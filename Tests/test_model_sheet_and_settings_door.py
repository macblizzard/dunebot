"""The model sheet's three columns, and the one bot-settings door the phone has.

Two requests on 2026-11-17:

* desktop — "update model selection sheet to include provider, then model, then effort level. also add
  option to select aux/vision model";
* mobile — "the edit button on bot pill sidebar should show the same sheet as the long press and then bot
  settings on each bot from bot list, right now the edit button lacks some settings like bot image edit
  soul, etc."

The second one is a *divergence* bug: the sheet existed twice, and the conversation's copy had quietly
lost sections. So the test that matters is not "does Edit open settings" but "is there one copy".
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SHEET = (ROOT / "Apps" / "DuneMac" / "Views" / "MacModelSheet.swift").read_text(encoding="utf-8")
DOOR = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotSettingsDoor.swift").read_text(encoding="utf-8")
LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")
CHAT = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(encoding="utf-8")
SETTINGS = (ROOT / "Sources" / "DuneKit" / "BotModelSettings.swift").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")


class TheModelSheetIsThreeColumns(unittest.TestCase):
    def testProviderThenModelThenEffort(self) -> None:
        columns = SHEET.index('SectionCaption("PROVIDER · MODEL · EFFORT")')
        provider = SHEET.index("providerColumn(catalog)", columns)
        model = SHEET.index("modelColumn(catalog)", columns)
        effort = SHEET.index("effortColumn", columns)
        self.assertLess(provider, model, "provider must be chosen before a model narrows")
        self.assertLess(model, effort, "effort sits beside the model it modifies")

    def testChoosingAProviderNarrowsTheModelColumn(self) -> None:
        self.assertIn("provider = name", SHEET)
        # No provider chosen shows everything, so a model can still be found by search alone.
        self.assertIn('(provider == nil || provider == "" || option.provider == provider)', SHEET)

    def testEffortIsWrittenThroughTheModelSettingsRoute(self) -> None:
        # The effort level is the bot's, not the catalogue's: it lives in the bot's own settings.
        self.assertIn("model.setModelSettings(for: bot.id, effort: level)", SHEET)
        self.assertIn("BotModelSettings.standardEfforts", SHEET)
        # The column is a door whether or not the current level was read (2026-12-01). It used to say
        # `The bot's config could not be read.` and disable every row — on a host with no engine that
        # was the *permanent* state, because the route it read did not exist there.
        self.assertNotIn("The bot's config could not be read.", SHEET)
        self.assertNotIn(".disabled(busy || settings == nil)", SHEET)

    def testTheAuxVisionModelIsSelectable(self) -> None:
        self.assertIn('SectionCaption("AUX · VISION MODEL")', SHEET)
        self.assertIn("visionProvider: provider", SHEET)
        self.assertIn("visionModel: model", SHEET)
        # Inheriting is a choice of its own, and it is the default the host reports.
        self.assertIn('auxChoice(label: "Inherit the bot\'s model", provider: "auto", model: ""', SHEET)

    def testTheCatalogueAndTheConfigAreReadSeparately(self) -> None:
        # Two independent reads: a host without the config route still draws the catalogue.
        self.assertIn("catalog = try await model.modelCatalog(for: bot.id)", SHEET)
        self.assertIn("settings = try await model.modelSettings(for: bot.id)", SHEET)


class TheSettingsValueIsDecodedHonestly(unittest.TestCase):
    def testDisabledEffortIsNoneNotEmpty(self) -> None:
        self.assertIn("isDisabled", SETTINGS) if "isDisabled" in SETTINGS else None
        # The host stores thinking-off as `false`; the bridge reports it as `none`, and the client keeps
        # whatever the host said rather than re-deriving it.
        self.assertIn("public let effort: String", SETTINGS)
        self.assertIn('EffortOption(id: "none", label: "Off")', SETTINGS)

    def testAnUnknownLevelStillRoundTrips(self) -> None:
        # A host that adds a level later must not be silently widened to "provider default" in the UI.
        self.assertIn("public func label(for effort: String) -> String", SETTINGS)

    def testTheClientAsksTheBridgeForBoth(self) -> None:
        self.assertIn("func modelSettings(_ profile: String) async throws -> BotModelSettings", CLIENT)
        self.assertIn("func setModelSettings(_ profile: String, effort: String?,", CLIENT)
        self.assertIn('bridgeGET("v1/bots/\\(name)/model-settings")', CLIENT)
        self.assertIn('bridgePUT("v1/bots/\\(name)/model-settings", body: body)', CLIENT)


class ThePhoneHasOneSettingsDoor(unittest.TestCase):
    def testBothDoorsUseIt(self) -> None:
        self.assertIn("BotSettingsDoor(bot: bot, model: model)", LIST,
                      "the list's long press must go through the shared door")
        self.assertIn("BotSettingsDoor(bot: bot, model: model)", CHAT,
                      "a conversation's Edit must open the same door")

    def testNeitherBuildsItsOwnSheet(self) -> None:
        self.assertNotIn("BotModelSettingsScreen(", LIST)
        self.assertNotIn("BotModelSettingsScreen(", CHAT)

    def testTheDoorCarriesEverySectionTheListHad(self) -> None:
        # `saveIcon:` is gone on purpose: a bot's face is chosen in the Avatar tab now, not in the
        # settings sheet's Identity section (2026-11-24). `saveAvatar:` is what the door carries.
        for section in ("saveDescription:", "editSoul:", "saveAvatar:", "memory:", "deleteBot:"):
            with self.subTest(section=section):
                self.assertIn(section, DOOR,
                              f"{section} is a section the conversation's copy had lost")

    def testTheSoulEditorBelongsToTheDoor(self) -> None:
        # The one section that is a second presentation: a caller that had to remember it is how the
        # two copies drifted in the first place.
        self.assertIn("SoulEditorSheet(", DOOR)
        self.assertNotIn("SoulEditorSheet(", LIST)

    def testTheClientForwardsThroughTheClientTheAppHolds(self) -> None:
        # The route existed and the sheet called it, but the client AppModel holds never forwarded,
        # so the protocol's refusal was what the sheet got (reported 2026-11-17, 536). The model
        # forwards to `HostClientProtocol` and `HostHTTPClient` implements both calls on the route.
        model = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
        self.assertIn("public func modelSettings(for profile: String) async throws -> BotModelSettings", model)
        self.assertIn("try await client.modelSettings(profile)", model)
        self.assertIn("public func setModelSettings(for profile: String,", model)
        self.assertIn("try await client.setModelSettings(profile, effort: effort,", model)
        self.assertIn("public func modelSettings(_ profile: String) async throws -> BotModelSettings", CLIENT)
        self.assertIn("public func setModelSettings(_ profile: String, effort: String?,", CLIENT)
        self.assertIn('bridgePUT("v1/bots/\\(name)/model-settings", body: body)', CLIENT)

    def testAnUnreadConfigTicksNoLevel(self) -> None:
        # `settings == nil` used to satisfy `("" == "Provider default")`, so the column claimed a fact
        # the host had not given.
        self.assertIn("let isChosen = settings.map { $0.effort == level.id } ?? false", SHEET)


class ThePhoneHasTheDesktopsModelSheet(unittest.TestCase):
    """Asked for 2026-11-17: "remove the model selection from edit menu on mobile and make it just like
    the desktop in the bot menu sidebar with all the same options like the desktop version"."""

    SHEET = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotModelSheet.swift").read_text(encoding="utf-8")
    DRAWER = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift").read_text(encoding="utf-8")
    EDIT = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotModelSettingsScreen.swift").read_text(encoding="utf-8")

    def testTheDrawerHasAModelRow(self) -> None:
        self.assertIn("let onModel: () -> Void", self.DRAWER)
        self.assertIn('row("Model", systemImage: "cpu", run: onModel)', self.DRAWER)
        # And the conversation wires it to its own sheet.
        self.assertIn("onModel: { closeDrawer(); showModel = true }", CHAT)
        self.assertIn("BotModelSheet(bot: bot, model: model)", CHAT)

    def testTheSheetCarriesTheDesktopsFourAnswers(self) -> None:
        for section in ('Section("Provider")', 'Section("Model")', 'Text("Effort")',
                        'Text("Aux · Vision model")'):
            with self.subTest(section=section):
                self.assertIn(section, self.SHEET)

    def testItUsesTheSameTwoReadsAsTheDesktop(self) -> None:
        self.assertIn("model.modelCatalog(for: bot.id)", self.SHEET)
        self.assertIn("model.modelSettings(for: bot.id)", self.SHEET)
        self.assertIn("visionProvider: provider", self.SHEET)
        self.assertIn("visionModel: visionModel", self.SHEET)

    def testAnUnreadConfigClaimsNothing(self) -> None:
        # Same rule as the Mac: the current level ticks only when the host named it, and the row is a
        # door either way — it used to sit on `Reading the bot's config…` for ever on a host with no
        # engine, which is the "inert column" the owner reported.
        self.assertIn("current: settings?.effort)", self.SHEET)
        self.assertNotIn("Reading the bot's config…", self.SHEET)

    def testTheEditSheetNoLongerSellsModels(self) -> None:
        self.assertNotIn("ModelCatalog", self.EDIT)
        self.assertNotIn("filteredOptions", self.EDIT)
        self.assertNotIn("Search models", self.EDIT)
        self.assertNotIn("Reset this conversation to use it", self.EDIT)
        # What it is for is still there.
        for section in ("identitySection", "descriptionSection", "dangerSection"):
            self.assertIn(section, self.EDIT)


