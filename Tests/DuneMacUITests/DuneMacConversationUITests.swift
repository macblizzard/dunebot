import XCTest
import CoreGraphics

/// The populated-workspace half of the macOS UI suite.
///
/// These tests launch with `-uiTestFixture` (see `Apps/DuneMac/Testing/PreviewFixture.swift`),
/// which swaps the app's store for a frozen, offline one: fixed bots, one fixed session, and a
/// transcript containing a markdown table, a fenced code block and a long paragraph. Nothing here
/// touches a network, a keychain or the developer's own preferences, and no assertion depends on
/// timing beyond bounded waits.
///
/// Every lookup is by accessibility identifier or by the label the app already publishes; the
/// identifiers added for this suite are `conversationSearchToggle`, `conversationSearchCount`,
/// `conversationTranscript` and the transcript's per-block Markdown identifiers. Queries stay on
/// narrow role collections (`staticTexts`, `buttons`, `textFields`, `scrollViews`) rather than a
/// whole-window descendant scan, which timed out evaluating the macOS tree.
/// Pure window-server predicate so the blocking-alert guard can be tested without an OS dialog.
/// System consent dialogs are large, tall, layer-0 windows owned by the notification/TCC agents;
/// notification banners and other apps' windows must not trip it.
enum FixtureWindowGuard {
    private static let consentOwners: Set<String> = [
        "UserNotificationCenter", "coreauthd", "tccd", "CoreServicesUIAgent",
    ]

    static func isBlocking(_ window: [String: Any]) -> Bool {
        let owner = window[kCGWindowOwnerName as String] as? String ?? ""
        let layer = window[kCGWindowLayer as String] as? Int ?? 0
        let bounds = window[kCGWindowBounds as String] as? [String: Any] ?? [:]
        let width = bounds["Width"] as? Double ?? 0
        let height = bounds["Height"] as? Double ?? 0
        return consentOwners.contains(owner) && layer == 0 && width >= 300 && height >= 140
    }

    static func blocking(in windows: [[String: Any]]) -> [[String: Any]] {
        windows.filter(isBlocking)
    }

    static func describe(_ window: [String: Any]) -> String {
        let owner = window[kCGWindowOwnerName as String] as? String ?? "?"
        let bounds = window[kCGWindowBounds as String] as? [String: Any] ?? [:]
        let width = Int(bounds["Width"] as? Double ?? 0)
        let height = Int(bounds["Height"] as? Double ?? 0)
        return "\(owner) \(width)x\(height)"
    }
}

final class DuneMacConversationUITests: XCTestCase {

    private var app: XCUIApplication!

    /// Must match `UITestFixture.launchToken`. Deliberately duplicated rather than shared: the
    /// UI-test bundle does not link the app target, and a typo here fails loudly (the fixture
    /// never activates) instead of silently running against an empty window.
    private static let fixtureToken = "dunebot-mac-uitest-fixture"

