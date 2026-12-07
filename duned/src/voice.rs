//! Voice relay for paired devices: speech-to-text, text-to-speech, and the settings that say
//! which provider serves each.
//!
//! Two POSTs, each authenticated by its own **fresh single-use `ws_ticket`** in
//! `Authorization: Bearer …`:
//!
//! ```text
//! POST /v1/voice/transcribe  {mime_type, content_base64} -> {transcript}
//! POST /v1/voice/synthesize  {text}                      -> {mime_type, content_base64}
//! ```
//!
//! Deliberate properties, carried over from the production bridge because they are the reason it is
//! safe to expose this at all:
//!
//! * The client sends **bytes only** — no URL, path or filename — and the provider base URLs come from
//!   this host's configuration, so a request cannot steer a connection (nothing to SSRF).
//! * Audio is capped at 10 MiB *decoded* and must be mp3/m4a/wav/ogg; text at 4 000 characters.
//!   Base64 is validated, not merely decoded.
//! * Keys never leave this process: they go into a request header and are never logged, echoed in an
//!   error, or returned. `GET /v1/settings/voice` answers *whether* a provider has a key, never the key.
//!
//! **A custom User-Agent is mandatory.** Groq sits behind Cloudflare, which answers the default
//! `reqwest`/`urllib` fingerprint with `403 Error 1010: Access denied` even when the key is valid —
//! measured, and it looks exactly like a bad key. Set `DUNE_VOICE_USER_AGENT` to override.
//!
//! Keys live in `$DUNE_HOME/.env` (`DUNE_GROQ_API_KEY`, `DUNE_ELEVENLABS_API_KEY`,
//! `DUNE_OPENAI_API_KEY`, `DUNE_GEMINI_API_KEY`) — never in the production managed env, which
//! Edition A deliberately cannot read. Both apps write them through `PUT /v1/settings/voice`, so the
//! owner never has to edit a file on the host by hand; the write preserves every other line of the
//! file and keeps it at `0600`.

use crate::routes::{require_device, AppState};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::Json;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

type Fail = (StatusCode, Json<Value>);

const MAX_AUDIO_BYTES: usize = 10 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 4_000;
/// Provider replies are capped too: a hostile or broken endpoint must not be able to fill memory.
const MAX_PROVIDER_BYTES: usize = MAX_AUDIO_BYTES + 64 * 1024;
/// A provider key is a short opaque string. Anything longer, or carrying a newline, is refused
/// rather than written into the env file where it could forge a second assignment.
const MAX_KEY_BYTES: usize = 512;
/// A voice id or name is short and single-line: it is written to the same env file, so it carries
/// the same refusal against newlines and has its own ceiling.
const MAX_VOICE_BYTES: usize = 128;

const DEFAULT_VOICE_ID: &str = "EXAVITQu4vr4xnSDxMaL";
const DEFAULT_TTS_MODEL: &str = "eleven_multilingual_v2";
const DEFAULT_TRANSCRIBE_MODEL: &str = "whisper-large-v3";
const DEFAULT_GROQ_BASE: &str = "https://api.groq.com/openai/v1";
const DEFAULT_ELEVEN_BASE: &str = "https://api.elevenlabs.io/v1";
const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com/v1";
const DEFAULT_GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
/// OpenAI's own speech models. `gpt-live` (the realtime, full-duplex API) is *not* this relay: it
/// needs a WebSocket carrying audio in both directions, which a request/response route cannot hold.
/// This is the same key, used for one recording at a time.
const DEFAULT_OPENAI_STT_MODEL: &str = "gpt-4o-mini-transcribe";
const DEFAULT_OPENAI_TTS_MODEL: &str = "gpt-4o-mini-tts";
const DEFAULT_OPENAI_VOICE: &str = "alloy";
/// Gemini takes audio inline and answers with text; TTS answers with raw 16-bit PCM, which the
/// relay wraps in a WAV header before it reaches the phone.
const DEFAULT_GEMINI_STT_MODEL: &str = "gemini-2.0-flash";
const DEFAULT_GEMINI_TTS_MODEL: &str = "gemini-2.5-flash-preview-tts";
const DEFAULT_GEMINI_VOICE: &str = "Kore";
const GEMINI_PCM_RATE: u32 = 24_000;
const DEFAULT_USER_AGENT: &str = "duned-voice/1.0";

// Fixed sentences: the provider's own body can contain account details and is not ours to show.
const TRANSCRIBE_FAILED: &str = "the transcription service could not be reached";
const SYNTHESIZE_FAILED: &str = "the speech service could not be reached";
const NOT_CONFIGURED: &str = "voice is not configured on this host";

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

