"""The three settings panes the owner sent screenshots of, held to what he asked for.

Four complaints, one branch (2026-12-01):

**1. Bots — the instructions box took the rest of the panel.** `TextEditor(...).frame(minHeight: 160)`
inside a `List` row grows to fill whatever the row is given, so "What a new bot starts from" was an
empty box the height of the window with Save pushed off the bottom — and the pane said the same
thing twice, under a section header "New bots start from" and again as its own title.

The first fix put a fixed height on the editor and the box still filled the pane (second screenshot,
2026-12-01). A fixed height bounds the editor; it does not bound the *pane*, and the pane is the
content of a `Section` in a `List`, whose row is proposed the rest of the panel's height. A `VStack`
containing a `TextEditor` — an `NSScrollView` with no intrinsic height — accepts that proposal, so
the rounded box drawn around the editor grew with the row while the text view inside it stayed eight
lines. The pane now pins its own vertical size (`.fixedSize(horizontal: false, vertical: true)`), so
the row has nothing left to hand it. Both halves are guarded below.

**2. Providers — a ragged right column.** Every driver drew its own `HStack`, so the name, the
`installed` pill, the mask and the buttons each started wherever that row's own text ended, and a
login the CLI wrote read `opencode-go ••••qsYb opencode-go` — the id printed beside itself.

**3. Connection — six verbs, two of them the same door.** Disconnect, Connect, Connect a new server…,
Sign in…, Manage Devices… and Sign out, stacked; signing in is what connecting to a saved host does.

**4. Ellipses on every button** — `Settings…`, `Connect a new server…`, `Sign out…`, `Manage
Devices…`, `Check for Updates…` — on a platform where the trailing ellipsis is the promise of a
sheet, and four of these five did not open one.

Swift does not build on this host, so these read the source, the same method as
`test_settings_navigation.py` and `test_settings_scroll.py`: they fail at the moment a pane grows the
defect again rather than after a ten-minute Mac build and a manual look. Comments are stripped
first — a guard a comment can satisfy is not a guard.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MAC = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(encoding="utf-8")
PANES = (ROOT / "Sources" / "DuneUI" / "BotSettingsPanes.swift").read_text(encoding="utf-8")
PROVIDERS = (ROOT / "Apps" / "DuneMac" / "Views" / "ProvidersSettingsTab.swift").read_text(encoding="utf-8")


def code(text: str) -> str:
    """The file with comments removed, so only real code can satisfy a check."""
    without_blocks = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_blocks.splitlines())


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one of them is gone."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


MAC_CODE = code(MAC)
PANES_CODE = code(PANES)
PROVIDERS_CODE = code(PROVIDERS)

BOTS = block(MAC_CODE, "private struct BotsSettingsTab: View", "\nprivate struct ConnectionSettingsTab: View")
CONNECTION = block(MAC_CODE, "private struct ConnectionSettingsTab: View", "\nprivate struct MacSettingsPreview")


class TheInstructionsBoxIsAnEditorNotAPage(unittest.TestCase):
    """Complaint 1: a modest, fixed-height editor under one heading."""

    def test_the_editor_has_a_fixed_height_of_six_to_eight_lines(self) -> None:
        height = re.search(r"private static let editorHeight: CGFloat = (\d+)", PANES_CODE)
        assert height is not None, "the instructions editor has no height of its own"
        value = int(height.group(1))
        self.assertGreaterEqual(value, 110, "fewer than six lines is not an editor")
        self.assertLessEqual(value, 180, "more than eight lines is the page it used to be")

    def test_the_height_is_fixed_not_a_minimum(self) -> None:
        editor = block(PANES_CODE, "TextEditor(text: $text)", ".overlay(alignment: .topLeading)")
        self.assertIn(".frame(height: Self.editorHeight)", editor)
        # A minimum is what let the box grow to fill the row — the defect itself.
        self.assertNotIn("minHeight", editor)
        self.assertNotIn(".frame(minHeight: 160)", PANES_CODE)

    def test_the_editor_still_scrolls_inside_itself(self) -> None:
        editor = block(PANES_CODE, "TextEditor(text: $text)", ".overlay(alignment: .topLeading)")
        self.assertIn(".scrollContentBackground(.hidden)", editor)
        self.assertIn(".padding(8)", editor)

    def test_the_frame_is_on_the_editor_not_on_the_box_around_it(self) -> None:
        # A frame on the padded, rounded wrapper would leave the editor itself flexible, and a
        # flexible AppKit scroll view is exactly what the row grew.
        editor = block(PANES_CODE, "TextEditor(text: $text)", ".padding(8)")
        self.assertIn(".frame(height: Self.editorHeight)", editor,
                      "the height must be applied to the TextEditor, before the padding")

    def test_the_pane_pins_its_own_vertical_size(self) -> None:
        # The half a fixed editor height cannot do: the pane is the row's content, so it must
        # report an ideal height instead of accepting the row's proposal.
        body = block(PANES_CODE, "public var body: some View {", "private func commit")
        self.assertTrue(body, "the pane's body is gone")
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", body,
                      "the pane no longer pins its own height")

    def test_no_stack_in_the_pane_asks_for_the_whole_height(self) -> None:
        # `.frame(maxHeight: .infinity)` on the pane or a stack above it is what handed the box the
        # rest of the panel in the first place.
        self.assertNotIn("maxHeight", PANES_CODE,
                         "the instructions pane must not ask for the whole pane's height")

    def test_one_heading_names_the_pane(self) -> None:
        # The list header is the heading; the pane is built without its own.
        self.assertIn('Section("What a new bot starts from")', BOTS)
        self.assertIn("showsHeading: false", BOTS)
        self.assertEqual(BOTS.count('"What a new bot starts from"'), 1,
                         "the pane and the section must not say the same thing twice")
        self.assertNotIn("New bots start from", BOTS,
                         "the second wording of the same heading is gone")

    def test_the_phone_keeps_a_heading_of_its_own(self) -> None:
        # The shared pane still draws one by default: the phone's section has no header to borrow.
        self.assertIn("if showsHeading {", PANES_CODE)
        self.assertIn("showsHeading: Bool = true", PANES_CODE)

    def test_save_and_its_status_stay_in_the_pane(self) -> None:
        self.assertIn('Text("Save")', PANES_CODE)
        self.assertIn("if let status {", PANES_CODE)
        self.assertIn("Text(status)", PANES_CODE)

    def test_the_bot_rows_keep_their_own_controls(self) -> None:
        for kept in ('Toggle("Pinned"', 'Button("Settings")', "botForSettings = bot"):
            self.assertIn(kept, BOTS, f"the bot row lost {kept}")


class TheProvidersPaneIsOneGrid(unittest.TestCase):
    """Complaint 2: one mask per row, the provider label once, one set of column stops."""

    def test_every_row_uses_the_same_three_stops_and_a_flexing_name_column(self) -> None:
        for name in ("statusColumn", "maskColumn", "actionColumn"):
            self.assertIn(f"private static let {name}: CGFloat = ", PROVIDERS_CODE, name)
        row = block(PROVIDERS_CODE, "private func row(_ row: Row) -> some View {", "\n    private func statusCell")
        self.assertIn(".frame(width: Self.statusColumn, alignment: .leading)", row)
        self.assertIn(".frame(width: Self.maskColumn, alignment: .leading)", row)
        self.assertIn(".frame(width: Self.actionColumn, alignment: .trailing)", row)
        # The name takes what is left, so the fixed columns to its right land on the same x.
        self.assertIn(".frame(maxWidth: .infinity, alignment: .leading)", row)

    def test_the_name_and_path_truncate_in_the_middle(self) -> None:
        row = block(PROVIDERS_CODE, "private func row(_ row: Row) -> some View {", "\n    private func statusCell")
        self.assertIn("Text(row.driver.displayName)", row)
        self.assertIn("Text(row.driver.path)", row)
        self.assertEqual(row.count(".truncationMode(.middle)"), 2,
                         "the name and the path both keep their ends")

    def test_one_mask_per_row(self) -> None:
        self.assertEqual(PROVIDERS_CODE.count("Text(Self.maskLine("), 1,
                         "a mask is drawn by one cell, once per row")
        self.assertEqual(PROVIDERS_CODE.count("credential.mask"), 1,
                         "the mask is read in one place — `maskLine`")

    def test_the_provider_label_appears_once(self) -> None:
        # The old row was `Text(credential.provider)` + mask + `credential.label`, and for a login
        # the CLI wrote the label *was* the id: `opencode-go ••••qsYb opencode-go`.
        self.assertNotIn("Text(credential.provider)", PROVIDERS_CODE)
        self.assertIn("static func maskLine(driver: ProviderDriver, credential: ProviderCredential) -> String",
                      PROVIDERS_CODE)
        line = block(PROVIDERS_CODE, "static func maskLine(", "\n    }")
        self.assertIn("credential.provider != driver.displayName", line)
        self.assertIn("label != credential.provider", line)
        self.assertIn('parts.joined(separator: " · ")', line)

    def test_a_warning_sits_under_its_own_row_not_across_the_buttons(self) -> None:
        row = block(PROVIDERS_CODE, "private func row(_ row: Row) -> some View {", "\n    private func statusCell")
        name_column = block(row, "VStack(alignment: .leading, spacing: 1) {",
                            ".frame(maxWidth: .infinity, alignment: .leading)")
        self.assertIn("note(for: row)", name_column,
                      "the row's own sentence belongs in its text column")
        # The sentence is the host's (`lines`), not a paragraph baked into the app: the app used to
        # tell the owner `omp` had "nowhere to put a login", which was not true of the harness.
        self.assertIn("row.driver.lines", PROVIDERS_CODE)
        self.assertNotIn("This harness reads no credential file", PROVIDERS_CODE)
        self.assertIn("guard row.carriesName else { return nil }", PROVIDERS_CODE,
                      "only the driver's own line explains itself")

    def test_the_footer_wraps_inside_the_text_column(self) -> None:
        # A `Section` footer spans the grouped row, which printed the paragraph under the buttons.
        self.assertNotIn("} footer: {", PROVIDERS_CODE,
                         "the explanation is a row of the grid, not a full-width section footer")
        footer = block(PROVIDERS_CODE, "private var footerNote: some View {", "\n    private func reload")
        self.assertIn("Self.statusColumn", footer)
        self.assertIn("Self.maskColumn", footer)
        self.assertIn("Self.actionColumn", footer)
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", footer)

    def test_the_installed_state_is_a_dot_in_the_fixed_column(self) -> None:
        status = block(PROVIDERS_CODE, "private func statusCell(_ row: Row) -> some View {",
                       "\n    static func maskLine")
        self.assertIn("Circle()", status)
        self.assertIn("row.driver.installed ? Tokens.success : Tokens.textDim", status)
        self.assertIn('row.driver.installed ? "installed" : "not installed"', status)

    def test_add_login_and_remove_keep_their_places(self) -> None:
        action = block(PROVIDERS_CODE, "private func actionCell(for row: Row) -> some View {",
                       "\n    private func note(for row: Row)")
        self.assertIn('Button("Add login")', action)
        self.assertIn('Button(removing == credential.provider ? "Removing" : "Remove")', action)
        # `Add login` is on the driver's line and `Remove` on each login's, so a driver that
        # already holds one login can still be given another.
        self.assertIn("sheetDriver = row.driver", action)


class TheConnectionPaneHasThreeActions(unittest.TestCase):
    """Complaint 3: exactly Connect a server, Manage Devices, Sign out."""

    def actions(self) -> str:
        """The pane's action section.

        The anchor is its first button, because `Section {` is not unique in this pane; the line the
        anchor consumed is put back so the count below is the count on screen.
        """
        first = 'Button("Connect a server") {'
        tail = block(CONNECTION,
                     'Section {\n                ' + first,
                     '} header: {\n                Text("This Mac")')
        return first + tail

    def test_the_action_section_holds_exactly_three_buttons(self) -> None:
        actions = self.actions()
        self.assertTrue(actions, "the action section is gone")
        self.assertEqual(actions.count("Button("), 3, actions)
        self.assertIn('Button("Connect a server")', actions)
        self.assertIn('Button("Manage Devices", action: openDevices)', actions)
        self.assertIn('"Sign out" : "Sign out this device"', actions)

    def test_disconnect_is_gone_from_settings(self) -> None:
        self.assertNotIn("Disconnect", CONNECTION)
        self.assertNotIn("store.disconnect()", CONNECTION)

    def test_the_duplicate_sign_in_row_is_gone(self) -> None:
        # Signing in is what `Connect a server` does for a saved host that is signed out.
        self.assertNotIn("isSignInSheetPresented", CONNECTION)
        self.assertNotIn('Button("Sign in', CONNECTION)

    def test_the_three_actions_still_do_what_they_did(self) -> None:
        actions = self.actions()
        # Connect a server: this window's own sheet, with nothing prefilled.
        self.assertIn("store.connectPrefill = nil", actions)
        self.assertIn("showAddHost = true", actions)
        self.assertIn(".sheet(isPresented: $showAddHost) {\n            OnboardingView(store: store, flow: .anotherHost)",
                      CONNECTION)
        # Manage Devices: the paired-devices window, and dead while signed out.
        self.assertIn(".disabled(!store.isPaired)", actions)
        self.assertIn("openDevices: { openWindow(id: \"paired-devices\") }", MAC_CODE)
        # Sign out: the confirmation, then `unpair()`.
        self.assertIn("confirmingUnpair = true", actions)
        self.assertIn("Task { await store.unpair() }", CONNECTION)

    def test_the_host_card_and_the_footer_are_still_there(self) -> None:
        self.assertIn("Avatar(host, size: .small, presence: presence)", CONNECTION)
        self.assertIn("store.model.connection.label", CONNECTION)
        self.assertIn("rtt ", CONNECTION)
        footer = 'Text("Connect a server takes an address and an account' + block(
            CONNECTION, 'Text("Connect a server takes an address and an account',
            '.font(TypeScale.font(TypeScale.caption))')
        for action in ("Connect a server", "Manage Devices", "Signing out"):
            self.assertIn(action, footer, f"the footer no longer describes {action}")
        self.assertNotIn("Connect a new server adds a second host", CONNECTION)

    def test_setting_up_a_host_is_still_there_and_is_not_an_action(self) -> None:
        self.assertIn('DisclosureGroup("Setting up a host", isExpanded: $showSetupInstructions)', CONNECTION)
        self.assertIn("OnboardingGuide.composeCommand", CONNECTION)
        # It sits outside the action section, so it cannot push the count above three.
        self.assertNotIn("DisclosureGroup", self.actions())

    def test_a_saved_host_is_a_door_rather_than_a_row_of_buttons(self) -> None:
        row = block(CONNECTION, "private func savedHostRow(_ row: SavedHostRow) -> some View {",
                    "private var presence")
        self.assertIn("Task { _ = await store.activate(row) }", row,
                      "pressing a signed-in host opens it")
        self.assertIn("store.connectPrefill = row", row,
                      "a signed-out host opens the connect step filled in — the signing-in door")
        self.assertIn('TextButton("Forget"', row)
        self.assertEqual(row.count("Button("), 2,
                         "`Forget` and the context menu's sign-out, and nothing else")


if __name__ == "__main__":
    unittest.main()
