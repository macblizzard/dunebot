"""The shipped integrations script against a stub host.

The seven faults the first bot reported were contracts, not crashes: a field the host did not read,
a reply field the script did not print, a 200 that meant failure, a list that stopped at fifty, a
listing without schemas, one refusal sentence for two mistakes, and accounts with no handle. The
host half is proved in `duned/src/integrations.rs`; this file proves the half a bot actually runs —
`dune_integrations.py` — because a correct route under a script that prints `null` is still a bot
that reports success for a failed GitHub call.

Everything here is a loopback stub: no Composio key, no network, no live host.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

ROOT = Path(__file__).resolve().parents[1]
DAEMON = next(p for p in ROOT.iterdir() if (p / "Cargo.toml").is_file())
SCRIPT = DAEMON / "assets" / "agent-skills" / "bin" / "dune_integrations.py"
TOKEN = "test-local-token-0123456789"


class StubHost:
    """A loopback duned that answers the three integration routes from one plan."""

    def __init__(self, state: dict, run_status: int = 200, run_body: dict | None = None,
                 tool_pages: dict | None = None):
        self.requests: list[dict] = []
        plan = {
            "state": state,
            "run_status": run_status,
            "run_body": run_body or {},
            "tool_pages": tool_pages or {"": {"tools": []}},
        }
        requests = self.requests

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, format, *args):  # keep pytest's output clean
                pass

            def _send(self, status: int, body: dict) -> None:
                payload = json.dumps(body).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def do_GET(self):  # noqa: N802 (BaseHTTPRequestHandler's name)
                parsed = urlparse(self.path)
                query = parse_qs(parsed.query)
                requests.append({"method": "GET", "path": parsed.path, "query": query})
                if parsed.path == "/v1/integrations":
                    self._send(200, plan["state"])
                    return
                if parsed.path.endswith("/tools"):
                    cursor = (query.get("cursor") or [""])[0]
                    self._send(200, plan["tool_pages"].get(cursor, plan["tool_pages"].get("", {})))
                    return
                self._send(404, {"detail": "no such stub route"})

            def do_POST(self):  # noqa: N802
                length = int(self.headers.get("Content-Length") or 0)
                body = json.loads(self.rfile.read(length) or b"{}")
                requests.append({"method": "POST", "path": self.path, "body": body})
                if self.path == "/v1/integrations/run":
                    self._send(plan["run_status"], plan["run_body"])
                    return
                self._send(404, {"detail": "no such stub route"})

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)

    def run_script(self, *args: str) -> subprocess.CompletedProcess:
        env = dict(os.environ)
        env["DUNED_LOCAL_TOKEN"] = TOKEN
        env.pop("DUNED_API_URL", None)
        env.pop("DUNE_BRIDGE_URL", None)
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args, "--bridge", self.url],
            capture_output=True, text=True, timeout=60, env=env,
        )


def gmail_state(accounts: list[dict]) -> dict:
    return {
        "configured": True,
        "user": "dune-owner",
        "services": [{
            "slug": "gmail",
            "name": "Gmail",
            "connected": bool(accounts),
            "account_id": accounts[0]["id"] if accounts else None,
            "available": True,
            "key_based": False,
            "accounts": accounts,
        }],
    }


class RunPrintsDataAndNeverInventsSuccess(unittest.TestCase):
    def test_a_successful_run_prints_data_and_sends_the_canonical_field(self) -> None:
        host = StubHost(
            state=gmail_state([{"id": "acc-1", "label": "work"}]),
            run_body={"successful": True, "error": None,
                      "data": {"messages": [{"id": "m-1"}]}, "log_id": "log-1"},
        )
        try:
            done = host.run_script("run", "--tool", "GMAIL_FETCH_EMAILS",
                                   "--args", '{"max_results": 1}')
        finally:
            host.close()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("m-1", done.stdout)
        self.assertNotIn("null", done.stdout)
        run = [r for r in host.requests if r["path"] == "/v1/integrations/run"][0]
        self.assertIn("tool_slug", run["body"], "the canonical field is what the route reads")
        self.assertNotIn("tool", run["body"], "the alias is for old clients, not the shipped one")
        self.assertEqual(run["body"]["tool_slug"], "GMAIL_FETCH_EMAILS")

    def test_an_older_host_that_answers_200_for_a_failed_tool_still_exits_non_zero(self) -> None:
        host = StubHost(
            state=gmail_state([{"id": "acc-1", "label": "work"}]),
            run_status=200,
            run_body={"successful": False, "error": "the tool failed",
                      "data": {"http_error": "Not Found", "status_code": 404}},
        )
        try:
            done = host.run_script("run", "--tool", "GMAIL_SEND_EMAIL")
        finally:
            host.close()
        self.assertNotEqual(done.returncode, 0, "a failed tool must not exit 0")
        self.assertEqual(done.stdout.strip(), "", "no success payload is printed")
        self.assertIn("GMAIL_SEND_EMAIL", done.stderr)
        self.assertIn("404", done.stderr)

    def test_a_new_hosts_502_prints_the_detail_and_exits_non_zero(self) -> None:
        host = StubHost(
            state=gmail_state([{"id": "acc-1", "label": "work"}]),
            run_status=502,
            run_body={"detail": "GMAIL_SEND_EMAIL failed upstream (HTTP 404): Not Found"},
        )
        try:
            done = host.run_script("run", "--tool", "GMAIL_SEND_EMAIL")
        finally:
            host.close()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("failed upstream (HTTP 404)", done.stderr)


class AccountsHaveHandles(unittest.TestCase):
    def test_list_prints_the_account_id_and_label(self) -> None:
        host = StubHost(state=gmail_state([
            {"id": "acc-1111", "label": "work"},
            {"id": "acc-2222", "label": "personal"},
        ]))
        try:
            done = host.run_script("list")
        finally:
            host.close()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("gmail\tacc-1111\twork", done.stdout)
        self.assertIn("gmail\tacc-2222\tpersonal", done.stdout)

    def test_a_label_resolves_to_its_id_in_the_run_body(self) -> None:
        host = StubHost(
            state=gmail_state([
                {"id": "acc-1111", "label": "work"},
                {"id": "acc-2222", "label": "personal"},
            ]),
            run_body={"successful": True, "data": {"ok": True}},
        )
        try:
            done = host.run_script("run", "--tool", "GMAIL_FETCH_EMAILS", "--account", "personal")
        finally:
            host.close()
        self.assertEqual(done.returncode, 0, done.stderr)
        run = [r for r in host.requests if r["path"] == "/v1/integrations/run"][0]
        self.assertEqual(run["body"]["account_id"], "acc-2222")

    def test_an_ambiguous_run_is_refused_with_the_candidates(self) -> None:
        host = StubHost(state=gmail_state([
            {"id": "acc-1111", "label": "work"},
            {"id": "acc-2222", "label": "personal"},
        ]))
        try:
            done = host.run_script("run", "--tool", "GMAIL_FETCH_EMAILS")
        finally:
            host.close()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("acc-1111 (work)", done.stderr)
        self.assertIn("acc-2222 (personal)", done.stderr)
        self.assertFalse([r for r in host.requests if r["path"] == "/v1/integrations/run"],
                         "an ambiguous run must not reach the host's execute route")


class ToolsAreNotTruncated(unittest.TestCase):
    def test_the_script_follows_the_paging_cursor(self) -> None:
        pages = {
            "": {"tools": [{"slug": "GITHUB_A", "name": "A"}],
                 "next_cursor": "1", "complete": False},
            "1": {"tools": [{"slug": "GITHUB_B", "name": "B",
                             "input_parameters": {"required": ["owner", "repo"]}}],
                  "complete": True},
        }
        host = StubHost(state=gmail_state([]), tool_pages=pages)
        try:
            done = host.run_script("tools", "github")
        finally:
            host.close()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("GITHUB_A", done.stdout)
        self.assertIn("GITHUB_B", done.stdout)
        self.assertIn("required: owner, repo", done.stdout,
                      "the schema from the listing is worth printing")


class HelpNamesEveryToolkit(unittest.TestCase):
    def test_the_positional_help_lists_more_than_the_google_services(self) -> None:
        env = dict(os.environ)
        env["DUNED_LOCAL_TOKEN"] = TOKEN
        done = subprocess.run([sys.executable, str(SCRIPT), "--help"],
                              capture_output=True, text=True, timeout=30, env=env)
        self.assertEqual(done.returncode, 0, done.stderr)
        for slug in ("gmail", "googlecalendar", "github", "cloudflare", "vercel"):
            self.assertIn(slug, done.stdout)


if __name__ == "__main__":
    unittest.main()
