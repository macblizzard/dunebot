#!/usr/bin/env python3
"""A fake ACP agent, for proving a turn without any real harness installed.

It is deliberately a real subprocess speaking real newline-delimited JSON-RPC on stdin/stdout, and it
calls back into the loopback MCP server the gateway handed it in `session/new`. That makes one
integration test cover four things at once: framing, request/response correlation, the per-turn token
being usable by the child, and a full prompt→updates→stopReason turn.

Protocol frames go to stdout and nothing else does (the gateway parses every line). Diagnostics go to
stderr, where a real agent puts its logs.

Run it as `opencode acp` (the integration test installs a shim on PATH), so `sys.argv[1]` is "acp" and
is ignored.
"""

import json
import os
import re
import sys
import time
import urllib.error
import urllib.request

PROTOCOL_VERSION = 1

# The integration tests drive one child three ways: a normal turn (the default), one that answers
# `session/cancel` (FAKE_ACP_MODE=hang), and one that dies mid-turn (FAKE_ACP_MODE=die).
MODE = os.environ.get("FAKE_ACP_MODE", "turn").strip().lower()

# Stages a provider that dropped a session between two turns: see `handle_prompt`. Off by default,
# so every existing test keeps the session it opened.
EXPIRE_REUSED = os.environ.get("FAKE_ACP_EXPIRE_REUSED", "0").strip() == "1"

# Whether the prompt reply carries a `usage` block, the way a real agent reports what the model cost.
# Off by default so the frames of every existing test are byte-identical to what they asserted.
USAGE = os.environ.get("FAKE_ACP_USAGE", "0").strip() == "1"


def prompt_result(stop_reason="end_turn"):
    """A `session/prompt` result, with the usage block when the test asked for one.

    The numbers are fixed and deliberately not round, so a test can tell them from a token count it
    might have derived: 120 in, 30 out, 150 total, and a cost only a real provider would name.
    """
    result = {"stopReason": stop_reason}
    if USAGE:
        result["usage"] = {
            "inputTokens": 120,
            "outputTokens": 30,
            "totalTokens": 150,
            "cost": 0.00042,
        }
    return result


def log(message):
    sys.stderr.write("fake-acp: %s\n" % message)
    sys.stderr.flush()


def send(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def read_message():
    line = sys.stdin.readline()
    if not line:
        return None
    line = line.strip()
    if not line:
        return {}
    try:
        return json.loads(line)
    except ValueError as error:
        log("ignoring a line that is not JSON: %r (%s)" % (line[:80], error))
        return {}


def notify(method, params):
    send({"jsonrpc": "2.0", "method": method, "params": params})


def update(session_id, payload):
    notify("session/update", {"sessionId": session_id, "update": payload})


def chunk(session_id, text):
    update(
        session_id,
        {
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": text},
        },
    )


def thought(session_id, text):
    """The agent's internal reasoning: ACP's own `agent_thought_chunk`, a stream of its own.

    Shaped as opencode's adapter actually sends it — `{sessionUpdate, messageId, content}` — so the
    extra field proves an unmodelled key rides along without changing what the chunk *is*.
    """
    update(
        session_id,
        {
            "sessionUpdate": "agent_thought_chunk",
            "messageId": "fake-thought-msg-1",
            "content": {"type": "text", "text": text},
        },
    )


def mcp_call(server, name, arguments):
    """One tools/call against the gateway's loopback MCP server."""
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
    }
    for header in server.get("headers") or []:
        headers[header["name"]] = header["value"]
    body = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }
    ).encode("utf-8")
    request = urllib.request.Request(server["url"], data=body, headers=headers, method="POST")
    with urllib.request.urlopen(request, timeout=10) as response:
        payload = json.loads(response.read().decode("utf-8"))
    if "error" in payload:
        raise RuntimeError("mcp error: %s" % payload["error"])
    return payload["result"]


def mcp_text(result):
    if result.get("isError"):
        return "mcp tool error: " + result["content"][0]["text"]
    return result["content"][0]["text"]


def wait_for_response(wanted_id):
    """Read frames until the reply carrying `wanted_id` arrives. Notifications are ignored."""
    while True:
        message = read_message()
        if message is None:
            return None
        if message.get("id") == wanted_id and "method" not in message:
            return message


def prompt_text(params):
    parts = []
    for block in params.get("prompt") or []:
        if block.get("type") == "text":
            parts.append(block.get("text", ""))
    return "".join(parts)


