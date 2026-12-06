"""`/v1/health` may only promise a socket when there is one — and this host has none.

The field was not decoration: the apps dialled a WebSocket when they read `ws: true`, and retried for
as long as the dial failed. It was hard-coded, so every direct host told the app a socket existed and
the app spent its evening reconnecting to nothing at all. With the engine gone there is no relay
socket to promise, so health names none — and decides nothing about an engine.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ROUTES = (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8")


def _health_body() -> str:
    start = ROUTES.index("pub async fn health")
    end = ROUTES.index("pub(crate) fn is_loopback", start)
    return ROUTES[start:end]


def test_health_names_no_socket():
    body = _health_body()
    assert "ws" not in body, "health still promises or denies a relay socket"
    assert "engine" not in body, (
        "health decides its socket answer from an engine again; this host runs its own bots and "
        "serves no relay socket"
    )


def test_health_still_says_nothing_about_the_host():
    """Unauthenticated: liveness only. A device count or a version was a free fingerprint."""
    body = _health_body()
    for leak in ("devices", "version\"", "bot_count"):
        assert leak not in body, f"health gives away {leak} without asking who is calling"
