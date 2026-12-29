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

    // Send physical key events through the window. Tab reaches the
    // first button and Space activates it without a touch.
    func testHardwareKeys() {
        app.typeKey(.tab, modifierFlags: [])
        app.typeKey(.space, modifierFlags: [])
        XCTAssertEqual(text("count"), "Count: 1")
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

    func testDisablingANumberFieldBeingEdited() {
        let field = app.textFields["amount"].exists
            ? app.textFields["amount"] : app.otherElements["amount"].textFields.firstMatch
        field.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10))
        // The field starts at 0; the caret may be on either side of it.
        app.keyboards.keys["5"].firstMatch.tap()
        XCTAssertEqual(text("amount-shown"), "Amount: 0", "not committed yet")
        for _ in 0..<3 { app.buttons["add"].tap() }
        XCTAssertEqual(text("count"), "Count: 3")
        XCTAssertFalse(field.isEnabled)
        waitFor("the edit is committed") { self.text("amount-shown") != "Amount: 0" }
        shot("10-number-disabled")
    }

    func testAWindowOpenedLater() {
        app.buttons["open"].tap()
        let close = app.buttons["close"]
        XCTAssertTrue(close.waitForExistence(timeout: 5))
        XCTAssertTrue(close.isHittable)
        XCTAssertFalse(app.buttons["add"].exists && app.buttons["add"].isHittable)
        sleep(1)
        shot("11-second-window")
        close.tap()
        waitFor("the first window is back") { self.app.buttons["add"].isHittable }
        // It is key again: it takes typing.
        app.textFields["name"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 10))
        app.keyboards.keys["H"].tap()
        XCTAssertEqual(text("greeting"), "Hello, H.")
    }

    /// Opens the window with a page; its size and how often it was given one.
    func openPage() -> String {
        app.buttons["open-page"].tap()
        XCTAssertTrue(app.webViews.textFields.firstMatch.waitForExistence(timeout: 20))
        sleep(1)
        return text("page-size")
    }

    func assertAboveTheKeyboard(_ field: XCUIElement) {
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 10))
        waitFor("the field is above the keyboard") {
            field.exists && field.frame.minY > 0 && field.frame.maxY <= keyboard.frame.minY
        }
    }

    func testAPageMovesForTheKeyboardAndItsWindowDoesNot() {
        let before = openPage()
        let field = app.webViews.textFields.firstMatch
        let rest = field.frame
        shot("12-page")
        field.tap()
        assertAboveTheKeyboard(field)
        XCTAssertGreaterThan(rest.maxY, app.keyboards.firstMatch.frame.minY, "it was covered")
        sleep(1)
        shot("13-page-keyboard")
        XCTAssertEqual(text("page-size"), before, "no resize")
        app.keyboards.keys["h"].tap()
        waitFor("the page takes the key") { self.text("page-said") == "The page said: h" }
        XCTAssertEqual(text("page-size"), before, "no resize")
    }

    func testTheFocusMovesBetweenAPageAndANativeField() {
        let before = openPage()
        let field = app.webViews.textFields.firstMatch
        let native = app.textFields["native"]
        let height = { (size: String) in
            Double(size.split(separator: " ")[2].dropLast()) ?? 0
        }
        field.tap()
        assertAboveTheKeyboard(field)
        XCTAssertEqual(text("page-size"), before)

        // To the native field, with the keyboard up: the window gets shorter.
        native.tap()
        waitFor("the window is shorter") {
            height(self.text("page-size")) < height(before) - 100
        }
        sleep(1)
        shot("14-page-native-field")

        // And back: as high as before, and the page moves instead.
        field.tap()
        waitFor("the window is as high as before") {
            height(self.text("page-size")) == height(before)
        }
        assertAboveTheKeyboard(field)
        sleep(1)
        shot("15-page-field-again")
        XCTAssertEqual(height(text("page-size")), height(before))
        app.keyboards.keys["h"].tap()
        waitFor("the page takes the key") { self.text("page-said") == "The page said: h" }
    }

    // Hardware keys: a page has every one but the window's Command shortcuts.
    func testAPageKeepsItsKeys() {
        _ = openPage()
        // The button has the focus first, and takes Space and Return.
        app.typeKey(.tab, modifierFlags: [])
        app.typeKey(.tab, modifierFlags: [])
        app.typeKey(.space, modifierFlags: [])
        XCTAssertEqual(text("page-presses"), "Presses: 1")
        app.typeKey("\n", modifierFlags: [])
        XCTAssertEqual(text("page-presses"), "Presses: 2")

        app.webViews.textFields.firstMatch.tap()
        sleep(1)
        shot("16-page-has-focus")
        app.typeKey(.space, modifierFlags: [])
        app.typeKey("\n", modifierFlags: [])
        app.typeKey("k", modifierFlags: .command)
        waitFor("the shortcut is the window's") {
            self.text("page-presses") == "Presses: 3"
        }
        app.typeKey(.tab, modifierFlags: [])
        sleep(1)
        XCTAssertEqual(text("page-keys"), "Its keys: [ ] [Enter] [Meta] [Tab]", "all but K")
        XCTAssertEqual(text("page-presses"), "Presses: 3")
    }

    func testAPageAsks() {
        let before = openPage()
        let page = app.webViews.firstMatch
        let alert = app.alerts.firstMatch

        // An alert that is there at the first key after the simulator has
        // started takes no keys, in any app. So one key comes before.
        app.typeKey(.leftArrow, modifierFlags: [])
        sleep(1)

        page.buttons["Confirm"].tap()
        XCTAssertTrue(alert.waitForExistence(timeout: 5))
        XCTAssertTrue(alert.staticTexts["Web page"].exists)
        XCTAssertTrue(alert.staticTexts["Are you sure?"].exists)
        sleep(1)
        shot("17-page-confirm")
        // Return is the dialog's, not the window's button's.
        app.typeKey("\n", modifierFlags: [])
        waitFor("yes") { self.text("page-said") == "The page said: true" }
        XCTAssertEqual(text("page-presses"), "Presses: 0")

        page.buttons["Prompt"].tap()
        let prompt = app.otherElements["page-prompt"]
        XCTAssertTrue(prompt.waitForExistence(timeout: 5))
        XCTAssertTrue(prompt.staticTexts["Web page"].exists)
        XCTAssertTrue(prompt.staticTexts["Your name?"].exists)
        let field = prompt.textFields.firstMatch
        XCTAssertEqual(field.value as? String, "Ada")
        sleep(1)
        shot("18-page-prompt")
        XCTAssertEqual(text("page-size"), before, "the dialog moves, not the window")
        field.typeText("x")
        let typed = field.value as? String ?? ""
        prompt.buttons["OK"].tap()
        waitFor("the text") { self.text("page-said") == "The page said: \(typed)" }
        waitFor("no resize") { self.text("page-size") == before }

        // The third in a row offers to stop them.
        let stop = "Prevent this page from showing more dialogs"
        page.buttons["Confirm"].tap()
        XCTAssertTrue(alert.waitForExistence(timeout: 5))
        sleep(1)
        shot("19-page-stop")
        alert.buttons[stop].tap()
        waitFor("cancelled") { self.text("page-said") == "The page said: false" }
        page.buttons["Prompt"].tap()
        waitFor("cancelled at once") { self.text("page-said") == "The page said: null" }
        XCTAssertFalse(prompt.exists)
    }

    // The dialog stays usable when the device is turned, for which the system
    // resizes the window, and Return is its. (Escape from here does not reach
    // UIKit's own alerts either.)
    func testAPromptAndATurnedDevice() {
        _ = openPage()
        let page = app.webViews.firstMatch
        let prompt = app.otherElements["page-prompt"]
        page.buttons["Prompt"].tap()
        XCTAssertTrue(prompt.waitForExistence(timeout: 5))
        for orientation in [UIDeviceOrientation.landscapeLeft, .portrait] {
            XCUIDevice.shared.orientation = orientation
            sleep(2)
            shot("18-page-prompt-turned-\(orientation.rawValue)")
            XCTAssertTrue(prompt.staticTexts["Web page"].isHittable)
            XCTAssertTrue(prompt.textFields.firstMatch.isHittable)
            XCTAssertTrue(prompt.buttons["Cancel"].isHittable)
        }
        app.typeKey("\n", modifierFlags: [])
        waitFor("the default") { self.text("page-said") == "The page said: Ada" }
        waitFor("gone") { !prompt.exists }
        XCTAssertEqual(text("page-presses"), "Presses: 0")
    }

    // WebKit's own menu and pickers.
    func testAPageChoosesAFile() {
        _ = openPage()
        let choose = app.webViews.firstMatch.buttons.matching(
            NSPredicate(format: "label CONTAINS[c] 'file'")).firstMatch
        choose.tap()
        let photos = app.buttons["Photo Library"]
        XCTAssertTrue(photos.waitForExistence(timeout: 5))
        shot("20-page-file-menu")
        photos.tap()
        // The picker is another process's, so its pictures have no elements
        // here: press where the first one is.
        sleep(5)
        shot("21-page-photos")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.25)).tap()
        sleep(1)
        shot("22-page-photo-chosen")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.809, dy: 0.262)).tap()
        waitFor("the page has it") { self.text("page-said") == "The page said: 1 file" }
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