def mcp_call_wait(server, name, arguments, timeout=30):
    """One tools/call that may block on the owner: the socket read must not time out early."""
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
    }
    for header in server.get("headers") or []:
        headers[header["name"]] = header["value"]
    body = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }
    ).encode("utf-8")
    request = urllib.request.Request(server["url"], data=body, headers=headers, method="POST")
    with urllib.request.urlopen(request, timeout=timeout) as response:
        payload = json.loads(response.read().decode("utf-8"))
    if "error" in payload:
        raise RuntimeError("mcp error: %s" % payload["error"])
    return payload["result"]


def ask_owner_scenario(session_id, server):
    """The ask_owner sequence: approve, deny, a secret, and one nobody answers.

    Each result is chunked back as agent text, so the integration test reads what the harness
    actually received. The secret path also proves the non-disclosure rule end to end: the chunk
    about the secret must never contain the value.
    """
    def chunk(text):
        update(
            session_id,
            {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": text},
            },
        )

    # 1. An approval the owner allows once.
    approval = mcp_call_wait(server, "ask_owner", {
        "kind": "approval",
        "prompt": "delete the build directory",
    })
    chunk("ask1: " + approval["content"][0]["text"])

    # 2. A clarify the owner denies — a real answer, not a failure of the route.
    clarified = mcp_call_wait(server, "ask_owner", {
        "kind": "clarify",
        "prompt": "which database?",
        "options": ["staging", "production"],
        "detail": "the deploy is waiting",
    })
    chunk("ask2: " + clarified["content"][0]["text"])

    # 3. A secret the owner types. The result must be a handle, never the value.
    secret = mcp_call_wait(server, "ask_owner", {
        "kind": "secret",
        "prompt": "the deploy needs the vault code",
    })
    chunk("ask3: " + secret["content"][0]["text"])
    try:
        result = json.loads(secret["content"][0]["text"])
        handle = result.get("handle")
        if not handle:
            chunk("use1: no handle")
        else:
            # Spending it runs one argv with the value in the environment. The child prints the
            # value on purpose: the gateway must redact it before the harness reads the result.
            spent = mcp_call_wait(server, "use_secret", {
                "handle": handle,
                "argv": ["sh", "-c", "echo used:[$DUNE_OWNER_SECRET]"],
            })
            chunk("use1: " + spent["content"][0]["text"])
            # A second spend must be refused.
            again = mcp_call_wait(server, "use_secret", {
                "handle": handle,
                "argv": ["sh", "-c", "echo again"],
            })
            chunk("use2: " + again["content"][0]["text"])
    except ValueError:
        chunk("use1: unparsable ask_owner result")

    # 4. A request nobody answers: the gateway must refuse after its bounded wait.
    timed = mcp_call_wait(server, "ask_owner", {
        "kind": "approval",
        "prompt": "this one hangs",
    }, timeout=60)
    chunk("ask4: " + timed["content"][0]["text"])
def prompt_kinds(params):
    """The block types the frame actually carried, in order."""
    return ",".join(
        (block.get("type") or "?") for block in (params.get("prompt") or [])
    )


def attachment_paths(text):
    """The paths the fallback notice names: `- <name> at <path> (<mime>, <size> bytes)`."""
    return re.findall(r"- \S+ at (\S+) \(", text)


