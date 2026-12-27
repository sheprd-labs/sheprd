import XCTest

final class MobileConvenienceTests: XCTestCase {
    @MainActor
    private func launch(draft: String = "") -> XCUIApplication {
        let shortcuts = Data(#"{"shortcuts":[{"id":"status","title":"Status","text":"Show status","pinned":true},{"id":"later","title":"Later","text":"Next"}],"updated_ms":1}"#.utf8)
        let app = XCUIApplication()
        app.launchArguments = [
            "-demo", "YES", "-demoChat", "c1", "-hideDemoBar", "YES", "-provisionalAlerts", "YES",
            "-draft", draft, "-AppleLanguages", "(en)", "-sharedTextShortcuts",
            "<" + shortcuts.map { String(format: "%02x", $0) }.joined() + ">",
        ]
        app.launch()
        return app
    }

    @MainActor
    func testOnlyPinnedPromptsSendDirectlyAndFailureKeepsText() {
        let app = launch()
        let status = app.buttons["pinned.Shortcuts:status"]
        let suggestions = app.buttons["Dismiss suggestions"]
        XCTAssertTrue(suggestions.waitForExistence(timeout: 10))
        XCTAssertFalse(status.exists)
        suggestions.tap()
        XCTAssertTrue(status.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["pinned.Shortcuts:later"].exists)
        status.tap()
        let refusal = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "This is a demo, so nothing is sent."))
        XCTAssertTrue(refusal.firstMatch.waitForExistence(timeout: 5))
        XCTAssertEqual(app.textViews.firstMatch.value as? String, "Show status")
        XCTAssertFalse(status.exists)
    }

    @MainActor
    func testDraftHidesPinnedActions() {
        let app = launch(draft: "Continue my draft")
        let field = app.textViews.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        XCTAssertEqual(field.value as? String, "Continue my draft")
        XCTAssertFalse(app.buttons["pinned.Shortcuts:status"].exists)
    }

    @MainActor
    func testSessionReachesFontSize() {
        let app = launch()
        let title = app.buttons["chat-session-title"]
        XCTAssertTrue(title.waitForExistence(timeout: 10))
        title.tap()
        let settings = app.buttons["session-phone-settings"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.tap()
        let chats = app.buttons["Chats"].firstMatch
        XCTAssertTrue(chats.waitForExistence(timeout: 5))
        chats.tap()
        let font = app.buttons["chat-font-size"]
        XCTAssertTrue(font.waitForExistence(timeout: 5))
        font.tap()
        XCTAssertTrue(app.navigationBars["Font & Text Size"].waitForExistence(timeout: 5))
    }
}