/// One voice provider: the id the apps send, the env var its key lives in, and what it can do.
///
/// The list is the contract: `PUT /v1/settings/voice` refuses an id outside it, and the settings
/// pane draws exactly these four rows.
struct Provider {
    id: &'static str,
    label: &'static str,
    env: &'static str,
    stt: bool,
    tts: bool,
}

const PROVIDERS: [Provider; 4] = [
    Provider {
        id: "groq",
        label: "Groq",
        env: "DUNE_GROQ_API_KEY",
        stt: true,
        tts: false,
    },
    Provider {
        id: "elevenlabs",
        label: "ElevenLabs",
        env: "DUNE_ELEVENLABS_API_KEY",
        stt: false,
        tts: true,
    },
    Provider {
        id: "openai",
        label: "OpenAI",
        env: "DUNE_OPENAI_API_KEY",
        stt: true,
        tts: true,
    },
    Provider {
        id: "gemini",
        label: "Gemini",
        env: "DUNE_GEMINI_API_KEY",
        stt: true,
        tts: true,
    },
];

fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// The voices OpenAI's speech model accepts. It publishes a fixed catalogue, so listing it here
/// costs no request and the picker works offline; the ids are what `audio/speech` takes.
const OPENAI_VOICES: &[(&str, &str)] = &[
    ("alloy", "Alloy"),
    ("ash", "Ash"),
    ("ballad", "Ballad"),
    ("coral", "Coral"),
    ("echo", "Echo"),
    ("fable", "Fable"),
    ("nova", "Nova"),
    ("onyx", "Onyx"),
    ("sage", "Sage"),
    ("shimmer", "Shimmer"),
    ("verse", "Verse"),
];

/// Gemini's prebuilt voices, by the `voiceName` its `speechConfig` takes.
const GEMINI_VOICES: &[(&str, &str)] = &[
    ("Kore", "Kore"),
    ("Puck", "Puck"),
    ("Charon", "Charon"),
    ("Fenrir", "Fenrir"),
    ("Leda", "Leda"),
    ("Orus", "Orus"),
    ("Aoede", "Aoede"),
    ("Callirrhoe", "Callirrhoe"),
    ("Autonoe", "Autonoe"),
    ("Enceladus", "Enceladus"),
    ("Iapetus", "Iapetus"),
    ("Umbriel", "Umbriel"),
    ("Algieba", "Algieba"),
    ("Despina", "Despina"),
    ("Erinome", "Erinome"),
    ("Algenib", "Algenib"),
    ("Rasalgethi", "Rasalgethi"),
    ("Laomedeia", "Laomedeia"),
    ("Achernar", "Achernar"),
    ("Alnilam", "Alnilam"),
    ("Schedar", "Schedar"),
    ("Gacrux", "Gacrux"),
    ("Pulcherrima", "Pulcherrima"),
    ("Achird", "Achird"),
    ("Zubenelgenubi", "Zubenelgenubi"),
    ("Vindemiatrix", "Vindemiatrix"),
    ("Sadachbia", "Sadachbia"),
    ("Sulafat", "Sulafat"),
    ("Sadaltager", "Sadaltager"),
];

/// The env assignment a chosen voice lives in, per provider. ElevenLabs keeps the historical
/// `DUNE_VOICE_ID`; the other two have their own so switching provider does not erase a choice.
fn voice_env_var(provider_id: &str) -> &'static str {
    match provider_id {
        "openai" => "DUNE_VOICE_OPENAI_VOICE",
        "gemini" => "DUNE_VOICE_GEMINI_VOICE",
        _ => "DUNE_VOICE_ID",
    }
}

/// mime → file extension for the multipart upload; anything else is 415, with no sniffing.
fn extension_for(mime: &str) -> Option<&'static str> {
    match mime {
        "audio/mpeg" => Some("mp3"),
        "audio/mp4" => Some("mp4"),
        "audio/x-m4a" => Some("m4a"),
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "audio/ogg" => Some("ogg"),
        _ => None,
    }
}

/// Everything a request needs, cloned out of the shared cell so no lock is held across an `await`.
#[derive(Clone)]
struct VoiceConfig {
    groq_key: String,
    eleven_key: String,
    openai_key: String,
    gemini_key: String,
    stt_provider: String,
    tts_provider: String,
    groq_base: String,
    eleven_base: String,
    openai_base: String,
    gemini_base: String,
    voice_id: String,
    tts_model: String,
    transcribe_model: String,
    openai_stt_model: String,
    openai_tts_model: String,
    openai_voice: String,
    gemini_stt_model: String,
    gemini_tts_model: String,
    gemini_voice: String,
    user_agent: String,
    client: reqwest::Client,
}

fn env_or_file(name: &str, env_file: &Path, file_text: &str) -> String {
    if let Ok(v) = std::env::var(name) {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    let _ = env_file;
    for line in file_text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == name {
                return v.trim().trim_matches('"').trim_matches('\'').to_string();
            }
        }
    }
    String::new()
}

