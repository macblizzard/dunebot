"""`/v1/health` may only promise a socket when there is one.

The field is not decoration: the apps dial a WebSocket when they read `ws: true`, and retry for as
long as the dial fails. It was hard-coded, so every direct host (the default install — no engine)
told the app a socket existed, and the app spent its evening reconnecting to nothing at all.

It was then answered from `rooms_host::engine_host`, but that asked whether the host *looked* like
an engine host — a `profiles/` directory under the engine home. A host that once carried an engine
home answers `true` with no engine process anywhere, and the storm came back; the same wrong
boolean also sent every group-chat route to `engine unreachable`. So `engine_host` is a liveness
answer now — a short cached TCP connect to the configured engine address — and both health and the
room routes read it. This guard pins what would quietly undo that:
the answer is not a constant, health asks `engine_host` rather than trusting the setting, the whole
suite agrees on one boolean, and the probe is a connect with a cache, not a string comparison.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ROUTES = (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8")
ROOMS_HOST = (ROOT / "duned" / "src" / "rooms_host.rs").read_text(encoding="utf-8")
PROBE = (ROOT / "duned" / "src" / "engine_probe.rs").read_text(encoding="utf-8")


def _health_body() -> str:
    start = ROUTES.index("pub async fn health")
    end = ROUTES.index("pub(crate) fn is_loopback", start)
    return ROUTES[start:end]


def _engine_host_body() -> str:
    start = ROOMS_HOST.index("pub(crate) fn engine_host(")
    return ROOMS_HOST[start:start + 400]


def test_the_socket_promise_is_not_a_constant():
    body = _health_body()
    assert "ws: true" not in body, "health promises a socket on every host again"


def test_the_socket_promise_asks_the_same_liveness_question_the_rooms_ask():
    body = _health_body()
    assert "rooms_host::engine_host" in body, (
        "health and the room routes must not disagree about whether an engine is here"
    )
    for shortcut in ("ws: st.engine_ws", "ws: !st.engine_ws", "engine_ws.is_empty()"):
        assert shortcut not in body, (
            f"health answers `{shortcut}` — a configured address is not a listening socket"
        )


def test_engine_host_is_a_connect_not_a_directory():
    body = _engine_host_body()
    assert "engine_probe" in body and ".answering(" in body, (
        "engine_host is not tied to whether an engine is answering right now"
    )
    assert "engine_owns" not in body, (
        "engine_host reads a layout again — a profiles/ directory is not a socket"
    )


def test_the_probe_is_a_connect_cached_for_a_moment():
    """A health poll must not open a socket per call, and a `true` must not outlive its listener."""
    assert "engine_listening" in PROBE, (
        "the probe does not connect — a URL says nothing about whether a socket exists"
    )
    assert "CACHE_TTL" in PROBE, "the probe connects on every health poll"
    assert "elapsed()" in PROBE, "the cached answer never expires"


def test_health_still_says_nothing_about_the_host():
    """Unauthenticated: liveness only. A device count or a version was a free fingerprint."""
    body = _health_body()
    for leak in ("devices", "version\"", "bot_count"):
        assert leak not in body, f"health gives away {leak} without asking who is calling"


def test_the_app_asks_before_it_dials():
    """A direct host answers ws:false; dialling anyway is a five-attempt storm on every launch."""
    model = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
    client = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
    assert "func healthSocket()" in client, "nothing reads the ws field the host sends"
    start = model.index("await loadHarnessRoster()")
    window = model[start:start + 1600]
    assert "healthSocket()" in window, (
        "the app dials the relay without asking whether this host has one"
    )
    assert "noteEngineUnavailable" in window, "a ws:false answer does not silence the relay ladder"
