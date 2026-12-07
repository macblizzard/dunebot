//! Bridge-owned collections: bot icons, defaults, disabled bots, approvals, push.
//!
//! Categories used to live in this file as a SQLite document. They are the host's own file now
//! (`categories.rs`), because a category is a fact both devices read and the engine may also own.
//!
//! These are exactly the things the *host service* owns and the engine does not: they are UI state,
//! not agent state, so they live in our SQLite documents and survive an engine swap. Shapes match the
//! Swift decoders field-for-field (checked against `BotCategories.swift`, `BotDefaults.swift`,
//! `ApprovalSettings.swift`, `BotIconPicker.swift`).


use crate::routes::{require_device, AppState};
use crate::store::Store;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::path::Path as FsPath;
use std::sync::Arc;

type AuthFail = (StatusCode, Json<Value>);

const DOC_DEFAULTS: &str = "bot_defaults";
pub(crate) const DOC_ICONS: &str = "bot_icons";
const DOC_DISABLED: &str = "bots_disabled";
const DOC_APPROVALS: &str = "approvals";
/// The owner's Settings → Chat switch, host-wide because it outlives any one device and every
/// harness must obey the same answer.
const DOC_HARNESS_SETTINGS: &str = "harness_settings";

// ---- bot defaults -----------------------------------------------------------------

fn defaults_doc_in(store: &Store) -> Value {
    store.doc_or(
        DOC_DEFAULTS,
        json!({"soul": {"text": "", "chars": 0, "present": false}, "built_in": null}),
    )
}

fn defaults_doc(st: &AppState) -> Value {
    defaults_doc_in(&st.store)
}

/// The baseline every new bot is born with when the owner has saved nothing of their own.
///
/// Compiled in rather than read from the install: a fresh host has no file to read, and the owner
/// who reported an empty soul was on exactly such a host. `include_str!` means the text ships in
/// the binary, so "the default is missing" cannot be a state this host is in.
pub(crate) const BUILTIN_SOUL: &str = include_str!("../assets/default-soul.md");

/// The soul a new bot starts from: the one the settings screen saved, else [`BUILTIN_SOUL`].
///
/// Read from the same document `GET /v1/bot-defaults` serves, opening the state directory's own
/// store rather than taking an [`AppState`]: `bot_admin::create` runs without one — the web form's
/// create does too — and both must seed exactly the bytes the pane shows. A saved default wins, so
/// an owner who writes their own baseline keeps it. Nothing saved (or only whitespace) means the
/// built-in baseline, never an empty soul: a new bot with no instructions was the bug that prompted
/// this. A store that cannot be read falls back to the built-in for the same reason.
pub(crate) fn default_soul(home: &FsPath) -> Option<String> {
    let saved = Store::open(&home.join("bridge.db"))
        .ok()
        .and_then(|store| {
            let doc = defaults_doc_in(&store);
            doc.get("soul")
                .and_then(|soul| soul.get("text"))
                .and_then(|text| text.as_str())
                .map(str::to_string)
        })
        .filter(|text| !text.trim().is_empty());
    Some(saved.unwrap_or_else(|| BUILTIN_SOUL.trim_end().to_string()))
}

pub async fn get_defaults(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    Ok(Json(defaults_doc(&st)))
}

pub async fn put_defaults_soul(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    let mut doc = defaults_doc(&st);
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    doc["soul"] = json!({
        "text": text,
        "chars": text.chars().count(),
        "present": !text.trim().is_empty(),
        // ISO-8601, not epoch seconds: the app decodes this with `.iso8601`, and a float fails the
        // whole document rather than just the field.
        "updated_at": crate::backup::now_iso(),
    });
    st.store.set_doc(DOC_DEFAULTS, &doc);
    Ok(Json(doc))
}

// ---- bot icons --------------------------------------------------------------------