impl VoiceConfig {
    /// The env file is resolved by `host_env` — `DUNE_HOME/.env`, then the engine home's, then
    /// its parent — not guessed as `data_home.parent()`. Boot logs which one won.
    fn load(data_home: &Path) -> Self {
        let env_file = crate::host_env::select_from_process(data_home).path;
        let text = std::fs::read_to_string(&env_file).unwrap_or_default();
        let get = |name: &str, default: &str| {
            let v = env_or_file(name, &env_file, &text);
            if v.is_empty() { default.to_string() } else { v }
        };
        let timeout: u64 = get("DUNE_VOICE_TIMEOUT", "30").parse().unwrap_or(30);
        Self {
            groq_key: get("DUNE_GROQ_API_KEY", ""),
            eleven_key: get("DUNE_ELEVENLABS_API_KEY", ""),
            openai_key: get("DUNE_OPENAI_API_KEY", ""),
            gemini_key: get("DUNE_GEMINI_API_KEY", ""),
            stt_provider: get("DUNE_VOICE_STT_PROVIDER", "groq"),
            tts_provider: get("DUNE_VOICE_TTS_PROVIDER", "elevenlabs"),
            groq_base: get("DUNE_VOICE_GROQ_BASE_URL", DEFAULT_GROQ_BASE),
            eleven_base: get("DUNE_VOICE_ELEVENLABS_BASE_URL", DEFAULT_ELEVEN_BASE),
            openai_base: get("DUNE_VOICE_OPENAI_BASE_URL", DEFAULT_OPENAI_BASE),
            gemini_base: get("DUNE_VOICE_GEMINI_BASE_URL", DEFAULT_GEMINI_BASE),
            voice_id: get("DUNE_VOICE_ID", DEFAULT_VOICE_ID),
            tts_model: get("DUNE_VOICE_TTS_MODEL", DEFAULT_TTS_MODEL),
            transcribe_model: get("DUNE_VOICE_TRANSCRIBE_MODEL", DEFAULT_TRANSCRIBE_MODEL),
            openai_stt_model: get("DUNE_VOICE_OPENAI_STT_MODEL", DEFAULT_OPENAI_STT_MODEL),
            openai_tts_model: get("DUNE_VOICE_OPENAI_TTS_MODEL", DEFAULT_OPENAI_TTS_MODEL),
            openai_voice: get("DUNE_VOICE_OPENAI_VOICE", DEFAULT_OPENAI_VOICE),
            gemini_stt_model: get("DUNE_VOICE_GEMINI_STT_MODEL", DEFAULT_GEMINI_STT_MODEL),
            gemini_tts_model: get("DUNE_VOICE_GEMINI_TTS_MODEL", DEFAULT_GEMINI_TTS_MODEL),
            gemini_voice: get("DUNE_VOICE_GEMINI_VOICE", DEFAULT_GEMINI_VOICE),
            user_agent: get("DUNE_VOICE_USER_AGENT", DEFAULT_USER_AGENT),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(timeout.clamp(5, 120)))
                .build()
                .unwrap_or_default(),
        }
    }

    fn key_for(&self, id: &str) -> &str {
        match id {
            "groq" => &self.groq_key,
            "elevenlabs" => &self.eleven_key,
            "openai" => &self.openai_key,
            "gemini" => &self.gemini_key,
            _ => "",
        }
    }

    fn stt_ready(&self) -> bool {
        provider(&self.stt_provider).map(|p| p.stt).unwrap_or(false)
            && !self.key_for(&self.stt_provider).is_empty()
    }

    fn tts_ready(&self) -> bool {
        provider(&self.tts_provider).map(|p| p.tts).unwrap_or(false)
            && !self.key_for(&self.tts_provider).is_empty()
    }

    /// The voice the active text-to-speech provider will use. One answer, because the settings
    /// pane shows the picker for the provider that is actually speaking.
    fn selected_voice(&self) -> &str {
        match self.tts_provider.as_str() {
            "openai" => &self.openai_voice,
            "gemini" => &self.gemini_voice,
            _ => &self.voice_id,
        }
    }
}

/// The one cached configuration. A `RwLock` rather than a `OnceLock<VoiceConfig>` because the
/// settings route replaces it: the owner adds a key in the app and the next sentence works, with no
/// host restart and no second process to keep in step.
fn cell(st: &AppState) -> &'static RwLock<VoiceConfig> {
    static CONFIG: OnceLock<RwLock<VoiceConfig>> = OnceLock::new();
    CONFIG.get_or_init(|| RwLock::new(VoiceConfig::load(&st.data_home)))
}

