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

**2. Providers — a ragged right column, then a grid that was still not a table.** The first fix
gave every driver one `HStack` with fixed stops, so the columns lined up and a CLI-written login
stopped printing its id beside itself. Read again against a second screenshot it was still not a
table: no header, no rules between rows, so the masked login floated at no column's x; `Add login`
sat beside a login that already existed, on the pane whose own note says there is one login per
harness; the host-wide note was indented under the last harness and read as that harness's
explanation; and the panel had no inner padding at all. It is now a table — `STATUS · HARNESS ·
LOGIN · ACTIONS` over a hairline, one inset container, verbs derived from what the row holds.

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
GEOMETRY = (ROOT / "Sources" / "DuneUI" / "Tokens.swift").read_text(encoding="utf-8")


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


class TheProvidersPaneIsATable(unittest.TestCase):
    """Complaint 2, rewritten for the table.

    The old guards pinned the *grid* that replaced the ragged `HStack` stack: three stops, a mask
    cell, `Add login` on the driver's line. What they could not see is that the grid still had no
    header row and no rules between rows, that `Add login` contradicted the pane's own "one login
    per harness" note, and that the host-wide note was indented under the last harness — the same
    screenshot, read again (2026-12-01). These guards hold the table that replaced it: four named
    columns in a header over a hairline, one baseline per row, verbs derived from what the row
    holds, and the note in a footer of its own.
    """

    STOPS = (("statusColumn", "leading"), ("loginColumn", "leading"), ("actionColumn", "trailing"))

    def header(self) -> str:
        text = block(PROVIDERS_CODE, "private var headerRow: some View {", "\n    private func headerLabel")
        self.assertTrue(text, "the table has no header row")
        return text

    def row(self) -> str:
        text = block(PROVIDERS_CODE, "private func rowView(_ row: Row) -> some View {",
                     "\n    private func statusCell")
        self.assertTrue(text, "the row builder is gone")
        return text

    def actions(self) -> str:
        text = block(PROVIDERS_CODE, "private func actionCell(_ row: Row) -> some View {",
                     "\n    private func note(for row: Row)")
        self.assertTrue(text, "the action cell is gone")
        return text

    def test_the_header_row_names_the_four_columns(self) -> None:
        header = self.header()
        for label in ("STATUS", "HARNESS", "LOGIN", "ACTIONS"):
            self.assertIn(f'headerLabel("{label}")', header, label)
        # Small caps, muted, in the settings window's own voice: 10 pt semibold with the tracking
        # the sidebar's group headings use.
        voice = block(PROVIDERS_CODE, "private func headerLabel(_ text: String) -> some View {",
                      "\n    private var hairline")
        self.assertIn("size: 10, weight: .semibold", voice)
        self.assertIn(".tracking(", voice)
        self.assertIn("Tokens.textMuted", voice)

    def test_a_hairline_runs_under_the_header_and_after_every_row(self) -> None:
        table = block(PROVIDERS_CODE, "ScrollView(.vertical) {",
                      "\n            }\n\n            if let failure")
        self.assertTrue(table, "the table's scroll body is gone")
        self.assertIn("headerRow\n", table)
        self.assertIn("hairline", block(table, "headerRow", "ForEach"),
                      "no rule between the header and the first row")
        loop = block(table, "ForEach(", "footerNote")
        self.assertIn("rowView(row)", loop, loop)
        self.assertIn("hairline", loop, "a row is not separated from the one below it")
        rule = block(PROVIDERS_CODE, "private var hairline: some View {",
                     "\n    private func rowView(_ row: Row)")
        self.assertIn("Rectangle()", rule)
        self.assertIn("Tokens.borderGrouped", rule)

    def test_the_header_and_the_rows_share_one_set_of_stops(self) -> None:
        for name, _ in self.STOPS:
            self.assertIn(f"private static let {name}: CGFloat = ", PROVIDERS_CODE, name)
        for part, label in ((self.header(), "header"), (self.row(), "row")):
            for stop, alignment in self.STOPS:
                self.assertIn(f".frame(width: Self.{stop}, alignment: .{alignment})", part,
                              f"the {label} does not use {stop}")
            # The harness column takes what is left, on one stop in both.
            self.assertIn(".frame(maxWidth: .infinity, alignment: .leading)", part, label)

    def test_every_cell_in_a_row_sits_on_one_baseline(self) -> None:
        self.assertIn("HStack(alignment: .firstTextBaseline, spacing: Self.columnGap)", self.row())
        verbs = self.actions()
        self.assertIn("HStack(alignment: .firstTextBaseline, spacing: 8)", verbs,
                      "Replace and Remove must share a baseline")

    def test_the_login_is_a_column_and_not_a_floating_run(self) -> None:
        login = block(PROVIDERS_CODE, "private func loginCell(_ row: Row) -> some View {",
                      "\n    @ViewBuilder")
        self.assertTrue(login, "the login cell is gone")
        # Account over mask, two lines inside the one stop.
        self.assertIn("VStack(alignment: .leading, spacing: 1)", login)
        self.assertIn("Self.accountLine(driver: row.driver, credential: credential)", login)
        self.assertIn("Text(credential.mask)", login)
        self.assertEqual(PROVIDERS_CODE.count("credential.mask"), 1,
                         "the mask is read in one place, in one cell")

    def test_the_name_and_its_second_line_truncate_in_the_middle(self) -> None:
        cell = block(PROVIDERS_CODE, "private func harnessCell(_ row: Row) -> some View {",
                      "\n    static func accountLine")
        self.assertIn("Text(row.driver.displayName)", cell)
        self.assertIn("Text(detail)", cell)
        # `version · transport`, or the credential path when the host sent neither.
        detail = block(PROVIDERS_CODE, "private func detailLine(_ driver: ProviderDriver) -> String? {",
                       "\n    }")
        self.assertIn("driver.path", detail)
        self.assertEqual(cell.count(".truncationMode(.middle)"), 2,
                         "the name and its second line both keep their ends")

    def test_the_provider_label_appears_once(self) -> None:
        # The old row was `Text(credential.provider)` + mask + `credential.label`, and for a login
        # the CLI wrote the label *was* the id: `opencode-go ••••qsYb opencode-go`.
        self.assertNotIn("Text(credential.provider)", PROVIDERS_CODE)
        self.assertIn("static func accountLine(driver: ProviderDriver, credential: ProviderCredential) -> String",
                      PROVIDERS_CODE)
        line = block(PROVIDERS_CODE, "static func accountLine(", "\n    }")
        self.assertIn("label != credential.provider", line)
        self.assertIn("label != driver.displayName", line)

    def test_a_refusal_explains_its_own_row_and_is_clamped(self) -> None:
        cell = block(PROVIDERS_CODE, "private func harnessCell(_ row: Row) -> some View {",
                      "\n    static func accountLine")
        self.assertIn("note(for: row)", cell, "the row's own sentence belongs in its row")
        self.assertIn(".lineLimit(2)", cell, "an explanation longer than two lines is a paragraph")
        self.assertIn(".frame(maxWidth: Self.noteMaxWidth, alignment: .leading)", cell,
                      "the sentence must not run the panel's width")
        # The words are the host's (`lines`), never a paragraph baked into the app: the copy this
        # replaced told the owner `omp` had nowhere to put a login, which was not true.
        self.assertIn("row.driver.lines", PROVIDERS_CODE)
        self.assertNotIn("This harness reads no credential file", PROVIDERS_CODE)
        self.assertIn("guard row.carriesName else { return nil }", PROVIDERS_CODE,
                      "only the driver's own line explains itself")
        # One sentence is still the app's: the config-file harness, for a host that sent no `lines`.
        # It is reached only when the host said the driver cannot take a login — never printed beside
        # a harness that could — so the ordering is what this pins.
        note = block(PROVIDERS_CODE, "private func note(for row: Row) -> String? {",
                     "\n    /// The pane's one host-wide fact")
        self.assertIn("This harness reads its own config file", note)
        self.assertIn("guard !row.driver.supported else {", note,
                      "only a harness that cannot take a login explains itself")
        self.assertLess(note.index("guard !row.driver.supported else {"),
                        note.index("This harness reads its own config file"),
                        "the config-file sentence must sit behind the supported guard")
        self.assertLess(note.index("row.driver.lines"),
                        note.index("guard !row.driver.supported else {"),
                        "the host's own lines come first, and silence the app's copy")

    def test_sign_in_stands_alone_when_there_is_no_login(self) -> None:
        verbs = self.actions()
        # Three arms, derived from the login's state: waiting, signed in, neither.
        self.assertIn("if row.driver.login.isPending {", verbs)
        self.assertIn("} else if row.driver.hasLogin {", verbs)
        self.assertIn("} else if row.driver.supported {", verbs)
        # No catch-all arm: a harness that cannot take a login gets no buttons at all.
        self.assertNotIn("} else {", verbs)
        self.assertIn('Button("Sign in")', verbs)
        self.assertEqual(verbs.count('Button("Sign in")'), 1)
        # The contradiction is gone: `Add login` beside a login that already exists, on the pane
        # whose own note says there is one login per harness.
        self.assertNotIn("Add login", PROVIDERS_CODE)
        sign_in = block(verbs, 'Button("Sign in")', "\n        }")
        self.assertIn(".buttonStyle(.borderedProminent)", sign_in, "Sign in is the primary verb")
        # Sign in comes after the Replace branch, so it can only be drawn without a credential.
        self.assertLess(verbs.index('Button("Replace")'), verbs.index('Button("Sign in")'))

    def test_replace_and_remove_when_there_is_a_login(self) -> None:
        verbs = self.actions()
        branch = block(verbs, "} else if row.driver.hasLogin {", "} else if row.driver.supported")
        self.assertIn('Button("Replace")', branch)
        self.assertIn('sheetDriver = row.driver', branch)
        self.assertIn("RemoveAction(", branch)
        self.assertIn("await remove(driver: row.driver)", branch)

    def test_remove_is_destructive_and_tints_on_hover(self) -> None:
        remove = block(PROVIDERS_CODE, "private struct RemoveAction: View {",
                       "\nstruct ProviderSignInSheet: View {")
        self.assertTrue(remove, "the destructive verb is gone")
        self.assertIn("Tokens.danger", remove)
        self.assertIn("hovering ? Tokens.dangerSoft : Color.clear", remove)
        self.assertIn(".onHover { hovering = $0 }", remove)
        self.assertIn(".disabled(!enabled)", remove)

    def test_the_installed_state_is_a_dot_and_a_word_in_the_fixed_column(self) -> None:
        status = block(PROVIDERS_CODE, "private func statusCell(_ row: Row) -> some View {",
                       "\n    private func harnessCell")
        self.assertIn("Circle()", status)
        self.assertIn("row.driver.installed ? Tokens.success : Tokens.textDim", status)
        self.assertIn('row.driver.installed ? "installed" : "not installed"', status)

    def test_the_host_wide_note_is_a_footer_outside_every_row(self) -> None:
        # Not a `Section` footer (it spans the grouped row and printed under the buttons), and not
        # a cell: indented under the last harness it read as that harness's explanation.
        self.assertNotIn("} footer: {", PROVIDERS_CODE)
        self.assertNotIn("footerNote", self.row(), "the note is being drawn inside a row")
        table = block(PROVIDERS_CODE, "ScrollView(.vertical) {",
                      "\n            }\n\n            if let failure")
        self.assertGreater(table.index("footerNote"), table.index("ForEach("),
                           "the note belongs below the last row")
        # The hairline that closes the last row is its rule; a second one here would double it.
        footer = block(PROVIDERS_CODE, "private var footerNote: some View {",
                       "\n    private func reload")
        self.assertIn(".frame(maxWidth: Self.noteMaxWidth, alignment: .leading)", footer)
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", footer)


