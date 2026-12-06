"""A host error belongs to the conversation its frame named — not to whatever pane is open.

The owner's screenshot: the `cody` pane carried "Dunebot could not start the assistant for this
session … No LLM provider configured" while cody's own conversation was fine. The app opens sessions
for other bots in the background (the preview sweep), one socket serves all of them, and `.error`
carried no session at all: `AppModel` assigned the text straight to `lastSendError`, which both apps
draw as the red banner over the open transcript. So a failure that had nothing to do with the open
conversation was painted in it.

The fix has two halves that must agree, and neither suite can see the other:

* `DuneKit` puts the frame's session on the event (it was decoded and then thrown away);
* `DuneAppKit` shows the text only when that session is the one on screen, and logs the rest under
  `session`. The conversation on screen is not silenced, and a failed send is still reported to the
  person who pressed send — that path is a `catch`, not this event.

The Swift sources are read as text. The executable half lived in
`Tests/DuneAppKitTests/HostErrorScopeTests.swift`, which drove the app through the deleted gateway's
`emit`; `AppModel.apply` is private now, so the arm itself is the guard.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

KIT = (ROOT / "Sources" / "DuneKit" / "ClientModels.swift").read_text(encoding="utf-8")
DECODER = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
BEHAVIOUR = ROOT / "Tests" / "DuneAppKitTests" / "HostErrorScopeTests.swift"


def block(source: str, opening: str, closing: str) -> str:
    """The text between one marker and the next, both exclusive."""
    assert opening in source, f"{opening!r} is gone"
    tail = source.split(opening, 1)[1]
    assert closing in tail, f"{closing!r} did not follow {opening!r}"
    return tail.split(closing, 1)[0]


BRANCH = block(MODEL, "        case .error(let session, _, let message):",
               "        case .unknown:")
DECODE = block(DECODER, '        case "error":', "        default:")


class TheEventCarriesItsSession(unittest.TestCase):
    """It was on the wire and normalised for every other event type — except this one."""

    def test_the_event_has_a_session(self) -> None:
        self.assertIn("case error(session: SessionID, code: Int?, message: String)", KIT)

    def test_the_decoder_puts_the_frames_session_on_it(self) -> None:
        self.assertIn(".error(session: session,", DECODE)
        self.assertIn('code: body["code"]?.intValue.map { Int($0) }', DECODE)
        self.assertIn('message: body["message"]?.stringValue', DECODE)

    def test_the_stream_is_what_tells_the_decoder_which_session(self) -> None:
        # The stream's own attribution — the conversation this app has open for the bot — is what
        # every event, including an error, is drawn under.
        self.assertIn("BotEventDecoder.events(frame: frame, session: attribution)", DECODER)
        self.assertIn("private var attribution: SessionID = \"\"", DECODER)


class TheModelScopesItToTheOpenConversation(unittest.TestCase):

    def test_the_session_is_resolved_through_the_runtime_aliases(self) -> None:
        # A frame may name the runtime id the host minted; the pane knows the stored one. One
        # resolver serves every branch that names a session (the error, and a reaction).
        self.assertIn("let named = Self.resolveSession(session, aliases: sessionAliases)", BRANCH)
        model = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text()
        self.assertIn("private static func resolveSession(_ session: SessionID,", model)
        self.assertIn("aliases[session] ?? session", model)

    def test_an_error_for_another_session_is_logged_and_never_shown(self) -> None:
        self.assertIn("guard !named.isEmpty, named == selectedSessionID else {", BRANCH)
        dropped = BRANCH.split("guard !named.isEmpty, named == selectedSessionID else {", 1)[1]
        dropped = dropped.split("return", 1)[0]
        self.assertIn("ClientLog.note(", dropped, "a dropped error still leaves a trace")
        self.assertIn('category: "session"', dropped)
        self.assertIn("is open:", dropped, "the log says which conversation was on screen")

    def test_the_open_conversation_keeps_its_banner(self) -> None:
        self.assertIn("lastSendError = message", BRANCH)
        self.assertLess(BRANCH.index("guard !named.isEmpty, named == selectedSessionID else {"),
                        BRANCH.index("lastSendError = message"),
                        "the text is painted after the scope check, never before it")
        self.assertIn('level: .error, category: "gateway"', BRANCH,
                      "the on-screen case is still an error in the log")

    def test_this_is_the_only_place_a_host_error_becomes_the_banner(self) -> None:
        self.assertEqual(MODEL.count("lastSendError = message"), 1)
        self.assertIn("case .error(let session, _, let message):", MODEL)
        # And no other branch reads a host error without asking which session it was about.
        self.assertNotIn("case .error(_, let message)", MODEL)

    def test_a_failed_send_is_still_reported_to_whoever_pressed_send(self) -> None:
        # The send path reports from its own `catch`; this change never touches it.
        self.assertIn("lastSendError = error.localizedDescription", MODEL)
        self.assertIn('lastSendError = "could not open the conversation: \\(error.localizedDescription)"', MODEL)

    def test_both_apps_read_that_one_drawing(self) -> None:
        for view in ("Apps/DuneMac/Conversation/MacComposerBar.swift",
                     "Apps/DuneMobile/Views/ConversationScreen.swift"):
            source = (ROOT / view).read_text(encoding="utf-8")
            self.assertIn("model.lastSendError", source,
                          f"{view} draws the banner from the model, so the scoping covers it")


class TheScopeIsTheFramesOwn(unittest.TestCase):
    """The executable half lived in `HostErrorScopeTests.swift`, which drove the app through the
    deleted gateway's `emit`. The scoping itself is still pinned above, against `AppModel.apply`;
    there is no socket left to fake, and `apply` is private, so the source is the guard."""

    def test_the_error_arm_still_asks_which_session(self) -> None:
        arm = block(MODEL, "case .error(let session, _, let message):", "case .")
        self.assertIn("guard !named.isEmpty, named == selectedSessionID else", arm)
        self.assertIn("Self.resolveSession(session, aliases: sessionAliases)", arm)


if __name__ == "__main__":
    unittest.main()
