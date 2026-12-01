//! A bot's model settings: how hard the model is asked to think, and which model looks at pictures.
//!
//! There are two kinds of bot on this host, and both answer the same two routes:
//!
//! * **A harness bot** (it carries a `binding.json`) keeps both facts in that binding, beside
//!   `model`: `effort` and `aux_model`. That is where its next turn already reads the model from, and
//!   it needs no engine — the read below is a file read, and a write goes through
//!   `bot_admin::edit`, the same function `PATCH /v1/bots/{bot}` calls, so the two doors write one
//!   file with one set of checks.
//! * **An engine bot** keeps them in the profile's `config.yaml`
//!   (`agent.reasoning_effort` and `auxiliary.vision.*`), which is where the engine reads them. The
//!   write is a merge, not a replacement: only the keys this sheet owns may change.
//!
//! ```text
//! GET  /v1/bots/{bot}/model-settings
//! PUT  /v1/bots/{bot}/model-settings
//!   { "effort": "high" | "",             // the level names the sheet shows ("", minimal, low,
//!                                        //   medium, high, xhigh, max, ultra, none)
//!     "vision_provider": "auto",         // "auto" is `Inherit the bot's model`
//!     "vision_model": "opencode-go/gpt-5" }
//! → { "bot": "aria", "effort": "high", "efforts": ["", "minimal", …],
//!     "vision_provider": "auto", "vision_model": "",
//!     "vision": { "provider": "auto", "model": "" },
//!     "aux_model": null,                 // harness bots: the binding's own value, null = inherit
//!     "source": "binding" }              // else "engine"
//! ```

use crate::harness::binding;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

/// The levels the sheet offers, in its own order: `""` is "provider default", `none` is "Off" (the
/// engine stores thinking-off as `false`, but `none` is the word the sheet and `PATCH` use). A level
/// either surface adds later still round-trips, because the current value is always shown.
const EFFORTS: [&str; 9] = ["", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "none"];

/// The words that mean "pictures go to the bot's own model", as the apps send them: the sheet's
/// `Inherit the bot's model` row writes the provider `auto`, and the model may be blank or `inherit`.
fn is_inherit(provider: Option<&str>, model: Option<&str>) -> bool {
    let model = model.map(str::trim).unwrap_or_default();
    model.is_empty()
        || model.eq_ignore_ascii_case(binding::AUX_INHERIT)
        || provider.map(|p| p.trim().eq_ignore_ascii_case("auto")).unwrap_or(false)
}

/// The level list both surfaces draw, in the sheet's order: provider default first, then the levels.
fn effort_levels() -> Vec<String> {
    EFFORTS.iter().map(|e| (*e).to_string()).collect()
}

fn valid_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= 64
        && profile.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn config_path(st: &AppState, profile: &str) -> PathBuf {
    st.engine_home.join("profiles").join(profile).join("config.yaml")
}

/// A harness bot's two answers, from its binding, in the shape the apps decode.
///
/// `vision.provider` is `auto` when nothing is pinned — that is the apps' word for "inherit", and it
/// is what the sheet ticks. `vision.model` is the stored id whole (`provider/model`), because that is
/// what the sheet compares an option against to tick it.
fn binding_view(bound: &binding::BoundBot) -> Value {
    let effort = bound.binding.effort.clone().unwrap_or_default();
    let aux = bound.binding.aux_model.clone();
    let provider = aux
        .as_deref()
        .map(|id| crate::model_catalogue::split_model(id).0)
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "auto".to_string());
    let model = aux.clone().unwrap_or_default();
    json!({
        "bot": bound.bot_id,
        "effort": effort,
        "efforts": effort_levels(),
        // The flat pair stays for older readers; the app reads the nested object.
        "vision_provider": provider,
        "vision_model": model,
        "vision": { "provider": provider, "model": model },
        // The binding's own value: `null` is inherit, and a harness host can say that out loud.
        "aux_model": aux,
        "source": "binding",
    })
}