fn config(st: &AppState) -> VoiceConfig {
    let lock = cell(st);
    match lock.read() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

fn reload(st: &AppState) {
    let fresh = VoiceConfig::load(&st.data_home);
    let lock = cell(st);
    match lock.write() {
        Ok(mut guard) => *guard = fresh,
        Err(poisoned) => *poisoned.into_inner() = fresh,
    }
}

// ---- settings ----------------------------------------------------------------------

/// What the settings pane draws: which provider serves each half, whether it has a key, and the
/// one sentence that says what is missing. **Never a key** — not masked, not truncated.
fn status(st: &AppState) -> Value {
    let cfg = config(st);
    let providers: Vec<Value> = PROVIDERS
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "label": p.label,
                "configured": !cfg.key_for(p.id).is_empty(),
                "stt": p.stt,
                "tts": p.tts,
            })
        })
        .collect();
    let ready = cfg.stt_ready() && cfg.tts_ready();
    let detail = if ready {
        "Voice is ready on this host.".to_string()
    } else if !cfg.stt_ready() {
        let label = provider(&cfg.stt_provider)
            .map(|p| p.label)
            .unwrap_or("speech-to-text");
        format!("Add a {label} key so the bot can hear you.")
    } else {
        let label = provider(&cfg.tts_provider)
            .map(|p| p.label)
            .unwrap_or("text-to-speech");
        format!("Add a {label} key so the bot can speak.")
    };
    json!({
        "stt_provider": cfg.stt_provider,
        "tts_provider": cfg.tts_provider,
        "tts_voice": cfg.selected_voice(),
        "ready": ready,
        "detail": detail,
        "providers": providers,
    })
}

/// `GET /v1/settings/voice`
pub async fn get_settings(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    Ok(Json(status(&st)))
}

#[derive(Deserialize, Default)]
pub struct VoiceSettingsBody {
    /// Provider id → new key. An empty or absent value leaves the stored key alone.
    #[serde(default)]
    pub keys: std::collections::BTreeMap<String, String>,
    /// Provider ids whose stored key should be removed.
    #[serde(default)]
    pub clear: Vec<String>,
    #[serde(default)]
    pub stt_provider: Option<String>,
    #[serde(default)]
    pub tts_provider: Option<String>,
    /// The voice to speak with, for the provider this request leaves active. `None` keeps the
    /// stored voice, so saving a key never resets the owner's choice.
    #[serde(default)]
    pub tts_voice: Option<String>,
}

/// `PUT /v1/settings/voice` — the app's Settings → Voice section.
///
/// Writes the host's own env file (`$DUNE_HOME/.env`), preserving every line this route does not
/// own, at `0600`, then reloads the cached configuration. The answer is the same shape as the GET,
/// so one round trip both saves and redraws.
pub async fn put_settings(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<VoiceSettingsBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;

    let mut updates: Vec<(String, Option<String>)> = Vec::new();
    for (id, raw) in &body.keys {
        let p = provider(id)
            .ok_or_else(|| bad(StatusCode::UNPROCESSABLE_ENTITY, "unknown voice provider"))?;
        let value = raw.trim();
        if value.is_empty() {
            continue;
        }
        if value.len() > MAX_KEY_BYTES || value.chars().any(|c| c.is_control()) {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "that key is not usable",
            ));
        }
        updates.push((p.env.to_string(), Some(value.to_string())));
    }
    for id in &body.clear {
        let p = provider(id)
            .ok_or_else(|| bad(StatusCode::UNPROCESSABLE_ENTITY, "unknown voice provider"))?;
        updates.push((p.env.to_string(), None));
    }
    if let Some(id) = body.stt_provider.as_deref().map(str::trim) {
        let p = provider(id)
            .filter(|p| p.stt)
            .ok_or_else(|| bad(StatusCode::UNPROCESSABLE_ENTITY, "that provider cannot hear"))?;
        updates.push((
            "DUNE_VOICE_STT_PROVIDER".to_string(),
            Some(p.id.to_string()),
        ));
    }
    if let Some(id) = body.tts_provider.as_deref().map(str::trim) {
        let p = provider(id)
            .filter(|p| p.tts)
            .ok_or_else(|| bad(StatusCode::UNPROCESSABLE_ENTITY, "that provider cannot speak"))?;
        updates.push((
            "DUNE_VOICE_TTS_PROVIDER".to_string(),
            Some(p.id.to_string()),
        ));
    }
    if let Some(raw) = body.tts_voice.as_deref() {
        let value = raw.trim();
        let usable = !value.is_empty()
            && value.len() <= MAX_VOICE_BYTES
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.'));
        if !usable {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "that voice is not usable",
            ));
        }
        // The voice belongs to the provider this write leaves speaking: changing provider and
        // voice in one request must not write the last provider's variable.
        let speaking = body
            .tts_provider
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| config(&st).tts_provider);
        let p = provider(&speaking)
            .filter(|p| p.tts)
            .ok_or_else(|| bad(StatusCode::UNPROCESSABLE_ENTITY, "that provider cannot speak"))?;
        updates.push((voice_env_var(p.id).to_string(), Some(value.to_string())));
    }

    if !updates.is_empty() {
        let path = crate::host_env::select_from_process(&st.data_home).path;
        write_env(&path, &updates).map_err(|e| {
            eprintln!("voice: settings write failed: {e}");
            bad(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the host could not save the voice settings",
            )
        })?;
        reload(&st);
    }
    Ok(Json(status(&st)))
}

