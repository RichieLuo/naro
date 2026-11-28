import XCTest

@MainActor
final class ConversationFlowUITests: XCTestCase {
    private struct Device: Decodable {
        let address: String
        let code: String
    }

    private struct Run: Decodable { let id: String }

    override func setUp() { continueAfterFailure = false }

    func testPreviewModelAndWithdrawWithoutLosingDraft() async throws {
        let devices: [Device]
        do {
            devices = try await control("fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let device = try XCTUnwrap(devices.first)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launch()

        let address = app.textFields["pairing.address"]
        XCTAssertTrue(address.waitForExistence(timeout: 8))
        address.tap()
        address.typeText(device.address)
        let code = app.textFields["pairing.code"]
        code.tap()
        code.typeText(device.code)
        app.buttons["pairing.connect"].tap()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))

        app.buttons["home.sessions"].tap()
        let history = app.buttons["sessions.row.codex:d637f227-050d-484d-bfa7-d43678be869a"]
        XCTAssertTrue(history.waitForExistence(timeout: 10))
        history.tap()
        let assistantThumbnail = app.buttons["preview file.png"].firstMatch
        XCTAssertTrue(assistantThumbnail.waitForExistence(timeout: 10))
        XCTAssertLessThan(assistantThumbnail.frame.maxX, app.frame.midX)
        assistantThumbnail.tap()
        XCTAssertTrue(app.navigationBars["preview file.png"].waitForExistence(timeout: 8))
        app.buttons["关闭"].tap()

        let run: Run = try await control("run", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = app.buttons["sessions.running." + run.id]
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        running.tap()
        XCTAssertTrue(app.buttons["conversation.stop"].waitForExistence(timeout: 10))

        let thumbnail = app.buttons["smoke.png"].firstMatch
        XCTAssertTrue(thumbnail.waitForExistence(timeout: 10))
        XCTAssertGreaterThan(thumbnail.frame.minX, app.frame.midX)
        thumbnail.tap()
        XCTAssertTrue(app.navigationBars["smoke.png"].waitForExistence(timeout: 8))
        capture("01-native-image-preview", in: app)
        app.buttons["关闭"].tap()

        let models = app.buttons["conversation.models"]
        models.tap()
        let modelPanelTitle = app.staticTexts["conversation.modelPanelTitle"]
        XCTAssertTrue(modelPanelTitle.waitForExistence(timeout: 8))
        let effort = app.descendants(matching: .any)["conversation.effort"].firstMatch
        XCTAssertTrue(effort.waitForExistence(timeout: 8))
        let leftEdge = effort.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5))
        let rightEdge = effort.coordinate(withNormalizedOffset: CGVector(dx: 1, dy: 0.5))
        leftEdge.tap()
        XCTAssertEqual(app.staticTexts["conversation.effortSelection"].label, "medium")
        leftEdge.press(forDuration: 0.1, thenDragTo: rightEdge)
        XCTAssertEqual(app.staticTexts["conversation.effortSelection"].label, "high")
        capture("02-model-controls", in: app)
        try await Task.sleep(for: .milliseconds(350))
        let effortBefore = effort.screenshot().pngRepresentation
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertNotEqual(effort.screenshot().pngRepresentation, effortBefore)

        let permissions = app.buttons["conversation.permissions"]
        XCTAssertTrue(permissions.waitForExistence(timeout: 8))
        permissions.tap()
        let permissionPanelTitle = app.staticTexts["conversation.permissionPanelTitle"]
        XCTAssertTrue(permissionPanelTitle.waitForExistence(timeout: 8))
        XCTAssertFalse(modelPanelTitle.exists)
        XCTAssertTrue(app.buttons["conversation.permission.request-approval"].exists)

        models.tap()
        XCTAssertTrue(modelPanelTitle.waitForExistence(timeout: 8))
        XCTAssertFalse(permissionPanelTitle.exists)
        XCTAssertEqual(app.staticTexts["conversation.effortSelection"].label, "high")
        models.tap()
        XCTAssertFalse(modelPanelTitle.exists)

        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        let queued = "Review queued on iPhone"
        let parked = "Keep this other draft"
        composer.tap()
        composer.typeText(queued)
        app.buttons["conversation.send"].tap()
        let withdraw = app.buttons["撤回修改"]
        XCTAssertTrue(withdraw.waitForExistence(timeout: 10))
        capture("03-queued-message", in: app)

        composer.tap()
        composer.typeText(parked)
        withdraw.tap()
        await expectText(queued, in: composer)
        let switchDraft = app.buttons["切换草稿"]
        XCTAssertTrue(switchDraft.waitForExistence(timeout: 8))
        capture("04-withdrawn-draft", in: app)
        switchDraft.tap()
        await expectText(parked, in: composer)

        composer.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: parked.count))
        let stop = app.buttons["conversation.stop"]
        XCTAssertTrue(stop.waitForExistence(timeout: 8))
        stop.tap()
        await fulfillment(
            of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: stop)],
            timeout: 10
        )
    }

    private func expectText(_ value: String, in element: XCUIElement) async {
        let expectation = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", value), object: element)
        await fulfillment(of: [expectation], timeout: 8)
    }

    private func capture(_ name: String, in app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private func control<T: Decodable>(_ endpoint: String, method: String = "GET") async throws -> T {
        let port = ProcessInfo.processInfo.environment["NARO_IOS_FIXTURE_PORT"] ?? "19743"
        var request = URLRequest(url: URL(string: "http://127.0.0.1:" + port + "/" + endpoint)!)
        request.httpMethod = method
        request.timeoutInterval = 2
        let (data, response) = try await URLSession.shared.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return try JSONDecoder().decode(T.self, from: data)
    }
}