/// A face's own entry: the chosen face (`avatar`), and optionally the avatar it draws itself with
/// (`definition`, the open-bot-avatar v1 JSON), that avatar's colour (`color`) and the material it
/// is painted in (`material`: `solid` or `glass`).
///
/// The document predates all three, so every field is optional and a missing one is not a change;
/// an absent `material` is `solid`, which is what every stored face already is. The shapes are
/// decoded by the apps' `BotIconService` / `MacBotIconService` field-for-field.
fn face_entry(doc: &Value, bot: &str) -> Value {
    doc.get("faces")
        .and_then(|faces| faces.get(bot))
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub async fn get_icons(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    let doc = st.store.doc_or(DOC_ICONS, json!({"faces": {}, "icons": {}}));
    Ok(Json(doc))
}

/// A bad definition is refused with the validator's own reason, and nothing is written: a partial
/// save here would leave a bot wearing half an avatar.
fn bad_request(reason: String) -> AuthFail {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "detail": reason })),
    )
}

pub async fn put_icon(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(bot): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    let mut doc = st.store.doc_or(DOC_ICONS, json!({"faces": {}, "icons": {}}));
    let mut entry = face_entry(&doc, &bot);
    let has = |key: &str| body.get(key).is_some();

    // The chosen face: a string sets it; an absent or null one clears it. That is exactly what the
    // pre-avatar picker has always sent, so an old client keeps its meaning.
    if has("avatar") {
        match body.get("avatar").and_then(|v| v.as_str()) {
            Some(avatar) => entry["avatar"] = json!(avatar),
            None => {
                if let Some(object) = entry.as_object_mut() {
                    object.remove("avatar");
                }
            }
        }
    }

    // The generated avatar: `null` clears it, an object must validate. The material is cleared with
    // it: a material describes how to paint a definition, and one left behind would be a setting
    // for a face that no longer exists.
    if has("definition") {
        match body.get("definition") {
            Some(Value::Null) | None => {
                if let Some(object) = entry.as_object_mut() {
                    object.remove("definition");
                    object.remove("material");
                }
            }
            Some(definition) => match crate::bot_avatar::validate(definition) {
                Ok(spec) => entry["definition"] = spec.to_json(),
                Err(errors) => {
                    // The first reason leads, the rest follow: an editor shows one line and may
                    // expand the list.
                    let lead = errors.first().cloned().unwrap_or_default();
                    let mut detail = format!("invalid avatar definition: {lead}");
                    if errors.len() > 1 {
                        detail.push_str(&format!(" (and {} more)", errors.len() - 1));
                    }
                    return Err(bad_request(detail));
                }
            },
        }
    }

    // The avatar's colour, overridable per bot. `null` falls back to the palette colour.
    if has("color") {
        match body.get("color").and_then(|v| v.as_str()) {
            Some(color) if crate::bot_avatar::is_hex_color(color) => entry["color"] = json!(color),
            Some(color) => {
                return Err(bad_request(format!(
                    "color must be #rgb or #rrggbb, not {color:?}"
                )))
            }
            None => {
                if let Some(object) = entry.as_object_mut() {
                    object.remove("color");
                }
            }
        }
    }

    // The material: `null` falls back to `solid` (the field is simply dropped), and anything that is
    // neither `solid` nor `glass` is refused with the contract's reason and nothing is written.
    if has("material") {
        match body.get("material") {
            Some(Value::Null) | None => {
                if let Some(object) = entry.as_object_mut() {
                    object.remove("material");
                }
            }
            Some(value) => match crate::bot_avatar::parse_material(value) {
                Ok(material) => entry["material"] = json!(material),
                Err(reason) => return Err(bad_request(reason)),
            },
        }
    }

    if let Some(faces) = doc["faces"].as_object_mut() {
        // Nothing left to say about this bot: keep the document clean for the next reader.
        if entry.as_object().map(|o| o.is_empty()).unwrap_or(false) {
            faces.remove(&bot);
        } else {
            faces.insert(bot, entry);
        }
    }
    st.store.set_doc(DOC_ICONS, &doc);
    Ok(Json(doc))
}

// ---- disabled bots ----------------------------------------------------------------

pub async fn get_disabled(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    Ok(Json(st.store.doc_or(DOC_DISABLED, json!({"disabled": []}))))
}

