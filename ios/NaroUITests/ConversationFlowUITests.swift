import XCTest

@MainActor
final class ConversationFlowUITests: XCTestCase {
    private struct Device: Decodable {
        let address: String
        let code: String
    }

    private struct Run: Decodable {
        let id: String
        let conversation_id: String?
        let session_id: String?
        let project_id: String?

        var rowID: String {
            if let conversation = [conversation_id, session_id].compactMap({ $0 }).first(where: { !$0.isEmpty }) {
                return "sessions.row.conv:" + conversation
            }
            return "sessions.row.run:" + id
        }

        var groupID: String {
            if let project_id, !project_id.isEmpty { return "sessions.group.project:" + project_id }
            return "sessions.group.folder:"
        }
    }
    private struct Empty: Decodable {}

    override func setUp() { continueAfterFailure = false }

    func testTeamMasterAndOrgChartSwipeRoundTrip() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("team-member/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("team-member/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let sidebarRow = app.buttons["sessions.row.conv:team-fixture-master"]
        XCTAssertTrue(sidebarRow.waitForExistence(timeout: 8))
        sidebarRow.tap()

        let switcher = app.segmentedControls["team.switcher"]
        let masterTab = switcher.buttons["team.tab.master"]
        let orgTab = switcher.buttons["team.tab.org"]
        let report = app.buttons.containing(NSPredicate(format: "label CONTAINS %@", "Simulator build")).firstMatch
        let evidence = app.staticTexts["Build evidence"]
        XCTAssertTrue(report.waitForExistence(timeout: 8))
        XCTAssertTrue(masterTab.isSelected)
        XCTAssertFalse(evidence.exists)

        let reportCenter = report.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        reportCenter.press(forDuration: 0.03, thenDragTo: reportCenter.withOffset(CGVector(dx: -40, dy: 0)),
                           withVelocity: .slow, thenHoldForDuration: 0.25)
        XCTAssertTrue(masterTab.isSelected)
        XCTAssertFalse(evidence.exists)

        reportCenter.press(forDuration: 0.03, thenDragTo: reportCenter.withOffset(CGVector(dx: -145, dy: 0)),
                           withVelocity: .slow, thenHoldForDuration: 0.25)
        let task = app.buttons["team.org.task.task-latest"]
        XCTAssertTrue(task.waitForExistence(timeout: 8))
        XCTAssertTrue(orgTab.isSelected)
        XCTAssertFalse(sidebarRow.exists)

        let taskCenter = task.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        taskCenter.press(forDuration: 0.03, thenDragTo: taskCenter.withOffset(CGVector(dx: 145, dy: 0)),
                         withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(report.waitForExistence(timeout: 8))
        XCTAssertTrue(masterTab.isSelected)
        XCTAssertFalse(app.buttons["team.taskDetail.close"].exists)
        XCTAssertFalse(evidence.exists, "Swiping from the report must leave it collapsed")
        XCTAssertFalse(sidebarRow.exists)

        let transcript = app.scrollViews["conversation.transcript"]
        let message = transcript.staticTexts["Start the team"]
        XCTAssertTrue(message.isHittable)
        let messageCenter = message.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        messageCenter.press(forDuration: 0.03, thenDragTo: messageCenter.withOffset(CGVector(dx: -145, dy: 0)),
                            withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(orgTab.isSelected, "Unselected message text should allow swiping to the chart")
        masterTab.tap()
        XCTAssertTrue(masterTab.isSelected)

        let content = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5))
        content.press(forDuration: 0.03, thenDragTo: content.withOffset(CGVector(dx: 180, dy: 0)),
                      withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(sidebarRow.waitForExistence(timeout: 8))
    }

    func testTeamMemberLocatesReusedTaskAndHandlesActions() async throws {
        struct Action: Decodable {
            let action: String
            let dispatch_id: String
            let message: String?
            let approval_id: String?
            let allow: Bool?
            let question_id: String?
            let answers: [String: [String]]?
            let delete_branch: Bool?
        }

        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("team-member/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("team-member/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = [
            "-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired",
            "-naro.ios.effort-display", "text",
        ]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let master = app.buttons["sessions.row.conv:team-fixture-master"]
        XCTAssertTrue(master.waitForExistence(timeout: 8))
        XCTAssertFalse(app.buttons["sessions.row.conv:team-fixture-member"].exists)
        master.tap()

        let report = app.buttons.containing(NSPredicate(format: "label CONTAINS %@", "Simulator build")).firstMatch
        XCTAssertTrue(report.waitForExistence(timeout: 8))
        let evidence = app.staticTexts["Build evidence"]
        XCTAssertFalse(evidence.exists)
        report.tap()
        XCTAssertTrue(evidence.waitForExistence(timeout: 8))
        report.tap()
        XCTAssertTrue(evidence.waitForNonExistence(timeout: 8))

        let switcher = app.segmentedControls["team.switcher"]
        XCTAssertTrue(switcher.waitForExistence(timeout: 8))
        XCTAssertTrue((44...48).contains(switcher.frame.height), "Native switcher height: \(switcher.frame.height)")
        let masterTab = switcher.buttons["team.tab.master"]
        let org = switcher.buttons["team.tab.org"]
        XCTAssertTrue(masterTab.isSelected)
        XCTAssertTrue(masterTab.label.contains("Master"))
        XCTAssertTrue(org.label.hasPrefix("团队架构, "))
        org.tap()
        XCTAssertTrue(org.isSelected)
        masterTab.tap()
        XCTAssertTrue(masterTab.isSelected)
        org.tap()
        let earlierTask = app.buttons["team.org.task.task-older"]
        XCTAssertTrue(earlierTask.waitForExistence(timeout: 8))
        earlierTask.tap()
        let locate = app.buttons["team.taskDetail.locate"]
        XCTAssertTrue(locate.waitForExistence(timeout: 8))
        XCTAssertTrue(locate.isEnabled)
        locate.tap()

        let back = app.buttons["team.member.back"]
        XCTAssertTrue(back.waitForExistence(timeout: 10))
        let firstHandoff = app.buttons.containing(NSPredicate(format: "label CONTAINS %@", "First handoff")).firstMatch
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true"), object: firstHandoff
        )], timeout: 10)
        XCTAssertTrue(firstHandoff.label.contains("Master 派发任务"))
        XCTAssertFalse(firstHandoff.label.contains("task-older"))
        let checklist = app.staticTexts["Delivery checklist"]
        XCTAssertFalse(checklist.exists)
        firstHandoff.tap()
        XCTAssertTrue(checklist.waitForExistence(timeout: 8))
        firstHandoff.tap()
        XCTAssertTrue(checklist.waitForNonExistence(timeout: 8))

        let memberActions = app.buttons["team.member.actions"]
        memberActions.tap()
        app.buttons["team.member.diff"].tap()
        XCTAssertTrue(app.staticTexts["Builder.swift"].waitForExistence(timeout: 8))
        XCTAssertTrue(app.staticTexts["+struct Builder {}"].exists)
        app.buttons["关闭"].firstMatch.tap()

        memberActions.tap()
        app.buttons["team.member.rework"].tap()
        let submit = app.buttons["team.member.rework.submit"]
        XCTAssertTrue(submit.waitForExistence(timeout: 8))
        submit.tap()
        XCTAssertTrue(submit.waitForNonExistence(timeout: 8))