fn load_binding_bot(st: &AppState, profile: &str) -> Result<Option<binding::BoundBot>, Fail> {
    if !binding::has_binding_file(&st.home, profile) {
        return Ok(None);
    }
    binding::load(&st.home, profile).map(Some).map_err(|e| {
        bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("the binding of `{profile}` could not be read: {}", e.message),
        )
    })
}

fn load(path: &PathBuf) -> serde_yaml_ng::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&s).ok())
        .filter(|v| v.is_mapping())
        .unwrap_or(serde_yaml_ng::Value::Mapping(Default::default()))
}

fn get_str(doc: &serde_yaml_ng::Value, section: &str, key: &str) -> String {
    doc.get(section)
        .and_then(|s| s.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// `auxiliary.vision.<key>` — the shape every shipped config uses and the engine reads
/// (`agent/image_routing.py` → `cfg["auxiliary"]["vision"]["provider"|"model"]`,
/// `agent/auxiliary_client.py` → `_get_auxiliary_task_config("vision")`).
fn nested_char(doc: &serde_yaml_ng::Value, section: &str, block: &str, key: &str) -> String {
    doc.get(section)
        .and_then(|s| s.get(block))
        .and_then(|b| b.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// The vision pair the engine would actually use: the nested object first, then the flat
/// `auxiliary.vision_provider` / `vision_model` an older config (or a pre-fix write of ours) has.
///
/// This is the live bug this module had: it only read the flat pair, which neither shipped config
/// nor the engine writes, so the app's vision row showed `auto` on every bot forever.
fn vision_pair(doc: &serde_yaml_ng::Value) -> (String, String) {
    let mut provider = nested_char(doc, "auxiliary", "vision", "provider");
    let mut model = nested_char(doc, "auxiliary", "vision", "model");
    if provider.is_empty() {
        provider = get_str(doc, "auxiliary", "vision_provider");
    }
    if model.is_empty() {
        model = get_str(doc, "auxiliary", "vision_model");
    }
    (provider, model)
}

fn view(doc: &serde_yaml_ng::Value) -> Value {
    let effort = get_str(doc, "agent", "reasoning_effort");
    let (raw_provider, vision_model) = vision_pair(doc);
    let provider = if raw_provider.is_empty() {
        "auto".to_string()
    } else {
        raw_provider
    };
    json!({
        "effort": effort,
        // Bare strings, in the same order (the leading `""` is "provider default"), because the
        // app's decoder looks each entry up as a `String` and drops anything richer.
        "efforts": effort_levels(),
        // The flat pair stays for older readers; the app reads the nested object.
        "vision_provider": provider,
        "vision_model": vision_model,
        "vision": { "provider": provider, "model": vision_model },
        "source": "engine",
    })
}

/// `GET /v1/bots/{bot}/model-settings` — the effort level and the aux/vision model.
///
/// A bot with a binding answers from it, before the engine is consulted at all: a harness host has no
/// `profiles/<bot>/config.yaml` to read, and answering 404 there is what left both columns dead with
/// `The bot's config could not be read.` under them.
pub async fn get_settings(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot name"));
    }
    if let Some(bound) = load_binding_bot(&st, &profile)? {
        return Ok(Json(binding_view(&bound)));
    }
    let path = config_path(&st, &profile);
    if !path.is_file() {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }
    Ok(Json(view(&load(&path))))
}

/// Set the vision pair in the **nested** form the engine reads, preserving every sibling key.
///
/// A replacement would drop `auxiliary.vision.base_url`, `mode`, `timeout`, or
/// `auxiliary.free_only` — settings this sheet does not own but that the engine does read. So the
/// existing maps are cloned, one key is written, and the rest is put back untouched.
fn apply_vision(
    doc: &mut serde_yaml_ng::Value,
    provider: Option<&str>,
    model: Option<&str>,
) {
    let mut auxiliary = doc
        .get("auxiliary")
        .and_then(|v| v.as_mapping().cloned())
        .unwrap_or_default();
    let mut vision = auxiliary
        .get(serde_yaml_ng::Value::from("vision"))
        .and_then(|v| v.as_mapping().cloned())
        .unwrap_or_default();
    if let Some(provider) = provider {
        vision.insert(
            serde_yaml_ng::Value::from("provider"),
            serde_yaml_ng::Value::from(provider.trim()),
        );
    }
    if let Some(model) = model {
        vision.insert(
            serde_yaml_ng::Value::from("model"),
            serde_yaml_ng::Value::from(model.trim()),
        );
    }
    auxiliary.insert(
        serde_yaml_ng::Value::from("vision"),
        serde_yaml_ng::Value::Mapping(vision),
    );
    doc["auxiliary"] = serde_yaml_ng::Value::Mapping(auxiliary);
}

/// Set `agent.reasoning_effort`, preserving the rest of the `agent` block.
fn apply_effort(doc: &mut serde_yaml_ng::Value, effort: &str) {
    let mut agent = doc
        .get("agent")
        .and_then(|v| v.as_mapping().cloned())
        .unwrap_or_default();
    agent.insert(
        serde_yaml_ng::Value::from("reasoning_effort"),
        serde_yaml_ng::Value::from(effort),
    );
    doc["agent"] = serde_yaml_ng::Value::Mapping(agent);
}

/// Render and replace the config atomically: a half-written config would break the bot's next turn.
fn save(path: &std::path::Path, doc: &serde_yaml_ng::Value) -> Result<(), String> {
    let rendered = serde_yaml_ng::to_string(doc)
        .map_err(|e| format!("could not render config: {e}"))?;
    let tmp = path.with_extension("yaml.tmp");
    std::fs::write(&tmp, rendered).map_err(|e| format!("could not write config: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("could not save config: {e}"))
}

#[derive(Deserialize)]
pub struct SettingsPut {
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub vision_provider: Option<String>,
    #[serde(default)]
    pub vision_model: Option<String>,
}

pub async fn put_settings(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<SettingsPut>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot name"));
    }
    // A harness bot: the same write as `PATCH /v1/bots/{bot}`, through the same function, so the
    // effort is checked against one list and the aux model against one catalogue wherever it arrives
    // from. A refusal keeps its own code and sentence — an unknown level, or a provider this host
    // does not know — rather than becoming "the config could not be read".
    if binding::has_binding_file(&st.home, &profile) {
        let edit = crate::bot_admin::BotEdit {
            effort: body.effort.clone().map(Some),
            aux_model: if body.vision_provider.is_some() || body.vision_model.is_some() {
                Some(if is_inherit(body.vision_provider.as_deref(), body.vision_model.as_deref()) {
                    None
                } else {
                    body.vision_model.clone()
                })
            } else {
                None
            },
            ..Default::default()
        };
        crate::bot_admin::edit(&st.home, &profile, &edit)
            .map_err(|error| (error.status, Json(json!({"detail": error.detail, "code": error.code}))))?;
        let bound = load_binding_bot(&st, &profile)?
            .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no such bot"))?;
        return Ok(Json(binding_view(&bound)));
    }
    let path = config_path(&st, &profile);
    if !path.is_file() {
        return Err(bad(StatusCode::NOT_FOUND, "no such bot"));
    }
    let mut doc = load(&path);

    if let Some(effort) = body.effort.clone() {
        let effort = effort.trim().to_string();
        if !EFFORTS.contains(&effort.as_str()) {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("unknown effort level: {effort}"),
            ));
        }
        apply_effort(&mut doc, &effort);
    }

    if body.vision_provider.is_some() || body.vision_model.is_some() {
        apply_vision(
            &mut doc,
            body.vision_provider.as_deref(),
            body.vision_model.as_deref(),
        );
    }

    save(&path, &doc).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(view(&load(&path))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn parse(text: &str) -> serde_yaml_ng::Value {
        serde_yaml_ng::from_str(text).expect("yaml")
    }

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-settings-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// The shipped shape (`<engine-home>/profiles/<profile>/config.yaml`): nested provider/model.
    /// Before this fix the row read the flat pair, found nothing, and said "auto" forever.
    #[test]
    fn the_nested_vision_pair_is_what_the_app_shows() {
        let doc = parse(
            "auxiliary:\n  vision:\n    provider: opencode-go\n    model: deepseek-v4.1-flash\n",
        );
        let shown = view(&doc);
        assert_eq!(shown["vision"]["provider"], "opencode-go");
        assert_eq!(shown["vision"]["model"], "deepseek-v4.1-flash");
        assert_eq!(shown["vision_provider"], "opencode-go");
        assert_eq!(shown["vision_model"], "deepseek-v4.1-flash");
    }

    /// An older config (or one this module wrote before the fix) carries only the flat pair; it
    /// must still read, so the row does not go blank on upgrade.
    #[test]
    fn a_flat_only_config_still_reads() {
        let doc = parse("auxiliary:\n  vision_provider: groq\n  vision_model: llama-3.2-11b-vision\n");
        let shown = view(&doc);
        assert_eq!(shown["vision"]["provider"], "groq");
        assert_eq!(shown["vision"]["model"], "llama-3.2-11b-vision");
    }

    /// Both shapes present: the nested one the engine reads wins, even when the flat leftover
    /// disagrees.
    #[test]
    fn nested_beats_flat_when_both_exist() {
        let doc = parse(
            "auxiliary:\n  vision_provider: stale\n  vision_model: stale-model\n  vision:\n    provider: opencode-go\n    model: fresh-model\n",
        );
        let shown = view(&doc);
        assert_eq!(shown["vision"]["provider"], "opencode-go");
        assert_eq!(shown["vision"]["model"], "fresh-model");
    }

    /// The write must land where the engine looks, and must not eat any sibling: `base_url`,
    /// `mode` and `auxiliary.free_only` are settings this sheet does not own.
    #[test]
    fn a_vision_write_is_nested_and_preserves_every_sibling() {
        let mut doc = parse(
            "agent:\n  reasoning_effort: high\n  max_turns: 40\n\
             auxiliary:\n  free_only: true\n  vision:\n    provider: old\n    model: old-model\n    base_url: https://example.invalid/v1\n    mode: text\n\
             skills:\n  external_dirs: [/tmp/skills]\n",
        );
        apply_vision(&mut doc, Some(" opencode-go "), Some("deepseek-v4.1-flash"));

        // Render and re-parse: a round trip through the file is what the engine reads.
        let again = parse(&serde_yaml_ng::to_string(&doc).unwrap());
        assert_eq!(again["auxiliary"]["vision"]["provider"], "opencode-go");
        assert_eq!(again["auxiliary"]["vision"]["model"], "deepseek-v4.1-flash");
        assert_eq!(
            again["auxiliary"]["vision"]["base_url"],
            "https://example.invalid/v1",
            "base_url was lost"
        );
        assert_eq!(again["auxiliary"]["vision"]["mode"], "text", "mode was lost");
        assert_eq!(again["auxiliary"]["free_only"], true, "free_only was lost");
        assert_eq!(again["agent"]["reasoning_effort"], "high");
        assert_eq!(again["agent"]["max_turns"], 40);
        assert_eq!(again["skills"]["external_dirs"][0], "/tmp/skills");
        assert!(again["auxiliary"].get("vision_provider").is_none(), "no new flat key");
    }

    /// One half of the pair alone must not clear the other.
    #[test]
    fn writing_only_the_model_keeps_the_provider() {
        let mut doc = parse("auxiliary:\n  vision:\n    provider: opencode-go\n    model: old\n");
        apply_vision(&mut doc, None, Some("new-model"));
        let again = parse(&serde_yaml_ng::to_string(&doc).unwrap());
        assert_eq!(again["auxiliary"]["vision"]["provider"], "opencode-go");
        assert_eq!(again["auxiliary"]["vision"]["model"], "new-model");
    }

    /// The effort write is a merge too: a second key in `agent` must survive.
    #[test]
    fn an_effort_write_keeps_the_agent_block() {
        let mut doc = parse("agent:\n  reasoning_effort: low\n  max_turns: 12\n");
        apply_effort(&mut doc, "high");
        let again = parse(&serde_yaml_ng::to_string(&doc).unwrap());
        assert_eq!(again["agent"]["reasoning_effort"], "high");
        assert_eq!(again["agent"]["max_turns"], 12);
    }

    /// Full path on a real file: load → mutate → save → load → view. This is the handler's flow
    /// minus the HTTP layer, and it catches a temp-name or rename mistake the pure tests cannot.
    #[test]
    fn a_settings_write_round_trips_through_the_file() {
        let dir = scratch("roundtrip");
        let path = dir.join("config.yaml");
        std::fs::write(
            &path,
            "auxiliary:\n  vision:\n    provider: old\n    model: old-model\n    timeout: 30\n",
        )
        .unwrap();

        let mut doc = load(&path);
        apply_vision(&mut doc, Some("opencode-go"), Some("deepseek-v4.1-flash"));
        save(&path, &doc).expect("save");

        let shown = view(&load(&path));
        assert_eq!(shown["vision"]["provider"], "opencode-go");
        assert_eq!(shown["vision"]["model"], "deepseek-v4.1-flash");
        assert_eq!(load(&path)["auxiliary"]["vision"]["timeout"], 30);
        assert!(!path.with_extension("yaml.tmp").exists(), "temp file left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A harness bot's two answers come from the binding — this is the read that used to 404 on a
    /// host with no engine, which is what left both columns inert.
    #[test]
    fn a_binding_answers_the_shape_the_apps_decode() {
        let dir = scratch("binding-view");
        let harness = dir.join("bots/aria/harness");
        std::fs::create_dir_all(&harness).unwrap();
        std::fs::write(
            harness.join("binding.json"),
            r#"{"harness": "opencode", "model": "opencode-go/gpt-6-luna",
                "effort": "xhigh", "aux_model": "openai/gpt-5"}"#,
        )
        .unwrap();
        let bound = binding::load(&dir, "aria").expect("binding loads");
        let shown = binding_view(&bound);

        assert_eq!(shown["effort"], "xhigh", "the level the sheet ticks");
        assert_eq!(shown["aux_model"], "openai/gpt-5");
        // The app compares an option's id against `vision.model` to tick it, so the id travels whole.
        assert_eq!(shown["vision"]["model"], "openai/gpt-5");
        assert_eq!(shown["vision"]["provider"], "openai");
        assert_eq!(shown["vision_provider"], "openai");
        assert_eq!(shown["source"], "binding");

        // Every level the sheet draws is in the list, in its order, starting with provider default.
        let levels: Vec<String> = shown["efforts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(levels, ["", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "none"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No aux model pinned is the sheet's `Inherit the bot's model`, not a bot on "auto" it never
    /// chose.
    #[test]
    fn no_aux_model_reads_as_inherit() {
        let dir = scratch("binding-inherit");
        let harness = dir.join("bots/aria/harness");
        std::fs::create_dir_all(&harness).unwrap();
        std::fs::write(harness.join("binding.json"), r#"{"harness": "opencode"}"#).unwrap();
        let shown = binding_view(&binding::load(&dir, "aria").expect("load"));
        assert!(shown["aux_model"].is_null(), "{shown}");
        assert_eq!(shown["effort"], "", "no pin is provider default");
        assert_eq!(shown["vision"]["provider"], "auto");
        assert_eq!(shown["vision"]["model"], "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The three spellings a client may use for "inherit": a blank model, the word `inherit`, or the
    /// provider `auto`. None of them may be stored as a model id.
    #[test]
    fn the_words_for_inherit_are_all_the_same_answer() {
        assert!(is_inherit(Some("auto"), Some("")));
        assert!(is_inherit(None, Some("inherit")));
        assert!(is_inherit(None, Some("  ")));
        assert!(!is_inherit(Some("openai"), Some("openai/gpt-5")));
        assert!(!is_inherit(Some("auto-ish"), Some("auto-ish/m")));
    }
}