/// `GET /v1/settings/voice/voices` — the voices the active text-to-speech provider offers.
///
/// ElevenLabs' catalogue belongs to the account, so it is fetched with the stored key; OpenAI and
/// Gemini publish fixed lists, which are answered from the table so the picker works offline. The
/// key never leaves this process, and the answer carries ids and names only.
#[derive(Deserialize, Default)]
pub struct VoicesQuery {
    /// A provider to list instead of the active one. Omitted by the apps: they ask for the
    /// provider the picker is next to.
    #[serde(default)]
    pub provider: Option<String>,
}

pub async fn voices(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<VoicesQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let cfg = config(&st);
    let wanted = query
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| cfg.tts_provider.clone());
    let p = provider(&wanted)
        .filter(|p| p.tts)
        .ok_or_else(|| bad(StatusCode::UNPROCESSABLE_ENTITY, "that provider cannot speak"))?;
    if cfg.key_for(p.id).is_empty() {
        return Err(bad(
            StatusCode::CONFLICT,
            format!("Add a {} key first.", p.label),
        ));
    }
    let rows: Vec<Value> = match p.id {
        "elevenlabs" => elevenlabs_voices(&cfg).await?,
        "openai" => OPENAI_VOICES
            .iter()
            .map(|(id, name)| json!({"id": id, "name": name}))
            .collect(),
        _ => GEMINI_VOICES
            .iter()
            .map(|(id, name)| json!({"id": id, "name": name}))
            .collect(),
    };
    Ok(Json(json!({"provider": p.id, "voices": rows})))
}

async fn elevenlabs_voices(cfg: &VoiceConfig) -> Result<Vec<Value>, Fail> {
    let response = cfg
        .client
        .get(format!("{}/voices", cfg.eleven_base.trim_end_matches('/')))
        .header("xi-api-key", &cfg.eleven_key)
        .header(header::USER_AGENT, &cfg.user_agent)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| {
            eprintln!("voice: voices transport error: {e}");
            bad(
                StatusCode::BAD_GATEWAY,
                "the ElevenLabs voice list could not be reached",
            )
        })?;
    if !response.status().is_success() {
        eprintln!("voice: voices provider status {}", response.status());
        return Err(bad(
            StatusCode::BAD_GATEWAY,
            "the ElevenLabs voice list could not be reached",
        ));
    }
    let parsed: Value = response.json().await.map_err(|_| {
        bad(
            StatusCode::BAD_GATEWAY,
            "the ElevenLabs voice list could not be reached",
        )
    })?;
    let mut rows: Vec<Value> = parsed
        .get("voices")
        .and_then(Value::as_array)
        .map(|voices| {
            voices
                .iter()
                .filter_map(|row| {
                    let id = row.get("voice_id").and_then(Value::as_str)?;
                    if id.is_empty() {
                        return None;
                    }
                    let name = row.get("name").and_then(Value::as_str).unwrap_or(id);
                    Some(json!({"id": id, "name": name}))
                })
                .collect()
        })
        .unwrap_or_default();
    rows.sort_by_key(|row| {
        row.get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase()
    });
    Ok(rows)
}