        let composer = app.textFields["conversation.composer"]
        XCTAssertTrue(composer.waitForExistence(timeout: 8))
        composer.tap()
        composer.typeText("Check the build")
        let send = app.buttons["conversation.send"]
        XCTAssertTrue(send.isEnabled)
        send.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "value != %@", "Check the build"), object: composer
        )], timeout: 8)

        let allow = app.buttons["允许一次"]
        XCTAssertTrue(allow.waitForExistence(timeout: 8))
        allow.tap()
        let choice = app.buttons["Simulator"]
        XCTAssertTrue(choice.waitForExistence(timeout: 8))
        choice.tap()
        app.buttons["提交答案"].tap()
        let streamedReply = app.staticTexts.containing(NSPredicate(
            format: "label CONTAINS %@", "with the selected target."
        )).firstMatch
        XCTAssertTrue(streamedReply.waitForExistence(timeout: 8))
        let stop = app.buttons["conversation.stop"]
        XCTAssertTrue(stop.waitForExistence(timeout: 8))
        stop.tap()
        XCTAssertTrue(stop.waitForNonExistence(timeout: 8))

        memberActions.tap()
        let merge = app.buttons["team.member.merge"]
        XCTAssertTrue(merge.waitForExistence(timeout: 8))
        merge.tap()
        let merged = app.staticTexts["分支已合并"]
        XCTAssertTrue(merged.waitForExistence(timeout: 8))
        memberActions.tap()
        app.buttons["team.member.cleanup"].tap()
        let confirmCleanup = app.buttons["删除 Worktree 和分支"]
        XCTAssertTrue(confirmCleanup.waitForExistence(timeout: 8))
        let beforeConfirmation: [Action] = try await control("team-member/actions")
        XCTAssertEqual(beforeConfirmation.last?.action, "merge_worktree")
        confirmCleanup.tap()
        XCTAssertTrue(app.staticTexts["team.member.branch"].waitForNonExistence(timeout: 8))

        let actions: [Action] = try await control("team-member/actions")
        XCTAssertEqual(actions.map(\.action), [
            "worktree_diff", "reject_member", "send_message", "approve", "answer_question",
            "stop_worker", "merge_worktree", "cleanup_worktree",
        ])
        XCTAssertEqual(Set(actions.map(\.dispatch_id)), ["dispatch-reused"])
        XCTAssertEqual(actions[1].message, "用户未填写具体修改意见，请重新与用户确认需求。")
        XCTAssertEqual(actions[2].message, "Check the build")
        XCTAssertEqual(actions[3].approval_id, "member-approval")
        XCTAssertEqual(actions[3].allow, true)
        XCTAssertEqual(actions[4].question_id, "member-question")
        XCTAssertEqual(actions[4].answers, ["target": ["Simulator"]])
        XCTAssertEqual(actions.last?.delete_branch, true)
        back.tap()
        XCTAssertTrue(earlierTask.waitForExistence(timeout: 8))
        app.buttons["team.org.role.builder"].tap()
        XCTAssertTrue(back.waitForExistence(timeout: 8))
        let latestHandoff = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Second handoff")).firstMatch
        XCTAssertTrue(latestHandoff.waitForExistence(timeout: 8))
    }

    func testTeamLegacyMemberShowsArchivedDeliveryAndSupportsEdgePop() async throws {
        let app = try await openLegacyTeamMember(mode: "expired")
        XCTAssertTrue(app.staticTexts["Build the second feature"].waitForExistence(timeout: 8))
        XCTAssertTrue(app.staticTexts["Implement and verify the archived feature"].exists)
        XCTAssertTrue(app.staticTexts["Archived delivery verified"].exists)
        XCTAssertTrue(app.staticTexts["Archived build output"].exists)
        XCTAssertTrue(app.staticTexts["Sources/ArchivedFeature.swift"].exists)
        XCTAssertTrue(app.staticTexts["该历史派发未保存独立会话记录，以上为已记录的交付内容"].exists)
        let reads: Int = try await control("team-member/snapshot-reads")
        XCTAssertEqual(reads, 1)

        let back = app.buttons["team.member.back"]
        let edge = app.coordinate(withNormalizedOffset: CGVector(dx: 0.005, dy: 0.45))
        let right = app.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.45))
        edge.press(forDuration: 0.03, thenDragTo: right, withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(back.waitForNonExistence(timeout: 8))
        let member = app.buttons["team.org.role.builder"]
        XCTAssertTrue(member.isHittable)
        let sidebarRow = app.buttons["sessions.row.conv:team-fixture-master"]
        let detail = app.buttons["team.taskDetail.close"]
        let switcher = app.segmentedControls["team.switcher"]
        let masterTab = switcher.buttons["team.tab.master"]
        let orgTab = switcher.buttons["team.tab.org"]
        let task = app.buttons["team.org.task.task-latest"]
        XCTAssertTrue(task.isHittable)

        let taskCenter = task.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        taskCenter.press(forDuration: 0.03, thenDragTo: taskCenter.withOffset(CGVector(dx: 40, dy: 0)),
                         withVelocity: .slow, thenHoldForDuration: 0.25)
        XCTAssertTrue(orgTab.isSelected, "A short horizontal drag should stay on the team chart")
        XCTAssertFalse(detail.exists)
        XCTAssertFalse(back.exists)
        XCTAssertFalse(sidebarRow.exists)

        taskCenter.press(forDuration: 0.03, thenDragTo: taskCenter.withOffset(CGVector(dx: 145, dy: 0)),
                         withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(masterTab.isSelected)
        XCTAssertFalse(detail.exists)
        XCTAssertFalse(back.exists)
        XCTAssertFalse(sidebarRow.exists)

        orgTab.tap()
        let roleCenter = member.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        roleCenter.press(forDuration: 0.03, thenDragTo: roleCenter.withOffset(CGVector(dx: 145, dy: 0)),
                         withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(masterTab.isSelected)
        XCTAssertFalse(back.exists)
        XCTAssertFalse(sidebarRow.exists)

        orgTab.tap()
        app.scrollViews["team.orgChart"].swipeDown(velocity: .slow)
        XCTAssertTrue(orgTab.isSelected)
        XCTAssertFalse(detail.exists)
        XCTAssertFalse(sidebarRow.exists)
        task.tap()
        XCTAssertTrue(detail.waitForExistence(timeout: 5))
        detail.tap()
        XCTAssertTrue(detail.waitForNonExistence(timeout: 5))
        masterTab.tap()

        let transcript = app.scrollViews["conversation.transcript"]
        XCTAssertTrue(transcript.isHittable)
        let content = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.5))
        content.press(forDuration: 0.03, thenDragTo: content.withOffset(CGVector(dx: 180, dy: 0)),
                      withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(sidebarRow.waitForExistence(timeout: 8))
    }

    func testTeamLegacyMemberRecoversRecentRunSnapshotAndSwipesBackFromTranscript() async throws {
        let app = try await openLegacyTeamMember(mode: "recent")
        let transcript = app.scrollViews["conversation.transcript"]
        let instruction = transcript.buttons.containing(NSPredicate(format: "label CONTAINS %@", "Master 追加指令")).firstMatch
        let instructionBody = app.staticTexts["Recovered instructions"]
        let reply = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Recovered member reply")).firstMatch
        let back = app.buttons["team.member.back"]
        let sidebarRow = app.buttons["sessions.row.conv:team-fixture-master"]
        XCTAssertTrue(instruction.waitForExistence(timeout: 8))
        XCTAssertTrue(reply.waitForExistence(timeout: 8))
        XCTAssertTrue(instruction.isHittable)
        XCTAssertFalse(instruction.label.contains("naro_worker_done"))
        XCTAssertFalse(instructionBody.exists)
        let reads: Int = try await control("team-member/snapshot-reads")
        XCTAssertEqual(reads, 1)

        let center = instruction.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        XCTAssertGreaterThan(center.screenPoint.x, transcript.frame.minX + transcript.frame.width * 0.35)
        center.press(forDuration: 0.03, thenDragTo: center.withOffset(CGVector(dx: 40, dy: 0)),
                     withVelocity: .slow, thenHoldForDuration: 0.25)
        XCTAssertTrue(back.isHittable)
        XCTAssertFalse(instructionBody.exists, "A short drag must leave the directive collapsed")
        XCTAssertFalse(sidebarRow.exists)

        center.press(forDuration: 0.03, thenDragTo: center.withOffset(CGVector(dx: 145, dy: 0)),
                     withVelocity: .fast, thenHoldForDuration: 0)
        XCTAssertTrue(back.waitForNonExistence(timeout: 8))
        let orgTab = app.segmentedControls["team.switcher"].buttons["team.tab.org"]
        let member = app.buttons["team.org.role.builder"]
        XCTAssertTrue(member.waitForExistence(timeout: 8))
        XCTAssertTrue(orgTab.isSelected)
        XCTAssertFalse(sidebarRow.exists)

        member.tap()
        XCTAssertTrue(back.waitForExistence(timeout: 8))
        XCTAssertTrue(instruction.waitForExistence(timeout: 8))
        XCTAssertFalse(instructionBody.exists)
        instruction.tap()
        XCTAssertTrue(instructionBody.waitForExistence(timeout: 8))
        XCTAssertFalse(app.staticTexts["Archived delivery verified"].exists)
    }

    func testTeamPlanApprovalAndSwitcherInBothAppearances() async throws {
        struct PlanAction: Decodable {
            let action: String
            let plan_id: String
        }

        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        addTeardownBlock {
            let _: Empty = try await self.control("team-member/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code

        for appearance in ["light", "dark"] {
            let _: Empty = try await control("team-member/enable?plan=1&dense-master=1", method: "POST")
            app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired",
                                   "-naro.ios.appearance", appearance]
            app.launch()
            let sidebar = app.buttons["home.sessions"]
            XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
            sidebar.tap()
            let master = app.buttons["sessions.row.conv:team-fixture-master"]
            XCTAssertTrue(master.waitForExistence(timeout: 8))
            master.tap()

            let switcher = app.segmentedControls["team.switcher"]
            XCTAssertTrue(switcher.waitForExistence(timeout: 8))
            XCTAssertTrue((44...48).contains(switcher.frame.height), "Native switcher height: \(switcher.frame.height)")
            let masterTab = switcher.buttons["team.tab.master"]
            let org = switcher.buttons["team.tab.org"]
            XCTAssertTrue(masterTab.label.contains("待审批"))
            XCTAssertEqual(org.label, "团队架构, 待处理 1")
            let approve = app.buttons["conversation.teamPlan.approve"]
            let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
            XCTAssertTrue(approve.waitForExistence(timeout: 8))
            XCTAssertTrue(composer.isHittable)
            masterTab.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
                .press(forDuration: 0.1, thenDragTo: org.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)))
            XCTAssertTrue(org.isSelected)
            XCTAssertTrue(app.scrollViews["team.orgChart"].exists)
            capture("team-chart-hides-composer-and-plan-\(appearance)", in: app)
            XCTAssertTrue(!approve.isHittable || !approve.isEnabled)
            XCTAssertTrue(!composer.isHittable || !composer.isEnabled)
            masterTab.tap()
            XCTAssertTrue(masterTab.isSelected)

            XCTAssertTrue(approve.isHittable)
            XCTAssertTrue(composer.isHittable)
            XCTAssertEqual(approve.label, "确认开工")
            XCTAssertTrue(approve.isEnabled)
            capture("team-plan-approval-\(appearance)", in: app)
            approve.tap()
            XCTAssertFalse(approve.isEnabled)
            capture("team-plan-approval-disabled-\(appearance)", in: app)
            let actions: [PlanAction] = try await control("team-member/actions")
            XCTAssertEqual(actions.map(\.action), ["approve_plan"])
            XCTAssertEqual(actions.map(\.plan_id), ["team-fixture-plan"])
            let _: Empty = try await control("team-member/finish-plan-approval", method: "POST")
            XCTAssertTrue(approve.waitForNonExistence(timeout: 8))
            XCTAssertEqual(masterTab.label, "Master")
            XCTAssertEqual(org.label, "团队架构, 已完成")

            let transcript = app.scrollViews["conversation.transcript"]
            let review = transcript.staticTexts.containing(NSPredicate(
                format: "label BEGINSWITH %@", "Master review notes."
            )).firstMatch
            XCTAssertTrue(review.waitForExistence(timeout: 8))
            let upper = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35))
            let lower = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.65))
            lower.press(forDuration: 0.1, thenDragTo: upper, withVelocity: .slow, thenHoldForDuration: 0.2)
            XCTAssertLessThan(review.frame.minY, switcher.frame.minY)
            XCTAssertGreaterThan(review.frame.maxY, switcher.frame.maxY)
            capture("team-switcher-over-transcript-\(appearance)", in: app)
            let reviewPosition = review.frame.minY
            for _ in 0..<2 {
                org.tap()
                XCTAssertTrue(org.isSelected)
                masterTab.tap()
                XCTAssertTrue(masterTab.isSelected)
                XCTAssertEqual(review.frame.minY, reviewPosition, accuracy: 2)
            }
            app.terminate()
        }
    }

    private func openLegacyTeamMember(mode: String) async throws -> XCUIApplication {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("team-member/enable?legacy=\(mode)", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("team-member/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let master = app.buttons["sessions.row.conv:team-fixture-master"]
        XCTAssertTrue(master.waitForExistence(timeout: 8))
        master.tap()
        let org = app.segmentedControls["team.switcher"].buttons["team.tab.org"]
        XCTAssertTrue(org.waitForExistence(timeout: 8))
        org.tap()
        let member = app.buttons["team.org.role.builder"]
        XCTAssertTrue(member.waitForExistence(timeout: 8))
        member.tap()
        XCTAssertTrue(app.buttons["team.member.back"].waitForExistence(timeout: 8))
        return app
    }

    func testLinkedSessionAppearsOnceAmongAllEngines() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("sessions/linked-fixture/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("sessions/linked-fixture/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let original = app.buttons["sessions.row.codex:d637f227-050d-484d-bfa7-d43678be869a"]
        XCTAssertTrue(original.waitForExistence(timeout: 8))
        await expectText("正在运行", in: original)
        XCTAssertTrue(app.buttons["sessions.row.claude:independent-claude-fixture"].exists)
        XCTAssertFalse(app.buttons["sessions.row.claude:native-claude-fixture"].exists)
        XCTAssertFalse(app.buttons["sessions.row.run:active-fixture"].exists)
    }

    func testRunningIndicatorFollowsProjectExpansion() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        let run: Run = try await control("run", method: "POST")
        sidebar.tap()
        let row = showSessionRow(run, in: app)
        await expectText("正在运行", in: row)
        let project = app.buttons[run.groupID]
        project.tap()
        await expectText("已折叠 · 正在运行", in: project)
        XCTAssertFalse(row.exists)
        project.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        await expectText("正在运行", in: row)
        capture("running-project-session", in: app)

        row.tap()
        let stop = app.buttons["conversation.stop"]
        XCTAssertTrue(stop.waitForExistence(timeout: 8))
        let elapsed = app.staticTexts["conversation.elapsed"]
        XCTAssertTrue(elapsed.waitForExistence(timeout: 8))
        let initialTime = elapsed.label
        XCTAssertTrue(initialTime.hasPrefix("已运行"))
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "label != %@", initialTime), object: elapsed
        )], timeout: 5)
        capture("main-conversation-elapsed", in: app)
        stop.tap()
        XCTAssertTrue(stop.waitForNonExistence(timeout: 10))
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "label BEGINSWITH %@", "用时"), object: elapsed
        )], timeout: 5)
        sidebar.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "NOT (value CONTAINS %@)", "正在运行"), object: row
        )], timeout: 12)
    }

    func testSidebarMarksUnreadReplyAndErrorUntilOpened() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("history/long", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("history/long/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let row = app.buttons["sessions.row.codex:d637f227-050d-484d-bfa7-d43678be869a"]
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        row.tap()
        let transcript = app.scrollViews["conversation.transcript"]
        let previous = transcript.staticTexts["Latest reply 36"].firstMatch
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true"), object: previous
        )], timeout: 10)
        transcript.swipeDown(velocity: .slow)
        transcript.swipeDown(velocity: .slow)
        XCTAssertTrue(app.buttons["滚动到底部"].waitForExistence(timeout: 5))
        XCTAssertFalse(previous.isHittable)
        sidebar.tap()

        let _: Run = try await control("run/attention-reply", method: "POST")
        await expectText("未读回复", in: row)
        row.tap()
        let reply = transcript.staticTexts["Model model-two confirmed"].firstMatch
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true"), object: reply
        )], timeout: 10)
        sidebar.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "NOT (value CONTAINS %@)", "未读回复"), object: row
        )], timeout: 8)

        let _: Run = try await control("run/attention-error", method: "POST")
        await expectText("会话出错", in: row)
        capture("unread-conversation-error", in: app)
        row.tap()
        XCTAssertTrue(app.staticTexts["conversation.runError"].waitForExistence(timeout: 8))
        sidebar.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        XCTAssertFalse((row.value as? String ?? "").contains("会话出错"))
    }

    func testUnreadReplyClearsWhenThePreviouslySelectedRunExpires() async throws {
        let device: Device
        do { device = try await control("attention/expired", method: "POST") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        addTeardownBlock {
            let _: Empty = try await self.control("history/release", method: "POST")
            let _: Empty = try await self.control("attention/expired/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let row = app.buttons["sessions.row.conv:expired-attention"]
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        row.tap()
        XCTAssertTrue(app.staticTexts["Read the saved reply"].waitForExistence(timeout: 8))
        sidebar.tap()
        let _: Empty = try await control("history/hold", method: "POST")
        let _: Empty = try await control("attention/expired/publish", method: "POST")
        await expectText("未读回复", in: row)
        row.tap()
        var received = false
        for _ in 0..<20 {
            received = try await control("attention/expired/received")
            if received { break }
            try await Task.sleep(for: .milliseconds(400))
        }
        XCTAssertTrue(received, "Opening the conversation sends its receipt while history is still loading")
        XCTAssertFalse(app.staticTexts["Saved reply after run expiry"].exists)
        let _: Empty = try await control("history/release", method: "POST")
        XCTAssertTrue(app.staticTexts["Saved reply after run expiry"].waitForExistence(timeout: 8))
        sidebar.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "NOT (value CONTAINS %@)", "未读回复"), object: row
        )], timeout: 8)
    }

    func testAgentActivityOpensListAndConversation() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession("d637f227-050d-484d-bfa7-d43678be869a", provider: "codex", in: app)

        let pill = app.buttons["conversation.agents"]
        XCTAssertTrue(pill.waitForExistence(timeout: 8))
        XCTAssertEqual(pill.label, "2 个智能体")
        capture("01-agent-pill", in: app)
        let spawn = app.buttons["conversation.agentActivity.spawn"].firstMatch
        XCTAssertTrue(spawn.waitForExistence(timeout: 5))
        for _ in 0..<3 where !spawn.isHittable { app.swipeDown() }
        XCTAssertTrue(spawn.isHittable)
        spawn.tap()
        let search = app.buttons["conversation.agent.agent-search"]
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        capture("02-agent-list", in: app)
        search.tap()
        let title = app.staticTexts["conversation.agentDetailTitle"]
        XCTAssertTrue(title.waitForExistence(timeout: 5))
        XCTAssertEqual(title.label, "search")
        XCTAssertEqual(app.staticTexts["conversation.agentDetailStatus"].label, "已完成")
        XCTAssertTrue(app.staticTexts["The child found the relevant files."].waitForExistence(timeout: 8))
        capture("03-agent-conversation", in: app)
        app.buttons["关闭"].tap()

        let run: Run = try await control("run", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = showSessionRow(run, in: app)
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        running.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == true && label == %@", "3 个智能体"),
            object: pill)], timeout: 8)
        pill.tap()
        let live = app.buttons["conversation.agent.agent-tests"]
        XCTAssertTrue(live.waitForExistence(timeout: 5))
        XCTAssertTrue(live.label.contains("正在处理"))
        live.tap()
        XCTAssertTrue(title.waitForExistence(timeout: 5))
        XCTAssertEqual(app.staticTexts["conversation.agentDetailStatus"].label, "正在处理")
        app.buttons["关闭"].tap()
        app.buttons["conversation.stop"].tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"),
            object: app.buttons["conversation.stop"])], timeout: 10)
    }

    func testLongFencedReplyKeepsRendererAndRemainsInteractive() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        let run: Run = try await control("run/long-code", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = showSessionRow(run, in: app)
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        running.tap()
        let transcript = app.scrollViews["conversation.transcript"]
        let copy = app.buttons["conversation.codeCopy"].firstMatch
        XCTAssertTrue(copy.waitForExistence(timeout: 10))
        let messageCopy = try XCTUnwrap(app.buttons.matching(identifier: "conversation.messageCopy")
            .allElementsBoundByIndex.last(where: \.isHittable))
        messageCopy.tap()
        XCTAssertEqual(messageCopy.label, "已复制")
        XCTAssertEqual(copy.label, "复制")
        try await Task.sleep(for: .milliseconds(1500))
        messageCopy.tap()
        try await Task.sleep(for: .milliseconds(1600))
        XCTAssertEqual(messageCopy.label, "已复制", "A second tap restarts the confirmation timer")
        XCTAssertTrue(messageCopy.wait(for: \.label, toEqual: "复制", timeout: 3))
        let _: Empty = try await control("long-code/stage/1", method: "POST")
        try await waitForLongCodeStage(1)
        for _ in 0..<8 where !copy.isHittable { transcript.swipeDown(velocity: .fast) }
        XCTAssertTrue(copy.isHittable)
        capture("long-code-before-structural-snapshot", in: app)
        let toolbarY = copy.frame.midY
        let tappedAt = ContinuousClock.now
        copy.tap()
        XCTAssertEqual(copy.label, "已复制")
        let _: Empty = try await control("long-code/stage/2", method: "POST")
        try await waitForLongCodeStage(2)
        // Wait for the host's structural snapshot, not merely its text deltas.
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(copy.exists, "A structural snapshot must keep the live code renderer")
        if ContinuousClock.now - tappedAt < .seconds(2) {
            XCTAssertEqual(copy.label, "已复制", "A snapshot must preserve the active confirmation")
        }
        XCTAssertTrue(copy.wait(for: \.label, toEqual: "复制", timeout: 4))
        // One newly inserted, collapsed work row legitimately moves the code down.
        // It must not reset the reader to the top/bottom of this very tall reply.
        let toolbarAfterWork = copy.frame.midY
        XCTAssertGreaterThanOrEqual(toolbarAfterWork, toolbarY - 3)
        XCTAssertLessThanOrEqual(toolbarAfterWork - toolbarY, 60)
        capture("long-code-after-structural-snapshot", in: app)

        let _: Empty = try await control("long-code/stage/3", method: "POST")
        // The model picker must remain usable while another large burst is streaming.
        let picker = app.buttons["conversation.models"]
        XCTAssertTrue(picker.isHittable)
        picker.tap()
        openModelDropdown(in: app)
        XCTAssertTrue(app.buttons["conversation.model.model-two"].waitForExistence(timeout: 5))
        app.buttons["conversation.model.model-two"].tap()
        picker.tap()
        try await waitForLongCodeStage(3)
        XCTAssertTrue(copy.exists)
        XCTAssertEqual(copy.frame.midY, toolbarAfterWork, accuracy: 3, "More text must not pull the reader to the bottom")
        capture("long-code-streaming-manual-scroll", in: app)
        let _: Empty = try await control("long-code/stage/4", method: "POST")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"),
            object: app.buttons["conversation.stop"])], timeout: 10)
        XCTAssertTrue(app.textFields["conversation.composer"].isHittable)
    }

    func testSlowManualDragDuringStreamingStaysAtReadingPosition() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        let run: Run = try await control("run/long-code", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = showSessionRow(run, in: app)
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        running.tap()
        let copy = app.buttons["conversation.codeCopy"].firstMatch
        XCTAssertTrue(copy.waitForExistence(timeout: 10))
        let _: Empty = try await control("long-code/stage/1", method: "POST")
        try await waitForLongCodeStage(1)
        try await Task.sleep(for: .milliseconds(500))
        let transcript = app.scrollViews["conversation.transcript"]
        let jump = app.buttons["滚动到底部"]
        let activity = transcript.staticTexts["conversation.activity"]
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: activity)], timeout: 5)
        XCTAssertFalse(jump.exists)
        let before = copy.frame.midY
        let _: Empty = try await control("long-code/slow", method: "POST")
        // Begin emitting after touch-down, not while XCTest is resolving the
        // gesture coordinates. That pre-touch growth legitimately follows latest
        // and must not be counted as motion against the reader's gesture.
        let _: Empty = try await control("long-code/stage/3?delay_ms=1500", method: "POST")
        let start = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        // Leave room for UIKit's pan-recognition slop while keeping every frame's
        // movement well below the old 6-point per-update detection threshold.
        let end = start.withOffset(CGVector(dx: 0, dy: 180))
        start.press(forDuration: 0.05, thenDragTo: end, withVelocity: 60, thenHoldForDuration: 0.1)
        let after = copy.frame.midY
        // UIKit subtracts pan-recognition slop (which varies under simulator
        // load); assert direction and a bounded distance, not an exact drag gain.
        XCTAssertGreaterThan(after - before, 5, "The viewport must follow a slow upward-reading gesture, not streaming text")
        XCTAssertLessThan(after - before, 230, "A short drag must not fling to an unrelated history position")
        print("Slow manual drag moved the reading anchor by \(after - before) points")
        XCTAssertTrue(jump.waitForExistence(timeout: 3))
        var samples = [after]
        for _ in 0..<12 {
            try await Task.sleep(for: .milliseconds(350))
            samples.append(copy.frame.midY)
        }
        XCTAssertLessThanOrEqual(samples.max()! - samples.min()!, 3,
            "After release, new text must not repeatedly pull the reading position: \(samples)")
        capture("slow-manual-drag-while-streaming", in: app)
        jump.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: activity)], timeout: 5)
        XCTAssertTrue(jump.waitForNonExistence(timeout: 3))
        app.buttons["conversation.stop"].tap()
        XCTAssertTrue(app.buttons["conversation.stop"].waitForNonExistence(timeout: 10))
    }

    private func waitForLongCodeStage(_ stage: Int) async throws {
        for _ in 0..<100 {
            let ready: Int = try await control("long-code/ready")
            if ready >= stage { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("The long fenced reply did not reach stage \(stage)")
    }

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
        let dropdown = app.buttons["conversation.modelDropdown"]
        models.tap()
        openModelDropdown(in: app)
        let choice = app.buttons["conversation.model.model-two"]
        XCTAssertTrue(choice.waitForExistence(timeout: 10))
        choice.tap()
        XCTAssertEqual(dropdown.value as? String, "Model Two")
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
        XCTAssertTrue(dropdown.waitForExistence(timeout: 5))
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
        XCTAssertTrue(dropdown.waitForExistence(timeout: 3), "Persisted models must not wait for startup refresh")
        XCTAssertTrue(app.buttons["conversation.refreshModels"].isEnabled, "Automatic warm refresh stays invisible")
        dropdown.tap()
        XCTAssertTrue(choice.waitForExistence(timeout: 5))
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

    func testAntigravityElapsedAppearsBelowFileActivity() async throws {
        guard let device: Device = try? await control("history/fixture"),
              URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run ios/tests/run-smoke.mjs with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        let run: Run = try await control("run/antigravity-file", method: "POST")
        sidebar.tap()
        let row = showSessionRow(run, in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 12))
        row.tap()

        let activity = app.staticTexts["conversation.activity"]
        let elapsed = app.staticTexts["conversation.elapsed"]
        let fileLabel = NSPredicate(format: "label == %@", "Antigravity · File desktop/src/desktop.rs")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: fileLabel, object: activity)], timeout: 8)
        XCTAssertTrue(elapsed.isHittable)
        XCTAssertGreaterThanOrEqual(elapsed.frame.minY, activity.frame.maxY)
        XCTAssertEqual(elapsed.frame.minX, activity.frame.minX, accuracy: 1)
        capture("antigravity-file-elapsed", in: app)
        app.buttons["conversation.stop"].tap()
    }

    func testAntigravityCommandApprovalUsesNativeButtons() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))

        let run: Run = try await control("run/antigravity-approval", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = showSessionRow(run, in: app)
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        await expectText("正在运行 · 权限待确认", in: running)
        running.tap()

        let allow = app.buttons["Allow once"]
        XCTAssertTrue(allow.waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        await expectText("正在运行 · 权限待确认", in: running)
        running.tap()
        XCTAssertTrue(app.buttons["Always allow git status"].exists)
        XCTAssertTrue(app.buttons["Reject once"].exists)
        XCTAssertTrue(app.buttons["Always reject git status"].exists)
        let summary = app.buttons["conversation.approval.summary"]
        let details = app.staticTexts["conversation.approval.details"]
        XCTAssertTrue(summary.isHittable)
        XCTAssertTrue(summary.label.hasPrefix("git status --short"))
        XCTAssertFalse(details.exists)
        capture("antigravity-command-approval", in: app)

        summary.tap()
        let close = app.buttons["conversation.approval.close"]
        XCTAssertTrue(close.waitForExistence(timeout: 5))
        XCTAssertTrue(details.exists)
        XCTAssertTrue(details.label.contains("CommandLine"))
        XCTAssertTrue(details.label.contains("BypassSandbox"))
        XCTAssertTrue(details.label.contains("last-fixture-argument"))
        capture("antigravity-command-approval-details", in: app)
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 5))
        XCTAssertFalse(app.buttons["需要你的回答"].exists)
        XCTAssertFalse(app.staticTexts["需要你回答"].exists)

        allow.tap()
        XCTAssertTrue(app.staticTexts["approved"].firstMatch.waitForExistence(timeout: 10))
        XCTAssertFalse(allow.exists)
        app.buttons["home.sessions"].tap()
        XCTAssertTrue(running.waitForNonExistence(timeout: 8))
    }

    func testConversationReferenceOpensAndBecomesUnavailableAfterDeletion() async throws {
        struct Fixture: Decodable {
            let address: String
            let code: String
            let source: String
            let target: Run
            let other_project: String
        }
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let fixture: Fixture = try await control("conversation-reference-fixture", method: "POST")
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = fixture.address + "#pair=" + fixture.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        showSessionRow(fixture.target, in: app).tap()
        app.buttons["conversation.attach"].tap()
        let addReference = app.buttons["conversation.addReference"]
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true"), object: addReference
        )], timeout: 8)
        addReference.coordinate(withNormalizedOffset: CGVector(dx: 0.37, dy: 0.5)).tap()
        XCTAssertTrue(app.staticTexts["conversation.referencePickerTitle"].waitForExistence(timeout: 8))
        let search = app.textFields["conversation.referenceSearch"]
        XCTAssertTrue(search.waitForExistence(timeout: 8))
        let source = app.buttons["conversation.referenceOption." + fixture.source]
        XCTAssertTrue(source.waitForExistence(timeout: 8))
        XCTAssertEqual(source.value as? String, "Claude Code")
        let project = app.buttons["conversation.referenceProject." + (try XCTUnwrap(fixture.target.project_id))]
        let otherProject = app.buttons["conversation.referenceProject." + fixture.other_project]
        XCTAssertTrue(otherProject.exists)
        XCTAssertLessThan(project.frame.minY, otherProject.frame.minY)
        let screenshot = XCTAttachment(screenshot: app.screenshot())
        screenshot.name = "Reference picker"
        screenshot.lifetime = .keepAlways
        add(screenshot)
        project.tap()
        XCTAssertTrue(source.waitForNonExistence(timeout: 5))
        search.tap()
        search.typeText("Earlier")
        XCTAssertTrue(source.waitForExistence(timeout: 8))
        source.tap()
        XCTAssertTrue(app.buttons["移除 Earlier conversation"].waitForExistence(timeout: 8))
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        composer.tap()
        composer.typeText("See earlier work if helpful")
        app.buttons["conversation.send"].tap()
        let link = app.buttons["conversation.reference." + fixture.source].firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 10))
        link.tap()
        XCTAssertTrue(app.staticTexts["Record work in source"].waitForExistence(timeout: 10))

        sidebar.tap()
        showSessionRow(fixture.target, in: app).tap()
        XCTAssertTrue(link.waitForExistence(timeout: 10))
        let _: Empty = try await control("conversation-reference-fixture/" + fixture.source, method: "DELETE")
        link.tap()
        XCTAssertTrue(app.staticTexts["引用的会话已删除或不可用。"].waitForExistence(timeout: 8))
        XCTAssertFalse(link.isEnabled)
    }

    func testFirstSendRemainsOpenableWhileSwitchingConversations() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let original: Run = try await control("run/attention-reply", method: "POST")
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let existing = showSessionRow(original, in: app)
        existing.tap()
        sidebar.tap()
        app.buttons["sessions.new"].tap()

        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        let send = app.buttons["conversation.send"]
        let status = app.staticTexts["conversation.sendStatus"]
        let prompt = "Keep my first message while switching chats"
        let bubble = app.scrollViews["conversation.transcript"].staticTexts[prompt]
        let rows = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@ AND label CONTAINS %@",
                                                    "sessions.row.", prompt))
        let localRow = rows.firstMatch

        let _: Empty = try await control("send/hold", method: "POST")
        composer.tap()
        composer.typeText(prompt)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: send)],
                          timeout: 8)
        send.tap()
        XCTAssertTrue(status.waitForExistence(timeout: 5))
        XCTAssertEqual(status.label, "发送中")

        sidebar.tap()
        XCTAssertTrue(localRow.waitForExistence(timeout: 8))
        let localRowID = localRow.identifier
        XCTAssertEqual(rows.count, 1)
        XCTAssertTrue((localRow.value as? String)?.contains("发送中") == true)
        existing.tap()
        XCTAssertFalse(bubble.exists)
        sidebar.tap()
        localRow.tap()
        XCTAssertTrue(bubble.waitForExistence(timeout: 5))
        XCTAssertEqual(status.label, "发送中")

        sidebar.tap()
        existing.tap()
        try await resolveHeldSend("reject")
        sidebar.tap()
        localRow.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "发送失败"), object: status)],
                          timeout: 8)
        XCTAssertTrue(bubble.exists)

        let _: Empty = try await control("send/hold", method: "POST")
        app.buttons["conversation.retryMessage"].tap()
        XCTAssertEqual(status.label, "发送中")
        sidebar.tap()
        existing.tap()
        try await resolveHeldSend("accept")
        var submitted: Run?
        for _ in 0..<40 {
            submitted = try await control("send/accepted-first")
            if submitted != nil { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        let saved = try XCTUnwrap(submitted)
        XCTAssertEqual(saved.project_id, original.project_id)
        sidebar.tap()
        let savedRow = showSessionRow(saved, in: app)
        XCTAssertTrue(savedRow.waitForExistence(timeout: 8))
        XCTAssertFalse(app.buttons[localRowID].exists)
        savedRow.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: status)],
                          timeout: 10)
        XCTAssertTrue(bubble.exists)
        XCTAssertEqual(app.scrollViews["conversation.transcript"].staticTexts.matching(identifier: prompt).count, 1)
    }

    func testKeepOutgoingMessagesVisibleWhileSendingAndAfterRejection() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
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
        let message = app.otherElements.matching(identifier: "你的消息").containing(.staticText, identifier: prompt).firstMatch
        let copy = message.buttons["复制"]
        XCTAssertTrue(copy.exists)
        XCTAssertLessThan(bubble.frame.maxY, status.frame.minY)
        XCTAssertLessThanOrEqual(status.frame.maxX, copy.frame.minX)
        XCTAssertEqual(status.frame.midY, copy.frame.midY, accuracy: 2)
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
        let running = showSessionRow(run, in: app)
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
            app.buttons["sessions.addDevice"].tap()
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

    func testLongWorkScrollsInsidePanelAndCollapsesFromItsEnd() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("history/work/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("history/work/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        let session = app.buttons["sessions.row.conv:long-work"]
        XCTAssertTrue(session.waitForExistence(timeout: 8))
        session.tap()

        let toggle = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "工作过程")).firstMatch
        let panel = app.scrollViews["conversation.workSteps"]
        XCTAssertTrue(toggle.waitForExistence(timeout: 8))
        XCTAssertFalse(panel.exists)
        toggle.tap()
        XCTAssertTrue(panel.waitForExistence(timeout: 4))
        XCTAssertLessThanOrEqual(panel.frame.height, 201)
        let headerY = toggle.frame.midY
        let last = panel.staticTexts["echo review-complete"].firstMatch
        XCTAssertFalse(last.isHittable)
        for _ in 0..<8 where !last.isHittable { panel.swipeUp() }
        XCTAssertTrue(last.isHittable)
        XCTAssertEqual(toggle.frame.midY, headerY, accuracy: 2)
        XCTAssertTrue(toggle.isHittable)
        toggle.tap()
        XCTAssertTrue(panel.waitForNonExistence(timeout: 3))
        XCTAssertTrue(app.staticTexts["Review complete."].firstMatch.isHittable)
    }

    func testTallFirstTurnOpensVisibleWithoutScrolling() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("history/tall-turn/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("history/tall-turn/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))

        app.buttons["home.sessions"].tap()
        let tall = app.buttons["sessions.row.conv:tall-turn"]
        XCTAssertTrue(tall.waitForExistence(timeout: 8))
        tall.tap()

        let tail = app.staticTexts["Tail reply visible immediately"].firstMatch
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true"), object: tail
        )], timeout: 10)
        XCTAssertFalse(app.buttons["滚动到底部"].exists)

        // Switch away and reopen to ensure cached/reused transcripts also land on visible tail content.
        app.buttons["home.sessions"].tap()
        let other = app.buttons["sessions.row.conv:tall-turn-alt"]
        XCTAssertTrue(other.waitForExistence(timeout: 8))
        other.tap()
        XCTAssertTrue(app.staticTexts["Short reply"].firstMatch.waitForExistence(timeout: 8))

        app.buttons["home.sessions"].tap()
        XCTAssertTrue(tall.waitForExistence(timeout: 8))
        tall.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true"), object: tail
        )], timeout: 10)
        XCTAssertFalse(app.buttons["滚动到底部"].exists)
    }

    func testRunningThinkingFollowsNewContentOnlyAtTheBottom() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let run: Run = try await control("run/thinking-scroll", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("thinking-scroll/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        let session = showSessionRow(run, in: app)
        XCTAssertTrue(session.waitForExistence(timeout: 8))
        session.tap()

        let header = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "正在思考")).firstMatch
        let panel = app.scrollViews["conversation.workSteps"]
        let jump = app.buttons["conversation.workSteps.scrollToBottom"]
        func tail(_ line: Int) -> XCUIElement { panel.staticTexts["Thinking line \(line)"].firstMatch }
        func expectBottom(_ line: Int) async {
            let marker = tail(line)
            let visible = XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: marker)
            await fulfillment(of: [visible], timeout: 8)
            XCTAssertTrue(panel.frame.contains(CGPoint(x: marker.frame.midX, y: marker.frame.midY)))
            XCTAssertFalse(jump.exists)
        }
        XCTAssertTrue(header.waitForExistence(timeout: 8))
        XCTAssertFalse(panel.exists)
        header.tap()
        await expectBottom(24)
        let _: Empty = try await control("thinking-scroll/1", method: "POST")
        await expectBottom(36)

        panel.swipeDown(velocity: .slow)
        XCTAssertTrue(jump.waitForExistence(timeout: 5))
        let _: Empty = try await control("thinking-scroll/2", method: "POST")
        XCTAssertTrue(tail(48).waitForExistence(timeout: 8))
        XCTAssertFalse(tail(48).isHittable)
        XCTAssertTrue(jump.isHittable)
        capture("thinking-panel-reading", in: app)
        jump.tap()
        await expectBottom(48)
        let _: Empty = try await control("thinking-scroll/3", method: "POST")
        await expectBottom(60)

        panel.swipeDown(velocity: .slow)
        XCTAssertTrue(jump.waitForExistence(timeout: 5))
        header.tap()
        XCTAssertTrue(panel.waitForNonExistence(timeout: 3))
        header.tap()
        await expectBottom(60)
    }

    func testExpandingTailCommandWorkPanelKeepsScrollPosition() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("history/tail-commands/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("history/tail-commands/disable", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        let session = app.buttons["sessions.row.conv:tail-commands"]
        XCTAssertTrue(session.waitForExistence(timeout: 8))
        session.tap()

        let transcript = app.scrollViews["conversation.transcript"]
        let tailText = transcript.staticTexts["下载 Naro 构建 57"].firstMatch
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: tailText)], timeout: 10)

        let buttons = transcript.buttons.matching(NSPredicate(format: "label CONTAINS %@", "运行了命令"))
        let count = buttons.count
        XCTAssertGreaterThanOrEqual(count, 2)
        let lastButton = buttons.element(boundBy: count - 1)
        XCTAssertTrue(lastButton.isHittable)
        let beforeY = lastButton.frame.minY
        capture("tail-command-before-expand", in: app)
        lastButton.tap()
        let tailCommand = transcript.staticTexts["xcodebuild -scheme Naro build 57"].firstMatch
        XCTAssertTrue(tailCommand.waitForExistence(timeout: 4))
        try await Task.sleep(for: .milliseconds(500))
        capture("tail-command-after-expand", in: app)
        XCTAssertTrue(tailCommand.isHittable, "Expanded tail command must be visible")
        XCTAssertTrue(tailText.isHittable, "Tail reply must stay visible")
        XCTAssertFalse(transcript.staticTexts["下载 Naro 构建 55"].isHittable,
            "Expanding tail command panel must not jump up to earlier turns")
        let expandedTailButton = transcript.buttons.matching(NSPredicate(format: "label CONTAINS %@", "运行了命令")).allElementsBoundByIndex.last
        let afterY = try XCTUnwrap(expandedTailButton).frame.minY
        XCTAssertLessThanOrEqual(afterY, beforeY + 4, "Tail command header must not jump downward: beforeY=\(beforeY), afterY=\(afterY)")
        XCTAssertLessThanOrEqual(beforeY - afterY, 80, "Tail command header jumped too far up: beforeY=\(beforeY), afterY=\(afterY)")

        // Scroll up slightly so followLatest is paused, then expand an earlier panel in place.
        transcript.swipeDown(velocity: .slow)
        XCTAssertTrue(app.buttons["滚动到底部"].waitForExistence(timeout: 5))
        let midButton = transcript.buttons.matching(NSPredicate(format: "label CONTAINS %@", "运行了命令")).allElementsBoundByIndex.first {
            $0.isHittable && $0.frame.minY > 150 && $0.frame.maxY < 450
        }
        let targetButton = try XCTUnwrap(midButton, "Expected a collapsed command panel in upper viewport")
        let midBeforeY = targetButton.frame.minY
        targetButton.tap()
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertLessThanOrEqual(abs(targetButton.frame.minY - midBeforeY), 4,
            "Expanding while scrolled up must keep header pinned: beforeY=\(midBeforeY), afterY=\(targetButton.frame.minY)")
    }

    func testShortRunningExpandedWorkDoesNotOscillate() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let run: Run = try await control("run/short-oscillation", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("run/short-oscillation/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        let session = showSessionRow(run, in: app)
        XCTAssertTrue(session.waitForExistence(timeout: 8))
        session.tap()

        let header = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "正在思考")).firstMatch
        XCTAssertTrue(header.waitForExistence(timeout: 8))
        header.tap()
        let panel = app.scrollViews["conversation.workSteps"]
        XCTAssertTrue(panel.waitForExistence(timeout: 5))
        panel.swipeDown(velocity: .slow)
        try await Task.sleep(for: .milliseconds(400))

        var samples: [CGFloat] = []
        for _ in 0..<14 {
            samples.append(header.frame.minY)
            try await Task.sleep(for: .milliseconds(400))
        }
        let spread = (samples.max() ?? 0) - (samples.min() ?? 0)
        capture("short-running-expanded-after", in: app)
        XCTAssertLessThanOrEqual(spread, 2, "Short running conversation header oscillated vertically: \(samples)")
        XCTAssertFalse(app.buttons["滚动到底部"].exists, "Short running conversation must not show jump-to-latest")
    }

    func testLongRunningExpandedThinkingDoesNotOscillate() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let run: Run = try await control("run/long-running-thinking", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("run/long-running-thinking/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        let session = showSessionRow(run, in: app)
        XCTAssertTrue(session.waitForExistence(timeout: 8))
        session.tap()

        let header = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "正在思考")).firstMatch
        XCTAssertTrue(header.waitForExistence(timeout: 8))
        header.tap()
        let panel = app.scrollViews["conversation.workSteps"]
        XCTAssertTrue(panel.waitForExistence(timeout: 5))
        try await Task.sleep(for: .milliseconds(500))

        var samples: [CGFloat] = []
        for _ in 0..<14 {
            samples.append(header.frame.minY)
            try await Task.sleep(for: .milliseconds(250))
        }
        let spread = (samples.max() ?? 0) - (samples.min() ?? 0)
        capture("long-running-expanded-after", in: app)
        XCTAssertLessThanOrEqual(spread, 2, "Long running conversation header oscillated vertically: \(samples)")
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
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        let transcript = app.scrollViews["conversation.transcript"]
        let latest = app.staticTexts["Latest reply 36"].firstMatch
        let jump = app.buttons["滚动到底部"]
        selectSession(id, provider: "codex", in: app)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: latest)], timeout: 12)
        XCTAssertFalse(jump.exists)
        capture("long-history-initial-bottom", in: app)

        // Re-enter through the history cache while the host refresh is still pending.
        selectSession(id, provider: "antigravity", in: app)
        let _: Empty = try await control("history/hold", method: "POST")
        selectSession(id, provider: "codex", in: app)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: latest)], timeout: 8)
        XCTAssertFalse(jump.exists)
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

        transcript.swipeDown(velocity: .slow)
        XCTAssertTrue(jump.waitForExistence(timeout: 5))
        XCTAssertFalse(updated.isHittable)
        transcript.swipeUp(velocity: .fast)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: updated)], timeout: 8)
        XCTAssertTrue(jump.waitForNonExistence(timeout: 3))
    }

    func testCompletedClaudeConversationCanScrollBackToLatestRepeatedly() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the fixture with a local public-text conversation replay") }
        let replay: Bool = try await control("history/replay")
        guard replay else { throw XCTSkip("Set NARO_IOS_REPLAY_TRANSCRIPT to replay the reported conversation") }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession("d637f227-050d-484d-bfa7-d43678be8610", provider: "claude", in: app)
        let transcript = app.scrollViews["conversation.transcript"]
        let latest = transcript.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "真机上是否彻底消除")).firstMatch
        XCTAssertTrue(latest.waitForExistence(timeout: 20))
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: latest)], timeout: 15)
        capture("completed-claude-history-initial-latest", in: app)
        let earlier = transcript.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "增量缓冲的顺序、Unicode")).firstMatch
        let upper = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.28))
        let lower = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.74))
        for cycle in 0..<3 {
            for _ in 0..<14 {
                if earlier.exists && earlier.isHittable { break }
                upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .fast, thenHoldForDuration: 0)
            }
            XCTAssertTrue(earlier.isHittable, "Cycle \(cycle): must reach the earlier answer shown in the user's screenshot")
            capture("completed-claude-history-earlier-\(cycle)", in: app)
            var reachedLatest = false
            for _ in 0..<18 {
                if latest.exists && latest.isHittable { reachedLatest = true; break }
                lower.press(forDuration: 0.05, thenDragTo: upper, withVelocity: .slow, thenHoldForDuration: 0)
            }
            XCTAssertTrue(reachedLatest || latest.isHittable,
                "Cycle \(cycle): upward swipes must return to the actual latest answer, not loop around older rows")
            capture("completed-claude-history-returned-latest-\(cycle)", in: app)
        }
    }

    func testManualHistoryScrollDoesNotOscillateAfterReleaseOrRefresh() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        let _: Empty = try await control("history/long", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("history/long/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession("d637f227-050d-484d-bfa7-d43678be869a", provider: "codex", in: app)
        let transcript = app.scrollViews["conversation.transcript"]
        let latest = transcript.staticTexts["Latest reply 36"].firstMatch
        XCTAssertTrue(latest.waitForExistence(timeout: 10))
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: latest)], timeout: 10)
        // Several real, alternating drags cross variable-height lazy rows. The
        // final release must leave the reader where their gesture put them.
        let upper = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        let lower = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.78))
        for _ in 0..<3 { upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .fast, thenHoldForDuration: 0) }
        lower.press(forDuration: 0.05, thenDragTo: upper, withVelocity: .slow, thenHoldForDuration: 0)
        upper.press(forDuration: 0.05, thenDragTo: lower, withVelocity: .slow, thenHoldForDuration: 0)
        try await Task.sleep(for: .milliseconds(700))
        let candidates = transcript.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@ OR label BEGINSWITH %@", "History prompt ", "Latest reply "))
        let bounds = transcript.frame.insetBy(dx: 0, dy: 180)
        let anchor = try XCTUnwrap(candidates.allElementsBoundByIndex.first { bounds.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) },
            "A known history row must remain visible after manual scrolling")
        let label = anchor.label
        let referenceY = anchor.frame.midY
        XCTAssertTrue(app.buttons["滚动到底部"].exists)
        XCTAssertFalse(latest.isHittable)
        capture("manual-history-scroll-released", in: app)
        let _: Empty = try await control("history/long/update", method: "POST")
        var samples: [CGFloat] = []
        for _ in 0..<12 {
            try await Task.sleep(for: .milliseconds(400))
            let row = transcript.staticTexts[label].firstMatch
            XCTAssertTrue(row.exists, "The reading anchor must not be recycled out of view after release")
            samples.append(row.frame.midY)
        }
        XCTAssertLessThanOrEqual((samples + [referenceY]).max()! - (samples + [referenceY]).min()!, 3,
            "Manual reading must not oscillate during background history polls: \(samples), start \(referenceY)")
        XCTAssertFalse(transcript.staticTexts["Latest reply 37"].firstMatch.isHittable)
        capture("manual-history-scroll-after-background-refresh", in: app)
        app.buttons["滚动到底部"].tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"),
            object: transcript.staticTexts["Latest reply 37"].firstMatch)], timeout: 10)
    }

    func testSessionLoadingIndicatorsAreCentered() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Set NARO_IOS_SMOKE_LOCAL=1 to test the loopback loading states")
        }
        let _: Empty = try await control("sessions/hold", method: "POST")
        addTeardownBlock {
            let port = ProcessInfo.processInfo.environment["NARO_IOS_FIXTURE_PORT"] ?? "19743"
            for endpoint in ["sessions/release", "history/release"] {
                var request = URLRequest(url: URL(string: "http://127.0.0.1:" + port + "/" + endpoint)!)
                request.httpMethod = "POST"
                request.timeoutInterval = 2
                _ = try await URLSession.shared.data(for: request)
            }
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let sessions = app.buttons["home.sessions"]
        XCTAssertTrue(sessions.waitForExistence(timeout: 10))
        sessions.tap()

        let list = app.scrollViews["sessions.list"]
        let listLoading = app.descendants(matching: .any)["sessions.loading"].firstMatch
        XCTAssertTrue(listLoading.waitForExistence(timeout: 8))
        XCTAssertTrue(list.exists)
        XCTAssertEqual(listLoading.frame.midX, list.frame.midX, accuracy: 2)
        XCTAssertEqual(listLoading.frame.midY, list.frame.midY, accuracy: 2)
        capture("session-list-centered-loading", in: app)

        let _: Empty = try await control("history/hold", method: "POST")
        let _: Empty = try await control("sessions/release", method: "POST")
        let session = app.buttons["sessions.row.codex:d637f227-050d-484d-bfa7-d43678be869a"]
        XCTAssertTrue(session.waitForExistence(timeout: 10))
        session.tap()

        let transcript = app.scrollViews["conversation.transcript"]
        let historyLoading = app.descendants(matching: .any)["conversation.historyLoading"].firstMatch
        XCTAssertTrue(historyLoading.waitForExistence(timeout: 8))
        XCTAssertTrue(transcript.exists)
        XCTAssertEqual(historyLoading.frame.midX, transcript.frame.midX, accuracy: 2)
        // The scroll view extends behind both glass bars. Use the first control in the bottom bar.
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        let helpers = app.buttons["conversation.helpers"]
        XCTAssertTrue(composer.exists)
        let bottomEdge = helpers.exists ? min(helpers.frame.minY, composer.frame.minY) : composer.frame.minY
        let visibleMidY = (sessions.frame.maxY + bottomEdge) / 2
        XCTAssertEqual(historyLoading.frame.midY, visibleMidY, accuracy: 10)
        capture("session-history-centered-loading", in: app)

        let _: Empty = try await control("history/release", method: "POST")
        XCTAssertTrue(app.buttons["preview file.png"].firstMatch.waitForExistence(timeout: 10))
        XCTAssertTrue(historyLoading.waitForNonExistence(timeout: 3))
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
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        let codexReply = app.buttons["preview file.png"].firstMatch
        let antigravityReply = app.staticTexts["Existing Antigravity response"].firstMatch
        let historyLoading = app.descendants(matching: .any)["conversation.historyLoading"].firstMatch
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(codexReply.waitForExistence(timeout: 10))
        selectSession(id, provider: "antigravity", in: app)
        XCTAssertTrue(antigravityReply.waitForExistence(timeout: 10))
        XCTAssertFalse(codexReply.exists)

        let _: Empty = try await control("history/hold", method: "POST")
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(codexReply.waitForExistence(timeout: 5))
        XCTAssertFalse(historyLoading.exists)
        XCTAssertFalse(antigravityReply.exists)
        let firstRevisions = try await heldHistoryRequests(count: 1)
        let revision = try XCTUnwrap(firstRevisions.first)
        XCTAssertFalse(revision.isEmpty)

        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launchEnvironment = [:]
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        selectSession(id, provider: "codex", in: app)
        XCTAssertTrue(codexReply.waitForExistence(timeout: 5))
        XCTAssertFalse(historyLoading.exists)
        let reopenedRevisions = try await heldHistoryRequests(count: 2)
        XCTAssertEqual(reopenedRevisions.last, revision)

        let _: Empty = try await control("history/update-and-release", method: "POST")
        let newPrompt = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "External prompt")).firstMatch
        XCTAssertTrue(newPrompt.waitForExistence(timeout: 12))
        let _: Empty = try await control("history/external-final", method: "POST")
        let final = app.staticTexts["External final answer."]
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: final)], timeout: 12)
        let agents = app.buttons["conversation.agents"]
        XCTAssertEqual(agents.label, "3 个智能体", "The Codex session roster can include agents outside the visible transcript")
    }

    func testReopenActiveConversationKeepsReplyAndExplicitSpeed() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        addTeardownBlock {
            let _: Empty = try await self.control("history/release", method: "POST")
            let _: Empty = try await self.control("send/reject", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired", "-naro.ios.send-mode", "queue"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))

        let run: Run = try await control("run", method: "POST")
        sidebar.tap()
        let running = showSessionRow(run, in: app)
        XCTAssertTrue(running.waitForExistence(timeout: 10))
        running.tap()
        let speed = app.buttons["conversation.fast"]
        XCTAssertTrue(speed.waitForExistence(timeout: 8))
        XCTAssertEqual(speed.label, "快速模式")
        speed.tap()
        XCTAssertEqual(speed.label, "标准速度")
        let _: Empty = try await control("delta", method: "POST")
        let reply = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "第二段🙂")).firstMatch
        XCTAssertTrue(reply.waitForExistence(timeout: 8))

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        selectSession(id, provider: "antigravity", in: app)
        XCTAssertTrue(app.staticTexts["Existing Antigravity response"].firstMatch.waitForExistence(timeout: 8))
        let _: Empty = try await control("history/hold?run=" + run.id, method: "POST")
        sidebar.tap()
        XCTAssertTrue(running.waitForExistence(timeout: 8))
        running.tap()
        XCTAssertTrue(reply.waitForExistence(timeout: 5))
        XCTAssertFalse(app.descendants(matching: .any)["conversation.historyLoading"].firstMatch.exists)
        XCTAssertEqual(speed.label, "标准速度")

        speed.tap()
        XCTAssertEqual(speed.label, "快速模式")
        selectSession(id, provider: "antigravity", in: app)
        sidebar.tap()
        XCTAssertTrue(running.waitForExistence(timeout: 8))
        running.tap()
        XCTAssertTrue(reply.waitForExistence(timeout: 5))
        XCTAssertEqual(speed.label, "快速模式")

        let _: Empty = try await control("history/release", method: "POST")
        let _: Empty = try await control("send/hold", method: "POST")
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        composer.tap()
        composer.typeText("Use the restored speed")
        let send = app.buttons["conversation.send"]
        XCTAssertTrue(send.wait(for: \.isEnabled, toEqual: true, timeout: 5))
        send.tap()
        try await resolveHeldSend("reject")
        let status = app.staticTexts["conversation.sendStatus"]
        XCTAssertTrue(status.wait(for: \.label, toEqual: "发送失败", timeout: 5))
        let queuedSpeed: Bool? = try await control("send/queued-speed")
        XCTAssertEqual(queuedSpeed, true)

        speed.tap()
        XCTAssertEqual(speed.label, "标准速度")
        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launchEnvironment = [:]
        app.launch()
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        XCTAssertTrue(running.waitForExistence(timeout: 8))
        running.tap()
        XCTAssertTrue(speed.waitForExistence(timeout: 8))
        XCTAssertEqual(speed.label, "标准速度")

        app.buttons["conversation.stop"].tap()
        XCTAssertTrue(app.buttons["conversation.stop"].waitForNonExistence(timeout: 10))
    }

    func testMissedTerminalEventRecoversSnapshotAndPurgedRunHistory() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        addTeardownBlock {
            let _: Empty = try await self.control("silent-run/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        for source in ["snapshot", "history"] {
            let run: Run = try await control("silent-run/" + source, method: "POST")
            if source == "snapshot" {
                sidebar.tap()
                let row = showSessionRow(run, in: app)
                XCTAssertTrue(row.waitForExistence(timeout: 10))
                row.tap()
            }
            let working = app.staticTexts["Working on " + source].firstMatch
            XCTAssertTrue(working.waitForExistence(timeout: 10))
            let activity = app.staticTexts["conversation.activity"]
            XCTAssertTrue(activity.exists)
            let _: Empty = try await control("silent-run/finish", method: "POST")
            if source == "history" {
                XCTAssertTrue(activity.waitForNonExistence(timeout: 10))
                XCTAssertTrue(app.staticTexts["Previous reply reloaded"].firstMatch.waitForExistence(timeout: 8))
                XCTAssertTrue(working.exists, "Keep the partial turn while history only has the previous answer")
                let _: Empty = try await control("silent-run/publish", method: "POST")
            }
            XCTAssertTrue(app.staticTexts["Recovered reply from " + source].firstMatch.waitForExistence(timeout: 12))
            XCTAssertTrue(activity.waitForNonExistence(timeout: 3))
            XCTAssertFalse(app.buttons["conversation.stop"].exists)
            XCTAssertFalse(app.staticTexts["任务已经结束或不存在"].exists)
        }
    }

    func testOpeningNewActiveRunReplacesParkedRunBeforeHistoryRefresh() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        addTeardownBlock {
            let _: Empty = try await self.control("history/release", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        let old: Run = try await control("run", method: "POST")
        sidebar.tap()
        let oldRow = showSessionRow(old, in: app)
        XCTAssertTrue(oldRow.waitForExistence(timeout: 8))
        oldRow.tap()
        XCTAssertTrue(app.staticTexts["wait until cancelled"].firstMatch.waitForExistence(timeout: 8))
        let _: Empty = try await control("run/" + old.id + "/queue", method: "POST")
        let parkedFollowUp = app.staticTexts["Keep the parked follow-up"].firstMatch
        XCTAssertTrue(parkedFollowUp.waitForExistence(timeout: 8))

        let id = "d637f227-050d-484d-bfa7-d43678be869a"
        selectSession(id, provider: "antigravity", in: app)
        XCTAssertTrue(app.staticTexts["Existing Antigravity response"].firstMatch.waitForExistence(timeout: 8))
        let _: Empty = try await control("run/" + old.id + "/stop", method: "POST")
        let newest: Run = try await control("run/long-code", method: "POST")
        let _: Empty = try await control("history/hold?run=" + old.id, method: "POST")

        sidebar.tap()
        let newestRow = showSessionRow(newest, in: app)
        XCTAssertTrue(newestRow.waitForExistence(timeout: 8))
        newestRow.tap()
        let newestPrompt = app.staticTexts["stream a long fenced prompt"].firstMatch
        XCTAssertTrue(newestPrompt.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["conversation.stop"].exists)

        let _: Empty = try await control("history/release", method: "POST")
        XCTAssertTrue(parkedFollowUp.waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["未发送"].firstMatch.waitForExistence(timeout: 5))
        let _: Empty = try await control("long-code/stage/4", method: "POST")
        let final = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "交付结束")).firstMatch
        XCTAssertTrue(final.waitForExistence(timeout: 8))
        XCTAssertTrue(app.buttons["conversation.stop"].waitForNonExistence(timeout: 8))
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
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the fixture with ios/tests/run-smoke.mjs")
        }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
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
        let running = showSessionRow(run, in: app)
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

        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        app.buttons["home.sessions"].tap()
        XCTAssertTrue(running.waitForExistence(timeout: 8))
        running.tap()
        models.tap()
        XCTAssertTrue(effort.waitForExistence(timeout: 8))
        XCTAssertEqual(app.staticTexts["conversation.effortSelection"].label, "high")
        models.tap()

        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        let queued = "Review queued on iPhone"
        let parked = "Keep this other draft"
        composer.tap()
        composer.typeText(queued)
        app.buttons["conversation.send"].tap()
        let withdraw = app.buttons["撤回修改"]
        XCTAssertTrue(withdraw.waitForExistence(timeout: 10))
        let steer = app.buttons["引导会话"]
        let queuedPrompt = app.staticTexts[queued]
        XCTAssertTrue(steer.exists)
        XCTAssertTrue(queuedPrompt.exists)
        XCTAssertLessThan(withdraw.frame.maxX, steer.frame.minX)
        let rightInset = app.frame.maxX - steer.frame.maxX
        let leftInset = queuedPrompt.frame.minX - app.frame.minX
        XCTAssertEqual(rightInset, leftInset, accuracy: 4)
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

    func testSettingsDefaultModelAppliesToNewConversation() async throws {
        let device: Device
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let models = app.buttons["conversation.models"]
        XCTAssertTrue(models.waitForExistence(timeout: 15))
        let original = models.value as? String
        app.buttons["home.sessions"].tap()
        let settings = app.buttons["sessions.settings"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.tap()

        let setting = app.buttons["settings.defaultModel"]
        XCTAssertTrue(setting.waitForExistence(timeout: 5))
        setting.tap()
        let prefix = "settings.defaultModel"
        let engines = app.segmentedControls[prefix + ".modelPanel.engine"]
        XCTAssertTrue(engines.waitForExistence(timeout: 5))
        let engine = engines.buttons[prefix + ".modelPanel.engine.antigravity"]
        XCTAssertTrue(engine.waitForExistence(timeout: 5))
        engine.tap()
        XCTAssertTrue(engine.isSelected)
        let dropdown = app.buttons[prefix + ".modelDropdown"]
        XCTAssertTrue(dropdown.waitForExistence(timeout: 5))
        let refresh = app.buttons[prefix + ".refreshModels"]
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: refresh)], timeout: 12)
        let automatic = app.buttons[prefix + ".model.automatic"]
        if dropdown.value as? String != "自动选择" {
            dropdown.tap()
            XCTAssertTrue(automatic.waitForExistence(timeout: 5))
            automatic.tap()
            XCTAssertTrue(automatic.waitForNonExistence(timeout: 5))
        }
        dropdown.tap()
        XCTAssertTrue(automatic.waitForExistence(timeout: 5))
        XCTAssertTrue(automatic.isSelected)
        let choice = app.buttons[prefix + ".model.model-three"]
        XCTAssertTrue(choice.waitForExistence(timeout: 8))
        XCTAssertEqual(choice.frame.width, dropdown.frame.width - 10, accuracy: 2)
        choice.tap()
        XCTAssertTrue(choice.waitForNonExistence(timeout: 5))
        XCTAssertEqual(dropdown.value as? String, "Model Three")
        let effort = app.descendants(matching: .any)[prefix + ".effort"].firstMatch
        let effortValue = app.staticTexts[prefix + ".effortSelection"]
        XCTAssertTrue(effort.waitForExistence(timeout: 5))
        let originalEffort = effortValue.label
        let alternate = originalEffort.lowercased() == "low" ? 0.98 : 0.02
        effort.coordinate(withNormalizedOffset: CGVector(dx: alternate, dy: 0.5)).tap()
        let chosenEffort = effortValue.label
        XCTAssertNotEqual(chosenEffort, originalEffort)
        XCTAssertFalse(app.buttons["使用默认强度"].exists)
        XCTAssertFalse(app.buttons[prefix + ".done"].exists)
        capture("default-engine-configuration", in: app)
        dropdown.tap()
        XCTAssertTrue(choice.waitForExistence(timeout: 5))
        XCTAssertTrue(choice.isSelected)
        capture("default-model-dropdown", in: app)
        dropdown.tap()
        XCTAssertTrue(choice.waitForNonExistence(timeout: 5))
        let panelTitle = app.staticTexts[prefix + ".modelPanelTitle"]
        let grabber = app.coordinate(withNormalizedOffset: .zero).withOffset(
            CGVector(dx: app.frame.width / 2, dy: panelTitle.frame.minY - 22)
        )
        grabber.press(forDuration: 0.05, thenDragTo: grabber.withOffset(CGVector(dx: 0, dy: 250)))
        XCTAssertTrue(panelTitle.waitForNonExistence(timeout: 5))
        let defaultEngine = app.buttons["settings.defaultEngine"]
        XCTAssertTrue(defaultEngine.waitForExistence(timeout: 5))
        defaultEngine.tap()
        let antigravity = app.buttons["settings.defaultEngine.antigravity"]
        XCTAssertTrue(antigravity.waitForExistence(timeout: 5))
        capture("default-engine-dropdown", in: app)
        antigravity.tap()
        XCTAssertEqual(defaultEngine.value as? String, "Antigravity")
        XCTAssertTrue(antigravity.waitForNonExistence(timeout: 5))
        app.navigationBars["设置"].buttons.firstMatch.tap()
        let closeSidebar = app.buttons["sessions.close"]
        if closeSidebar.isHittable { closeSidebar.tap() }
        XCTAssertEqual(models.value as? String, original)

        app.buttons["home.new"].tap()
        models.tap()
        let selected = app.segmentedControls["conversation.modelPanel.engine"]
            .buttons["conversation.modelPanel.engine.antigravity"]
        XCTAssertTrue(selected.waitForExistence(timeout: 5))
        XCTAssertTrue(selected.isSelected)
        let model = app.buttons["conversation.modelDropdown"]
        XCTAssertTrue(model.waitForExistence(timeout: 5))
        XCTAssertEqual(model.value as? String, "Model Three")
        XCTAssertEqual(app.staticTexts["conversation.effortSelection"].label, chosenEffort)
        XCTAssertEqual(selected.label, "Antigravity")
        XCTAssertEqual(models.label, "模型设置")
        capture("provider-logos-conversation-model-panel", in: app)
        model.tap()
        let inherited = app.buttons["conversation.model.model-three"]
        XCTAssertTrue(inherited.waitForExistence(timeout: 5))
        XCTAssertTrue(inherited.isSelected)
        XCTAssertEqual(inherited.frame.width, model.frame.width - 10, accuracy: 2)
        XCTAssertFalse(app.buttons["conversation.model.automatic"].exists)
        capture("conversation-model-dropdown", in: app)
        model.tap()
        XCTAssertTrue(inherited.waitForNonExistence(timeout: 5))
        XCTAssertEqual(model.value as? String, "Model Three")
    }

    func testSameEngineModelSwitchKeepsSupportedEffort() async throws {
        let devices: [Device]
        do {
            devices = try await control("fixture")
        } catch {
            throw XCTSkip("Start the local Rust fixture with ios/tests/run-smoke.mjs")
        }
        let device = try XCTUnwrap(devices.first)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let models = app.buttons["conversation.models"]
        XCTAssertTrue(models.waitForExistence(timeout: 15))
        models.tap()
        let effort = app.descendants(matching: .any)["conversation.effort"].firstMatch
        let selection = app.staticTexts["conversation.effortSelection"]
        let dropdown = app.buttons["conversation.modelDropdown"]
        let modelTwo = app.buttons["conversation.model.model-two"]
        let listedDefault = app.buttons["conversation.model.model-listed-default"]

        openModelDropdown(in: app)
        XCTAssertTrue(modelTwo.waitForExistence(timeout: 5))
        modelTwo.tap()
        XCTAssertTrue(modelTwo.waitForNonExistence(timeout: 5))
        effort.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.5)).tap()
        XCTAssertEqual(selection.label, "high")
        openModelDropdown(in: app)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "hittable == true"), object: listedDefault)], timeout: 5)
        capture("conversation-model-codex-menu", in: app)
        listedDefault.tap()
        XCTAssertEqual(dropdown.value as? String, "Model Listed Default")
        XCTAssertEqual(selection.label, "low")

        openModelDropdown(in: app)
        modelTwo.tap()
        XCTAssertTrue(modelTwo.waitForNonExistence(timeout: 5))
        effort.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5)).tap()
        XCTAssertEqual(selection.label, "medium")
        openModelDropdown(in: app)
        listedDefault.tap()
        XCTAssertEqual(dropdown.value as? String, "Model Listed Default")
        XCTAssertEqual(selection.label, "medium")
    }

    func testSwitchEngineInModelPanelPreservesDraftAndContinuesConversation() async throws {
        let device: Device
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust fixture with ios/tests/run-smoke.mjs")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 15))

        // The first recorded model establishes the baseline without adding a label.
        let session = "d637f227-050d-484d-bfa7-d43678be869a"
        selectSession(session, provider: "codex", in: app)
        let transcript = app.scrollViews["conversation.transcript"]
        let originalPrompt = transcript.staticTexts["Original Codex prompt"].firstMatch
        XCTAssertTrue(originalPrompt.waitForExistence(timeout: 8))
        let changes = transcript.staticTexts.matching(identifier: "conversation.modelChange")
        XCTAssertEqual(changes.count, 0)

        // Type a draft before switching engines in Model Settings panel.
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 8))
        composer.tap()
        let draftText = "Continue this task in Claude from iOS"
        composer.typeText(draftText)

        // Open Model Settings panel: top shows Codex, Claude Code, Antigravity.
        let models = app.buttons["conversation.models"]
        models.tap()
        let codexBtn = app.buttons["conversation.modelPanel.engine.codex"]
        let claudeBtn = app.buttons["conversation.modelPanel.engine.claude"]
        let agyBtn = app.buttons["conversation.modelPanel.engine.antigravity"]
        XCTAssertTrue(codexBtn.waitForExistence(timeout: 8))
        XCTAssertTrue(claudeBtn.exists)
        XCTAssertTrue(agyBtn.exists)

        let dropdown = app.buttons["conversation.modelDropdown"]
        let codexChoice = app.buttons["conversation.model.model-two"]
        XCTAssertFalse(codexChoice.exists)
        openModelDropdown(in: app)
        XCTAssertTrue(codexChoice.waitForExistence(timeout: 5))
        capture("model-dropdown-open", in: app)
        codexChoice.tap()
        XCTAssertFalse(codexChoice.exists)
        XCTAssertEqual(dropdown.value as? String, "Model Two")
        XCTAssertFalse(app.buttons["计划模式"].exists)
        let effort = app.descendants(matching: .any)["conversation.effort"].firstMatch
        XCTAssertTrue(effort.isHittable)
        effort.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5)).tap()
        XCTAssertEqual(app.staticTexts["conversation.effortSelection"].label, "medium")
        capture("model-dropdown-closed", in: app)
        models.tap()
        XCTAssertTrue(changes.firstMatch.waitForExistence(timeout: 5))
        XCTAssertEqual(changes.firstMatch.label, "模型已从 model-history 切换为 Model Two")
        models.tap()

        // Switch to Antigravity, then Claude Code -> draft is preserved and models/speed update without starting a run!
        agyBtn.tap()
        openModelDropdown(in: app)
        XCTAssertTrue(app.buttons["conversation.model.model-fixed"].waitForExistence(timeout: 8))
        app.buttons["conversation.model.model-fixed"].tap()
        claudeBtn.tap()
        openModelDropdown(in: app)
        XCTAssertTrue(app.buttons["conversation.model.model-two"].waitForExistence(timeout: 8))
        app.buttons["conversation.model.model-two"].tap()
        XCTAssertFalse(app.buttons["conversation.speed.fast"].exists, "Speed must not be duplicated in the model panel")
        XCTAssertFalse(app.buttons["conversation.speed.standard"].exists)
        models.tap()
        XCTAssertEqual(changes.count, 1)
        XCTAssertEqual(changes.firstMatch.label, "模型已从 model-history 切换为 Model Two")

        // The composer lightning button is the only speed control and still toggles both ways.
        let fast = app.buttons["conversation.fast"]
        XCTAssertTrue(fast.waitForExistence(timeout: 8))
        XCTAssertEqual(fast.label, "标准速度")
        fast.tap()
        XCTAssertEqual(fast.label, "快速模式")
        fast.tap()
        XCTAssertEqual(fast.label, "标准速度")
        fast.tap()
        XCTAssertEqual(fast.label, "快速模式")

        // Composer summary shows the chosen model without engine prefix, and draft text is still intact.
        let summaryValue = models.value as? String ?? ""
        XCTAssertTrue(summaryValue.localizedCaseInsensitiveContains("model-two") || summaryValue.contains("Model Two"), "Expected model-two in model summary, got: \(summaryValue)")
        XCTAssertFalse(summaryValue.contains("Claude"), "Composer must not show engine prefix, got: \(summaryValue)")
        XCTAssertTrue((composer.value as? String)?.contains(draftText) == true)

        // Send message on Claude Code inside the same Codex conversation!
        let send = app.buttons["conversation.send"]
        XCTAssertTrue(send.waitForExistence(timeout: 5))
        send.tap()

        // The selected model's notice stays before its prompt as the historical reply settles.
        XCTAssertTrue(transcript.staticTexts["Claude reply"].firstMatch.waitForExistence(timeout: 10))
        XCTAssertEqual(changes.count, 1)
        XCTAssertEqual(changes.firstMatch.label, "模型已从 model-history 切换为 Model Two")
        let switchedPrompt = transcript.staticTexts[draftText].firstMatch
        XCTAssertTrue(switchedPrompt.exists)
        XCTAssertLessThan(changes.firstMatch.frame.maxY, switchedPrompt.frame.minY)
        XCTAssertFalse(transcript.staticTexts["conversation.replyMeta"].firstMatch.exists)
        capture("model-change-notice", in: app)
        for _ in 0..<4 where !originalPrompt.isHittable { transcript.swipeDown(velocity: .slow) }
        XCTAssertTrue(originalPrompt.isHittable)

        // Switch back to Codex in Model Settings panel and verify Codex engine selection works cleanly.
        models.tap()
        XCTAssertTrue(codexBtn.waitForExistence(timeout: 5))
        codexBtn.tap()
        XCTAssertTrue(app.buttons["conversation.modelDropdown"].waitForExistence(timeout: 5))
        models.tap()
        let codexSummary = models.value as? String ?? ""
        XCTAssertFalse(codexSummary.contains("Codex"), "Composer must not show engine prefix, got: \(codexSummary)")
    }

    private func openModelDropdown(in app: XCUIApplication) {
        let dropdown = app.buttons["conversation.modelDropdown"]
        XCTAssertTrue(dropdown.waitForExistence(timeout: 8))
        dropdown.tap()
    }

    private func showSessionRow(_ run: Run, in app: XCUIApplication) -> XCUIElement {
        let project = app.buttons[run.groupID]
        if project.waitForExistence(timeout: 8), (project.value as? String)?.contains("已折叠") == true {
            project.tap()
        }
        return app.buttons[run.rowID]
    }

    private func selectSession(_ id: String, provider: String, in app: XCUIApplication) {
        app.buttons["home.sessions"].tap()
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

    private nonisolated func control<T: Decodable>(_ endpoint: String, method: String = "GET") async throws -> T {
        let port = ProcessInfo.processInfo.environment["NARO_IOS_FIXTURE_PORT"] ?? "19743"
        var request = URLRequest(url: URL(string: "http://127.0.0.1:" + port + "/" + endpoint)!)
        request.httpMethod = method
        request.timeoutInterval = 2
        let (data, response) = try await URLSession.shared.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return try JSONDecoder().decode(T.self, from: data)
    }
}