    private static let lastReply = "Backup verified while you were in the bot list."
    private static let userMessage = "Audit the vault backup and tell me which files changed."
    private static let longParagraphLead = "I take the first snapshot"

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        // A previous test can leave the app running (tearDown only terminates a foreground app),
        // and two instances make `windows.firstMatch` answer for the wrong process.
        app.terminate()
    }

    override func tearDownWithError() throws {
        if app.state == .runningForeground {
            screenshot("Final state")
            app.terminate()
        }
    }

    // MARK: - Transcript

    func testPopulatedTranscriptRendersMarkdownTableCodeAndProse() {
        launchFixture()

        // A message exists, and it is the one the user wrote.
        let userMessage = staticText(containing: Self.userMessage)
        XCTAssertTrue(userMessage.waitForExistence(timeout: 20), "the user's message is not on screen")

        // The assistant's answer rendered as blocks: a heading, the table's cells, the fenced
        // code, and a sentence from the long paragraph.
        XCTAssertTrue(staticText(containing: "Vault backup audit").waitForExistence(timeout: 10),
                      "markdown heading missing")
        XCTAssertTrue(staticText(containing: "vault/attachments").waitForExistence(timeout: 10),
                      "markdown table missing")
        XCTAssertTrue(staticText(containing: "diff -rq ~/vault/docs").waitForExistence(timeout: 10),
                      "fenced code block missing")
        XCTAssertTrue(staticText(containing: "paying that cost once").waitForExistence(timeout: 10),
                      "long paragraph missing")
        XCTAssertTrue(button(identifier: "botPanelButton").waitForExistence(timeout: 10),
                      "the conversation header is not on screen")

        screenshot("Populated conversation")
    }

    /// The same fixture under the light palette, so the glass and canvas tokens are checked in
    /// both directions rather than only against Midnight's near-black page.
    func testPopulatedTranscriptRendersInLightAppearance() {
        launchFixture(extraArguments: ["-dunebot.theme", "parchment"])

        XCTAssertTrue(staticText(containing: Self.userMessage).waitForExistence(timeout: 20),
                      "the user's message is not on screen")
        XCTAssertTrue(staticText(containing: "Vault backup audit").waitForExistence(timeout: 10),
                      "markdown heading missing")
        XCTAssertTrue(button(identifier: "botPanelButton").waitForExistence(timeout: 10),
                      "the conversation header is not on screen")

        screenshot("Populated conversation · Parchment")
    }

    /// The fade only exists in the rendered result: scroll the long paragraph into the floating
    /// header's band and keep that frame, in both palettes, as the proof attachment.
    func testHeaderFadeShowsTranscriptUnderGlassInMidnight() {
        launchFixture()
        captureTranscriptUnderHeader(named: "Header fade · Midnight · transcript under glass")
    }

    func testHeaderFadeShowsTranscriptUnderGlassInParchment() {
        launchFixture(extraArguments: ["-dunebot.theme", "parchment"])
        captureTranscriptUnderHeader(named: "Header fade · Parchment · transcript under glass")
    }

    // MARK: - In-chat search

    func testInChatSearchReportsAndNarrowsTheMatchCount() {
        launchFixture()

        // The search bar is keyboard-only chrome now (the audit removed a permanently visible
        // row), so open it the way a user does: ⌘F. Target the workspace window rather than
        // asking XCTest to resolve the entire application (menu bar and status windows included).
        window.typeKey("f", modifierFlags: .command)

        let field = textField(identifier: "conversationSearchField")
        XCTAssertTrue(field.waitForExistence(timeout: 10), "the conversation search field did not open")
        field.click()
        field.typeText("vault")

        // Three rows mention "vault": the user turn, the assistant's answer, and the tool row.
        // The docs-only summary, the closing note, and the late reply do not.
        let count = staticText(identifier: "conversationSearchCount")
        XCTAssertTrue(waitForText("Match 1 of 3 messages", on: count, timeout: 10),
                      "expected 3 matches, got \(accessibleText(of: count))")
        screenshot("Search · vault · 3 matches")

        // Narrow the same query: only the answer's table row mentions attachments.
        field.typeKey("a", modifierFlags: .command)
        field.typeText("attachments")
        XCTAssertTrue(waitForText("1 matching message", on: count, timeout: 10),
                      "expected 1 match, got \(accessibleText(of: count))")
        screenshot("Search · attachments · 1 match")

        window.buttons["Done"].click()
        let closed = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: field)
        wait(for: [closed], timeout: 10)
    }

    /// The report, as a test: the search meant for the transcript must never be answered by the
    /// bot list's field.
    func testFindInConversationDoesNotOpenTheSidebarField() {
        launchFixture()

        window.typeKey("f", modifierFlags: .command)

        XCTAssertTrue(textField(identifier: "conversationSearchField").waitForExistence(timeout: 10),
                      "⌘F did not open the conversation bar")
        XCTAssertFalse(sidebarSearchField.exists,
                       "⌘F opened the bot panel's filter instead of the conversation bar")
        screenshot("Search · opened over the transcript")
    }

    /// Escape closes the bar *and clears it*: the next ⌘F starts from an empty field.
    func testEscapeClosesTheBarAndClearsTheQuery() {
        launchFixture()

        window.typeKey("f", modifierFlags: .command)
        let field = textField(identifier: "conversationSearchField")
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.click()
        field.typeText("vault")
        let count = staticText(identifier: "conversationSearchCount")
        XCTAssertTrue(waitForText("Match 1 of 3 messages", on: count, timeout: 10),
                      "expected 3 matches, got \(accessibleText(of: count))")

        window.typeKey(.escape, modifierFlags: [])
        let closed = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: field)
        wait(for: [closed], timeout: 10)

        // Reopened, the field is empty: typing `vault` again answers `1 of 3`, where a surviving
        // query would have made `vaultvault` and answered nothing.
        window.typeKey("f", modifierFlags: .command)
        XCTAssertTrue(field.waitForExistence(timeout: 10), "⌘F did not reopen the bar")
        field.click()
        field.typeText("vault")
        XCTAssertTrue(waitForText("Match 1 of 3 messages", on: count, timeout: 10),
                      "Escape left the query behind: \(accessibleText(of: count))")
    }

    /// The header carries a visible Find button, not only the menu shortcut.
    func testHeaderFindButtonOpensTheConversationBar() {
        launchFixture()

        let find = button(identifier: "conversationFindButton")
        XCTAssertTrue(find.waitForExistence(timeout: 10), "the header Find button is missing")
        find.click()
        XCTAssertTrue(textField(identifier: "conversationSearchField").waitForExistence(timeout: 10),
                      "the header Find button did not open the conversation search")
    }

    /// The bot panel's own row is the mouse door to the same bar.
    func testTheBotPanelRowOpensTheConversationBar() {
        launchFixture()

        app.typeKey("e", modifierFlags: .command)
        let row = button(labelContaining: "Search this conversation")
        XCTAssertTrue(row.waitForExistence(timeout: 10), "the bot panel's search row is missing")
        row.click()

        XCTAssertTrue(textField(identifier: "conversationSearchField").waitForExistence(timeout: 10),
                      "the panel's row did not open the conversation bar")
        XCTAssertFalse(sidebarSearchField.exists,
                       "the panel's row opened the bot filter instead")
    }

    // MARK: - Message menu

    func testMessageContextMenuOffersShareAndCopy() {
        launchFixture()

        let reply = staticText(containing: Self.lastReply)
        XCTAssertTrue(reply.waitForExistence(timeout: 20), "the last reply is not on screen")
        XCTAssertTrue(reply.exists, "the last reply is not reachable without scrolling")

        // The markdown text block is an accessibility element but not hit-testable itself; the
        // row's NSMenu monitor takes a real right-click at its centre.
        reply.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).rightClick()

        // The app's own menu reads "Copy Message" and a `ShareLink` ("Share" / "Share…").
        let copy = app.menuItems["Copy Message"]
        XCTAssertTrue(copy.waitForExistence(timeout: 10), "Copy Message is missing from the message menu")
        let share = app.menuItems.matching(NSPredicate(format: "label BEGINSWITH[c] 'Share'")).firstMatch
        XCTAssertTrue(share.exists, "Share is missing from the message menu")
        screenshot("Message context menu")

        app.typeKey(.escape, modifierFlags: [])
    }

    // MARK: - Bot list

    func testSidebarBotListShowsPinnedAndUnreadAffordances() {
        launchFixture()

        let rows = botRows()
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 20), "the sidebar bot list is empty")
        XCTAssertGreaterThanOrEqual(rows.count, 3, "expected the fixture's three bots")

        // Pinned sorts first, and the row says so in the label it publishes.
        let first = rows.element(boundBy: 0)
        XCTAssertTrue(first.label.hasPrefix("Assistant"),
                      "the pinned bot should lead the list, got \(first.label)")
        XCTAssertTrue(first.label.contains("pinned"), "Assistant's row does not advertise the pin")

        // The unread dot came from a real `.messageComplete` while the list was showing.
        let unread = rows.matching(NSPredicate(format: "label CONTAINS[c] 'unread'")).firstMatch
        XCTAssertTrue(unread.exists, "no bot row shows the unread dot")
        XCTAssertTrue(unread.label.contains("Assistant"), "the unread dot is on the wrong bot")

        // An unpinned bot must not borrow either affordance.
        let ops = rows.matching(NSPredicate(format: "label BEGINSWITH[c] 'Ops'")).firstMatch
        XCTAssertTrue(ops.exists, "Ops is missing from the bot list")
        XCTAssertFalse(ops.label.contains("pinned"), "Ops should not be pinned")

        screenshot("Sidebar bot list")
    }

    // MARK: - The gate itself

    /// The fixture is opt-in. Without both launch arguments the app must behave exactly as it
    /// always has: no canned bot, no canned transcript, no connection.
    func testNormalLaunchDoesNotShowFixtureContent() {
        app.launch()
        app.activate()
        ensureWorkspaceWindow()
        guard window.exists else { return }

        // Ask the cheap collection (static texts) rather than a whole-tree descendants query:
        // without the fixture this launch may be showing a pairing sheet, and the generic query
        // took minutes to evaluate here.
        let heading = staticText(containing: "Vault backup audit")
        let message = staticText(containing: Self.userMessage)
        XCTAssertFalse(heading.waitForExistence(timeout: 3), "fixture content rendered in a normal launch")
        XCTAssertFalse(message.exists, "fixture transcript rendered in a normal launch")
        screenshot("Normal launch")
    }

    // MARK: - Helpers

    /// The workspace window, not the whole application tree. Queries must stay inside it: the
    /// app's descendants also include the macOS menu bar and status-item windows, and evaluating
    /// a broad predicate across that tree is what timed out in CI.
    private var window: XCUIElement { app.windows.firstMatch }

    /// Ask the app's own menu command to create its main SwiftUI scene if LaunchServices started
    /// the menu-bar process without opening a window. This uses the same user-visible route that
    /// restores a workspace after its last window was closed, then fails with a bounded diagnostic
    /// if the runner still cannot create one.
    private func ensureWorkspaceWindow() {
        if window.waitForExistence(timeout: 8) { return }

        let appMenu = app.menuBars.menuBarItems["Dunebot"]
        XCTAssertTrue(appMenu.waitForExistence(timeout: 5),
                      "Dunebot's menu bar item is missing (state=\(app.state.rawValue))")
        guard appMenu.exists else { return }
        appMenu.click()

        let showWorkspace = app.menuItems["Show Workspace"]
        XCTAssertTrue(showWorkspace.waitForExistence(timeout: 5),
                      "the Show Workspace menu command is missing")
        guard showWorkspace.exists else { return }
        showWorkspace.click()

        XCTAssertTrue(window.waitForExistence(timeout: 20),
                      "Show Workspace did not create a window (state=\(app.state.rawValue))\n\(app.debugDescription.prefix(3000))")
    }

    private func launchFixture(extraArguments: [String] = []) {
        // Force the fixture's visible defaults instead of inheriting a developer's stored window
        // state or appearance. The light test overrides the theme through `extraArguments`.
        var arguments = ["-uiTestFixture",
                         "-uiTestFixtureToken",
                         Self.fixtureToken,
                         "-dunebot.workspace.sidebarHidden", "NO",
                         "-appearance.windowOpacity", "1"]
        if !extraArguments.contains("-dunebot.theme") {
            arguments += ["-dunebot.theme", "midnight"]
        }
        app.launchArguments = arguments + extraArguments
        app.launch()
        // A hosted runner can start the app behind other windows; activation is what makes the
        // window query reliable, not `isHittable` (which depends on focus, not on existence).
        app.activate()
        ensureWorkspaceWindow()
        guard window.exists else { return }

        // Settle: the fixture's late reply is the last thing that changes the transcript, and
        // the search counts depend on it having landed.
        XCTAssertTrue(staticText(containing: Self.lastReply).waitForExistence(timeout: 30),
                      "the fixture host never attached")
        assertNoBlockingSystemAlert()
    }

    /// A fixture launch is offline; any macOS permission alert over the fixtures is a failure,
    /// not harmless chrome. Read the window server instead of `app.alerts`: an XCUI alert query
    /// asks for a full accessibility snapshot of the transcript, which is the slow path this suite
    /// already fights. Window owners are an O(windows) lookup and cannot stall the app.
    ///
    /// A failed window-list read is a failed check, never a silent pass. Notification banners are
    /// filtered out by their shorter height; permission dialogs are wide, tall, layer-0 windows
    /// owned by one of the system consent processes.
    private func assertNoBlockingSystemAlert() {
        guard let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                       kCGNullWindowID) as? [[String: Any]] else {
            XCTFail("window server list unavailable; cannot verify there is no blocking system alert")
            return
        }
        let alerts = FixtureWindowGuard.blocking(in: windows)
        XCTAssertTrue(alerts.isEmpty,
                      "unexpected blocking system alert: \(alerts.map(FixtureWindowGuard.describe).joined(separator: "; "))")
    }

    /// The predicate is separated from the window-server call so its false-positive and
    /// false-negative edges are tested deterministically without waiting for a real OS alert.
    func testFixtureWindowGuardDistinguishesPermissionDialogFromNotificationBanner() {
        func window(owner: String, width: Double, height: Double, layer: Int = 0) -> [String: Any] {
            [kCGWindowOwnerName as String: owner,
             kCGWindowLayer as String: layer,
             kCGWindowBounds as String: ["Width": width, "Height": height]]
        }
        XCTAssertTrue(FixtureWindowGuard.isBlocking(window(owner: "UserNotificationCenter", width: 460, height: 220)))
        XCTAssertTrue(FixtureWindowGuard.isBlocking(window(owner: "tccd", width: 320, height: 150)))
        XCTAssertFalse(FixtureWindowGuard.isBlocking(window(owner: "UserNotificationCenter", width: 350, height: 110)),
                       "a notification banner is shorter than a permission dialog")
        XCTAssertFalse(FixtureWindowGuard.isBlocking(window(owner: "Finder", width: 460, height: 220)),
                       "an unrelated app window is not a system alert")
        XCTAssertFalse(FixtureWindowGuard.isBlocking(window(owner: "UserNotificationCenter", width: 180, height: 220)),
                       "a tiny window is not a blocking dialog")
        XCTAssertFalse(FixtureWindowGuard.isBlocking(window(owner: "UserNotificationCenter",
                                                            width: 460, height: 220, layer: 25)),
                       "a high-layer overlay is not the alert window")
    }

    private func captureTranscriptUnderHeader(named name: String) {
        let pill = button(identifier: "botPanelButton")
        XCTAssertTrue(pill.waitForExistence(timeout: 10), "the conversation header is not on screen")
        let prose = transcriptParagraph()
        XCTAssertTrue(prose.waitForExistence(timeout: 20), "the fixture's long paragraph is missing")
        let scrollView = transcriptScrollView
        XCTAssertTrue(scrollView.waitForExistence(timeout: 10),
                      "the transcript scroll view is missing")

        let positioned = scrollLongParagraphUnderHeader(prose, in: scrollView, pill: pill)
        XCTAssertTrue(positioned.exists, "the long paragraph disappeared after scrolling")
        XCTAssertTrue(pill.exists, "the floating header pill disappeared after scrolling")

        let paragraphGroup = transcriptParagraphGroup()
        XCTAssertTrue(paragraphGroup.waitForExistence(timeout: 10),
                      "the enclosing group does not expose the fixture's long paragraph")

        let pillFrame = pill.frame
        let proseFrame = positioned.frame
        // The header's glass is solid through its controls and dissolves for ~60 pt below the pill.
        // Position the paragraph below the pill but overlapping that band, with its body continuing
        // past the dissolve so the screenshot shows real text reading through the fade.
        XCTAssertTrue(proseFrame.minY >= pillFrame.maxY,
                      "the long paragraph is behind the pill rather than beneath it: prose=\(proseFrame), header=\(pillFrame)")
        XCTAssertTrue(proseFrame.minY <= pillFrame.maxY + 40,
                      "the long paragraph did not reach the header band: prose=\(proseFrame), header=\(pillFrame)")
        XCTAssertTrue(proseFrame.maxY > pillFrame.maxY + 60,
                      "the long paragraph is hidden rather than visible under the header: prose=\(proseFrame), header=\(pillFrame)")
        XCTAssertTrue(proseFrame.minY < pillFrame.maxY + 60,
                      "the long paragraph does not overlap the fade band: prose=\(proseFrame), header=\(pillFrame)")
        XCTAssertTrue(window.frame.intersects(proseFrame),
                      "the long paragraph is outside the workspace window after scrolling")
        XCTAssertTrue(window.frame.intersects(pillFrame),
                      "the header pill is outside the workspace window after scrolling")

        // Only capture the named evidence once every positioning assertion above has passed.
        screenshot(name)
    }

    /// The long paragraph's frame comes from its dedicated static-text block rendered by
    /// `MacMarkdownText`. The transcript tags each Markdown block as `<prefix>-block-<index>`
    /// through `markdownBlockIdentifierPrefix`; the fixture assigns rows ids 1...5, so
    /// `fixture-row-2` becomes `harness-2`, and its long paragraph is block 1 (after the heading).
    /// Its prose is asserted through the enclosing accessibility Group because the child
    /// StaticText's value can be abbreviated.
    private func transcriptParagraph() -> XCUIElement {
        staticText(identifier: "transcriptReply-harness-2-block-1")
    }

    /// The assistant reply's enclosing accessibility Group publishes the paragraph prose in its
    /// label. macOS truncates that accessibility payload at 512 characters, so match the unique
    /// opening phrase rather than the tail (which is present in the rendered fixture but past
    /// the accessibility limit).
    private func transcriptParagraphGroup() -> XCUIElement {
        let predicate = NSPredicate(format: "label CONTAINS[c] %@", Self.longParagraphLead)
        return window.groups.matching(predicate).firstMatch
    }

    private var transcriptScrollView: XCUIElement {
        window.scrollViews.matching(identifier: "conversationTranscript").firstMatch
    }

    /// Move the long paragraph into the top/header region with bounded, verifying scrolls. The
    /// delta sign is calibrated from the first observed movement because XCTest's scroll delta is
    /// expressed in scroll-view coordinates, not screen coordinates. Stagnant scrolls at the edge
    /// stop early instead of spinning, and exhausting the bound returns the current frame so the
    /// capture assertions report the exact geometry.
    private func scrollLongParagraphUnderHeader(_ prose: XCUIElement,
                                                 in scrollView: XCUIElement,
                                                 pill: XCUIElement) -> XCUIElement {
        var contentDownSign: CGFloat = 1
        var calibrated = false
        var stagnantScrolls = 0
        let step: CGFloat = 16

        for _ in 0..<40 {
            let pillFrame = pill.frame
            let before = prose.frame
            if before.minY >= pillFrame.maxY + 2, before.minY <= pillFrame.maxY + 36 {
                return prose
            }

            let wantContentDown = before.minY < pillFrame.maxY + 2
            let delta = (wantContentDown ? contentDownSign : -contentDownSign) * step
            scrollView.scroll(byDeltaX: 0, deltaY: delta)
            Thread.sleep(forTimeInterval: 0.1)

            let after = prose.frame
            let movement = after.minY - before.minY
            if abs(movement) < 1 {
                if !calibrated {
                    contentDownSign = -contentDownSign
                    calibrated = true
                    let retry = (wantContentDown ? contentDownSign : -contentDownSign) * step
                    scrollView.scroll(byDeltaX: 0, deltaY: retry)
                    Thread.sleep(forTimeInterval: 0.1)
                } else {
                    stagnantScrolls += 1
                    if stagnantScrolls >= 2 { break }
                }
            } else {
                stagnantScrolls = 0
                if !calibrated {
                    contentDownSign = movement > 0 ? (delta > 0 ? 1 : -1) : (delta > 0 ? -1 : 1)
                    calibrated = true
                }
            }
        }
        return prose
    }

    /// Text-matched element inside the workspace window. Role-specific collections are cheap to
    /// evaluate on macOS; a window-wide descendant/any query is what timed out in CI. SwiftUI
    /// exposes a `Text`'s string through `value` on macOS (often with a nil `label`), and an
    /// assistant reply also publishes its full prose on the enclosing Group's `label` when the
    /// child StaticText's value is abbreviated. Match the child by label/value first, then the
    /// enclosing Group by label.
    private func staticText(containing text: String) -> XCUIElement {
        let textPredicate = NSPredicate(format: "label CONTAINS[c] %@ OR value CONTAINS[c] %@", text, text)
        let child = window.staticTexts.matching(textPredicate).firstMatch
        if child.exists { return child }
        let groupPredicate = NSPredicate(format: "label CONTAINS[c] %@", text)
        return window.groups.matching(groupPredicate).firstMatch
    }

    private func staticText(identifier id: String) -> XCUIElement {
        window.staticTexts.matching(identifier: id).firstMatch
    }

    private func button(identifier id: String) -> XCUIElement {
        window.buttons.matching(identifier: id).firstMatch
    }

    private func button(labelContaining text: String) -> XCUIElement {
        let predicate = NSPredicate(format: "label CONTAINS[c] %@", text)
        return window.buttons.matching(predicate).firstMatch
    }

    private func textField(identifier id: String) -> XCUIElement {
        window.textFields.matching(identifier: id).firstMatch
    }

    /// The sidebar's own filter field: prefer its published identifier, with its accessibility label
    /// as a role-specific fallback if AppKit exposes the identifier on the enclosing container.
    private var sidebarSearchField: XCUIElement {
        let predicate = NSPredicate(format: "identifier == %@ OR label == %@",
                                    "sidebar.botSearch", "Search bots and messages")
        return window.textFields.matching(predicate).firstMatch
    }

    /// The sidebar's bot rows: the app labels each one "<name>, bot[, pinned][, unread]".
    private func botRows() -> XCUIElementQuery {
        // The conversation header's "Assistant, bot actions" pill also contains ", bot"; it is not
        // a sidebar row. Exclude it so the pin/unread assertions read the roster itself.
        window.buttons.matching(NSPredicate(format: "label CONTAINS[c] ', bot' AND NOT label CONTAINS[c] 'bot actions'"))
    }

    @discardableResult
    private func waitForText(_ text: String, on element: XCUIElement, timeout: TimeInterval) -> Bool {
        let expectation = expectation(
            for: NSPredicate(format: "label == %@ OR value == %@", text, text),
            evaluatedWith: element)
        let result = XCTWaiter.wait(for: [expectation], timeout: timeout)
        return result == .completed
    }

    /// SwiftUI static text can carry its words in either `label` or `value`; use whichever is set
    /// for failure diagnostics instead of assuming `label` is non-empty.
    private func accessibleText(of element: XCUIElement) -> String {
        if !element.label.isEmpty { return element.label }
        return (element.value as? String) ?? ""
    }

    private func screenshot(_ name: String) -> Void {
        assertNoBlockingSystemAlert()
        let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
