//! A bot's model settings: how hard the model is asked to think, and which model looks at pictures.
//!
//! A bot on this host carries a `binding.json`, and both facts live in that binding beside `model`:
//! `effort` and `aux_model`. That is where the next turn reads them from, and a write goes through
//! `bot_admin::edit`, the same function `PATCH /v1/bots/{bot}` calls, so the two doors write one
//! file with one set of checks.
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
//!     "aux_model": null,                 // the binding's own value, null = inherit
//!     "source": "binding" }
//! ```

use crate::harness::binding;
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

/// The levels the sheet offers, in its own order: `""` is "provider default", `none` is "Off", and
/// an older engine stored thinking-off as `false` — `none` is the word the sheet and `PATCH` use. A
/// level either surface adds later still round-trips, because the current value is always shown.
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

/// `GET /v1/bots/{bot}/model-settings` — the effort level and the aux/vision model.
///
/// A bot with a binding answers from it; anything else is not a bot this host runs, and the sheet
/// shows its own sentence for a `404`.
pub async fn get_settings(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_profile(&profile) {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid bot name"));
    }
    let bound = load_binding_bot(&st, &profile)?
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no such bot"))?;
    Ok(Json(binding_view(&bound)))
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
    Err(bad(StatusCode::NOT_FOUND, "no such bot"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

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