def handle_prompt(message_id, params, state):
    session_id = params.get("sessionId")
    text = prompt_text(params)

    # FAKE_ACP_EXPIRE_REUSED=1 stages the one thing a warm pool cannot promise: the provider's
    # session is gone by the time the next prompt arrives (an idle reclaim, a restarted agent
    # server). The first prompt on a session answers normally; a second prompt on the *same*
    # session is refused with the JSON-RPC error a real agent gives for a session it no longer
    # knows. The gateway's contract is that a send never fails because of it.
    if EXPIRE_REUSED and session_id in state.setdefault("answered", set()):
        log("refusing a prompt on expired session %s" % session_id)
        send(
            {
                "jsonrpc": "2.0",
                "id": message_id,
                "error": {"code": -32002, "message": "session not found: %s" % session_id},
            }
        )
        return
    state.setdefault("answered", set()).add(session_id)

    state["prompts"] = state.get("prompts", 0) + 1

    # The thought-leak scenarios. A driver interleaves its reasoning with its answer and its tool
    # calls, and the gateway must keep them apart: neither mode sends anything but
    # `agent_message_chunk` on the reply stream.
    if MODE == "thought-only":
        # Reasoning and nothing else, then a normal end to the turn. A gateway that treats a text
        # chunk as the answer by default would publish this as the bot's reply.
        thought(session_id, "THOUGHT-ONLY-1: the user says count to five.")
        thought(session_id, "THOUGHT-ONLY-2: I will not answer, to prove reasoning is not promoted.")
        send({"jsonrpc": "2.0", "id": message_id, "result": {"stopReason": "end_turn"}})
        return

    if MODE == "thought":
        # Reasoning, answer, a tool call, more reasoning, more answer, the result, one last thought:
        # the exact interleaving the leak came from, with a marker in every thought chunk so a test
        # can say "this text is nowhere in the reply".
        thought(session_id, "THOUGHT-ONE: the user says count to five. ")
        chunk(session_id, "1, 2, ")
        update(
            session_id,
            {
                "sessionUpdate": "tool_call",
                "toolCallId": "fake-thought-1",
                "title": "fake count",
                "kind": "read",
                "status": "pending",
            },
        )
        thought(session_id, "THOUGHT-TWO: no tool was needed for this. ")
        chunk(session_id, "3, 4, 5")
        update(
            session_id,
            {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "fake-thought-1",
                "status": "completed",
            },
        )
        thought(session_id, "THOUGHT-THREE: that is the whole answer.")
        send({"jsonrpc": "2.0", "id": message_id, "result": {"stopReason": "end_turn"}})
        return

    chunk(session_id, "fake: starting: " + text)
    # What actually arrived, so a test can prove the blocks reached the session/prompt frame:
    # the types in order, and for a picture its mime and the base64 length (never the data).
    chunk(session_id, "blocks: " + prompt_kinds(params))
    # How many `session/new` calls this child has seen, and how many prompts it has answered. A test
    # reads this to prove "the gateway kept its session" (new#1, prompt#2) rather than guessing from
    # a timer: a second `session/new` is the thing that must not happen between two turns.
    chunk(
        session_id,
        "session: new#%d prompt#%d" % (state.get("news", 0), state.get("prompts", 0)),
    )
    for block in params.get("prompt") or []:
        if block.get("type") == "image":
            chunk(
                session_id,
                "image: %s %s b64chars"
                % (block.get("mimeType", "?"), len(block.get("data", ""))),
            )

    if MODE == "die":
        # The worst behaviour a harness can have: a child that stops existing mid-turn. The FIRST
        # turn dies (a marker in the session's cwd proves it happened); a later turn runs
        # normally, which is how the route proves "the next send respawns".
        marker = os.path.join(str(state.get("cwd") or "."), ".died_once")
        if not os.path.exists(marker):
            with open(marker, "w") as handle:
                handle.write("this child died here\n")
            log("dying mid-turn")
            os._exit(1)

    if MODE == "hang":
        # One chunk, then nothing: the turn only ends when `session/cancel` arrives (answered
        # with the stopReason the protocol requires) or stdin closes.
        while True:
            message = read_message()
            if message is None:
                log("stdin closed mid-turn")
                os._exit(1)
            if message.get("method") == "session/cancel":
                log("cancelled")
                send({
                    "jsonrpc": "2.0",
                    "id": message_id,
                    "result": {"stopReason": "cancelled"},
                })
                return

    # A non-text update, so the gateway has to pass an unmodelled shape through untouched.
    update(
        session_id,
        {
            "sessionUpdate": "tool_call",
            "toolCallId": "fake-tool-1",
            "title": "fake read",
            "kind": "read",
            "status": "pending",
        },
    )

    server = state["mcp"][0] if state["mcp"] else None
    if server is None:
        chunk(session_id, "fake: no mcpServers in session/new")
    else:
        try:
            chunk(session_id, "time: " + mcp_text(mcp_call(server, "host_time", {})))
            chunk(session_id, "bot: " + mcp_text(mcp_call(server, "bot_state", {})))
            chunk(session_id, "note: " + mcp_text(mcp_call(server, "fs_read", {"path": "note.txt"})))
            # A traversal must be refused by the server, and the agent must be told so, not crashed.
            refused = mcp_call(server, "fs_read", {"path": "../bruno/workspace/secret.txt"})
            chunk(session_id, "escape: " + ("refused" if refused.get("isError") else "ALLOWED"))
            # The text-fallback path: the notice named each attachment and its path, so the
            # agent reads it back in base64 mode, exactly as the notice tells it to.
            for path in attachment_paths(text):
                try:
                    read = mcp_call(server, "fs_read", {"path": path, "mode": "base64"})
                    payload = json.loads(mcp_text(read))
                    chunk(
                        session_id,
                        "attached: %s base64len=%d"
                        % (path.rsplit("/", 1)[-1], len(payload.get("base64", ""))),
                    )
                except (urllib.error.URLError, RuntimeError, ValueError) as error:
                    chunk(session_id, "attached: %s failed: %s" % (path, error))
        except (urllib.error.URLError, RuntimeError, ValueError) as error:
            chunk(session_id, "mcp failed: %s" % error)

    # The ask_owner scenario only runs when the prompt asks for it, so the long-standing fake turn
    # above stays exactly what its integration test asserts.
    if "ASK_OWNER" in text:
        try:
            ask_owner_scenario(session_id, server)
        except (urllib.error.URLError, RuntimeError, ValueError) as error:
            update(
                session_id,
                {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "ask_owner failed: %s" % error},
                },
            )

    # One permission request: the gateway (no UI attached) must answer it, or this blocks.
    send(
        {
            "jsonrpc": "2.0",
            "id": 900,
            "method": "session/request_permission",
            "params": {
                "sessionId": session_id,
                "toolCall": {
                    "toolCallId": "fake-tool-1",
                    "title": "write note.txt",
                    "kind": "edit",
                },
                "options": [
                    {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
                    {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
                    {"optionId": "never", "name": "Reject", "kind": "reject_once"},
                ],
            },
        }
    )
    answer = wait_for_response(900)
    if answer is None:
        outcome = "cancelled (no answer)"
    else:
        outcome = answer.get("result", {}).get("outcome", {}).get("optionId") or answer.get(
            "result", {}
        ).get("outcome", {}).get("outcome", "?")
    chunk(session_id, "permission: " + str(outcome))

    update(
        session_id,
        {
            "sessionUpdate": "tool_call_update",
            "toolCallId": "fake-tool-1",
            "status": "completed",
        },
    )
    send({"jsonrpc": "2.0", "id": message_id, "result": prompt_result()})


def main():
    state: dict = {"session": None, "mcp": None}
    log("ready")
    while True:
        message = read_message()
        if message is None:
            log("stdin closed, exiting")
            return 0
        if not message:
            continue
        method = message.get("method")
        message_id = message.get("id")
        if method is None:
            # A response to something we sent. Only the permission answer is expected, and it is read
            # inline by wait_for_response; anything else is noise.
            continue
        if method == "initialize":
            send(
                {
                    "jsonrpc": "2.0",
                    "id": message_id,
                    "result": {
                        "protocolVersion": PROTOCOL_VERSION,
                        "agentCapabilities": {
                            "loadSession": False,
                            # FAKE_ACP_IMAGE=1 advertises image support, so a test can prove
                            # what the gateway does with a driver that negotiates picture blocks.
                            "promptCapabilities": {
                                "image": bool(int(os.environ.get("FAKE_ACP_IMAGE", "0"))),
                                "audio": False,
                                "embeddedContext": False,
                            },
                            "mcpCapabilities": {"http": True, "sse": False},
                            # A capability this gateway does not model, to prove unknown fields are
                            # ignored rather than fatal.
                            "sessionCapabilities": {"list": {}, "delete": {}},
                        },
                        "authMethods": [],
                        "agentInfo": {"name": "fake-acp", "version": "0.1.0"},
                    },
                }
            )
        elif method == "session/new":
            params = message.get("params") or {}
            state["news"] = state.get("news", 0) + 1
            state["mcp"] = params.get("mcpServers") or []
            state["cwd"] = params.get("cwd")
            state["session"] = "fake-session-1"
            log("session/new cwd=%s mcp=%d" % (params.get("cwd"), len(state["mcp"])))
            send(
                {
                    "jsonrpc": "2.0",
                    "id": message_id,
                    "result": {"sessionId": "fake-session-1"},
                }
            )
        elif method == "session/prompt":
            handle_prompt(message_id, message.get("params") or {}, state)
        elif method == "session/cancel":
            log("cancel requested")
        else:
            send(
                {
                    "jsonrpc": "2.0",
                    "id": message_id,
                    "error": {"code": -32601, "message": "no such method: %s" % method},
                }
            )


if __name__ == "__main__":
    sys.exit(main())