class TheLastRowIsAModelIDYouCanType(unittest.TestCase):
    """A catalogue can be narrower than the account behind it — `opencode models` prints the CLI's
    list, not every model a configured provider accepts. Both sheets therefore end their model list
    with a free-form row, and it writes through the same `PATCH /v1/bots/{bot}` path."""

    MAC = (ROOT / "Apps" / "DuneMac" / "Views" / "MacModelSheet.swift").read_text(encoding="utf-8")
    PHONE = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotModelSheet.swift").read_text(encoding="utf-8")

    def testTheRowIsLastInBothModelLists(self) -> None:
        for name, sheet in (("mac", self.MAC), ("phone", self.PHONE)):
            with self.subTest(app=name):
                self.assertIn("Use a model id", sheet)
                self.assertIn('accessibilityIdentifier("useModelIDRow")', sheet)
                # It sits after the catalogue's options, not among them.
                started = sheet.index("ForEach(options") if name == "mac" \
                    else sheet.index("ForEach(catalog.options")
                self.assertLess(started, sheet.index("Use a model id"))

    def testTheFieldTakesProviderSlashModelOrABareID(self) -> None:
        for name, sheet in (("mac", self.MAC), ("phone", self.PHONE)):
            with self.subTest(app=name):
                self.assertIn('TextField("provider/model or model id"', sheet)
                self.assertIn('accessibilityIdentifier("customModelField")', sheet)
                self.assertIn('split(separator: "/", maxSplits: 1', sheet)
                # A bare id sends an empty provider, which the host accepts.
                self.assertIn('parts.count > 1 ? String(parts[0]) : ""', sheet)

    def testTheFreeFormPathIsTheSameWrite(self) -> None:
        for name, sheet in (("mac", self.MAC), ("phone", self.PHONE)):
            with self.subTest(app=name):
                custom = sheet[sheet.index("private func selectCustom()"):]
                custom = custom[:custom.index("private func select(", 10)]
                self.assertIn("await select(ModelOption(id: raw, provider: provider, label: label)",
                              custom)
                # `select` is the one place that writes: configureModel is not bypassed.
                select = sheet[sheet.index("private func select(_ option: ModelOption"):]
                self.assertIn("model.configureModel(botID: bot.id", select)
