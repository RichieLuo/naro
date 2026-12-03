import XCTest

/// Native normal-conversation flow against the isolated Node contract fixture only.
@MainActor
final class ConversationHelpersUITests: XCTestCase {
    private struct Empty: Decodable {}
    private struct Fixture: Decodable { let address: String; let code: String }
    private struct Record: Decodable {
        struct Profile: Decodable {
            let provider: String; let model: String?; let reasoning_effort: String?; let fast_mode: Bool?; let permission_mode: String?; let read_only: Bool
            let role: String?; let capabilities: [String]?; let name: String
        }
        struct Authorization: Decodable { let enabled: Bool; let scope: String; let profiles: [Profile] }
        struct Run: Decodable { let prompt: String; let provider: String; let session_id: String?; let permission_mode: String?; let collaboration: Authorization? }
        struct Action: Decodable {
            struct Payload: Decodable { let operation_id: String; let action: String; let helper_id: String?; let approval_id: String?; let question_id: String?; let option_id: String?; let answers: [String: [String]]? }
            let payload: Payload
        }
        struct Request: Decodable { let endpoint: String }
        let runRequests: [Run]; let helperActions: [Action]; let requests: [Request]
    }

    override func setUp() { continueAfterFailure = false }

    func testPlainConversationAndNewSessionNeverRequireTeamConfiguration() async throws {
        let app = try await launch()
        app.buttons["home.new"].tap()
        XCTAssertTrue(app.descendants(matching: .any)["conversation.composer"].firstMatch.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["team.config.start"].exists)
        XCTAssertFalse(app.buttons["普通会话"].exists)
        assertFeatureBar(app, enabled: false)
        capture("smart-teams-feature-bar-new-session", app)
        try await openOrdinary(app)
        try await send("Plain native turn", app, count: 1)
        let record: Record = try await control("fixture/record")
        XCTAssertNil(record.runRequests[0].collaboration)
        XCTAssertEqual(record.runRequests[0].session_id, "ordinary-codex")
        assertCurrentRoutes(record)
    }

    func testOptionalTurnAuthorizationUsesNullCLIDefaultsThenExpires() async throws {
        let app = try await launch(); try await openOrdinary(app)
        assertFeatureBar(app, enabled: false)
        capture("smart-teams-feature-bar-off", app)
        openAuthorization(app)
        let allow = app.buttons["collaboration.authorize"]
        XCTAssertTrue(allow.waitForExistence(timeout: 12)); waitEnabled(allow)
        let beforeConsent: Record = try await control("fixture/record")
        XCTAssertTrue(beforeConsent.runRequests.isEmpty && beforeConsent.helperActions.isEmpty, "Opening the feature bar must not dispatch helpers")
        XCTAssertFalse(app.textFields["team.config.name"].exists)
        XCTAssertTrue(app.staticTexts["collaboration.sourceNotice"].exists)
        allow.tap()
        assertFeatureBar(app, enabled: true)
        capture("smart-teams-feature-bar-active", app)
        try await send("Authorized native turn", app, count: 1)
        var record: Record = try await control("fixture/record")
        let auth = try XCTUnwrap(record.runRequests.first?.collaboration)
        XCTAssertEqual(auth.scope, "turn"); XCTAssertTrue(auth.enabled)
        XCTAssertEqual(auth.profiles.count, 1)
        let profile = auth.profiles[0]
        XCTAssertEqual(profile.provider, "codex"); XCTAssertEqual(profile.name, "")
        XCTAssertNil(profile.model); XCTAssertNil(profile.reasoning_effort); XCTAssertNil(profile.fast_mode); XCTAssertNil(profile.permission_mode)
        XCTAssertTrue(profile.read_only); XCTAssertNil(profile.role); XCTAssertNil(profile.capabilities)
        try await send("Plain next native turn", app, count: 2)
        record = try await control("fixture/record")
        XCTAssertNil(record.runRequests[1].collaboration, "Turn permission must not silently survive another send")
        assertCurrentRoutes(record)
    }