/// A deleted bot must not keep a disabled marker that a later bot with the same name inherits —
/// the purge route clears it here, beside the document the toggle writes.
///
/// It takes the store rather than the whole [`AppState`] on purpose: the bot lifecycle must work on
/// a host with no engine, and nothing about this document needs an engine socket.
pub(crate) fn forget_disabled(store: &crate::store::Store, profile: &str) {
    let mut doc = store.doc_or(DOC_DISABLED, json!({"disabled": []}));
    if let Some(arr) = doc["disabled"].as_array_mut() {
        arr.retain(|v| v.as_str() != Some(profile));
    }
    store.set_doc(DOC_DISABLED, &doc);
}

/// Turn a bot off (`{"enabled": false}`) or back on. Cosmetic for now: pausing the engine's cron jobs
/// is the production behaviour and lands with the routines routes.
pub async fn post_bot_state(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    let enabled = body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
    let mut doc = st.store.doc_or(DOC_DISABLED, json!({"disabled": []}));
    if let Some(arr) = doc["disabled"].as_array_mut() {
        arr.retain(|v| v.as_str() != Some(profile.as_str()));
        if !enabled {
            arr.push(json!(profile));
        }
    }
    st.store.set_doc(DOC_DISABLED, &doc);
    Ok(Json(json!({"profile": profile, "enabled": enabled})))
}

// ---- reasoning ---------------------------------------------------------------------

/// Whether every harness turn should run with thinking off.
///
/// Stored as a document rather than an environment variable because both apps read and write it,
/// and because it must survive a restart of the host. The turn path asks this once per turn.
pub(crate) fn reasoning_disabled(store: &Store) -> bool {
    store
        .doc_or(DOC_HARNESS_SETTINGS, json!({"reasoning": "on"}))
        .get("reasoning")
        .and_then(Value::as_str)
        .map(|value| value.eq_ignore_ascii_case("off"))
        .unwrap_or(false)
}

/// `GET /v1/settings/reasoning`
pub async fn get_reasoning(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    Ok(Json(json!({"disabled": reasoning_disabled(&st.store)})))
}

/// `PUT /v1/settings/reasoning` — `{"disabled": true}` turns thinking off for every harness.
///
/// The parked children are closed after the write: a warm child was spawned under the old answer,
/// and the next turn must open (or reuse a session) under the new one. Closing is the only way
/// `omp`'s `--thinking off` reaches a process that is already running.
pub async fn put_reasoning(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    let disabled = body.get("disabled").and_then(Value::as_bool).unwrap_or(false);
    st.store.set_doc(
        DOC_HARNESS_SETTINGS,
        &json!({"reasoning": if disabled { "off" } else { "on" }}),
    );
    for driver in crate::harness::drivers::DRIVERS {
        crate::harness::warm::Pool::shared().close_driver(driver.id).await;
    }
    Ok(Json(json!({"disabled": disabled})))
}

// ---- approvals --------------------------------------------------------------------

/// The host's three spellings — the same ones `dune_cli.approval_mode` and the apps use. A mode
/// outside this list is not guessed at; it is treated as unset, which asks the owner.
const APPROVAL_MODES: [&str; 3] = ["manual", "smart", "off"];

/// What an unset host runs. It is the pane's recommended mode and the app pre-fills it on first
/// load, so the fleet report can say what the host will do rather than leaving the answer blank.
const APPROVAL_FALLBACK: &str = "smart";

fn approvals_doc_in(store: &Store) -> Value {
    store.doc_or(
        DOC_APPROVALS,
        json!({"mode": null, "profiles": {}, "unset": [], "updated": [], "failed": {}}),
    )
}

/// The approval mode saved for the whole host, or `None` when nobody has chosen one. This is what
/// the turn path reads: one document, one answer, for every bot and every driver.
pub(crate) fn saved_mode(store: &Store) -> Option<String> {
    approvals_doc_in(store)
        .get("mode")
        .and_then(Value::as_str)
        .filter(|mode| APPROVAL_MODES.contains(mode))
        .map(str::to_string)
}

