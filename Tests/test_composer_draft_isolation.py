import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text()
STORE = (ROOT / "Sources/DuneAppKit/ComposerDraftStore.swift").read_text()
MAC = (ROOT / "Apps/DuneMac/Conversation/MacComposerBar.swift").read_text()
PHONE = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()


class ComposerDraftIsolation(unittest.TestCase):
    def test_busy_retry_leaves_the_next_draft_alone(self) -> None:
        send = APP.split("public func send() async {", 1)[1]
        before, after = send.split("try await submitTurn(sid: sid, text: outgoing)", 1)
        self.assertIn('draft = ""', before.split("let attachedNames", 1)[1])
        retry = after.split("if Self.isTurnAlreadyRunning(error)", 1)[1].split("return", 1)[0]
        self.assertIn("await steer(text, turnID: turn)", retry)
        self.assertNotIn("draft =", retry)

    def test_draft_is_no_longer_a_published_model_property(self) -> None:
        self.assertNotIn("@Published public var draft", APP)
        self.assertIn("public let composerDraft = ComposerDraftStore()", APP)
        self.assertIn("public var draft: String {", APP)
        self.assertIn("composerDraft.onChange = { [weak self] text in", APP)
        self.assertIn("self.storeDraft(text, for: self.selectedBotID)", APP)

    def test_store_publishes_only_real_changes(self) -> None:
        self.assertIn("private var storage = \"\"", STORE)
        self.assertIn("guard storage != newValue else { return }", STORE)
        self.assertIn("objectWillChange.send()", STORE)
        self.assertIn("storage = newValue", STORE)
        self.assertIn("onChange?(newValue)", STORE)
        self.assertNotIn("@Published", STORE)

    def test_both_composers_bind_through_the_isolated_host(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", PHONE)):
            self.assertIn("ComposerDraftHost(store: model.composerDraft) { text in", source, name)
            self.assertIn("Composer(text: text,", source, name)
            self.assertNotIn("$model.draft", source, name)


    def test_upload_does_not_consume_a_later_reply(self) -> None:
        send = APP.split("public func send() async {", 1)[1].split("var outgoing =", 1)
        before = send[0].split("try await events.upload", 1)[0]
        quote = send[1].split("let isMidTurn", 1)[0]
        self.assertIn("let outgoingReply = replyTarget", before)
        self.assertIn("if let reply = outgoingReply {", quote)
        self.assertIn("if replyTarget == reply { replyTarget = nil }", quote)
        self.assertNotIn("if let reply = replyTarget", quote)


if __name__ == "__main__":
    unittest.main()
