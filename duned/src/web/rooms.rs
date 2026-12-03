//! Group chats in the browser: the rail's section, a room's conversation, and the three writes.
//!
//! The Mac and the phone have had rooms for a while; the browser app never did, so a host that
//! answered `GET /v1/rooms` truthfully still showed a browser nothing but bots. Everything here is
//! drawn from that same answer — `crate::rooms`'s own value functions, which are the bodies of the
//! `/v1/rooms` routes rather than a second reader — so a room created in an app appears in this
//! rail on the next render, and a line said in an app is the line this page draws.
//!
//! Three decisions worth stating:
//!
//! * **Membership is fixed and the header says so.** A room is a frozen roster (2–6 bots) in the
//!   host's own record; rename and delete are the only edits, and delete asks first because it
//!   disbands the room for every device.
//! * **The room list is resolved once per request, in the middleware.** The rail draws on every
//!   page, and `nav()` is a synchronous builder; `with_rooms` puts the answer in a task-local the
//!   same way the palette and the fold are carried, so a page render never waits twice.
//! * **A room's answer is not one turn.** A send asks each member in turn, so there is no single
//!   turn to stream. The log is the record — the same rows `GET /v1/rooms/{room}/log` serves — and
//!   `events` tails it over SSE, which is what makes a line arrive while it is being said.

use super::{face, gate, roster, shell, Gate, Section, Session, Web};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One room reduced to what this app draws: the rail row and the page's header.
#[derive(Clone)]
pub(super) struct RoomRow {
    pub id: String,
    pub name: String,
    /// The members' profile names, in the room's own order.
    pub members: Vec<String>,
    /// The sequence number of the newest line — the number unread is measured from.
    pub latest: i64,
    pub last_text: Option<String>,
    pub last_speaker: Option<String>,
    pub last_from_owner: bool,
    pub last_at: Option<f64>,
}

impl RoomRow {
    /// The one line under a row's name: who said it, and what. A room nobody has spoken in says so
    /// rather than borrowing a message from somewhere else.
    fn preview(&self) -> String {
        match (&self.last_text, &self.last_speaker, self.last_from_owner) {
            (Some(text), _, true) => format!("You: {}", super::one_line(text)),
            (Some(text), Some(who), false) => format!("{who}: {}", super::one_line(text)),
            (Some(text), None, false) => super::one_line(text),
            (None, _, _) => "No messages yet".to_string(),
        }
    }

