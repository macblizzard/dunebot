#!/usr/bin/env python3
"""What the owner has connected, and what a bot may call for it.

    dune_integrations.py list
    dune_integrations.py tools github
    dune_integrations.py run --tool GITHUB_LIST_REPOSITORIES_FOR_THE_AUTHENTICATED_USER
    dune_integrations.py connect gmail

`list` says which services the owner has connected and names each account by id and label.
`tools` prints the real tool slugs for one service, following the host's paging cursor so a
toolkit with more than fifty tools is not silently cut off; it also prints the input names a tool
requires, from Composio's own schema. `run` executes one tool and prints its `data` — a failed tool
exits non-zero and says what failed. `connect` asks the owner to connect one: it prints a link for
*them*, and waits until the connection appears.

Acting, not asking: to read mail or create an event, call the Composio tools (this host exposes them
to Dune). This script tells you which ones exist, what they need, and whether the account behind
them is connected.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request


# --- where this host is ------------------------------------------------------------------------
#
# duned serves two loopback listeners and the scripts must not confuse them:
#   * the main API (8788) — cards, integrations, local computers — needs a bearer;
#   * the browser channel (8790) — /v1/browser/* only — carries no device credential.
# An explicit --bridge (or DUNE_BRIDGE_URL) still governs both, so a host that still runs the
# Python bridge works with one override.
DEFAULT_API = "http://127.0.0.1:8788"
DEFAULT_BROWSER = "http://127.0.0.1:8790"
#: The service's local bearer. `DUNED_LOCAL_TOKEN` wins; otherwise this file, which sits beside
#: `bin/` in the service's state directory (`<state>/local.token`, mode 0600).
TOKEN_FILE = os.environ.get("DUNED_LOCAL_TOKEN_FILE") or os.path.join(
    os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "local.token")


class AuthError(RuntimeError):
    """No usable local bearer. The message says where we looked, never what was there."""


def local_token() -> str:
    value = os.environ.get("DUNED_LOCAL_TOKEN", "").strip()
    if value:
        return value
    try:
        with open(TOKEN_FILE, encoding="utf-8") as handle:
            token = handle.read().strip()
    except OSError as exc:
        raise AuthError(
            f"no local bearer: set DUNED_LOCAL_TOKEN, or make {TOKEN_FILE} readable ({exc.strerror})"
        ) from None
    if not token:
        raise AuthError(f"the local bearer file {TOKEN_FILE} is empty")
    return token


def auth_header() -> dict:
    return {"Authorization": f"Bearer {local_token()}"}


def endpoints(bridge: str | None = None, browser: str | None = None) -> tuple[str, str]:
    """(main API, browser channel). `--bridge` governs both, as it did on the Python bridge."""
    api = (bridge or os.environ.get("DUNED_API_URL") or os.environ.get("DUNE_BRIDGE_URL")
           or DEFAULT_API).rstrip("/")
    compat = bridge or os.environ.get("DUNE_BRIDGE_URL")
    channel = browser or os.environ.get("DUNED_BROWSER_URL") or compat or DEFAULT_BROWSER
    return api, channel.rstrip("/")


POLL_SECONDS = 2.0
CONNECT_TIMEOUT = 180
#: Rows per tools page. The host's ceiling is 200 and it says when a page is the whole catalogue.
TOOLS_PAGE = 200


def _call(bridge: str, method: str, path: str, body: dict | None = None, timeout: float = 60) -> dict:
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(f"{bridge}{path}", data=data, method=method)
    if data is not None:
        request.add_header("Content-Type", "application/json")
    for name, value in auth_header().items():
        request.add_header(name, value)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as reply:
            return json.loads(reply.read() or b"{}")
    except urllib.error.HTTPError as exc:
        if exc.code == 401:
            raise AuthError(
                f"the service refused the local bearer (401) — restart duned to mint a new one "
                f"at {TOKEN_FILE}") from None
        raise


def _http_detail(exc: urllib.error.HTTPError) -> str:
    """The sentence the host sent with a refusal, when it sent one. Reads the body once."""
    try:
        payload = json.loads(exc.read().decode(errors="replace") or "{}")
    except (ValueError, UnicodeDecodeError):
        return ""
    if isinstance(payload, dict):
        for key in ("detail", "message"):
            value = payload.get(key)
            if isinstance(value, str) and value.strip():
                return value.strip()
    return ""


def _state(bridge: str) -> dict | None:
    """The integrations answer, or None when it could not be read. Never invents an empty list."""
    try:
        return _call(bridge, "GET", "/v1/integrations")
    except (urllib.error.HTTPError, urllib.error.URLError, OSError):
        return None


def _connected(bridge: str, slug: str) -> bool:
    state = _state(bridge) or {}
    for service in state.get("services", []):
        if service.get("slug") == slug:
            return bool(service.get("connected"))
    return False


def _service(state: dict, slug: str) -> dict:
    for service in state.get("services", []):
        if service.get("slug") == slug:
            return service
    return {}


def _toolkit(tool: str) -> str:
    """Composio slugs are `{TOOLKIT}_{ACTION}`; the prefix lower-cased is the catalogue slug."""
    return tool.split("_", 1)[0].lower() if "_" in tool else ""


def _candidates(accounts: list[dict]) -> str:
    return ", ".join(
        f"{account.get('id') or 'no id'} ({account.get('label') or 'account'})"
        for account in accounts)


def _choose_account(state: dict, tool: str, wanted: str | None) -> tuple[str | None, str | None]:
    """(account id, refusal sentence). Resolves a label, and refuses an ambiguous choice.

    The host makes the same decision, but doing it here keeps the sentence short and avoids a round
    trip that would come back 409 with the same list.
    """
    accounts = _service(state, _toolkit(tool)).get("accounts") or []
    if not accounts:
        return wanted, None
    if wanted:
        by_id = [a for a in accounts if (a.get("id") or "") == wanted]
        if by_id:
            return by_id[0]["id"], None
        by_label = [a for a in accounts if (a.get("label") or "").lower() == wanted.lower()]
        if len(by_label) == 1:
            return by_label[0].get("id") or wanted, None
        if len(by_label) > 1:
            return None, (f"`{wanted}` matches more than one account for {tool}; "
                          f"pass --account as one of: {_candidates(by_label)}")
        return None, (f"account `{wanted}` is not connected for {tool}; "
                      f"pass --account as one of: {_candidates(accounts)}")
    if len(accounts) > 1:
        return None, (f"{tool} can use more than one connected account; "
                      f"pass --account as one of: {_candidates(accounts)}")
    return accounts[0].get("id"), None


def cmd_list(bridge: str) -> int:
    state = _call(bridge, "GET", "/v1/integrations")
    if not state.get("configured"):
        print("integrations are not set up on this host: no Composio key")
        return 0
    # A host that could not ask Composio knows nothing about what is connected. Saying "nothing
    # connected yet" here was the lie that made this look like the owner's fault.
    error = state.get("error")
    if error:
        print(f"could not ask Composio ({error}) — this says nothing about what is connected; "
              f"check the key and this host's network, then run list again", file=sys.stderr)
        return 2
    rows = state.get("services", [])
    connected = [r for r in rows if r.get("connected")]
    if not connected:
        print("nothing connected yet — the owner can connect services in Settings → Integrations")
        return 0
    # One line per account: service, account id, label. The id is what `run --account` takes, so
    # printing only `gmail  GitHub` (the old shape) left a bot no handle to pass.
    for row in connected:
        accounts = row.get("accounts") or []
        if not accounts:
            print(f"{row['slug']}\t-\t{row.get('name') or row['slug']}")
            continue
        for account in accounts:
            print(f"{row['slug']}\t{account.get('id') or '-'}\t{account.get('label') or row.get('name')}")
    return 0


def cmd_tools(bridge: str, slug: str) -> int:
    tools: list[dict] = []
    cursor: str | None = None
    seen: set[str] = set()
    while True:
        path = f"/v1/integrations/{slug}/tools?limit={TOOLS_PAGE}"
        if cursor:
            path += "&cursor=" + urllib.parse.quote(cursor)
        try:
            reply = _call(bridge, "GET", path)
        except urllib.error.HTTPError as exc:
            detail = _http_detail(exc)
            print(f"could not list tools: HTTP {exc.code}{' — ' + detail if detail else ''}",
                  file=sys.stderr)
            return 2
        tools.extend(reply.get("tools") or [])
        # A host before paging answers no cursor; a host that pages gives one until the last page.
        cursor = reply.get("next_cursor")
        if not cursor or cursor in seen:
            break
        seen.add(cursor)
    if not tools:
        print(f"no tools listed for {slug}")
        return 0
    if not _connected(bridge, slug):
        print(f"note: {slug} is not connected yet — ask the owner, or run: connect {slug}")
    for tool in tools:
        line = f"{tool['slug']}\t{tool.get('name', '')}"
        required = (tool.get("input_parameters") or {}).get("required") or []
        if required:
            line += "\trequired: " + ", ".join(str(name) for name in required)
        print(line)
    return 0


def cmd_connect(bridge: str, slug: str, alias: str | None = None) -> int:
    if _connected(bridge, slug):
        print(f"{slug} is already connected")
        return 0
    try:
        body = {"alias": alias} if alias else {}
        reply = _call(bridge, "POST", f"/v1/integrations/{slug}/connect", body, timeout=90)
    except urllib.error.HTTPError as exc:
        detail = _http_detail(exc)
        print(f"could not start the connection: HTTP {exc.code}{' — ' + detail if detail else ''}",
              file=sys.stderr)
        return 2
    url = reply.get("url")
    if not url:
        print("the service did not return a link", file=sys.stderr)
        return 2
    print(f"Ask the owner to open this and approve {slug}:")
    print(url)
    print("waiting…", file=sys.stderr)
    waited = 0.0
    while waited < CONNECT_TIMEOUT:
        time.sleep(POLL_SECONDS)
        waited += POLL_SECONDS
        if _connected(bridge, slug):
            print(f"{slug} connected")
            return 0
    print(f"not connected after {int(CONNECT_TIMEOUT)}s — ask the owner, then run list")
    return 0


def cmd_run(bridge: str, tool: str, account: str | None, arguments: str | None) -> int:
    """Run one tool and print its result. This is how a bot actually reads or acts."""
    try:
        args = json.loads(arguments) if arguments else {}
    except json.JSONDecodeError as exc:
        print(f"--args is not JSON: {exc}", file=sys.stderr)
        return 2
    # A label is accepted wherever an id is: `list` prints both, and asking a bot to translate
    # "work" into an opaque id is how the wrong account gets used.
    state = _state(bridge)
    chosen = account
    if state and state.get("configured") and not state.get("error"):
        chosen, refusal = _choose_account(state, tool, account)
        if refusal:
            print(refusal, file=sys.stderr)
            return 2
    # `tool_slug` is the canonical field the route reads; `tool` is only an alias older hosts lack.
    body = {"tool_slug": tool, "arguments": args}
    if chosen:
        body["account_id"] = chosen
    try:
        reply = _call(bridge, "POST", "/v1/integrations/run", body, timeout=120)
    except urllib.error.HTTPError as exc:
        detail = _http_detail(exc)
        print(f"could not run {tool}: HTTP {exc.code}{' — ' + detail if detail else ''}",
              file=sys.stderr)
        return 2
    # An older host answered 200 for a tool that failed. Honour `successful`, so this script is
    # correct against both: a failure is never printed as `null` success.
    if reply.get("successful") is False:
        raw = reply.get("data")
        data = raw if isinstance(raw, dict) else {}
        reason = reply.get("error") or data.get("http_error") or "the tool reported failure"
        status = data.get("status_code")
        suffix = f" (HTTP {status})" if status else ""
        print(f"{tool} failed{suffix}: {reason}", file=sys.stderr)
        return 2
    data = reply.get("data")
    print(json.dumps(data, indent=2, ensure_ascii=False)[:4000])
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Connected integrations and their tool names")
    parser.add_argument("verb", choices=("list", "tools", "connect", "run"))
    parser.add_argument(
        "slug", nargs="?",
        help=("gmail, googlecalendar, googledrive, googledocs, googlesheets, googlemaps, "
              "github, cloudflare, vercel"))
    parser.add_argument("--alias", default=None, help="connect: a name for this account, e.g. work")
    parser.add_argument("--tool", default=None,
                        help="run: tool slug, e.g. GITHUB_LIST_REPOSITORIES_FOR_THE_AUTHENTICATED_USER")
    parser.add_argument("--account", default=None,
                        help="run: the account id or label printed by list (required with two accounts)")
    parser.add_argument("--args", default=None, help="run: JSON arguments, e.g. '{\"per_page\": 5}'")
    parser.add_argument("--bridge", default=None,
                        help="main API base URL; only needed to reach a host other than this one")
    args = parser.parse_args()
    bridge, _browser = endpoints(args.bridge)
    if args.verb in ("tools", "connect") and not args.slug:
        parser.error(f"{args.verb} needs a service, e.g. {args.verb} gmail")
    if args.verb == "run":
        if not args.tool:
            parser.error("run needs --tool, e.g. --tool GMAIL_FETCH_EMAILS")
        return cmd_run(bridge, args.tool, args.account, args.args)
    if args.verb == "list":
        return cmd_list(bridge)
    if args.verb == "tools":
        return cmd_tools(bridge, args.slug)
    return cmd_connect(bridge, args.slug, args.alias)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except AuthError as exc:
        print(f"dune_integrations: {exc}", file=sys.stderr)
        sys.exit(3)