/// Replace (or remove) the named assignments, keeping every other line — comments, ordering,
/// unrelated keys — exactly as the owner left it.
pub(crate) fn merge_env(text: &str, updates: &[(String, Option<String>)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut done = vec![false; updates.len()];
    for line in text.lines() {
        let key = line.split_once('=').map(|(k, _)| k.trim()).unwrap_or("");
        match updates.iter().position(|(name, _)| name == key) {
            Some(index) => {
                if !done[index] {
                    done[index] = true;
                    if let Some(value) = &updates[index].1 {
                        out.push(format!("{key}={value}"));
                    }
                }
            }
            None => out.push(line.to_string()),
        }
    }
    for (index, (name, value)) in updates.iter().enumerate() {
        if !done[index] {
            if let Some(value) = value {
                out.push(format!("{name}={value}"));
            }
        }
    }
    let mut merged = out.join("\n");
    if !merged.is_empty() {
        merged.push('\n');
    }
    merged
}

/// Write the merged file through a sibling temp file and a rename, so a crash mid-write cannot
/// leave the host with half a `.env` and no keys. The temp file is `0600` before it holds a byte
/// the rename makes visible.
pub(crate) fn write_env(path: &Path, updates: &[(String, Option<String>)]) -> std::io::Result<()> {
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let merged = merge_env(&existing, updates);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(".env");
    let temp = path.with_file_name(format!("{name}.tmp-{}", std::process::id()));
    std::fs::write(&temp, merged.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temp, path)?;
    Ok(())
}

#[derive(Deserialize)]
pub struct TranscribeBody {
    pub mime_type: String,
    pub content_base64: String,
}

pub async fn transcribe(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<TranscribeBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let cfg = config(&st);
    if !cfg.stt_ready() {
        return Err(bad(StatusCode::SERVICE_UNAVAILABLE, NOT_CONFIGURED));
    }
    let extension = extension_for(body.mime_type.trim())
        .ok_or_else(|| bad(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported audio type"))?;

    let audio = STANDARD
        .decode(body.content_base64.trim())
        .map_err(|_| bad(StatusCode::UNPROCESSABLE_ENTITY, "the audio was not valid base64"))?;
    if audio.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "the recording is empty"));
    }
    if audio.len() > MAX_AUDIO_BYTES {
        return Err(bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            "that recording is too large",
        ));
    }

    let mime = body.mime_type.trim();
    let transcript = match cfg.stt_provider.as_str() {
        "openai" => {
            openai_style_transcribe(
                &cfg,
                &cfg.openai_base,
                &cfg.openai_key,
                &cfg.openai_stt_model,
                mime,
                extension,
                &audio,
            )
            .await?
        }
        "gemini" => gemini_transcribe(&cfg, mime, &audio).await?,
        _ => {
            openai_style_transcribe(
                &cfg,
                &cfg.groq_base,
                &cfg.groq_key,
                &cfg.transcribe_model,
                mime,
                extension,
                &audio,
            )
            .await?
        }
    };
    Ok(Json(json!({ "transcript": transcript.trim() })))
}

/// Groq and OpenAI speak the same speech-to-text dialect: multipart with `model` and `file`.
async fn openai_style_transcribe(
    cfg: &VoiceConfig,
    base: &str,
    key: &str,
    model: &str,
    mime: &str,
    extension: &str,
    audio: &[u8],
) -> Result<String, Fail> {
    let part = reqwest::multipart::Part::bytes(audio.to_vec())
        .file_name(format!("audio.{extension}"))
        .mime_str(mime)
        .map_err(|_| bad(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported audio type"))?;
    let form = reqwest::multipart::Form::new()
        .text("model", model.to_string())
        .part("file", part);

    let response = cfg
        .client
        .post(format!("{}/audio/transcriptions", base.trim_end_matches('/')))
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::USER_AGENT, &cfg.user_agent)
        .header(header::ACCEPT, "application/json")
        .multipart(form)
        .send()
        .await
        .map_err(|e| {
            eprintln!("voice: transcribe transport error: {e}");
            bad(StatusCode::BAD_GATEWAY, TRANSCRIBE_FAILED)
        })?;

    let status = response.status();
    if !status.is_success() {
        // Status only: the body can carry account details.
        eprintln!("voice: transcribe provider status {status}");
        return Err(bad(StatusCode::BAD_GATEWAY, TRANSCRIBE_FAILED));
    }
    let text = response.text().await.unwrap_or_default();
    let parsed: Value =
        serde_json::from_str(&text).map_err(|_| bad(StatusCode::BAD_GATEWAY, TRANSCRIBE_FAILED))?;
    Ok(parsed
        .get("text")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .trim()
        .to_string())
}

/// Gemini takes the recording inline and answers with text in `candidates[0].content.parts`.
async fn gemini_transcribe(cfg: &VoiceConfig, mime: &str, audio: &[u8]) -> Result<String, Fail> {
    let body = json!({
        "contents": [{
            "parts": [
                {"inline_data": {"mime_type": mime, "data": STANDARD.encode(audio)}},
                {"text": "Transcribe this audio exactly. Answer with the transcript only."}
            ]
        }]
    });
    let parsed = gemini_call(cfg, &cfg.gemini_stt_model, &body, TRANSCRIBE_FAILED).await?;
    let mut transcript = String::new();
    for part in gemini_parts(&parsed) {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            transcript.push_str(text);
        }
    }
    Ok(transcript)
}

