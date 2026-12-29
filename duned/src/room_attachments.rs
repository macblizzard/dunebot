//! Room-scoped staged attachments (`/v1/rooms/{room_id}/attachments…`).
//!
//! Bytes live outside the publicly served trees under `data_home/room_attachments/<room_id>/`
//! with opaque server-generated storage names. The database row carries the display name, media
//! type, size, SHA-256, upload id and — once a send claims it atomically — the owner event id.
//! Uploads are idempotent by `(room_id, upload_id)` with matching bytes/hash; a different hash is
//! a typed 409. Only authenticated devices can upload, inspect, download or cancel their room's
//! staging objects, and every query checks the room association.

use crate::auth::{random_token, sha256_hex};
use crate::routes::{require_device, AppState};
use crate::store::RoomAttachmentRow;
use crate::harness::images;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

pub(crate) const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_FILES_PER_MESSAGE: usize = 4;
pub(crate) const MAX_MESSAGE_BYTES: i64 = 24 * 1024 * 1024;
const MAX_STAGED_BYTES: i64 = 64 * 1024 * 1024;
const MAX_STAGED_COUNT: usize = 32;
const STAGING_TTL_SECONDS: f64 = 24.0 * 60.0 * 60.0;

pub(crate) fn bad(status: StatusCode, code: &str, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into(), "code": code })))
}

fn safe_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut cleaned = String::new();
    for ch in base.chars() {
        if ch.is_control() { continue; }
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            cleaned.push(ch);
        } else if ch.is_whitespace() {
            if !cleaned.ends_with('-') { cleaned.push('-'); }
        } else if !cleaned.ends_with('_') {
            cleaned.push('_');
        }
        if cleaned.len() >= 120 { break; }
    }
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == '-' || c == '_').to_string();
    if trimmed.is_empty() { "file".to_string() } else { trimmed }
}

fn safe_upload_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 120 { return None; }
    if !trimmed.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return None;
    }
    Some(trimmed.to_string())
}

fn decoded_header(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(name)?.to_str().ok()?;
    urlencoding::decode(raw).ok().map(|s| s.into_owned())
}

fn media_type_for(name: &str, header: Option<&str>) -> String {
    if let Some(mime) = images::image_mime(name) { return mime.to_string(); }
    let lowered = name.to_lowercase();
    if lowered.ends_with(".pdf") { return "application/pdf".into(); }
    if lowered.ends_with(".txt") || lowered.ends_with(".log") || lowered.ends_with(".md") {
        return "text/plain".into();
    }
    if lowered.ends_with(".json") { return "application/json".into(); }
    if let Some(declared) = header.map(str::trim).filter(|h| !h.is_empty()) {
        let lower = declared.to_lowercase();
        if lower.starts_with("image/") || lower == "application/pdf" || lower == "text/plain"
            || lower == "application/json" || lower == "application/octet-stream"
            || lower == "application/zip"
            || lower == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            || lower == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            || lower == "application/vnd.openxmlformats-officedocument.presentationml.presentation" {
            return lower;
        }
    }
    "application/octet-stream".into()
}

fn kind_for(name: &str, media: &str) -> &'static str {
    if images::image_mime(name).is_some() || media.starts_with("image/") { "image" } else { "file" }
}

pub(crate) fn directory(st: &AppState, room_id: &str) -> std::path::PathBuf {
    st.data_home.join("room_attachments").join(safe_room_dir(room_id))
}

fn safe_room_dir(room_id: &str) -> String {
    let safe: String = room_id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect();
    if safe.is_empty() { "room".into() } else { safe }
}

pub(crate) fn storage_path(st: &AppState, room_id: &str, storage_name: &str) -> std::path::PathBuf {
    directory(st, room_id).join(storage_name)
}

pub(crate) fn descriptor_value(row: &RoomAttachmentRow) -> Value {
    json!({
        "id": row.attachment_id,
        "name": row.name,
        "media_type": row.media_type,
        "byte_count": row.byte_count,
        "sha256": row.sha256,
        "kind": row.kind,
    })
}

pub(crate) fn descriptors_value(rows: &[RoomAttachmentRow]) -> Vec<Value> {
    rows.iter().map(descriptor_value).collect()
}