/// Whether this host has been told to answer permission requests itself. `off` is the pane's
/// "Allow always"; `manual`, `smart` and an unset host all ask the owner, which is the historical
/// rule. Read when a turn is claimed, so a mode chosen mid-turn applies to the next one.
pub(crate) fn auto_approve(store: &Store) -> bool {
    saved_mode(store).as_deref() == Some("off")
}

/// Every bot this host can run: a harness binding under `$DUNE_HOME/bots/<id>` plus the engine's
/// own `profiles/<id>`, deduped and sorted — the same union the bot list draws. Names that are not
/// valid bot ids are skipped: they would become a path segment anywhere else.
fn host_bots(home: &FsPath, data_home: &FsPath) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let push = |dir: &FsPath, ids: &mut Vec<String>| {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if !entry.path().is_dir() {
                    continue;
                }
                if let Some(name) = entry.file_name().to_str() {
                    if crate::harness::binding::valid_bot_id(name) && !ids.iter().any(|id| id == name) {
                        ids.push(name.to_string());
                    }
                }
            }
        }
    };
    push(&home.join("bots"), &mut ids);
    push(&data_home.join("profiles"), &mut ids);
    ids.sort();
    ids
}

/// The shape both approvals routes answer with. The setting is host-wide, so `profiles` names
/// every bot on the host and the mode it runs under — the effective mode, which is the saved one
/// or the recommended fallback while nothing is saved. `unset` is the bots with no saved mode, so
/// the apps can apply the recommended default once. Counting `profiles` is therefore counting
/// bots: an empty document can no longer read as "applies to 0".
fn approvals_view(st: &AppState, updated: bool) -> Value {
    let saved = saved_mode(&st.store);
    let effective = saved.clone().unwrap_or_else(|| APPROVAL_FALLBACK.to_string());
    let bots = host_bots(&st.home, &st.data_home);
    let mut profiles = serde_json::Map::new();
    for bot in &bots {
        profiles.insert(bot.clone(), json!(effective));
    }
    let unset = if saved.is_none() { bots.clone() } else { Vec::new() };
    json!({
        "mode": saved,
        "profiles": profiles,
        "unset": unset,
        "updated": if updated { json!(bots) } else { json!([]) },
        "failed": {},
        // Named separately from `profiles` so the sentence can say what it counts even before a
        // mode is chosen, and so a host with no bots is distinguishable from a broken document.
        "bots": bots.len(),
    })
}

pub async fn get_approvals(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    Ok(Json(approvals_view(&st, false)))
}

pub async fn put_approvals(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or("");
    if !APPROVAL_MODES.contains(&mode) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"detail": format!(
                "`mode` must be one of {} — got `{mode}`",
                APPROVAL_MODES.join(", ")
            )})),
        ));
    }
    let mut doc = approvals_doc_in(&st.store);
    doc["mode"] = json!(mode);
    st.store.set_doc(DOC_APPROVALS, &doc);
    // The answer is the same shape as GET: what the host will now do, for every bot, not an echo
    // of what was written.
    Ok(Json(approvals_view(&st, true)))
}

// ---- rooms / push / previews ------------------------------------------------------