    /// `2 bots · aria, cody` — what the header says under the name. Facts only.
    fn membership(&self) -> String {
        let count = self.members.len();
        let noun = if count == 1 { "bot" } else { "bots" };
        if self.members.is_empty() {
            format!("{count} {noun}")
        } else {
            format!("{count} {noun} · {}", self.members.join(", "))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Reading the list, once per request
// ---------------------------------------------------------------------------------------------

tokio::task_local! {
    /// The rooms this request's page draws in its rail. Set once by the header layer.
    static CURRENT: Vec<RoomRow>;
}

/// The rows the rail draws, or an empty list outside a request (a unit test, or a page rendered
/// without the middleware — which draws no section rather than a section it cannot fill).
pub(super) fn current() -> Vec<RoomRow> {
    CURRENT.try_with(|rows| rows.clone()).unwrap_or_default()
}

/// Resolve the list, then run the request with it in scope.
///
/// One read per `/app` request: the rail is on every page, and asking twice per render would be two
/// answers that could disagree while a room is created. An asset request asks nothing.
pub(super) async fn with_rooms<T>(web: &Web, path: &str, next: impl std::future::Future<Output = T>) -> T {
    let rows = if path.starts_with("/app/assets") { Vec::new() } else { rows(web).await };
    CURRENT.scope(rows, next).await
}

/// The host's rooms as this app draws them. A host whose engine does not answer gets no section —
/// the page still renders, and the next request tries again, which is the same trade the rail's
/// categories already make.
pub(super) async fn rows(web: &Web) -> Vec<RoomRow> {
    match crate::rooms::list_value(&web.app).await {
        Ok(value) => parse(&value),
        Err((_, axum::Json(body))) => {
            let detail = body["detail"].as_str().unwrap_or("the rooms could not be read");
            eprintln!("web: group chats are not being drawn this request: {detail}");
            Vec::new()
        }
    }
}

/// One room, preferring the list the middleware already resolved for this request.
async fn lookup(web: &Web, id: &str) -> Option<RoomRow> {
    let mut all = current();
    if all.is_empty() {
        all = rows(web).await;
    }
    all.into_iter().find(|row| row.id == id)
}

fn parse(value: &Value) -> Vec<RoomRow> {
    value
        .get("rooms")
        .and_then(Value::as_array)
        .map(|rooms| rooms.iter().filter_map(row).collect())
        .unwrap_or_default()
}

fn row(room: &Value) -> Option<RoomRow> {
    let id = room.get("room_id").and_then(Value::as_str)?.to_string();
    let name = room
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&id)
        .to_string();
    let members: Vec<String> = room
        .get("members")
        .and_then(Value::as_array)
        .map(|members| {
            members
                .iter()
                .filter_map(|member| {
                    member
                        .get("profile")
                        .and_then(Value::as_str)
                        .or_else(|| member.get("handle").and_then(Value::as_str))
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    Some(RoomRow {
        id,
        name,
        members,
        latest: room.get("latest_seq").and_then(Value::as_i64).unwrap_or(0),
        last_text: room
            .get("last_text")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string),
        last_speaker: room.get("last_speaker").and_then(Value::as_str).map(str::to_string),
        last_from_owner: room.get("last_from_owner").and_then(Value::as_bool).unwrap_or(false),
        last_at: room.get("last_at").and_then(Value::as_f64),
    })
}

// ---------------------------------------------------------------------------------------------
// Sends in flight, and the stream that follows them
// ---------------------------------------------------------------------------------------------

/// The rooms this process is currently fanning a send out for.
///
/// A room's `POST …/send` asks each member in turn and can take most of a minute; the browser must
/// not sit on that request, so the send is spawned and the page follows the log instead. This map is
/// what tells the stream whether to keep waiting, and it is what stops two sends for one room from
/// interleaving their lines.
#[derive(Default)]
pub struct RoomSends {
    rooms: Mutex<std::collections::HashSet<String>>,
}

impl RoomSends {
    fn begin(&self, room: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            rooms.insert(room.to_string());
        }
    }

    fn end(&self, room: &str) {
        if let Ok(mut rooms) = self.rooms.lock() {
            rooms.remove(room);
        }
    }

    /// Whether a send is being fanned out for this room right now.
    pub fn in_flight(&self, room: &str) -> bool {
        self.rooms
            .lock()
            .map(|rooms| rooms.contains(room))
            .unwrap_or(false)
    }
}

#[derive(Deserialize)]
pub(super) struct StreamQuery {
    /// The last sequence number this browser already drew. Absent means "only new lines", which is
    /// what a page that rendered the whole log asks for.
    #[serde(default)]
    since: Option<i64>,
}

/// `GET /app/rooms/{room}/events` — the room's log, tailed.
///
/// The bot conversation streams one turn over `/app/bots/{bot}/events/{turn}`. A room has no single
/// turn: its answer is one turn per member, asked in order. So the stream follows the thing all of
/// them write into — the log — one frame per line, carrying the line itself rather than drawn
/// markup: the page builds a text node from it, and the host's markdown renderer draws the
/// transcript on the next load. `id:` is the sequence number, so a reconnecting browser resumes
/// where it stopped instead of redrawing the room.
pub(super) async fn events(
    State(web): State<Arc<Web>>,
    Path(room): Path<String>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
) -> Response {
    if !matches!(gate(&web, &headers), Gate::Ok(..)) {
        return super::forbidden("Sign in to follow a group chat.");
    }
    // Where to start: the browser's own cursor, else the room's newest line. The newest line is
    // asked of the same reader the stream uses — on an engine host the local store knows nothing
    // about the room, so its own sequence number would be a wrong zero.
    let start = match headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .or(query.since)
    {
        Some(seq) => seq,
        None => crate::rooms::log_value(&web.app, &room, None, None, Some(1))
            .await
            .ok()
            .and_then(|value| value.get("latest_seq").and_then(Value::as_i64))
            .unwrap_or(0),
    };
    let state = StreamState {
        web: Arc::clone(&web),
        room,
        since: start,
        pending: std::collections::VecDeque::new(),
        idle_sent: false,
        polls: 0,
        stopped: false,
    };
    let stream = futures_util::stream::unfold(state, |mut state| async move {
        let event = state.next_event().await?;
        Some((Ok::<_, std::convert::Infallible>(event), state))
    });
    let mut response = Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
        .headers_mut()
        .insert("X-Accel-Buffering", header::HeaderValue::from_static("no"));
    response
}

struct StreamState {
    web: Arc<Web>,
    room: String,
    since: i64,
    /// Lines read from the log but not yet sent — one frame each, in the room's own order.
    pending: std::collections::VecDeque<Value>,
    idle_sent: bool,
    polls: u32,
    /// Set once the stream has said everything it can. The next call ends it, so neither a refusal
    /// nor the ceiling can be answered with the same frame forever.
    stopped: bool,
}

/// The stream's own clock. A direct host answers from SQLite, so a fast tick is free; an engine host
/// answers over its socket, so the tick is slower rather than flooding it with `groups.log`.
const POLL_LOCAL: Duration = Duration::from_millis(450);
const POLL_ENGINE: Duration = Duration::from_millis(1_500);
/// The longest a single page holds one stream open. Long enough for any room's answer; short enough
/// that a forgotten tab does not hold a connection for a day. The page reloads on `end`.
const STREAM_CEILING_POLLS: u32 = 1_200;

impl StreamState {
    async fn next_event(&mut self) -> Option<Event> {
        let engine = crate::rooms_host::engine_host(&self.web.app);
        loop {
            if self.stopped {
                return None;
            }
            // One frame per line: the words go to the page as data, and the script builds text
            // nodes from them. The alternative — server-drawn markup assigned to `innerHTML` —
            // would put message text through the HTML parser in the browser, which this app
            // refuses everywhere else.
            if let Some(line) = self.pending.pop_front() {
                let seq = line.get("seq").and_then(Value::as_i64).unwrap_or(self.since);
                self.since = seq;
                return Some(
                    Event::default()
                        .event("room")
                        .id(seq.to_string())
                        .data(line.to_string()),
                );
            }
            if self.polls >= STREAM_CEILING_POLLS {
                self.stopped = true;
                return Some(Event::default().event("end").data("{}"));
            }
            self.polls += 1;
            match crate::rooms::log_value(&self.web.app, &self.room, Some(self.since), None, Some(80)).await {
                Ok(value) => {
                    let events: Vec<Value> = value
                        .get("events")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(newest) = events.iter().filter_map(|event| event.get("seq").and_then(Value::as_i64)).max() {
                        self.since = newest;
                        self.idle_sent = false;
                        self.pending.extend(events);
                        continue;
                    }
                }
                Err((_, axum::Json(body))) => {
                    // Said once, then the stream ends: a stream that kept re-asking a host that
                    // refuses would flood the page with the same sentence.
                    self.stopped = true;
                    let detail = body["detail"].as_str().unwrap_or("the room's log could not be read");
                    return Some(
                        Event::default()
                            .event("problem")
                            .data(serde_json::json!({ "detail": detail }).to_string()),
                    );
                }
            }
            if !self.web.room_sends.in_flight(&self.room) {
                if self.idle_sent {
                    return None;
                }
                // The fan-out is over and the log is quiet: the composer may go back to work. The
                // stream stays open so a slow member's line still arrives.
                self.idle_sent = true;
                return Some(Event::default().event("idle").data("{}"));
            }
            tokio::time::sleep(if engine { POLL_ENGINE } else { POLL_LOCAL }).await;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------------------------

/// `GET /app/rooms/new` — pick the bots and a name.
pub(super) async fn new_page(State(web): State<Arc<Web>>, headers: HeaderMap) -> Response {
    let session = match signed_in(&web, &headers, "/app/rooms/new") {
        Ok(session) => session,
        Err(response) => return response,
    };
    render_new(&web, &session, None).await
}

/// `GET /app/rooms/{room}` — one room's conversation.
pub(super) async fn page(
    State(web): State<Arc<Web>>,
    Path(room): Path<String>,
    Query(query): Query<PageQuery>,
    headers: HeaderMap,
) -> Response {
    let session = match signed_in(&web, &headers, &format!("/app/rooms/{room}")) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let Some(row) = lookup(&web, &room).await else {
        return super::not_found(&format!(
            "There is no group chat called `{room}` on this host. It may have been deleted."
        ));
    };
    let log = match crate::rooms::log_value(&web.app, &room, None, None, Some(200)).await {
        Ok(value) => value,
        Err((status, axum::Json(body))) => {
            return super::fail(status, body["detail"].as_str().unwrap_or("That group chat could not be read."))
        }
    };
    let events: Vec<Value> = log
        .get("events")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let latest = log
        .get("latest_seq")
        .and_then(Value::as_i64)
        .unwrap_or(row.latest);
    let busy = web.room_sends.in_flight(&room);
    let roster = roster::read(&web).await;
    let faces = face::table(&web.app.store);
    Html(shell(
        &web,
        &session,
        &roster,
        &row.name,
        Some(&room),
        Section::Rooms,
        html! {
            (head_markup(&session, &row, &faces))
            div class="chat-body" id="chat-body" {
                div class="chat-inner" {
                    @if let Some(notice) = &query.notice {
                        div class="notice bad" role="alert" { (notice) }
                    }
                    // `data-room-id` is the page's marker for the script: the room this stream
                    // follows, the newest line it already drew, and whether an answer is in flight.
                    div class="thread" id="thread" data-room-id=(room) data-room-latest=(latest)
                        data-room-sending=(if busy { "1" } else { "0" }) {
                        @if events.is_empty() {
                            div class="empty" { p { "No messages yet. Say something and every bot in the room answers in turn." } }
                        }
                        @for event in &events {
                            (render_event(event))
                        }
                    }
                }
            }
            (composer_markup(&session, &row.id, busy))
        },
    ))
    .into_response()
}

#[derive(Deserialize)]
pub(super) struct PageQuery {
    #[serde(default)]
    notice: Option<String>,
}

/// `POST /app/rooms` — create a room and land in it.
///
/// The checks are `rooms::validated_members`, the same function `POST /v1/rooms` runs, so a browser
/// cannot make a room (or a name) the apps would refuse. On a refusal the form is drawn again with
/// the host's sentence rather than a page of its own.
pub(super) async fn create(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match signed_in(&web, &headers, "/app/rooms/new") {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let members: Vec<crate::rooms::MemberIn> = form
        .keys()
        .filter_map(|key| key.strip_prefix("bot_"))
        .map(|profile| crate::rooms::MemberIn {
            profile: profile.to_string(),
        })
        .collect();
    let body = crate::rooms::CreateBody {
        name: form.get("name").cloned().unwrap_or_default(),
        members,
    };
    let (name, profiles) = match crate::rooms::validated_members(&body) {
        Ok(parts) => parts,
        Err((_, axum::Json(value))) => {
            let detail = value["detail"].as_str().unwrap_or("that group chat was not accepted");
            return render_new(&web, &session, Some(detail.to_string())).await;
        }
    };
    // A name this host does not serve is the one check only a local room can make; the host's own
    // `create` makes it again (`rooms_host::create`), so a page that lied is refused there too.
    for profile in &profiles {
        if super::find_bot(&web, profile).is_none() {
            return render_new(
                &web,
                &session,
                Some(format!("`{profile}` is not a bot on this host")),
            )
            .await;
        }
    }
    match crate::rooms::create_value(&web.app, &name, &profiles).await {
        Ok(value) => {
            let room = value["room"]["room_id"].as_str().unwrap_or_default().to_string();
            web.audit(&session, "room.create", "web", "ok", &name);
            if room.is_empty() {
                return render_new(&web, &session, Some("The host made the room without an id.".to_string())).await;
            }
            Redirect::to(&format!("/app/rooms/{room}")).into_response()
        }
        Err((_, axum::Json(value))) => {
            let detail = value["detail"].as_str().unwrap_or("The host refused that group chat.");
            web.audit(&session, "room.create", "web", "refused", detail);
            render_new(&web, &session, Some(detail.to_string())).await
        }
    }
}

/// `POST /app/rooms/{room}/send` — one line from the owner, then the room's answer.
///
/// The fan-out is spawned rather than awaited: it can take a minute, and a form post that sat on it
/// would be a page that appears to have hung. The line lands in the log as each member is asked, and
/// the page follows the log over `events`. A second press while a send is in flight is refused with
/// a sentence rather than queued behind the first — two answers interleaved would read as one.
pub(super) async fn send(
    State(web): State<Arc<Web>>,
    Path(room): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match signed_in(&web, &headers, &format!("/app/rooms/{room}")) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let text = form.get("text").map(|text| text.trim().to_string()).unwrap_or_default();
    if text.is_empty() {
        return Redirect::to(&format!("/app/rooms/{room}")).into_response();
    }
    if text.chars().count() > super::MAX_MESSAGE_CHARS {
        return super::problem(&format!(
            "A message is at most {} characters.",
            super::MAX_MESSAGE_CHARS
        ));
    }
    if web.room_sends.in_flight(&room) {
        return Redirect::to(&format!(
            "/app/rooms/{room}?notice={}",
            urlencoding::encode("The group is still answering. Wait for it to finish, then send.")
        ))
        .into_response();
    }
    web.room_sends.begin(&room);
    let spawned = Arc::clone(&web);
    let asking = room.clone();
    tokio::spawn(async move {
        if let Err((_, axum::Json(body))) =
            crate::rooms::send_value(&spawned.app, &asking, &text, None).await
        {
            // A send that wrote nothing is a failure the owner must be able to read. The room's own
            // log is the only place a browser is looking, so the sentence goes there — on a direct
            // host, which is where the log is this process's to write.
            let detail = body["detail"].as_str().unwrap_or("the group could not be asked").to_string();
            eprintln!("web: room `{asking}` send failed: {detail}");
            if !crate::rooms_host::engine_host(&spawned.app) {
                crate::rooms_host::append_system(&spawned.app, &asking, &detail);
            }
        }
        spawned.room_sends.end(&asking);
    });
    Redirect::to(&format!("/app/rooms/{room}")).into_response()
}

/// `POST /app/rooms/{room}/rename` — the room's own heading, rewritten.
pub(super) async fn rename(
    State(web): State<Arc<Web>>,
    Path(room): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match signed_in(&web, &headers, &format!("/app/rooms/{room}")) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    let name = form.get("name").map(|name| name.trim().to_string()).unwrap_or_default();
    if name.is_empty() {
        return Redirect::to(&format!(
            "/app/rooms/{room}?notice={}",
            urlencoding::encode("A group chat needs a name.")
        ))
        .into_response();
    }
    if name.chars().count() > 80 {
        return Redirect::to(&format!(
            "/app/rooms/{room}?notice={}",
            urlencoding::encode("A name is at most 80 characters.")
        ))
        .into_response();
    }
    match crate::rooms::rename_value(&web.app, &room, &name).await {
        Ok(_) => {
            web.audit(&session, "room.rename", "web", "ok", &name);
            Redirect::to(&format!("/app/rooms/{room}")).into_response()
        }
        Err((_, axum::Json(body))) => Redirect::to(&format!(
            "/app/rooms/{room}?notice={}",
            urlencoding::encode(body["detail"].as_str().unwrap_or("The name was not changed."))
        ))
        .into_response(),
    }
}

/// `GET /app/rooms/{room}/delete` — the question, in the app's own voice.
pub(super) async fn delete_confirm(
    State(web): State<Arc<Web>>,
    Path(room): Path<String>,
    headers: HeaderMap,
) -> Response {
    let session = match signed_in(&web, &headers, &format!("/app/rooms/{room}/delete")) {
        Ok(session) => session,
        Err(response) => return response,
    };
    let Some(row) = lookup(&web, &room).await else {
        return super::not_found(&format!("There is no group chat called `{room}` on this host."));
    };
    let roster = roster::read(&web).await;
    Html(shell(
        &web,
        &session,
        &roster,
        "Delete group chat",
        Some(&room),
        Section::Rooms,
        html! {
            div class="topbar" {
                a class="button ghost" href={ "/app/rooms/" (room) } { "Back to the group chat" }
                h1 { "Delete group chat" }
            }
            div class="page" {
                section class="card" {
                    h2 { "Delete " (row.name) "?" }
                    p {
                        "The group chat is disbanded on every device that can see this host. Its "
                        "messages are kept — what was said in the room stays in the room's log — but "
                        "the room leaves every list, and a browser that was reading it is told it is gone."
                    }
                    p class="meta" { (row.membership()) }
                    form method="post" action={ "/app/rooms/" (room) "/delete" } {
                        input type="hidden" name="_csrf" value=(session.csrf);
                        input type="hidden" name="confirm" value="delete";
                        div class="row" {
                            button type="submit" class="button danger" { "Delete group chat" }
                            a class="button ghost" href={ "/app/rooms/" (room) } { "Keep it" }
                        }
                    }
                }
            }
        },
    ))
    .into_response()
}

/// `POST /app/rooms/{room}/delete` — disband, once the question was answered.
pub(super) async fn delete(
    State(web): State<Arc<Web>>,
    Path(room): Path<String>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match signed_in(&web, &headers, &format!("/app/rooms/{room}/delete")) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if !super::csrf_ok(&session, &form) {
        return super::csrf_failure();
    }
    if form.get("confirm").map(String::as_str) != Some("delete") {
        return super::problem("That delete was not confirmed. Open the group chat's Delete page and try again.");
    }
    match crate::rooms::disband_value(&web.app, &room).await {
        Ok(_) => {
            web.audit(&session, "room.delete", "web", "ok", &room);
            Redirect::to("/app/bots").into_response()
        }
        Err((status, axum::Json(body))) => {
            let detail = body["detail"].as_str().unwrap_or("The group chat was not deleted.");
            web.audit(&session, "room.delete", "web", "refused", detail);
            super::fail(status, detail)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Markup
// ---------------------------------------------------------------------------------------------

/// The one door into this module's pages: a session, or the login redirect that comes back here.
fn signed_in(web: &Web, headers: &HeaderMap, next: &str) -> Result<Session, Response> {
    match gate(web, headers) {
        Gate::Ok(_, session) => Ok(session),
        Gate::Unset => Err(Redirect::to("/setup").into_response()),
        Gate::Anonymous => Err(Redirect::to(&format!(
            "/app/login?next={}",
            urlencoding::encode(next)
        ))
        .into_response()),
    }
}

/// The room's header: its faces, its name, its membership, and the two edits.
///
/// Rename is a `<details>` with a plain form — it works with the page's script refused, like every
/// other write here — and delete is a link to the question, which is what puts a confirm in front of
/// it without a `confirm()` the CSP would refuse.
fn head_markup(session: &Session, row: &RoomRow, faces: &HashMap<String, String>) -> Markup {
    html! {
        header class="chat-head" {
            div class="room-head" {
                div class="room-faces" aria-hidden="true" {
                    @for member in row.members.iter().take(3) {
                        (face::markup(member, &face::for_bot(faces, member), "face"))
                    }
                }
                div class="room-id" {
                    h1 class="room-name" { (row.name) }
                    span class="room-members" { (row.membership()) }
                }
                details class="room-menu" {
                    summary class="button ghost" title="Rename or delete this group chat" {
                        "Edit"
                    }
                    div class="room-menu-body" {
                        form method="post" action={ "/app/rooms/" (row.id) "/rename" } {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            label class="field" {
                                span class="meta" { "Name" }
                                input type="text" name="name" value=(row.name) maxlength="80" required;
                            }
                            button type="submit" { "Rename" }
                        }
                        a class="button danger" href={ "/app/rooms/" (row.id) "/delete" } {
                            "Delete group chat"
                        }
                        p class="meta" { "Deleting disbands the room on every device. Its messages are kept." }
                    }
                }
            }
        }
    }
}

/// The composer the room shares with the bot conversation: one field, one arrow, the drawer button on
/// a phone. No model pill and no attachment ring — a room's models are its members' own.
fn composer_markup(session: &Session, room: &str, busy: bool) -> Markup {
    html! {
        div class="composer" {
            form id="composer" method="post" action={ "/app/rooms/" (room) "/send" } class="composer-form" {
                input type="hidden" name="_csrf" value=(session.csrf);
                div class="composer-row" {
                    // The same one drawer button as the bot conversation, in the same place: on a
                    // phone the rail is off-canvas and this is the only way back to it.
                    button type="button" class="foot-btn drawer-btn" data-action="drawer"
                           aria-label="Group chats" aria-expanded="false" title="Show the group chats" {
                        (maud::PreEscaped(super::SIDEBAR))
                    }
                    @if busy {
                        textarea name="text" rows="1" placeholder="Wait for the group to finish answering…" disabled {}
                    } @else {
                        textarea name="text" rows="1" placeholder="Message the group…" required autofocus {}
                    }
                    button type="submit" class="send" disabled[busy] aria-label="Send message" {
                        (maud::PreEscaped(super::SEND))
                    }
                }
            }
        }
    }
}

/// One line of a room, as the conversation draws it.
///
/// The owner's line is the bubble on the right, as everywhere else in this app. A bot's answer is
/// text on the reading column and its head names **which** bot — that is the whole difference a group
/// chat has to show. A `message.system` line is the room saying a bot did not answer: it gets the
/// failure's rule rather than a speaker, because nobody in the room said it.
pub(super) fn render_event(event: &Value) -> Markup {
    let kind = event.get("kind").and_then(Value::as_str).unwrap_or("");
    let text = event.get("text").and_then(Value::as_str).unwrap_or("");
    let at = event.get("at").and_then(Value::as_f64).unwrap_or(0.0);
    let label = event
        .get("actor")
        .and_then(|actor| actor.get("label"))
        .and_then(Value::as_str)
        .unwrap_or("Room");
    if kind == "message.system" {
        return html! {
            div class="failure" role="alert" data-kind="system" {
                div class="failure-head" {
                    span class="failure-label" { "No answer" }
                    (super::stamp_markup(at))
                }
                p class="md-p" { (text) }
            }
        };
    }
    let user = kind == "message.user";
    let who = if user { "you" } else { label };
    let shape = if user { "bubble" } else { "body" };
    // A member's answer is scanned by the conversation's own `scan_cards`: a card marker leaves the
    // words and becomes the slot `blocks.js` hydrates, exactly as on the bot page. The owner's line
    // and the room's own system lines are never card sources — there is no bot home to resolve them
    // against, so they are drawn as typed.
    let bot = event
        .get("actor")
        .and_then(|actor| actor.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty());
    let scan = if kind == "message.member" {
        Some(super::scan_cards(text))
    } else {
        None
    };
    let prose = scan.as_ref().map(|scan| scan.prose.as_str()).unwrap_or(text);
    html! {
        div class=(if user { "msg user" } else { "msg assistant" }) data-role=(if user { "user" } else { "bot" })
            data-text=(prose) {
            div class="msg-head" {
                span class="who" { (who) }
                (super::stamp_markup(at))
            }
            div class=(shape) { (super::markdown::render(prose)) }
            @if let (Some(scan), Some(bot)) = (&scan, bot) {
                @for card in &scan.cards {
                    (super::card_slot(bot, card))
                }
            }
            // Copy, Reply and Read: the verbs that mean the same thing in a room. React is left to
            // the bot conversation — a reaction is stored against one conversation, and a room's
            // messages belong to the room.
            div class="actions" role="group" aria-label="Message actions" {
                button type="button" class="action" data-action="speak" hidden[true]
                       title="Read this message aloud" aria-label="Read this message aloud" {
                    (maud::PreEscaped(super::SPEAK)) span class="label" { "Read" }
                }
                button type="button" class="action" data-action="copy" title="Copy this message" {
                    (maud::PreEscaped(super::COPY)) span { "Copy" }
                }
                button type="button" class="action" data-action="reply" title="Reply to this message" {
                    (maud::PreEscaped(super::REPLY)) span { "Reply" }
                }
            }
        }
    }
}

/// `GET /app/rooms/new`, and the page a refused create comes back to.
async fn render_new(web: &Web, session: &Session, error: Option<String>) -> Response {
    let bots = super::bots(web);
    let roster = roster::read(web).await;
    let faces = face::table(&web.app.store);
    Html(shell(
        web,
        session,
        &roster,
        "New group chat",
        None,
        Section::Rooms,
        html! {
            div class="topbar" {
                a class="button ghost" href="/app/bots" { "Bots" }
                h1 { "New group chat" }
            }
            div class="page" {
                @if let Some(error) = &error {
                    div class="notice bad" role="alert" { (error) }
                }
                section class="card" {
                    h2 { "Pick two or more bots" }
                    @if bots.len() < 2 {
                        p class="notice bad" {
                            "This host has fewer than two bots, so there is nobody to put in a group chat."
                        }
                    } @else {
                        form method="post" action="/app/rooms" {
                            input type="hidden" name="_csrf" value=(session.csrf);
                            label class="field" {
                                span class="meta" { "Name" }
                                input type="text" name="name" maxlength="80" placeholder="Group chat" required;
                            }
                            fieldset class="members" {
                                legend { "Bots" }
                                @for bot in &bots {
                                    label class="member" {
                                        input type="checkbox" name={ "bot_" (bot.id) } value="on";
                                        (face::markup(&bot.id, &face::for_bot(&faces, &bot.id), "face"))
                                        span class="row-name" { (bot.id) }
                                    }
                                }
                            }
                            button type="submit" { "Create group chat" }
                        }
                    }
                }
            }
        },
    ))
    .into_response()
}

/// The rail's own section: Group chats, drawn under the owner's bot groups.
///
/// Each row is the room's name, how many bots are in it, and its last line. The unread mark is the
/// one thing the server cannot know: it is this browser's (`localStorage`), so the row carries the
/// newest sequence number and the script decides. `hidden` on the dot is what a browser with script
/// refused sees — no mark, rather than a mark that is always on.
pub(super) fn rail_section(
    rooms: &[RoomRow],
    active: Option<&str>,
    section: Section,
    folded: bool,
    faces: &HashMap<String, String>,
) -> Markup {
    html! {
        section class="group group-rooms" data-category="Group chats" {
            @if !folded {
                h2 class="group-head" {
                    span class="group-name" { "GROUP CHATS" }
                    span class="group-count" title=(format!("{} group chat(s)", rooms.len())) {
                        (rooms.len())
                    }
                    a class="group-add" href="/app/rooms/new" title="New group chat"
                      aria-label="New group chat" {
                        (maud::PreEscaped(super::PLUS))
                    }
                }
            }
            @if rooms.is_empty() && !folded {
                p class="group-note" data-note="no-rooms" {
                    "No group chats yet. " a href="/app/rooms/new" { "Start one" } "."
                }
            }
            @if !rooms.is_empty() {
                ul class="rows" {
                    @for room in rooms {
                        li class="row-item" data-room=(room.id) {
                            a class=(if section == Section::Rooms && active == Some(room.id.as_str()) { "row is-selected" } else { "row" })
                              href={ "/app/rooms/" (room.id) }
                              aria-current=(if section == Section::Rooms && active == Some(room.id.as_str()) { "page" } else { "false" })
                              data-room=(room.id) data-latest-seq=(room.latest)
                              title=(if folded { room.name.as_str() } else { "" }) {
                                // The folded rail is a strip of faces: a room wears its first
                                // member's, which is the only face a room has.
                                @if let Some(member) = room.members.first() {
                                    (face::markup(member, &face::for_bot(faces, member), "face"))
                                } @else {
                                    span class="face" {}
                                }
                                @if !folded {
                                    span class="row-main" {
                                        span class="row-top" {
                                            span class="row-name" { (room.name) }
                                            (super::row_stamp(room.last_at))
                                        }
                                        span class="row-preview" { (room.preview()) }
                                    }
                                    span class="row-unread" hidden[true] title="Unread" {}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