/// `POST /v1/rooms/{room_id}/attachments` — raw bytes, filename/upload-id headers.
pub async fn upload(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(room_id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let Some(room) = st.store.room_get(&room_id) else {
        return Err(bad(StatusCode::NOT_FOUND, "room_not_found", "no such room"));
    };
    if room.disbanded_at.is_some() {
        return Err(bad(StatusCode::CONFLICT, "room_disbanded", "this room was disbanded"));
    }
    let Some(upload_id) = decoded_header(&headers, "x-dune-upload-id").and_then(|v| safe_upload_id(&v)) else {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "bad_upload_id", "x-dune-upload-id is required"));
    };
    if body.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "empty_file", "the file is empty"));
    }
    if body.len() > MAX_FILE_BYTES {
        return Err(bad(StatusCode::PAYLOAD_TOO_LARGE, "file_too_large", "a room file is limited to 8 MB"));
    }
    let declared = decoded_header(&headers, "x-dune-filename").unwrap_or_else(|| "file".into());
    let name = safe_filename(&declared);
    if name.len() > 255 {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "name_too_long", "the filename is too long"));
    }
    let declared_mime = decoded_header(&headers, "x-dune-media-type");
    let media_type = media_type_for(&name, declared_mime.as_deref());
    if let Some(mime) = images::image_mime(&name) {
        if !images::sniff(&body, mime) {
            return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "bad_image", "those bytes do not look like the image type"));
        }
    }
    let digest = sha256_hex(&body);
    let now = crate::pairing::now();
    // Idempotent retry of the same staging upload. A claimed accepted object is immutable: same
    // bytes returns the original receipt. An unclaimed ready staging object is verified on disk
    // before replay; expired or missing/corrupt staging is refreshed under the same upload id and
    // hash (never a stale "valid" receipt, never a duplicate attachment id). Different bytes under
    // the same upload id is a typed 409.
    if let Some(existing) = st.store.room_attachment_by_upload(&room_id, &upload_id) {
        if existing.sha256 != digest || existing.byte_count as usize != body.len() {
            return Err(bad(StatusCode::CONFLICT, "upload_conflict",
                           "that upload id was already used for different bytes"));
        }
        if existing.status == "claimed" {
            return Ok(Json(json!({ "attachment": receipt_value(&existing) })));
        }
        if existing.status == "staged" {
            let path = storage_path(&st, &room_id, &existing.storage_name);
            let intact = existing.expires_at > now
                && std::fs::read(&path).map(|bytes| bytes.len() as i64 == existing.byte_count
                    && sha256_hex(&bytes) == existing.sha256).unwrap_or(false);
            if intact {
                return Ok(Json(json!({ "attachment": receipt_value(&existing) })));
            }
            // Refresh expired/corrupt staging with the now-validated bytes under the same identity.
            let new_storage = format!("obj-{}", random_token(16));
            if write_object(&st, &room_id, &new_storage, &body).is_err() {
                return Err(bad(StatusCode::INSUFFICIENT_STORAGE, "disk_full", "cannot refresh the room file"));
            }
            let expires = now + STAGING_TTL_SECONDS;
            if !st.store.room_attachment_refresh_staged(&room_id, &existing.attachment_id, &new_storage, expires) {
                let _ = std::fs::remove_file(storage_path(&st, &room_id, &new_storage));
                return Err(bad(StatusCode::CONFLICT, "upload_conflict", "that upload was claimed concurrently"));
            }
            let _ = std::fs::remove_file(path);
            let mut fresh = existing;
            fresh.storage_name = new_storage;
            fresh.expires_at = expires;
            fresh.created_at = now;
            fresh.status = "staged".into();
            return Ok(Json(json!({ "attachment": receipt_value(&fresh) })));
        }
    }
    // Expire abandoned staging and enforce room staging quota atomically with the insert.
    for storage in st.store.room_attachments_expire(&room_id, now) {
        let _ = std::fs::remove_file(storage_path(&st, &room_id, &storage));
    }
    let attachment_id = format!("att-{}", random_token(12));
    let storage_name = format!("obj-{}", random_token(16));
    let dir = directory(&st, &room_id);
    std::fs::create_dir_all(&dir).map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, "storage", format!("cannot prepare room storage: {e}")))?;
    let final_path = dir.join(&storage_name);
    let temp_path = dir.join(format!("{storage_name}.part"));
    std::fs::write(&temp_path, &body).map_err(|e| bad(StatusCode::INSUFFICIENT_STORAGE, "disk_full", format!("cannot write the room file: {e}")))?;
    if let Err(e) = std::fs::rename(&temp_path, &final_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(bad(StatusCode::INSUFFICIENT_STORAGE, "disk_full", format!("cannot finalize the room file: {e}")));
    }
    let kind = kind_for(&name, &media_type).to_string();
    let row = RoomAttachmentRow {
        attachment_id: attachment_id.clone(),
        room_id: room_id.clone(),
        upload_id: upload_id.clone(),
        name,
        media_type: media_type.clone(),
        byte_count: body.len() as i64,
        sha256: digest,
        kind,
        storage_name: storage_name.clone(),
        status: "staged".into(),
        created_at: now,
        expires_at: now + STAGING_TTL_SECONDS,
        event_id: None,
        position: 0,
    };
    match st.store.room_attachment_insert_checked(&row, MAX_STAGED_COUNT, MAX_STAGED_BYTES, now) {
        crate::store::RoomAttachmentInsert::Inserted => {
            Ok(Json(json!({ "attachment": receipt_value(&row) })))
        }
        crate::store::RoomAttachmentInsert::Existing(existing) => {
            let _ = std::fs::remove_file(&final_path);
            if existing.sha256 == row.sha256 && existing.byte_count == row.byte_count {
                Ok(Json(json!({ "attachment": receipt_value(&existing) })))
            } else {
                Err(bad(StatusCode::CONFLICT, "upload_conflict",
                        "that upload id was already used for different bytes"))
            }
        }
        crate::store::RoomAttachmentInsert::Conflict => {
            let _ = std::fs::remove_file(&final_path);
            Err(bad(StatusCode::CONFLICT, "upload_conflict",
                    "that upload id was already used for different bytes"))
        }
        crate::store::RoomAttachmentInsert::Full => {
            let _ = std::fs::remove_file(&final_path);
            Err(bad(StatusCode::TOO_MANY_REQUESTS, "staging_full",
                    "too many unclaimed room files are staged; send or remove them first"))
        }
        crate::store::RoomAttachmentInsert::Failed => {
            let _ = std::fs::remove_file(&final_path);
            Err(bad(StatusCode::INTERNAL_SERVER_ERROR, "storage", "the room file could not be recorded"))
        }
    }
}