    func testExplicitCLIOptionsSessionScopeAndDisablePreserveParentPermissions() async throws {
        let app = try await launch(); try await openOrdinary(app)
        openAuthorization(app)
        let allow = app.buttons["collaboration.authorize"]
        XCTAssertTrue(allow.waitForExistence(timeout: 12)); waitEnabled(allow)
        app.segmentedControls["collaboration.scope"].buttons["当前会话"].tap()
        choose("collaboration.profile.provider", "codex", app)
        let fast = app.buttons["collaboration.profile.fast"]
        XCTAssertFalse(fast.exists, "The default model does not support fast mode")
        choose("collaboration.profile.model", "cli-codex-one", app)
        let readOnly = app.switches["collaboration.profile.readOnly"]
        reveal(readOnly, app)
        readOnly.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        XCTAssertFalse(app.buttons["collaboration.profile.permission"].exists)
        readOnly.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        choose("collaboration.profile.permission", "native-review", app)
        let effort = app.staticTexts["collaboration.profile.effortSelection"]
        reveal(effort, app)
        XCTAssertEqual(effort.label, "Shared")
        let rail = app.descendants(matching: .any)["collaboration.profile.effort"].firstMatch
        reveal(rail, app)
        rail.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).press(forDuration: 0.1, thenDragTo:
            rail.coordinate(withNormalizedOffset: CGVector(dx: 0.08, dy: 0.5)))
        XCTAssertEqual(effort.label, "Deep")
        reveal(fast, app)
        XCTAssertEqual(fast.label, "标准速度")
        fast.tap()
        XCTAssertEqual(fast.label, "快速模式")
        XCTAssertFalse(app.buttons["collaboration.profile.effortReset"].exists)
        XCTAssertFalse(app.buttons["collaboration.profile.fastReset"].exists)
        capture("smart-teams-member-options", app)
        waitEnabled(allow); allow.tap()
        try await send("Explicit session helper options", app, count: 1)
        var record: Record = try await control("fixture/record")
        let auth = try XCTUnwrap(record.runRequests.first?.collaboration)
        XCTAssertEqual(auth.scope, "session")
        XCTAssertEqual(auth.profiles[0].model, "cli-codex-one")
        XCTAssertEqual(auth.profiles[0].reasoning_effort, "deep")
        XCTAssertEqual(auth.profiles[0].fast_mode, true)
        XCTAssertEqual(auth.profiles[0].permission_mode, "native-review")
        XCTAssertFalse(auth.profiles[0].read_only)
        XCTAssertEqual(record.runRequests[0].permission_mode, "bypass-all", "Helper authorization must not rewrite ordinary native permission selection")
        let disable = app.buttons["conversation.helpers.toggle"]
        XCTAssertTrue(disable.waitForExistence(timeout: 8)); disable.tap()
        XCTAssertTrue(disable.waitForNonExistence(timeout: 8))
        try await send("Explicitly disabled session helpers", app, count: 2)
        record = try await control("fixture/record")
        XCTAssertEqual(record.runRequests[1].collaboration?.enabled, false)
        XCTAssertEqual(record.runRequests[1].collaboration?.scope, "session")
        XCTAssertEqual(record.runRequests[1].collaboration?.profiles.count, 0)
        XCTAssertTrue(record.helperActions.contains { $0.payload.action == "stop" })
    }

    func testActivityCentersApprovalAndDisplaysCatalogModels() async throws {
        let app = try await launch()
        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: [
            "reported_model": "claude-opus-5-5", "model": "cli-claude-one"
        ])
        try await openOrdinary(app)
        openActivity(app)

        let badge = app.staticTexts["collaboration.model.helper-one"]
        await expectLabel("Opus 5.5", on: badge)
        XCTAssertTrue(app.staticTexts["Claude Code"].exists)
        XCTAssertFalse(app.staticTexts["Unrelated session result must not appear"].exists)
        let approval = app.buttons["collaboration.approval.helper-one"]
        XCTAssertTrue(approval.waitForExistence(timeout: 8))
        XCTAssertTrue(approval.isHittable)
        XCTAssertEqual(approval.label, "处理审批请求")
        let goal = app.staticTexts["Inspect the native conversation contract"]
        let reply = app.staticTexts["Authoritative helper result for the selected native session"]
        XCTAssertTrue(goal.exists && reply.exists)
        XCTAssertGreaterThan(approval.frame.minY, goal.frame.maxY)
        XCTAssertLessThan(approval.frame.maxY, reply.frame.minY)
        XCTAssertGreaterThan(approval.frame.width, app.frame.width * 0.7)
        XCTAssertEqual(approval.frame.midX, app.frame.midX, accuracy: 2)
        capture("activity-centered-approval-opus-5-5", app)

        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: ["model": "company/claude-opus-5-5"])
        await expectLabel("Company Opus QA", on: badge)
        capture("activity-custom-catalog-label", app)
        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: ["reported_model": "company/claude-opus-5-5-private"])
        await expectLabel("company/claude-opus-5-5-private", on: badge)
        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: ["reported_model": "  ", "model": "cli-claude-one"])
        await expectLabel("Catalog One", on: badge)

        approval.tap()
        assertApprovalRequest(app)
        capture("activity-approval-title-details-actions", app)
        app.buttons["collaboration.approval.option.allow-helper-once"].tap()
        XCTAssertTrue(approval.waitForNonExistence(timeout: 8))
        let record: Record = try await control("fixture/record")
        XCTAssertEqual(record.helperActions.count, 1)
        let action = try XCTUnwrap(record.helperActions.first?.payload)
        XCTAssertEqual(action.action, "approve")
        XCTAssertEqual(action.helper_id, "helper-one")
        XCTAssertEqual(action.approval_id, "helper-approval")
        XCTAssertEqual(action.option_id, "allow-helper-once")
        XCTAssertNotNil(UUID(uuidString: action.operation_id))
        capture("activity-after-allow-once", app)
    }

    func testActivityModelFallbackWithoutCatalogAndRejectApproval() async throws {
        let app = try await launch(modelsUnavailable: true)
        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: ["reported_model": "claude-opus-5-5"])
        try await openOrdinary(app)
        openActivity(app)
        let badge = app.staticTexts["collaboration.model.helper-one"]
        await expectLabel("Opus 5.5", on: badge)
        capture("activity-opus-without-catalog", app)
        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: ["model": "claude-sonnet-4-6"])
        await expectLabel("Sonnet 4.6", on: badge)
        let _: Empty = try await control("fixture/helpers/model", method: "POST", body: ["reported_model": "company/claude-opus-5-5"])
        await expectLabel("company/claude-opus-5-5", on: badge)
        capture("activity-custom-id-without-catalog", app)
        let _: Empty = try await control("fixture/helpers/model", method: "POST")
        await expectLabel("Claude Code", on: badge)

        let approval = app.buttons["collaboration.approval.helper-one"]
        XCTAssertTrue(approval.isHittable)
        approval.tap()
        assertApprovalRequest(app)
        capture("activity-reject-approval-actions", app)
        app.buttons["collaboration.approval.option.reject-helper-once"].tap()
        XCTAssertTrue(approval.waitForNonExistence(timeout: 8))
        let record: Record = try await control("fixture/record")
        XCTAssertEqual(record.helperActions.count, 1)
        XCTAssertEqual(record.helperActions.first?.payload.option_id, "reject-helper-once")
        XCTAssertTrue(record.requests.contains { $0.endpoint == "/api/models/claude" })
    }

    private func expectLabel(_ label: String, on element: XCUIElement) async {
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "exists == true AND label == %@", label), object: element
        )], timeout: 12)
    }

    private func assertApprovalRequest(_ app: XCUIApplication) {
        XCTAssertTrue(app.navigationBars["审批请求"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Approve isolated native check"].exists)
        XCTAssertTrue(app.staticTexts["swiftc -typecheck"].exists)
        for (id, label) in [("allow-helper-once", "Allow once"), ("allow-helper-always", "Always allow"), ("reject-helper-once", "Reject once")] {
            let option = app.buttons["collaboration.approval.option." + id]
            XCTAssertTrue(option.exists && option.isHittable)
            XCTAssertEqual(option.label, label)
        }
    }

    func testSelectedAuthoritativeResultsOneTimeApprovalQuestionAndStop() async throws {
        let app = try await launch()
        app.buttons["home.sessions"].tap()
        let ordinary = app.buttons["sessions.row.codex:ordinary-codex"]
        XCTAssertTrue(ordinary.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["sessions.row.claude:conversation-helper-session"].exists)
        XCTAssertFalse(app.buttons["sessions.row.claude:conversation-child"].exists)
        XCTAssertFalse(app.buttons["sessions.row.conv:conversation-helper-session"].exists)
        XCTAssertFalse(app.buttons["sessions.teams"].exists)
        ordinary.tap()
        openActivity(app)
        XCTAssertTrue(app.staticTexts["Authoritative helper result for the selected native session"].waitForExistence(timeout: 8))
        XCTAssertFalse(app.staticTexts["Unrelated session result must not appear"].exists)
        XCTAssertTrue(app.staticTexts["collaboration.delivery.helper-one"].label.contains("下一轮"))
        app.buttons["collaboration.approval.helper-one"].tap()
        let allow = app.buttons["collaboration.approval.option.allow-helper-once"]
        XCTAssertTrue(allow.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Always allow"].exists)
        allow.tap()
        let _: Empty = try await control("fixture/helpers/question", method: "POST")
        let question = app.buttons["collaboration.question.helper-one"]
        XCTAssertTrue(question.waitForExistence(timeout: 10)); question.tap()
        let simulator = app.buttons.containing(NSPredicate(format: "label CONTAINS %@", "Simulator")).firstMatch
        XCTAssertTrue(simulator.waitForExistence(timeout: 5)); simulator.tap()
        app.buttons["提交答案"].tap()
        let stopHelper = app.buttons["collaboration.stopHelper.helper-one"]
        XCTAssertTrue(stopHelper.waitForExistence(timeout: 5)); stopHelper.tap()
        let stop = app.buttons["collaboration.stop.conversation-collaboration"]
        reveal(stop, app); stop.tap()
        app.buttons.matching(identifier: "collaboration.stop.confirm").firstMatch.tap()
        let stopped = app.staticTexts["collaboration.status.conversation-collaboration"]
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "已停止"), object: stopped)], timeout: 8)
        let record: Record = try await control("fixture/record")
        XCTAssertEqual(record.helperActions.map { $0.payload.action }, ["approve", "answer", "stop_helper", "stop"])
        XCTAssertEqual(record.helperActions[0].payload.approval_id, "helper-approval")
        XCTAssertEqual(record.helperActions[0].payload.option_id, "allow-helper-once")
        XCTAssertEqual(record.helperActions[1].payload.answers, ["target": ["Simulator"]])
        XCTAssertNil(record.helperActions[1].payload.option_id)
        XCTAssertTrue(record.helperActions.allSatisfy { UUID(uuidString: $0.payload.operation_id) != nil })
    }

    func testPrivacyRevocationRejectsLateSnapshotsAndClearsResults() async throws {
        let app = try await launch(); try await openOrdinary(app); openActivity(app)
        XCTAssertTrue(app.staticTexts["Authoritative helper result for the selected native session"].waitForExistence(timeout: 8))
        let _: Empty = try await control("fixture/helpers/hold", method: "POST")
        struct Held: Decodable { let count: Int }
        var held: Held = try await control("fixture/helpers/held")
        for _ in 0..<50 where held.count == 0 {
            try await Task.sleep(for: .milliseconds(200)); held = try await control("fixture/helpers/held")
        }
        XCTAssertGreaterThan(held.count, 0)
        let _: Empty = try await control("fixture/privacy/mutation", method: "POST")
        app.buttons["collaboration.stop.conversation-collaboration"].tap()
        app.buttons.matching(identifier: "collaboration.stop.confirm").firstMatch.tap()
        XCTAssertTrue(app.staticTexts["collaboration.accessRevoked"].waitForExistence(timeout: 8))
        let _: Empty = try await control("fixture/helpers/release", method: "POST")
        try await Task.sleep(for: .seconds(1))
        XCTAssertTrue(app.staticTexts["collaboration.accessRevoked"].exists)
        XCTAssertFalse(app.staticTexts["Authoritative helper result for the selected native session"].exists)
        XCTAssertFalse(app.buttons["collaboration.approval.helper-one"].exists)
    }

    func testSavedProfileIsPreferenceOnlyAndStillNeedsConfirmation() async throws {
        let app = try await launch(); try await openOrdinary(app)
        openAuthorization(app)
        let allow = app.buttons["collaboration.authorize"]
        XCTAssertTrue(allow.waitForExistence(timeout: 12)); waitEnabled(allow)
        let profile = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "collaboration.profile.")).firstMatch
        profile.tap()
        let save = app.buttons["collaboration.profile.save"]
        reveal(save, app); save.tap()
        let saved = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "配置偏好已保存在目标电脑")).firstMatch
        XCTAssertTrue(saved.waitForExistence(timeout: 6))
        var record: Record = try await control("fixture/record")
        XCTAssertTrue(record.runRequests.isEmpty); XCTAssertTrue(record.helperActions.isEmpty)
        app.navigationBars.buttons.element(boundBy: 0).tap()
        app.buttons["取消"].tap()
        openAuthorization(app)
        let profiles = app.buttons["使用已保存配置偏好"]
        XCTAssertTrue(profiles.waitForExistence(timeout: 8)); profiles.tap()
        let choice = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "collaboration.savedProfile.")).firstMatch
        XCTAssertTrue(choice.waitForExistence(timeout: 5)); choice.tap()
        app.buttons["取消"].tap()
        try await send("Saved preference is not a grant", app, count: 1)
        record = try await control("fixture/record")
        XCTAssertNil(record.runRequests[0].collaboration)
    }

    private func assertCurrentRoutes(_ record: Record) {
        XCTAssertFalse(record.requests.contains { $0.endpoint.hasPrefix("/api/teams") || $0.endpoint.hasPrefix("/api/team-") }, "No removed API may be requested")
    }

    private func launch(modelsUnavailable: Bool = false) async throws -> XCUIApplication {
        let _: Empty = try await control("fixture/reset", method: "POST")
        if modelsUnavailable {
            let _: Empty = try await control("fixture/models/unavailable", method: "POST")
        }
        let fixture: Fixture = try await control("fixture")
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = fixture.address + "#pair=" + fixture.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 15))
        return app
    }

    private func openOrdinary(_ app: XCUIApplication) async throws {
        app.buttons["home.sessions"].tap()
        let row = app.buttons["sessions.row.codex:ordinary-codex"]
        XCTAssertTrue(row.waitForExistence(timeout: 10)); row.tap()
        XCTAssertTrue(app.staticTexts["Normal native conversation remains the main path"].waitForExistence(timeout: 8))
    }
    private func assertFeatureBar(_ app: XCUIApplication, enabled: Bool) {
        let bar = app.buttons["conversation.helpers"]
        XCTAssertTrue(bar.waitForExistence(timeout: 8))
        XCTAssertTrue(bar.isHittable, "Smart Teams is a first-class visible composer feature, not hidden in a menu")
        XCTAssertTrue(bar.label.contains("智能团队"))
        XCTAssertTrue(bar.label.contains(enabled ? "协作设置" : "启用协作"))
        XCTAssertEqual(bar.value as? String, "当前 AI 主导，按需协作")
        XCTAssertGreaterThanOrEqual(bar.frame.width, app.frame.width - 32)
        XCTAssertGreaterThanOrEqual(bar.frame.height, 50)
        XCTAssertLessThanOrEqual(bar.frame.height, 64)
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        XCTAssertLessThan(bar.frame.maxY, composer.frame.minY + 1, "Feature bar belongs directly above the composer")
    }
    private func capture(_ name: String, _ app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name; attachment.lifetime = .keepAlways
        add(attachment)
    }
    private func openAuthorization(_ app: XCUIApplication) {
        let bar = app.buttons["conversation.helpers"]
        XCTAssertTrue(bar.waitForExistence(timeout: 8)); bar.tap()
    }
    private func openActivity(_ app: XCUIApplication) {
        let activity = app.buttons["collaboration.activity"]
        XCTAssertTrue(activity.waitForExistence(timeout: 10))
        XCTAssertTrue(activity.isHittable)
        activity.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        XCTAssertTrue(app.navigationBars["智能团队动态"].waitForExistence(timeout: 5))
    }
    private func send(_ text: String, _ app: XCUIApplication, count: Int) async throws {
        let composer = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == %@ AND (elementType == %d OR elementType == %d)", "conversation.composer", XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue)).firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 8)); composer.tap(); composer.typeText(text)
        let send = app.buttons["conversation.send"]
        waitEnabled(send); send.tap()
        var record: Record = try await control("fixture/record")
        for _ in 0..<40 where record.runRequests.count < count {
            try await Task.sleep(for: .milliseconds(200)); record = try await control("fixture/record")
        }
        XCTAssertEqual(record.runRequests.count, count)
        XCTAssertTrue(app.buttons["conversation.send"].waitForExistence(timeout: 8))
    }
    private func choose(_ identifier: String, _ id: String, _ app: XCUIApplication) {
        let picker = app.buttons[identifier]; reveal(picker, app); picker.tap()
        let option = app.buttons["\(identifier).\(id)"]
        reveal(option, app); option.tap()
    }
    private func reveal(_ element: XCUIElement, _ app: XCUIApplication) {
        for _ in 0..<10 {
            if element.exists && element.isHittable && element.frame.maxY < app.frame.maxY - 60 { return }
            app.swipeUp()
        }
        XCTAssertTrue(element.waitForExistence(timeout: 5))
    }
    private func waitEnabled(_ element: XCUIElement) {
        expectation(for: NSPredicate(format: "exists == true AND enabled == true"), evaluatedWith: element)
        waitForExpectations(timeout: 12)
    }
    private func control<T: Decodable>(_ path: String, method: String = "GET", body: [String: String]? = nil) async throws -> T {
        var request = URLRequest(url: URL(string: "http://127.0.0.1:19745/" + path)!)
        request.httpMethod = method
        if let body {
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await URLSession.shared.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return try JSONDecoder().decode(T.self, from: data)
    }
}
