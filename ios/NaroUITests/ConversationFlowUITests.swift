import XCTest

@MainActor
final class ConversationFlowUITests: XCTestCase {
    private struct Device: Decodable {
        let address: String
        let code: String
    }

    private struct Run: Decodable { let id: String }
    private struct Empty: Decodable {}

    override func setUp() { continueAfterFailure = false }

    func testModelCatalogSurvivesRelaunchWhileBackgroundRefreshIsBlocked() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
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

        let models = app.buttons["conversation.models"]
        models.tap()
        let choice = app.buttons["conversation.model.model-two"]
        XCTAssertTrue(choice.waitForExistence(timeout: 10))
        choice.tap()
        models.tap()
        var initialRequests = 0
        for _ in 0..<20 {
            initialRequests = try await control("models/count")
            if initialRequests >= 3 { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(initialRequests, 3)
        let session = "d637f227-050d-484d-bfa7-d43678be869a"
        selectSession(session, provider: "codex", in: app)
        models.tap()
        XCTAssertTrue(choice.waitForExistence(timeout: 5))
        models.tap()
        let repeatedRequests: Int = try await control("models/count")
        XCTAssertEqual(repeatedRequests, initialRequests, "Switching conversations must reuse models")

        let _: Empty = try await control("models/hold", method: "POST")
        defer {
            let request = URLRequest(url: URL(string: "http://127.0.0.1:19743/models/release")!)
            var release = request
            release.httpMethod = "POST"
            URLSession.shared.dataTask(with: release).resume()
        }
        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        models.tap()
        XCTAssertTrue(choice.waitForExistence(timeout: 3), "Persisted models must not wait for startup refresh")
        XCTAssertTrue(app.buttons["conversation.refreshModels"].isEnabled, "Automatic warm refresh stays invisible")
        choice.tap()
        XCTAssertTrue((models.value as? String)?.contains("Model Two") == true)
        var held = 0
        for _ in 0..<20 {
            held = try await control("models/held")
            if held >= 3 { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(held, 3, "Each provider should refresh just once at startup")
        capture("model-cache-during-blocked-startup-refresh", in: app)
        let _: Empty = try await control("models/release", method: "POST")
    }

    func testAntigravityCommandApprovalUsesNativeButtons() async throws {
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

        let run: Run = try await control("run/antigravity-approval", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = app.buttons["sessions.running." + run.id]
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        running.tap()

        let allow = app.buttons["Allow once"]
        XCTAssertTrue(allow.waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["Always allow git status"].exists)
        XCTAssertTrue(app.buttons["Reject once"].exists)
        XCTAssertTrue(app.buttons["Always reject git status"].exists)
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "git status --short")).firstMatch.exists)
        XCTAssertFalse(app.buttons["需要你的回答"].exists)
        XCTAssertFalse(app.staticTexts["需要你回答"].exists)
        capture("antigravity-command-approval", in: app)

        allow.tap()
        XCTAssertTrue(app.staticTexts["approved"].firstMatch.waitForExistence(timeout: 10))
        XCTAssertFalse(allow.exists)
    }

    func testKeepOutgoingMessagesVisibleWhileSendingAndAfterRejection() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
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

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        selectSession(id, provider: "codex", in: app)
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        let send = app.buttons["conversation.send"]
        let status = app.staticTexts["conversation.sendStatus"]
        let prompt = "Keep this initial message visible"
        let bubble = app.staticTexts[prompt]

        let _: Empty = try await control("send/hold", method: "POST")
        composer.tap()
        composer.typeText(prompt)
        send.tap()
        XCTAssertTrue(bubble.waitForExistence(timeout: 5))
        XCTAssertTrue(status.waitForExistence(timeout: 5))
        XCTAssertEqual(status.label, "发送中")
        try await resolveHeldSend("reject")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "发送失败"), object: status)], timeout: 5)
        XCTAssertTrue(bubble.exists)

        selectSession(id, provider: "antigravity", in: app)
        XCTAssertFalse(bubble.exists)
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(bubble.waitForExistence(timeout: 5))
        XCTAssertEqual(status.label, "发送失败")

        app.buttons["编辑消息"].tap()
        await expectText(prompt, in: composer)
        let _: Empty = try await control("send/hold", method: "POST")
        send.tap()
        XCTAssertTrue(status.waitForExistence(timeout: 5))
        XCTAssertEqual(status.label, "发送中")
        try await resolveHeldSend("accept")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: status)], timeout: 8)
        XCTAssertTrue(bubble.exists)
        XCTAssertEqual(app.staticTexts.matching(identifier: prompt).count, 1)

        let run: Run = try await control("run", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = app.buttons["sessions.running." + run.id]
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        running.tap()
        XCTAssertTrue(app.buttons["conversation.stop"].waitForExistence(timeout: 10))

        let queued = "Keep this follow-up visible"
        let _: Empty = try await control("send/hold", method: "POST")
        composer.tap()
        composer.typeText(queued)
        send.tap()
        XCTAssertTrue(app.staticTexts[queued].waitForExistence(timeout: 5))
        XCTAssertEqual(status.label, "发送中")
        try await resolveHeldSend("reject")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "发送失败"), object: status)], timeout: 5)
        XCTAssertTrue(app.staticTexts[queued].exists)
        let stop = app.buttons["conversation.stop"]
        stop.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: stop)], timeout: 10)
    }

    private func resolveHeldSend(_ action: String) async throws {
        for _ in 0..<20 {
            let held: Int = try await control("send/held")
            if held > 0 {
                let _: Empty = try await control("send/" + action, method: "POST")
                return
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("The simulator did not make a send request")
    }

    func testLongAntigravityHistoryStaysVisibleWhileSendingAndStreaming() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let _: Empty = try await control("history/long", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("send/accept", method: "POST")
            let _: Empty = try await self.control("history/long/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launch()
        if app.buttons["home.sessions"].exists {
            app.buttons["home.sessions"].tap()
            app.buttons["sessions.devices"].tap()
        }
        let address = app.textFields["pairing.address"]
        XCTAssertTrue(address.waitForExistence(timeout: 8))
        address.tap()
        address.typeText(device.address)
        let code = app.textFields["pairing.code"]
        code.tap()
        code.typeText(device.code)
        app.buttons["pairing.connect"].tap()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession("d637f227-050d-484d-bfa7-d43678be8693", provider: "antigravity", in: app)

        let transcript = app.scrollViews["conversation.transcript"]
        func expectVisible(_ text: String, file: StaticString = #filePath, line: UInt = #line) async {
            let message = transcript.staticTexts[text].firstMatch
            let visible = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: message)
            await fulfillment(of: [visible], timeout: 12)
            let frame = message.frame
            XCTAssertTrue(transcript.frame.contains(CGPoint(x: frame.midX, y: frame.midY)), text, file: file, line: line)
        }

        let history = "End of the previous reply."
        let prompt = "Continue this long conversation"
        let fragment = "Here is the first part."
        await expectVisible(history)
        let _: Empty = try await control("send/hold", method: "POST")
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        composer.tap()
        composer.typeText(prompt)
        app.buttons["conversation.send"].tap()
        await expectVisible(prompt)
        await expectVisible(history)
        XCTAssertTrue(app.staticTexts["conversation.sendStatus"].isHittable)

        try await resolveHeldSend("accept")
        await expectVisible(fragment)
        await expectVisible(prompt)
        await expectVisible(history)
        let stop = app.buttons["conversation.stop"]
        XCTAssertTrue(stop.isHittable)
        capture("long-antigravity-streaming", in: app)

        let _: Empty = try await control("ios-resumed-reply-finish", method: "POST")
        XCTAssertTrue(stop.waitForNonExistence(timeout: 10))
        await expectVisible("The reply is complete.")
        await expectVisible(fragment)
        await expectVisible(prompt)
        await expectVisible(history)
    }

    func testLongHistoryOpensAtLatestAndRespectsManualScroll() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let _: Empty = try await control("history/long", method: "POST")
        addTeardownBlock {
            let port = ProcessInfo.processInfo.environment["NARO_IOS_FIXTURE_PORT"] ?? "19743"
            var request = URLRequest(url: URL(string: "http://127.0.0.1:" + port + "/history/long/clear")!)
            request.httpMethod = "POST"
            request.timeoutInterval = 2
            _ = try await URLSession.shared.data(for: request)
        }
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

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        let transcript = app.scrollViews["conversation.transcript"]
        let latest = app.staticTexts["Latest reply 36"].firstMatch
        let jump = app.buttons["滚动到底部"]
        selectSession(id, provider: "codex", in: app)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: latest)], timeout: 12)
        XCTAssertTrue(jump.waitForNonExistence(timeout: 3))
        capture("long-history-initial-bottom", in: app)

        // Re-enter through the history cache while the host refresh is still pending.
        selectSession(id, provider: "antigravity", in: app)
        let _: Empty = try await control("history/hold", method: "POST")
        selectSession(id, provider: "codex", in: app)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: latest)], timeout: 8)
        XCTAssertTrue(jump.waitForNonExistence(timeout: 3))
        let _: Empty = try await control("history/update-and-release", method: "POST")

        transcript.swipeDown(velocity: .slow)
        transcript.swipeDown(velocity: .slow)
        XCTAssertTrue(jump.waitForExistence(timeout: 5))
        XCTAssertFalse(latest.isHittable)
        let _: Empty = try await control("history/long/update", method: "POST")
        // Allow the regular history poll to bring in the new message without stealing the scroll position.
        try await Task.sleep(for: .seconds(5))
        let updated = app.staticTexts["Latest reply 37"].firstMatch
        XCTAssertFalse(updated.isHittable)
        XCTAssertTrue(jump.isHittable)
        jump.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: updated)], timeout: 8)
        XCTAssertTrue(jump.waitForNonExistence(timeout: 3))
        capture("long-history-jump-to-latest", in: app)
    }

    func testReopenHistoryWhileRefreshIsBlockedAndAfterRelaunch() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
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

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        let codexReply = app.buttons["preview file.png"].firstMatch
        let antigravityReply = app.staticTexts["Existing Antigravity response"].firstMatch
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(codexReply.waitForExistence(timeout: 10))
        selectSession(id, provider: "antigravity", in: app)
        XCTAssertTrue(antigravityReply.waitForExistence(timeout: 10))
        XCTAssertFalse(codexReply.exists)

        let _: Empty = try await control("history/hold", method: "POST")
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(codexReply.waitForExistence(timeout: 5))
        XCTAssertFalse(antigravityReply.exists)
        let firstRevisions = try await heldHistoryRequests(count: 1)
        let revision = try XCTUnwrap(firstRevisions.first)
        XCTAssertFalse(revision.isEmpty)

        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(codexReply.waitForExistence(timeout: 5))
        let reopenedRevisions = try await heldHistoryRequests(count: 2)
        XCTAssertEqual(reopenedRevisions.last, revision)

        let _: Empty = try await control("history/update-and-release", method: "POST")
        let newPrompt = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "External prompt")).firstMatch
        XCTAssertTrue(newPrompt.waitForExistence(timeout: 12))
    }

    func testReusesConversationImageAfterClosingSwitchingAndRelaunching() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let _: Empty = try await control("previews/allow", method: "POST")
        let initialCount: Int = try await control("previews/count")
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

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        let thumbnail = app.buttons["preview file.png"].firstMatch
        let image = app.images["conversation.previewImage"]
        let position = app.staticTexts["conversation.imagePosition"]
        func openImage() {
            XCTAssertTrue(thumbnail.waitForExistence(timeout: 8))
            thumbnail.tap()
            XCTAssertTrue(image.waitForExistence(timeout: 5))
        }
        func showImage() {
            openImage()
            app.buttons["关闭"].tap()
        }
        selectSession(id, provider: "codex", in: app)
        openImage()
        XCTAssertEqual(position.label, "2 / 2")
        let center = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        let left = app.coordinate(withNormalizedOffset: CGVector(dx: 0.16, dy: 0.5))
        let right = app.coordinate(withNormalizedOffset: CGVector(dx: 0.84, dy: 0.5))
        left.press(forDuration: 0.05, thenDragTo: right, withVelocity: .fast, thenHoldForDuration: 0)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "1 / 2"), object: position)], timeout: 5)
        XCTAssertTrue(image.waitForExistence(timeout: 5))
        XCTAssertEqual(image.label, "图片 3")
        right.press(forDuration: 0.05, thenDragTo: left, withVelocity: .fast, thenHoldForDuration: 0)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "2 / 2"), object: position)], timeout: 5)
        XCTAssertEqual(image.label, "preview file.png")

        image.pinch(withScale: 1.8, velocity: 1.3)
        let zoom = (image.value as? String)?.trimmingCharacters(in: CharacterSet(charactersIn: "%"))
        XCTAssertGreaterThan(Int(zoom ?? "") ?? 0, 100)
        center.doubleTap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", "100%"), object: image)], timeout: 5)
        center.doubleTap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", "250%"), object: image)], timeout: 5)

        let lower = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.84))
        center.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(position.exists, "Dragging a zoomed image must keep the viewer open")
        center.doubleTap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", "100%"), object: image)], timeout: 5)
        center.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .fast, thenHoldForDuration: 0)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: position)], timeout: 5)
        let warmCount: Int = try await control("previews/count")
        XCTAssertEqual(warmCount, initialCount + 1, "The thumbnail and full preview share the download")

        let _: Empty = try await control("previews/block", method: "POST")
        showImage()
        selectSession(id, provider: "antigravity", in: app)
        XCTAssertTrue(app.staticTexts["Existing Antigravity response"].firstMatch.waitForExistence(timeout: 8))
        selectSession(id, provider: "codex", in: app)
        showImage()

        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession(id, provider: "codex", in: app)
        openImage()
        let finalCount: Int = try await control("previews/count")
        XCTAssertEqual(finalCount, warmCount, "Reopening the image uses local storage")
        let _: Empty = try await control("previews/revoke-file-access", method: "POST")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: image)], timeout: 8)
        XCTAssertEqual(position.label, "2 / 2")
        left.press(forDuration: 0.05, thenDragTo: right, withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(image.waitForExistence(timeout: 5))
        XCTAssertEqual(image.label, "图片 3")
        app.buttons["关闭"].tap()
        let _: Empty = try await control("previews/allow", method: "POST")
    }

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

    private func selectSession(_ id: String, provider: String, in app: XCUIApplication) {
        app.buttons["home.sessions"].tap()
        app.buttons["sessions.filter." + provider].tap()
        let session = app.buttons["sessions.row.\(provider):\(id)"]
        XCTAssertTrue(session.waitForExistence(timeout: 8))
        session.tap()
    }

    private func heldHistoryRequests(count: Int) async throws -> [String] {
        var revisions: [String] = []
        for _ in 0..<20 {
            revisions = try await control("history/held")
            if revisions.count >= count { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertGreaterThanOrEqual(revisions.count, count)
        return revisions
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