fn write_object(st: &AppState, room_id: &str, storage_name: &str, body: &[u8]) -> std::io::Result<()> {
    let dir = directory(st, room_id);
    std::fs::create_dir_all(&dir)?;
    let final_path = dir.join(storage_name);
    let temp_path = dir.join(format!("{storage_name}.part"));
    std::fs::write(&temp_path, body)?;
    if let Err(e) = std::fs::rename(&temp_path, &final_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(e);
    }
    Ok(())
}

fn receipt_value(row: &RoomAttachmentRow) -> Value {
    json!({
        "id": row.attachment_id,
        "upload_id": row.upload_id,
        "name": row.name,
        "media_type": row.media_type,
        "byte_count": row.byte_count,
        "sha256": row.sha256,
        "kind": row.kind,
        "status": row.status,
        "expires_at": row.expires_at,
    })
}

/// `DELETE /v1/rooms/{room_id}/attachments/{attachment_id}` — cancel unclaimed staging only.
pub async fn delete(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((room_id, attachment_id)): Path<(String, String)>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let Some(row) = st.store.room_attachment_get(&room_id, &attachment_id) else {
        return Err(bad(StatusCode::NOT_FOUND, "attachment_not_found", "no such room attachment"));
    };
    if row.status != "staged" {
        return Err(bad(StatusCode::CONFLICT, "attachment_claimed",
                       "this file is part of a sent message and cannot be cancelled"));
    }
    let Some(storage) = st.store.room_attachment_delete_staged(&room_id, &attachment_id) else {
        return Err(bad(StatusCode::CONFLICT, "attachment_claimed", "this file is no longer staged"));
    };
    let _ = std::fs::remove_file(storage_path(&st, &room_id, &storage));
    Ok(Json(json!({ "deleted": true, "id": attachment_id })))
}

/// `GET /v1/rooms/{room_id}/attachments/{attachment_id}` — authorized bytes for that room.
pub async fn download(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((room_id, attachment_id)): Path<(String, String)>,
) -> Result<Response, Fail> {
    require_device(&st, &headers)?;
    let Some(row) = st.store.room_attachment_get(&room_id, &attachment_id) else {
        return Err(bad(StatusCode::NOT_FOUND, "attachment_not_found", "no such room attachment"));
    };
    if row.status != "staged" && row.status != "claimed" {
        return Err(bad(StatusCode::NOT_FOUND, "attachment_not_found", "no such room attachment"));
    }
    if row.event_id.is_none() {
        let expires = row.expires_at;
        if expires <= crate::pairing::now() {
            return Err(bad(StatusCode::GONE, "attachment_expired", "this upload has expired"));
        }
    }
    let bytes = std::fs::read(storage_path(&st, &room_id, &row.storage_name))
        .map_err(|_| bad(StatusCode::NOT_FOUND, "attachment_missing", "attachment bytes are missing"))?;
    if bytes.len() as i64 != row.byte_count || sha256_hex(&bytes) != row.sha256 {
        return Err(bad(StatusCode::INTERNAL_SERVER_ERROR, "attachment_corrupt", "attachment bytes failed integrity check"));
    }
    let mut resp = Response::new(axum::body::Body::from(bytes));
    let h = resp.headers_mut();
    let content_type = row.media_type.parse().unwrap_or_else(|_| "application/octet-stream".parse().unwrap());
    h.insert(header::CONTENT_TYPE, content_type);
    let disposition = if row.kind == "image" { "inline" } else { "attachment" };
    h.insert(header::CONTENT_DISPOSITION,
             format!("{disposition}; filename=\"{}\"", row.name).parse().unwrap());
    h.insert("x-dune-sha256", row.sha256.parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    Ok(resp)
}

#[cfg(test)]
pub(crate) fn safe_filename_for_tests(raw: &str) -> String { safe_filename(raw) }
#[cfg(test)]
pub(crate) fn media_type_for_tests(name: &str, header: Option<&str>) -> String { media_type_for(name, header) }
