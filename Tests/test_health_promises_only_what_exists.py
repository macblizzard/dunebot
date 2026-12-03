"""`/v1/health` may only promise a socket when there is one.

The field is not decoration: the apps dial a WebSocket when they read `ws: true`, and retry for as
long as the dial fails. It was hard-coded, so every direct host (the default install — no engine)
told the app a socket existed, and the app spent its evening reconnecting to nothing at all. The
answer now comes from the same question the rest of the host asks.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ROUTES = (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8")


def _health_body() -> str:
    start = ROUTES.index("pub async fn health")
    end = ROUTES.index("pub(crate) fn is_loopback", start)
    return ROUTES[start:end]


def test_the_socket_promise_is_a_plain_no():
    body = _health_body()
    assert "ws: false" in body, "health stopped answering `ws` with a plain false"
    assert "ws: true" not in body, "health promises a socket again"
    assert "engine" not in body, (
        "health decides its socket answer from an engine again; this host runs its own bots and "
        "serves no relay socket, so the answer cannot depend on one"
    )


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
