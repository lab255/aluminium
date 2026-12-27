import XCTest

/// Drives the installed example with real touches. Each step leaves a
/// screenshot in the directory named by SHOTS.
final class Tests: XCTestCase {
    let app = XCUIApplication(bundleIdentifier: "dev.aluminium.ipad-example")

    override func setUp() {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
        app.launch()
        XCTAssertTrue(app.buttons["add"].waitForExistence(timeout: 20))
    }

    override func tearDown() { XCUIDevice.shared.orientation = .portrait }

    func shot(_ name: String) {
        guard let dir = ProcessInfo.processInfo.environment["SHOTS"] else { return }
        let png = XCUIScreen.main.screenshot().pngRepresentation
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent(name + ".png"))
    }

    func text(_ id: String) -> String { app.staticTexts[id].label }

    func waitFor(_ what: String, _ condition: @escaping () -> Bool) {
        let met = expectation(for: NSPredicate { _, _ in condition() }, evaluatedWith: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [met], timeout: 8), .completed, what)
    }

    func testButtonAndScroll() {
        shot("01-launch")
        app.buttons["add"].tap()
        app.buttons["add"].tap()
        XCTAssertEqual(text("count"), "Count: 2")
        shot("02-tapped")

        let reset = app.buttons["reset"]
        XCTAssertFalse(reset.isHittable, "the last rows start off screen")
        for _ in 0..<8 where !reset.isHittable { app.scrollViews.firstMatch.swipeUp() }
        XCTAssertTrue(reset.isHittable)
        shot("03-scrolled")
        reset.tap()
        XCTAssertEqual(text("count"), "Count: 0")
    }

    func testKeyboard() {
        let before = text("size")
        app.textFields["name"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10))
        waitFor("the window gets shorter") { self.text("size") != before }
        // One key at a time on the on-screen keyboard.
        for key in ["H", "i"] { app.keyboards.keys[key].tap() }
        XCTAssertEqual(text("greeting"), "Hello, Hi.")
        shot("04-keyboard")
        app.keyboards.buttons["Return"].firstMatch.tap()
        waitFor("the window is as before") { self.text("size") == before }
        XCTAssertFalse(app.keyboards.firstMatch.exists)
        XCTAssertEqual(text("greeting"), "Hello, Hi.")
    }

    func testKeyboardKeepsTheFocusedFieldVisible() {
        let last = app.textFields["last"]
        for _ in 0..<8 where !last.isHittable { app.scrollViews.firstMatch.swipeUp() }
        last.tap()
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10))
        sleep(1)
        shot("05-last-field")
        XCTAssertLessThanOrEqual(last.frame.maxY, keyboard.frame.minY)
    }

    func testRotation() {
        let portrait = text("size")
        app.buttons["add"].tap()
        XCUIDevice.shared.orientation = .landscapeLeft
        waitFor("the size follows") { self.text("size") != portrait }
        XCTAssertTrue(text("size").hasSuffix("Expanded"), text("size"))
        XCTAssertEqual(text("count"), "Count: 1", "state survives")
        sleep(1)
        shot("06-landscape")
        app.buttons["add"].tap()
        XCTAssertEqual(text("count"), "Count: 2")
        app.textFields["name"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10))
        sleep(1)
        shot("07-landscape-keyboard")
        XCUIDevice.shared.orientation = .portrait
        waitFor("and back") { self.text("size").hasSuffix("Medium") }
    }
}