class TheProvidersPaneIsInsetLikeItsNeighbours(unittest.TestCase):
    """It had no inner padding at all — header, rows and buttons flush against the pane's edges.

    The fix is the settings window's own rhythm rather than a number of its own: one padding
    container per pane, the same `Geometry.settingsPaneInset` Integrations, Vault and Appearance
    draw at, so switching panes does not shift the text sideways.
    """

    def test_the_whole_pane_is_one_padding_container_with_the_shared_inset(self) -> None:
        body = block(PROVIDERS_CODE, "var body: some View {", "\n        .sheet(item: $sheetDriver)")
        self.assertTrue(body, "the pane's body is gone")
        self.assertIn("private static let panelInset: CGFloat = Geometry.settingsPaneInset",
                      PROVIDERS_CODE)
        self.assertIn(".padding(.horizontal, Self.panelInset)", body)
        self.assertIn(".padding(.top, Self.topInset)", body)
        self.assertIn(".padding(.bottom, Self.panelInset)", body)
        self.assertEqual(body.count(".padding(.horizontal"), 1,
                         "one horizontal inset for the pane, not one per row")
        # The neighbouring panes draw the same measurement.
        for name in ("Apps/DuneMac/Views/IntegrationsTab.swift",
                     "Apps/DuneMac/Credentials/VaultPane.swift",
                     "Apps/DuneMac/Views/AppearanceSettingsTab.swift"):
            neighbour = code((ROOT / name).read_text(encoding="utf-8"))
            self.assertIn(".padding(Geometry.settingsPaneInset)", neighbour, name)

    def test_every_row_pads_its_text_off_its_own_dividers(self) -> None:
        row = block(PROVIDERS_CODE, "private func rowView(_ row: Row) -> some View {",
                    "\n    private func statusCell")
        self.assertIn(".padding(.vertical, Self.rowPadding)", row)
        value = re.search(r"private static let rowPadding: CGFloat = (\d+)", PROVIDERS_CODE)
        self.assertIsNotNone(value, "the row has no padding of its own")
        self.assertGreaterEqual(int(value.group(1)), 10, "less than 10 pt does not separate a row")
        self.assertLessEqual(int(value.group(1)), 12, "more than 12 pt is a paragraph, not a row")
        # The header sits under the window's title bar, not against it.
        top = re.search(r"private static let topInset: CGFloat = (\d+)", PROVIDERS_CODE)
        self.assertIsNotNone(top, "the pane has no top inset")
        self.assertGreaterEqual(int(top.group(1)), 12)

    def test_the_pane_scrolls_rather_than_clipping(self) -> None:
        self.assertIn("ScrollView(.vertical) {", PROVIDERS_CODE)

    def test_the_settings_sidebar_leaves_room_for_its_last_row(self) -> None:
        # The window is borderless and edge-to-edge, so the sidebar's last row was cut by the
        # window's bottom edge at the minimum height (reported 2026-12-01).
        self.assertIn(".padding(.bottom, Geometry.settingsSidebarBottomInset)", MAC_CODE)
        self.assertIn(".contentMargins(.bottom, Geometry.settingsSidebarBottomInset, for: .scrollContent)",
                      MAC_CODE)
        room = re.search(r"settingsSidebarBottomInset: CGFloat = (\d+)", GEOMETRY)
        self.assertIsNotNone(room, "the sidebar's bottom inset is gone")
        self.assertGreaterEqual(int(room.group(1)), 16, "16 pt is the least that clears a row's wash")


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
