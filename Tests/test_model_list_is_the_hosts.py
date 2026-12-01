"""The model list is the host's catalogue — on both apps, and never an invented one.

The owner's phone showed exactly one model (`deepseek-v4.1-flash` on `opencode-go`) as if the host
had named it. The catalogue the sheets render is `GET /v1/models`' answer, and the only place a
hardcoded list could enter was a stub — a fixture answering one `ModelOption` from `modelOptions()`
with no host behind it. The host answers properly now (`driver-cli`, `authoritative: true`, 40
options, 29 of them `opencode-go`, measured against `dune-live`), so this file keeps it that way:

* **no hardcoded catalogue** — no source or app file may construct a `ModelOption` from a string
  literal: every option on screen must be one the host sent, or the sheet must say there is none;
* **the phone's sheet is the desktop's** — grouped by provider, one row per option the host sent,
  the count per provider, the running model ticked, the search matching `provider/model`, bare ids
  and provider slugs, and the "Use a model id" row last;
* **the empty and unreachable states are sentences** — a host that does not answer is named as one,
  in the place the list would be, and a non-authoritative catalogue carries the host's note.

Swift does not build on this box, so these read the sources.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
PHONE = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotModelSheet.swift").read_text(encoding="utf-8")
MAC = (ROOT / "Apps" / "DuneMac" / "Views" / "MacModelSheet.swift").read_text(encoding="utf-8")
PREVIEW = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
UI_TEST = (ROOT / "Apps" / "DuneMac" / "Testing" / "PreviewFixture.swift").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "GatewayClient.swift").read_text(encoding="utf-8")
POINTER = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


def strip_comments(source: str) -> str:
    """Source without comments: every guard here counts *code*, and a comment is not code."""
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


def swift_sources() -> list[pathlib.Path]:
    """Every Swift file under `Sources/` and `Apps/` — the two trees the apps are built from."""
    return sorted(set((ROOT / "Sources").rglob("*.swift")) | set((ROOT / "Apps").rglob("*.swift")))


class NoHardcodedCatalogueSurvives(unittest.TestCase):
    """The stub answered one model from memory; nothing in the apps may do that again."""

    def test_no_option_is_constructed_from_a_literal(self) -> None:
        # `ModelOption(id: "…"` is a model named in code — the shape the stub took. Options come
        # from the host's fields (`id`/`raw`/`model`/`driver`), never from a string in the source.
        offenders = []
        for path in swift_sources():
            code = strip_comments(path.read_text(encoding="utf-8"))
            for index, line in enumerate(code.splitlines()):
                if re.search(r'ModelOption\(\s*id:\s*"', line):
                    offenders.append(f"{path.relative_to(ROOT)}:{index + 1}")
        self.assertEqual(offenders, [], "a model named in code is a model the host never sent")

    def test_no_literal_catalogue_is_returned_anywhere(self) -> None:
        # The other shape the stub took: a catalogue built on the spot from its own entries —
        # `options: [ModelOption(id:…]` or a shared `Self.currentModel` handed to every method.
        # `let options: [ModelOption] = …` from the wire is a decode, not a list, so the type
        # annotation does not match: only a constructed element does.
        offenders = []
        for path in swift_sources():
            code = strip_comments(path.read_text(encoding="utf-8"))
            if re.search(r"options:\s*\[ModelOption\(", code) or re.search(r"current:\s*Self\.\w+", code):
                offenders.append(str(path.relative_to(ROOT)))
        self.assertEqual(offenders, [])

    def test_the_stub_is_gone_from_both_fixtures(self) -> None:
        for name, source in (("the preview fixture", PREVIEW), ("the UI-test fixture", UI_TEST)):
            with self.subTest(fixture=name):
                self.assertNotIn("deepseek-v4.1-flash", strip_comments(source),
                                 f"{name} must not carry a model of its own")
                self.assertNotIn("claude-fable", strip_comments(source))

    def test_the_fixtures_refuse_instead_of_pretending(self) -> None:
        # A preview has no host; the designed answer is the same one the real client gives when its
        # socket is down. `notConnected` is what the sheet's unreachable sentence renders.
        for name, source in (("the preview fixture", PREVIEW), ("the UI-test fixture", UI_TEST)):
            with self.subTest(fixture=name):
                code = strip_comments(source)
                self.assertIn("func modelOptions() async throws -> [ModelOption]", code)
                self.assertIn("throw GatewayError.notConnected", code)
                self.assertNotIn("return ModelCatalog(", code)


class ThePhoneSheetRendersWhatTheHostSends(unittest.TestCase):
    """Asked for by the owner: the phone must list every model the Mac lists."""

    def test_the_list_is_one_row_per_option_the_host_sent(self) -> None:
        # The rows are `catalog.options` filtered, never truncated, and nothing else feeds the list.
        self.assertIn("model.modelCatalog(for: bot.id)", PHONE)
        self.assertNotIn(".prefix(", PHONE)
        self.assertNotIn(".suffix(", PHONE)

    def test_the_list_is_grouped_by_provider_with_counts(self) -> None:
        # One section per provider, the count beside each provider row, both derived from the same
        # `options` the host sent.
        self.assertIn("ForEach(providers(catalog), id: \\.self)", PHONE)
        self.assertIn('Section(name)', PHONE)
        self.assertIn('Text("\\(catalog.options.filter { $0.provider == name }.count) models")', PHONE)

    def test_the_running_model_is_ticked(self) -> None:
        self.assertIn("if option.id == catalog.settled?.id", PHONE)
        self.assertIn("&& option.provider == catalog.settled?.provider", PHONE)

    def test_the_use_a_model_id_row_survives_the_search(self) -> None:
        # It sits after the catalogue's rows, and it is not filtered away by a query.
        started = PHONE.index("ForEach(catalog.options")
        self.assertLess(started, PHONE.index("Use a model id"))
        self.assertIn('accessibilityIdentifier("useModelIDRow")', PHONE)
        self.assertIn('accessibilityIdentifier("customModelField")', PHONE)

    def test_search_matches_the_id_the_bare_id_and_the_provider(self) -> None:
        # The desktop's filter, verbatim in intent: label (the bare id), `provider/model` id, slug.
        mac_filter = MAC[MAC.index("private func filteredOptions"):MAC.index("private var pendingBinding")]
        for fragment in ("option.label.localizedCaseInsensitiveContains(trimmed)",
                         "option.id.localizedCaseInsensitiveContains(trimmed)",
                         "option.provider.localizedCaseInsensitiveContains(trimmed)"):
            with self.subTest(fragment=fragment):
                self.assertIn(fragment, mac_filter, "the desktop's filter is the reference")
                self.assertIn(fragment, PHONE, "the phone filters by the same three fields")
        self.assertIn(".searchable(text: $query", PHONE)
        self.assertIn('prompt: Text("Search models")', PHONE)

    def test_an_empty_search_result_is_a_sentence_not_a_widened_list(self) -> None:
        self.assertIn("No models match “", PHONE)
        self.assertIn("No models match", MAC)
        # …and an empty catalogue is its own sentence, not a blank list.
        self.assertIn("The host listed no models.", PHONE)

    def test_the_search_does_not_lie_about_the_provider_rows(self) -> None:
        # A provider whose every model is filtered out has no section: the group shrinks with the
        # query instead of rendering an empty provider.
        self.assertIn("$0.provider == name && matches($0)", PHONE)


class TheEmptyAndUnreachableStatesAreSentences(unittest.TestCase):
    """A host that does not answer is not an empty catalogue, and neither is a stub."""

    def test_the_unreachable_state_is_one_sentence(self) -> None:
        self.assertIn("modelListUnreachable", PHONE)
        self.assertIn(
            "The model list is what the host's driver can run, and the host did not answer",
            PHONE)
        # The sheet's error text stays too: the host's own words, then the meaning for the list.
        self.assertIn("Text(error)", PHONE)

    def test_nothing_is_invented_where_the_list_would_be(self) -> None:
        # The provider and model sections only exist with a catalogue in hand.
        self.assertIn("if let catalog {", PHONE)
        self.assertIn("providerSection(catalog)", PHONE)
        self.assertIn("modelSection(catalog)", PHONE)

    def test_a_non_authoritative_catalogue_says_so_and_still_lists_everything(self) -> None:
        self.assertIn("if let caveat = catalog.caveat {", PHONE)
        self.assertIn('accessibilityIdentifier("modelCatalogueNote")', PHONE)
        self.assertIn("guard !authoritative else { return nil }", CLIENT)
        # And the decode reads the fields that carry the whole answer — one function, on the
        # catalogue itself, shared with a harness's own `/v1/providers/{id}/models`.
        for field in ('object["default"] as? String', 'object["note"] as? String',
                      'object["authoritative"] as? Bool ?? true',
                      'object["context_window"] as? Int'):
            self.assertIn(field, CLIENT, field)

    def test_both_sheets_read_the_same_catalogue(self) -> None:
        self.assertIn("model.modelCatalog(for: bot.id)", MAC)
        self.assertIn("model.modelCatalog(for: bot.id)", PHONE)
        # The preview fixtures refuse rather than invent: this assertion used to expect the fixture
        # to forward to a client, and the branch ended by making it throw `notConnected` instead —
        # the sheet's designed states are reading, the host's list, and the unreachable sentence.
        self.assertIn("throw GatewayError.notConnected", PREVIEW)
        self.assertNotIn("ModelOption(id:", PREVIEW)


class TheDocsSayTheListIsTheHosts(unittest.TestCase):
    def test_one_line_names_the_rule(self) -> None:
        self.assertIn("The list is the host's, and it is the same list on both apps", APPS_DOC)
        self.assertIn("rather than naming a model nobody sent", APPS_DOC)


if __name__ == "__main__":
    unittest.main()