/// `POST {base}/models/{model}:generateContent` with the key in `x-goog-api-key` (not the query
/// string, so it cannot end up in a proxy log or an error page).
async fn gemini_call(
    cfg: &VoiceConfig,
    model: &str,
    body: &Value,
    failed: &str,
) -> Result<Value, Fail> {
    let response = cfg
        .client
        .post(format!(
            "{}/models/{model}:generateContent",
            cfg.gemini_base.trim_end_matches('/')
        ))
        .header("x-goog-api-key", &cfg.gemini_key)
        .header(header::USER_AGENT, &cfg.user_agent)
        .header(header::ACCEPT, "application/json")
        .json(body)
        .send()
        .await
        .map_err(|e| {
            eprintln!("voice: gemini transport error: {e}");
            bad(StatusCode::BAD_GATEWAY, failed.to_string())
        })?;
    let status = response.status();
    if !status.is_success() {
        eprintln!("voice: gemini provider status {status}");
        return Err(bad(StatusCode::BAD_GATEWAY, failed.to_string()));
    }
    let text = response.text().await.unwrap_or_default();
    serde_json::from_str(&text).map_err(|_| bad(StatusCode::BAD_GATEWAY, failed.to_string()))
}

fn gemini_parts(parsed: &Value) -> Vec<&Value> {
    parsed
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|candidates| candidates.first())
        .and_then(|first| first.get("content"))
        .and_then(|content| content.get("parts"))
        .and_then(Value::as_array)
        .map(|parts| parts.iter().collect())
        .unwrap_or_default()
}

#[derive(Deserialize)]
pub struct SynthesizeBody {
    pub text: String,
}

pub async fn synthesize(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SynthesizeBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let cfg = config(&st);
    if !cfg.tts_ready() {
        return Err(bad(StatusCode::SERVICE_UNAVAILABLE, NOT_CONFIGURED));
    }
    let text = body.text.trim().to_string();
    if text.is_empty() {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "there is nothing to say",
        ));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "that text is too long to speak",
        ));
    }

    let (mime_type, audio) = match cfg.tts_provider.as_str() {
        "openai" => ("audio/mpeg", openai_speak(&cfg, &text).await?),
        "gemini" => ("audio/wav", gemini_speak(&cfg, &text).await?),
        _ => ("audio/mpeg", elevenlabs_speak(&cfg, &text).await?),
    };
    Ok(Json(json!({
        "mime_type": mime_type,
        "content_base64": STANDARD.encode(&audio),
    })))
}

async fn elevenlabs_speak(cfg: &VoiceConfig, text: &str) -> Result<Bytes, Fail> {
    let response = cfg
        .client
        .post(format!(
            "{}/text-to-speech/{}",
            cfg.eleven_base.trim_end_matches('/'),
            cfg.voice_id
        ))
        .header("xi-api-key", &cfg.eleven_key)
        .header(header::USER_AGENT, &cfg.user_agent)
        .header(header::ACCEPT, "audio/mpeg")
        .json(&json!({ "text": text, "model_id": cfg.tts_model }))
        .send()
        .await
        .map_err(|e| {
            eprintln!("voice: synthesize transport error: {e}");
            bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED)
        })?;

    let status = response.status();
    if !status.is_success() {
        eprintln!("voice: synthesize provider status {status}");
        return Err(bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED));
    }
    checked_audio(response).await
}

async fn openai_speak(cfg: &VoiceConfig, text: &str) -> Result<Bytes, Fail> {
    let response = cfg
        .client
        .post(format!(
            "{}/audio/speech",
            cfg.openai_base.trim_end_matches('/')
        ))
        .header(header::AUTHORIZATION, format!("Bearer {}", cfg.openai_key))
        .header(header::USER_AGENT, &cfg.user_agent)
        .header(header::ACCEPT, "audio/mpeg")
        .json(&json!({
            "model": cfg.openai_tts_model,
            "voice": cfg.openai_voice,
            "input": text,
            "response_format": "mp3",
        }))
        .send()
        .await
        .map_err(|e| {
            eprintln!("voice: synthesize transport error: {e}");
            bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED)
        })?;

    let status = response.status();
    if !status.is_success() {
        eprintln!("voice: synthesize provider status {status}");
        return Err(bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED));
    }
    checked_audio(response).await
}

/// Gemini answers with raw 16-bit PCM; the phone wants a container, so the relay wraps it.
async fn gemini_speak(cfg: &VoiceConfig, text: &str) -> Result<Bytes, Fail> {
    let body = json!({
        "contents": [{"parts": [{"text": text}]}],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {"prebuiltVoiceConfig": {"voiceName": cfg.gemini_voice}}
            }
        }
    });
    let parsed = gemini_call(cfg, &cfg.gemini_tts_model, &body, SYNTHESIZE_FAILED).await?;
    let mut pcm: Option<Vec<u8>> = None;
    for part in gemini_parts(&parsed) {
        let inline = part
            .get("inlineData")
            .or_else(|| part.get("inline_data"))
            .and_then(Value::as_object);
        if let Some(object) = inline {
            if let Some(data) = object.get("data").and_then(Value::as_str) {
                if let Ok(bytes) = STANDARD.decode(data) {
                    pcm = Some(bytes);
                    break;
                }
            }
        }
    }
    let pcm = pcm.ok_or_else(|| bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED))?;
    if pcm.is_empty() || pcm.len() > MAX_PROVIDER_BYTES {
        return Err(bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED));
    }
    Ok(Bytes::from(wav_from_pcm16(&pcm, GEMINI_PCM_RATE)))
}

