import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text()
STORE = (ROOT / "Sources/DuneAppKit/ComposerDraftStore.swift").read_text()
MAC = (ROOT / "Apps/DuneMac/Conversation/MacComposerBar.swift").read_text()
PHONE = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()


class ComposerDraftIsolation(unittest.TestCase):
    def test_failed_upload_and_submit_preserve_followup_drafts(self) -> None:
        send = APP.split("public func send() async {", 1)[1].split("\n    }", 1)[0]
        setup, upload = send.split("try await events.upload", 1)
        upload, submit = upload.split("try await submitTurn", 1)
        self.assertIn("restoreFailedDraft()", upload)
        self.assertIn("restoreFailedDraft()", submit)
        self.assertIn("guard !cardAction, !text.isEmpty, storageScope == originScope", setup)
        self.assertIn("if selectedBotID == originBot", setup)
        self.assertIn("storedDraft(for: originBot)", setup)
        self.assertIn('text + "\\n\\n" + followup', setup)
        self.assertNotIn("draft = text", upload + submit)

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


if __name__ == "__main__":
    unittest.main()