/// Rooms are hosted by the engine (`groups.*`); the empty list keeps the sidebar honest until the
/// relay side of rooms lands.
pub async fn get_rooms(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, AuthFail> {
    require_device(&st, &headers)?;
    Ok(Json(json!([])))
}

// Previews and push are not documents and are not answered here: `previews.rs` reads each
// profile's state.db (read-only) for the bot list's last line, and `push.rs` owns the Bark relay.
// This module used to carry stubs for both; two answers for one route is how a list ends up empty
// while the database is full.

#[cfg(test)]
mod tests {
    //! The avatar half of the bot-icon document, through the real handlers.
    //!
    //! These call `get_icons`/`put_icon` themselves — not a copy of their body — so the route's
    //! auth gate, the document merge and the validator's refusal are all exercised together. The
    //! state is a throwaway `bridge.db` (`crate::test_support::state`), and the bearer is the local
    //! token that state installs.

    use super::*;
    use axum::extract::{Path, State};

    const LOCAL: &str = "test-local-token";

    fn auth() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {LOCAL}").parse().unwrap(),
        );
        headers
    }

    fn definition() -> Value {
        json!({
            "version": 1,
            "id": "box",
            "name": "Box",
            "body": { "path": "M20 20 H80 V80 H20 Z" },
            "eyes": { "x": 50, "y": 46, "spacing": 15, "scale": 1 },
        })
    }

    async fn put(st: &Arc<AppState>, bot: &str, body: Value) -> Result<Json<Value>, AuthFail> {
        put_icon(State(Arc::clone(st)), auth(), Path(bot.to_string()), Json(body)).await
    }

    async fn get(st: &Arc<AppState>) -> Value {
        get_icons(State(Arc::clone(st)), auth()).await.expect("icons").0
    }

    #[tokio::test]
    async fn a_definition_and_colour_round_trip_through_the_document() {
        let dir = crate::test_support::scratch("bot-avatar-round-trip");
        let st = Arc::new(crate::test_support::state(&dir));

        let _ = put(&st, "cody", json!({
            "avatar": "#A97EFE::shape_1",
            "definition": definition(),
            "color": "#A97EFE",
        }))
        .await
        .expect("a valid definition is stored");

        let stored = get(&st).await;
        assert_eq!(stored["faces"]["cody"]["avatar"], json!("#A97EFE::shape_1"));
        assert_eq!(stored["faces"]["cody"]["definition"], definition());
        assert_eq!(stored["faces"]["cody"]["color"], json!("#A97EFE"));

        // A second GET reads the document back from SQLite, which is what a paired device sees.
        let again = get(&st).await;
        assert_eq!(again["faces"]["cody"]["definition"], definition());
    }

    #[tokio::test]
    async fn an_invalid_definition_is_refused_and_nothing_is_written() {
        let dir = crate::test_support::scratch("bot-avatar-refusal");
        let st = Arc::new(crate::test_support::state(&dir));

        let mut bad = definition();
        bad["body"]["path"] = json!("M20 20 H140 V80 H20 Z");
        let (status, body) = put(&st, "cody", json!({ "definition": bad }))
            .await
            .expect_err("a path leaving the box must be refused");
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let detail = body.0["detail"].as_str().unwrap_or_default();
        assert!(detail.contains("invalid avatar definition"), "{detail}");
        assert!(detail.contains("right edge x=140"), "{detail}");

        assert_eq!(get(&st).await["faces"].as_object().map(|f| f.len()), Some(0));
    }

    #[tokio::test]
    async fn a_bad_colour_is_refused() {
        let dir = crate::test_support::scratch("bot-avatar-colour");
        let st = Arc::new(crate::test_support::state(&dir));
        let (status, body) = put(&st, "cody", json!({ "color": "orange" }))
            .await
            .expect_err("a colour that is not hex must be refused");
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.0["detail"].as_str().unwrap_or_default().contains("color"));
    }

    #[tokio::test]
    async fn clearing_the_avatar_clears_the_entry_but_the_face_alone_keeps_it() {
        let dir = crate::test_support::scratch("bot-avatar-clear");
        let st = Arc::new(crate::test_support::state(&dir));

        let _ = put(&st, "cody", json!({ "avatar": "#A97EFE", "definition": definition() }))
            .await
            .expect("stored");
        // The old picker's own write: it only ever sends `avatar`, and clearing the face must not
        // touch the avatar it does not know about.
        let _ = put(&st, "cody", json!({ "avatar": null }))
            .await
            .expect("cleared face");
        assert_eq!(get(&st).await["faces"]["cody"]["definition"], definition());

        let _ = put(&st, "cody", json!({ "definition": null }))
            .await
            .expect("cleared avatar");
        assert_eq!(get(&st).await["faces"].as_object().map(|f| f.len()), Some(0));
    }

    #[tokio::test]
    async fn a_material_round_trips_beside_the_definition() {
        let dir = crate::test_support::scratch("bot-avatar-material");
        let st = Arc::new(crate::test_support::state(&dir));

        let _ = put(&st, "cody", json!({
            "definition": definition(),
            "color": "#A97EFE",
            "material": "glass",
        }))
        .await
        .expect("glass is a material");

        let stored = get(&st).await;
        assert_eq!(stored["faces"]["cody"]["material"], json!("glass"));
        // …and it is in SQLite, which is what a paired device reads on the next launch.
        assert_eq!(get(&st).await["faces"]["cody"]["material"], json!("glass"));

        // Back to solid: the field is stored, not dropped, because a bot may choose it explicitly.
        let _ = put(&st, "cody", json!({ "material": "solid" }))
            .await
            .expect("solid is a material");
        assert_eq!(get(&st).await["faces"]["cody"]["material"], json!("solid"));
    }

    #[tokio::test]
    async fn an_absent_material_is_not_written_and_means_solid() {
        let dir = crate::test_support::scratch("bot-avatar-material-absent");
        let st = Arc::new(crate::test_support::state(&dir));

        let _ = put(&st, "cody", json!({ "definition": definition(), "color": "#A97EFE" }))
            .await
            .expect("stored");
        // Absent, not defaulted into the document: nothing already saved is rewritten, and every
        // reader treats a missing field as solid.
        assert!(get(&st).await["faces"]["cody"].get("material").is_none());

        // An explicit null is the same thing: solid, and not a value in the document.
        let _ = put(&st, "cody", json!({ "material": null })).await.expect("null clears");
        assert!(get(&st).await["faces"]["cody"].get("material").is_none());
    }

    #[tokio::test]
    async fn an_unknown_material_is_refused_and_nothing_is_written() {
        let dir = crate::test_support::scratch("bot-avatar-material-refusal");
        let st = Arc::new(crate::test_support::state(&dir));

        let (status, body) = put(&st, "cody", json!({
            "definition": definition(),
            "material": "chrome",
        }))
        .await
        .expect_err("chrome is not a material");
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let detail = body.0["detail"].as_str().unwrap_or_default();
        // The sentence names every material the runtime does accept, so an editor can show it as-is.
        assert_eq!(
            detail,
            "material must be \"solid\", \"glass\", \"matte\" or \"metal\", not \"chrome\""
        );
        // The whole write is refused, not just the field: a bot must not keep half a change.
        assert_eq!(get(&st).await["faces"].as_object().map(|f| f.len()), Some(0));
    }

    #[tokio::test]
    async fn every_material_the_app_offers_round_trips_through_the_document() {
        // The table in `BotAvatarMaterial.swift` grows, and this is the host's own check that each
        // row it names is storable — the Python guard compares the two lists, this stores them.
        let dir = crate::test_support::scratch("bot-avatar-materials-round-trip");
        let st = Arc::new(crate::test_support::state(&dir));

        for material in crate::bot_avatar::MATERIALS {
            let _ = put(&st, "cody", json!({ "definition": definition(), "material": material }))
                .await
                .unwrap_or_else(|(status, body)| {
                    panic!("{material} is not storable: {status} {}", body.0)
                });
            assert_eq!(get(&st).await["faces"]["cody"]["material"], json!(material));
        }
    }

    #[tokio::test]
    async fn clearing_the_definition_clears_the_material_with_it() {
        let dir = crate::test_support::scratch("bot-avatar-material-clear");
        let st = Arc::new(crate::test_support::state(&dir));

        let _ = put(&st, "cody", json!({ "definition": definition(), "material": "glass" }))
            .await
            .expect("stored");
        assert_eq!(get(&st).await["faces"]["cody"]["material"], json!("glass"));

        let _ = put(&st, "cody", json!({ "definition": null }))
            .await
            .expect("cleared");
        // A material describes how to paint a definition; with the definition gone it is a setting
        // for a face that does not exist, and the whole entry goes.
        assert_eq!(get(&st).await["faces"].as_object().map(|f| f.len()), Some(0));
    }

    // ---- approvals ----------------------------------------------------------------

    async fn put_mode(st: &Arc<AppState>, body: Value) -> Result<Json<Value>, AuthFail> {
        put_approvals(State(Arc::clone(st)), auth(), Json(body)).await
    }

    async fn get_mode(st: &Arc<AppState>) -> Value {
        get_approvals(State(Arc::clone(st)), auth()).await.expect("approvals").0
    }

    fn bot_dirs(st: &Arc<AppState>, bots: &[&str]) {
        for bot in bots {
            std::fs::create_dir_all(st.home.join("bots").join(bot).join("harness"))
                .expect("binding dir");
        }
    }

    #[tokio::test]
    async fn a_host_wide_mode_is_reported_for_every_bot_on_the_host() {
        let dir = crate::test_support::scratch("approvals-fleet");
        let st = Arc::new(crate::test_support::state(&dir));
        bot_dirs(&st, &["aria", "cody", "jason"]);
        // The engine knows a profile the bindings do not, and one bot both sources know: the
        // union is counted once, which is what the bot list draws.
        std::fs::create_dir_all(st.data_home.join("profiles").join("aria"))
            .expect("engine profile");

        let saved = put_mode(&st, json!({"mode": "off"})).await.expect("mode saved").0;
        assert_eq!(saved["mode"], json!("off"));
        assert_eq!(saved["bots"], json!(3), "{saved}");
        for bot in ["aria", "cody", "jason"] {
            assert_eq!(saved["profiles"][bot], json!("off"), "{saved}");
        }
        assert_eq!(saved["unset"], json!([]));
        assert_eq!(saved["updated"].as_array().map(|a| a.len()), Some(3));

        // A paired device reads the same answer back through GET, from SQLite.
        let again = get_mode(&st).await;
        assert_eq!(again["mode"], json!("off"));
        assert_eq!(again["profiles"]["cody"], json!("off"));
        assert_eq!(again["bots"], json!(3));
    }

    #[tokio::test]
    async fn with_no_mode_saved_the_recommended_mode_is_what_the_host_runs() {
        let dir = crate::test_support::scratch("approvals-unset");
        let st = Arc::new(crate::test_support::state(&dir));
        bot_dirs(&st, &["aria"]);

        let view = get_mode(&st).await;
        assert_eq!(view["mode"], Value::Null);
        // The fallback is the pane's recommended Auto, and the app applies it once — so the fleet
        // report says what the host will do, not a blank.
        assert_eq!(view["profiles"]["aria"], json!("smart"));
        assert_eq!(view["unset"], json!(["aria"]));
        assert_eq!(view["bots"], json!(1));
    }

    #[tokio::test]
    async fn a_mode_outside_the_three_spellings_is_refused_not_stored() {
        let dir = crate::test_support::scratch("approvals-refusal");
        let st = Arc::new(crate::test_support::state(&dir));
        bot_dirs(&st, &["aria"]);

        let (status, body) = put_mode(&st, json!({"mode": "allow-everything"}))
            .await
            .expect_err("a mode the turn path does not know is not guessed at");
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body.0["detail"]
                .as_str()
                .unwrap_or_default()
                .contains("manual, smart, off"),
            "{body:?}"
        );
        // Nothing was written: the host still runs the unset behaviour (the recommended fallback,
        // which asks), and the pane does not show a mode nobody can honour.
        let view = get_mode(&st).await;
        assert_eq!(view["mode"], Value::Null);
        assert_eq!(view["profiles"]["aria"], json!("smart"));
    }

    #[tokio::test]
    async fn the_turn_path_reads_the_same_document() {
        let dir = crate::test_support::scratch("approvals-turn-path");
        let st = Arc::new(crate::test_support::state(&dir));

        assert!(!auto_approve(&st.store), "an unset host asks");
        let _ = put_mode(&st, json!({"mode": "manual"})).await.expect("saved");
        assert!(!auto_approve(&st.store), "manual asks");
        let _ = put_mode(&st, json!({"mode": "off"})).await.expect("saved");
        assert!(auto_approve(&st.store), "off is Allow always");
    }
}