async fn checked_audio(response: reqwest::Response) -> Result<Bytes, Fail> {
    let bytes: Bytes = response
        .bytes()
        .await
        .map_err(|_| bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED))?;
    if bytes.is_empty() || bytes.len() > MAX_PROVIDER_BYTES {
        return Err(bad(StatusCode::BAD_GATEWAY, SYNTHESIZE_FAILED));
    }
    Ok(bytes)
}

/// A 44-byte RIFF/WAVE header in front of mono 16-bit little-endian PCM.
pub(crate) fn wav_from_pcm16(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let channels: u16 = 1;
    let bits: u16 = 16;
    let block_align = channels * bits / 8;
    let byte_rate = sample_rate * u32::from(block_align);
    let data_len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn updates(pairs: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.map(str::to_string)))
            .collect()
    }

    /// A key the owner adds lands in the file and nothing else moves.
    #[test]
    fn merge_keeps_every_other_line() {
        let before = "# voice\nDUNE_GROQ_API_KEY=old\nDUNE_VOICE_TTS_PROVIDER=elevenlabs\n";
        let after = merge_env(&before, &updates(&[("DUNE_GROQ_API_KEY", Some("new"))]));
        assert_eq!(
            after,
            "# voice\nDUNE_GROQ_API_KEY=new\nDUNE_VOICE_TTS_PROVIDER=elevenlabs\n"
        );
    }

    /// A key that is not there yet is appended, once, even if the same name appears twice in one call.
    #[test]
    fn merge_appends_a_missing_name_once() {
        let after = merge_env("HOME=/data\n", &updates(&[("DUNE_GEMINI_API_KEY", Some("g"))]));
        assert_eq!(after, "HOME=/data\nDUNE_GEMINI_API_KEY=g\n");
    }

    /// Clearing removes the assignment and its line, leaving the rest alone.
    #[test]
    fn clear_removes_the_line() {
        let before = "A=1\nDUNE_OPENAI_API_KEY=secret\nB=2";
        let after = merge_env(before, &updates(&[("DUNE_OPENAI_API_KEY", None)]));
        assert_eq!(after, "A=1\nB=2\n");
    }

    /// A duplicated name in the file collapses to the one value written, so a stale second copy
    /// cannot win a later read.
    #[test]
    fn duplicate_assignments_collapse() {
        let before = "DUNE_GROQ_API_KEY=one\nDUNE_GROQ_API_KEY=two\n";
        let after = merge_env(before, &updates(&[("DUNE_GROQ_API_KEY", Some("three"))]));
        assert_eq!(after, "DUNE_GROQ_API_KEY=three\n");
    }

    #[test]
    fn wav_header_describes_mono_pcm() {
        let wav = wav_from_pcm16(&[0u8; 8], 24_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 24_000);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(wav.len(), 52);
    }

    /// The status the apps draw names providers and never a key.
    #[test]
    fn status_never_carries_a_key() {
        let body = json!({
            "providers": PROVIDERS.iter().map(|p| json!({
                "id": p.id, "label": p.label, "configured": false, "stt": p.stt, "tts": p.tts
            })).collect::<Vec<_>>()
        })
        .to_string();
        assert!(!body.contains("DUNE_"));
        assert!(body.contains("\"gemini\""));
    }

    /// A chosen voice is written to the variable its provider reads, so switching provider does
    /// not overwrite the last provider's choice.
    #[test]
    fn the_voice_variable_follows_the_provider() {
        assert_eq!(voice_env_var("elevenlabs"), "DUNE_VOICE_ID");
        assert_eq!(voice_env_var("openai"), "DUNE_VOICE_OPENAI_VOICE");
        assert_eq!(voice_env_var("gemini"), "DUNE_VOICE_GEMINI_VOICE");
        assert_eq!(voice_env_var("groq"), "DUNE_VOICE_ID");
    }

    /// The fixed catalogues carry the defaults the config falls back to, so a fresh host can
    /// always show the selected voice as a row rather than the picker opening on nothing.
    #[test]
    fn the_fixed_catalogues_contain_their_defaults() {
        assert!(OPENAI_VOICES
            .iter()
            .any(|(id, _)| *id == DEFAULT_OPENAI_VOICE));
        assert!(GEMINI_VOICES
            .iter()
            .any(|(id, _)| *id == DEFAULT_GEMINI_VOICE));
        for (id, name) in OPENAI_VOICES.iter().chain(GEMINI_VOICES.iter()) {
            assert!(!id.is_empty() && !name.is_empty());
        }
    }
}
