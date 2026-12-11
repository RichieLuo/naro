import XCTest

@MainActor
final class NaroSmokeTests: XCTestCase {
    private struct Fixture: Decodable {
        let name: String
        let address: String
        let code: String
        let cwd: String
    }

    private struct PairingProxy: Decodable {
        let address: String
        let code: String
    }

    private struct Run: Decodable {
        let conversation_id: String
        let project_id: String
    }

    override func setUp() { continueAfterFailure = false }

    func testSidebarManagesArchivedSessions() async throws {
        struct SessionFixture: Decodable {
            let address: String
            let code: String
            let id: String
        }
        let devices: [Fixture]
        do { devices = try await control("fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard let address = devices.first?.address, URL(string: address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let device: SessionFixture = try await control("sessions/management/fixture", method: "POST", timeout: 15)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let row = app.buttons["sessions.row.conv:" + device.id]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        let scope = app.segmentedControls["sessions.scope"]
        XCTAssertTrue(scope.exists)

        func pick(_ action: String) {
            row.press(forDuration: 0.7)
            let item = app.buttons[action].firstMatch
            XCTAssertTrue(item.waitForExistence(timeout: 5))
            item.tap()
        }

        pick("Pin session")
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "value CONTAINS %@", "Pinned"), object: row
        )], timeout: 5)
        pick("Unpin")
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "NOT (value CONTAINS %@)", "Pinned"), object: row
        )], timeout: 5)

        let rename = app.alerts["Rename"]
        let field = rename.textFields.firstMatch
        let originalLabel = row.label
        pick("Rename")
        XCTAssertTrue(rename.waitForExistence(timeout: 5))
        let originalName = try XCTUnwrap(field.value as? String)
        XCTAssertFalse(originalName.isEmpty)
        field.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.5)).tap()
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: originalName.count) + " ")
        XCTAssertFalse(rename.buttons["Save"].isEnabled)
        field.typeText("discarded")
        XCTAssertTrue(rename.buttons["Save"].isEnabled)
        rename.buttons["Cancel"].tap()
        XCTAssertTrue(rename.waitForNonExistence(timeout: 5))
        XCTAssertEqual(row.label, originalLabel)

        pick("Rename")
        XCTAssertTrue(rename.waitForExistence(timeout: 5))
        XCTAssertEqual(field.value as? String, originalName)
        field.tap()
        field.typeText(" renamed")
        rename.buttons["Save"].tap()
        XCTAssertTrue(rename.waitForNonExistence(timeout: 5))
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "label CONTAINS %@", "renamed"), object: row
        )], timeout: 8)

        pick("Archive")
        XCTAssertTrue(row.waitForNonExistence(timeout: 8))
        scope.buttons["Archived"].tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        row.tap()
        XCTAssertTrue(app.staticTexts["Session management fixture"].waitForExistence(timeout: 8))
        let more = app.buttons["home.sessionActions"]
        more.tap()
        app.buttons["Rename"].tap()
        XCTAssertTrue(rename.waitForExistence(timeout: 5))
        XCTAssertTrue((field.value as? String)?.contains("renamed") == true)
        rename.buttons["Cancel"].tap()
        XCTAssertTrue(rename.waitForNonExistence(timeout: 5))

        more.tap()
        app.buttons["Unarchive"].tap()
        sidebar.tap()
        XCTAssertTrue(row.waitForNonExistence(timeout: 8))
        scope.buttons["Projects"].tap()
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        XCTAssertTrue(row.label.contains("renamed"))

        pick("Delete conversation")
        let deletion = app.alerts["Delete conversation"]
        XCTAssertTrue(deletion.waitForExistence(timeout: 5))
        deletion.buttons["Cancel"].tap()
        XCTAssertTrue(deletion.waitForNonExistence(timeout: 5))
        XCTAssertTrue(row.exists)

        row.tap()
        XCTAssertTrue(scope.waitForNonExistence(timeout: 5))
        XCTAssertTrue(more.isHittable)
        more.tap()
        let deleteChoice = app.buttons["Delete conversation"]
        XCTAssertTrue(deleteChoice.waitForExistence(timeout: 5))
        deleteChoice.tap()
        XCTAssertTrue(deletion.waitForExistence(timeout: 5))
        deletion.buttons["Confirm deletion"].tap()
        XCTAssertTrue(deletion.waitForNonExistence(timeout: 5))
        sidebar.tap()
        XCTAssertTrue(row.waitForNonExistence(timeout: 8))
        scope.buttons["Archived"].tap()
        XCTAssertTrue(app.staticTexts["No archived sessions"].waitForExistence(timeout: 8))
    }

    func testArchivedSessionsStayVisibleDuringBackgroundRefresh() async throws {
        let proxy: PairingProxy
        do { proxy = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: proxy.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let device: PairingProxy = try await control("sessions/archive/fixture", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("sessions/release", method: "POST")
            let _: Empty = try await self.control("sessions/archive/clear", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        open.tap()
        let scope = app.segmentedControls["sessions.scope"]
        let projects = app.buttons["sessions.row.conv:active-fixture"]
        let archived = app.buttons["sessions.row.conv:archive-fixture"]
        let loading = app.descendants(matching: .any).matching(identifier: "sessions.loading")
        XCTAssertTrue(projects.waitForExistence(timeout: 8))
        let firstProjectsLabel = projects.label

        let _: Empty = try await control("sessions/hold", method: "POST")
        scope.buttons["Archived"].tap()
        XCTAssertTrue(loading.firstMatch.waitForExistence(timeout: 8))
        XCTAssertEqual(loading.count, 1)
        let _: Empty = try await control("sessions/release", method: "POST")
        XCTAssertTrue(archived.waitForExistence(timeout: 8))
        let cachedLabel = archived.label
        XCTAssertTrue(cachedLabel.contains("Archive snapshot"))

        scope.buttons["Projects"].tap()
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "exists == true AND label != %@", firstProjectsLabel), object: projects
        )], timeout: 8)
        let initialReads: Int = try await control("sessions/archive/reads")
        let _: Empty = try await control("sessions/hold", method: "POST")
        scope.buttons["Archived"].tap()
        var reads = initialReads
        for _ in 0..<30 where reads == initialReads {
            reads = try await control("sessions/archive/reads")
            if reads == initialReads { try await Task.sleep(for: .milliseconds(100)) }
        }
        XCTAssertGreaterThan(reads, initialReads)
        XCTAssertTrue(archived.exists)
        XCTAssertEqual(archived.label, cachedLabel)
        XCTAssertEqual(loading.count, 0)
        let _: Empty = try await control("sessions/release", method: "POST")
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "label != %@", cachedLabel), object: archived
        )], timeout: 8)
    }

    func testSessionProviderLogosKeepOrderDateAndAccessibleNamesInBothThemes() async throws {
        let device: PairingProxy
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let _: Empty = try await control("sessions/provider-logos/enable", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("sessions/provider-logos/disable", method: "POST")
        }
        let app = XCUIApplication()
        for appearance in ["light", "dark"] {
            app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired",
                                   "-naro.ios.appearance", appearance]
            app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
            app.launch()
            let open = app.buttons["home.sessions"]
            XCTAssertTrue(open.waitForExistence(timeout: 10))
            open.tap()
            let multi = app.buttons["sessions.row.conv:brands"]
            XCTAssertTrue(multi.waitForExistence(timeout: 10))
            let names = ["Claude Code", "Codex", "Antigravity"]
            var previous = multi.label.startIndex
            for name in names {
                XCTAssertEqual(multi.label.components(separatedBy: name).count - 1, 1,
                               "Announce each linked provider once")
                let range = try XCTUnwrap(multi.label.range(of: name))
                XCTAssertGreaterThanOrEqual(range.lowerBound, previous)
                previous = range.upperBound
                XCTAssertFalse(multi.staticTexts[name].exists, "Known providers use logos, not subtitle text")
            }
            let date = Date(timeIntervalSince1970: 100).formatted(
                .dateTime.month(.abbreviated).day().locale(Locale(identifier: "en"))
            )
            XCTAssertTrue(multi.label.contains(date), "The date remains beside the logos")
            let active = app.buttons["sessions.row.conv:active"]
            XCTAssertTrue(active.label.contains("Antigravity"))
            XCTAssertFalse(active.label.contains("Claude"))
            let noDate = app.buttons["sessions.row.conv:no-date"]
            XCTAssertTrue(noDate.label.contains("Codex"), "Show a logo even without a date")
            XCTAssertFalse(noDate.label.contains(date))
            let unknown = app.buttons["sessions.row.conv:unknown"]
            XCTAssertTrue(unknown.label.contains("custom-provider"))
            XCTAssertTrue(unknown.staticTexts["custom-provider"].exists, "Unknown providers retain their name")
            for provider in ["claude", "codex", "antigravity"] {
                XCTAssertFalse(unknown.images["sessions.provider." + provider].exists)
            }
            capture("session-provider-logos-" + appearance, app)
            app.terminate()
        }
    }

    func testReturningToSessionsShowsSelectedConversationAfterListRefresh() async throws {
        let device: PairingProxy
        do { device = try await control("sessions/sticky-projects/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        addTeardownBlock {
            let _: Empty = try await self.control("sessions/sticky-projects/reset", method: "POST")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        open.tap()

        let first = app.buttons["sessions.group.project:sticky-first"]
        XCTAssertTrue(first.waitForExistence(timeout: 10))
        first.tap()
        let second = app.buttons["sessions.group.project:sticky-second"]
        second.tap()
        let row = app.buttons["sessions.row.conv:sticky-second-0"]
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        row.tap()
        XCTAssertTrue(app.staticTexts["home.title"].waitForExistence(timeout: 8))
        let _: Empty = try await control("sessions/sticky-projects/update", method: "POST")
        let deadline = ContinuousClock.now + .seconds(8)
        var refreshed: Bool = try await control("sessions/sticky-projects/refreshed")
        while !refreshed && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(200))
            refreshed = try await control("sessions/sticky-projects/refreshed")
        }
        XCTAssertTrue(refreshed)

        open.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(
            predicate: NSPredicate(format: "hittable == true AND selected == true"), object: row
        )], timeout: 8)
    }

    func testProjectHeadersStayAtTheTopWhileConversationsScroll() async throws {
        let device: PairingProxy
        do { device = try await control("sessions/sticky-projects/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        open.tap()

        let list = app.scrollViews["sessions.list"]
        let first = app.buttons["sessions.group.project:sticky-first"]
        let second = app.buttons["sessions.group.project:sticky-second"]
        let row = app.buttons["sessions.row.conv:sticky-first-1"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertTrue(row.isHittable)
        XCTAssertTrue(first.isHittable)
        let top = first.frame.minY
        let rowTop = row.frame.minY
        let start = list.coordinate(withNormalizedOffset: CGVector(dx: 0.55, dy: 0.78))
        let end = list.coordinate(withNormalizedOffset: CGVector(dx: 0.55, dy: 0.42))
        start.press(forDuration: 0.01, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0)
        XCTAssertTrue(first.isHittable)
        XCTAssertEqual(first.frame.minY, top, accuracy: 4)
        XCTAssertTrue(!row.isHittable || row.frame.minY < rowTop - 40)

        for _ in 0..<6 {
            if second.isHittable { break }
            list.swipeUp()
        }
        XCTAssertTrue(second.isHittable)
        if (second.value as? String)?.contains("Collapsed") == true { second.tap() }
        for _ in 0..<6 {
            if second.isHittable && abs(second.frame.minY - top) < 4 { break }
            list.swipeUp()
        }
        XCTAssertTrue(second.isHittable)
        XCTAssertEqual(second.frame.minY, top, accuracy: 4)
        XCTAssertFalse(first.isHittable)
    }

    func testCollapsingScrolledProjectKeepsProjectListVisible() async throws {
        let device: PairingProxy
        do { device = try await control("sessions/sticky-projects/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let _: Empty = try await control("sessions/sticky-projects/update", method: "POST")
        defer { Task { let _: Empty? = try? await self.control("sessions/sticky-projects/reset", method: "POST") } }

        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        open.tap()

        let list = app.scrollViews["sessions.list"]
        let first = app.buttons["sessions.group.project:sticky-first"]
        let second = app.buttons["sessions.group.project:sticky-second"]
        XCTAssertTrue(first.waitForExistence(timeout: 10))
        XCTAssertTrue(first.isHittable)

        // Collapse first, expand second (48 rows), scroll to the very bottom, then collapse second while pinned.
        first.tap()
        XCTAssertTrue(second.waitForExistence(timeout: 5))
        if (second.value as? String)?.contains("Collapsed") == true { second.tap() }
        let secondRow = app.buttons["sessions.row.conv:sticky-new-1"]
        XCTAssertTrue(secondRow.waitForExistence(timeout: 5))
        for _ in 0..<5 {
            list.swipeUp()
        }
        XCTAssertTrue(second.isHittable)
        second.tap()

        XCTAssertTrue(first.waitForExistence(timeout: 5), "First project header disappeared after collapsing deeply scrolled second project")
        XCTAssertTrue(first.isHittable, "First project header not hittable after collapsing deeply scrolled second project")
        XCTAssertTrue(second.waitForExistence(timeout: 5), "Second project header disappeared after collapsing")
        XCTAssertTrue(second.isHittable, "Second project header not hittable after collapsing")
    }

    func testSessionListHeaderButtonOrderAndActions() async throws {
        let device: PairingProxy
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        open.tap()
        let newSession = app.buttons["sessions.new"]
        let search = app.buttons["sessions.openSearch"]
        let close = app.buttons["sessions.close"]
        for button in [newSession, search, close] {
            XCTAssertTrue(button.isHittable)
        }
        XCTAssertLessThan(newSession.frame.midX, search.frame.midX)
        XCTAssertLessThan(search.frame.midX, close.frame.midX)
        XCTAssertEqual(close.label, "收起会话列表")
        search.tap()
        XCTAssertTrue(app.textFields["sessions.search"].isHittable)
        app.buttons["sessions.cancelSearch"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))
        await expectSidebar(close, visible: true)
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 5))
        XCTAssertTrue(open.waitForExistence(timeout: 5))
        // XCTest can report the visible glass toolbar button as unhittable after dismissal.
        open.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        await expectSidebar(newSession, visible: true)
        newSession.tap()
        XCTAssertTrue(newSession.waitForNonExistence(timeout: 5))
        XCTAssertTrue(open.waitForExistence(timeout: 5))
    }

    func testSessionListPagesWithHorizontalDrags() async throws {
        let device: PairingProxy
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        let run: Run = try await control("run", method: "POST")
        open.tap()
        let list = app.scrollViews["sessions.list"]
        XCTAssertGreaterThan(list.frame.width, app.frame.width * 0.9)
        XCTAssertEqual(list.frame.midX, app.frame.midX, accuracy: 2)
        let search = app.textFields["sessions.search"]
        XCTAssertFalse(search.isHittable)
        app.buttons["sessions.openSearch"].tap()
        search.typeText("test")
        capture("session-list-search", app)
        app.buttons["sessions.cancelSearch"].tap()
        XCTAssertFalse(search.isHittable)
        let project = app.buttons["sessions.group.project:" + run.project_id]
        XCTAssertTrue(project.waitForExistence(timeout: 8))
        if (project.value as? String)?.contains("已折叠") == true { project.tap() }
        let row = app.buttons["sessions.row.conv:" + run.conversation_id]
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        row.tap()
        let transcript = app.scrollViews["conversation.transcript"]
        XCTAssertTrue(transcript.waitForExistence(timeout: 8))
        let close = app.buttons["sessions.close"]
        let start = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.28, dy: 0.5))
        for delta in [CGVector(dx: 30, dy: -150), CGVector(dx: 30, dy: 150), CGVector(dx: 112, dy: 80)] {
            start.press(forDuration: 0.01, thenDragTo: start.withOffset(delta),
                        withVelocity: .fast, thenHoldForDuration: 0)
            XCTAssertTrue(open.isHittable, "A scroll with rightward drift must leave the conversation visible")
        }
        start.press(forDuration: 0.01, thenDragTo: start.withOffset(CGVector(dx: 120, dy: 4)))
        await expectSidebar(close, visible: true)
        let from = list.coordinate(withNormalizedOffset: CGVector(dx: 0.84, dy: 0.48))
        from.press(forDuration: 0.01, thenDragTo: from.withOffset(CGVector(dx: -46, dy: 2)),
                   withVelocity: .slow, thenHoldForDuration: 0.5)
        XCTAssertEqual(list.frame.midX, app.frame.midX, accuracy: 2)
        capture("session-list-full-page", app)
        from.press(forDuration: 0.01, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.17, dy: 0.48)))
        await expectSidebar(close, visible: false)
        await expectSidebar(open, visible: true)
        start.press(forDuration: 0.01, thenDragTo: start.withOffset(CGVector(dx: 48, dy: 3)),
                    withVelocity: .fast, thenHoldForDuration: 0)
        await expectSidebar(close, visible: true)
        close.tap()
        await expectSidebar(open, visible: true)
        open.tap()
        close.tap()
        await expectSidebar(open, visible: true)
    }

    func testSidebarSwipeBesideImageAndWideImageStripScrolling() async throws {
        let device: PairingProxy
        do { device = try await control("history/fixture", timeout: 10) }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let _: Empty = try await control("history/image-strip/enable", method: "POST", timeout: 10)
        addTeardownBlock {
            let _: Empty = try await self.control("history/image-strip/disable", method: "POST", timeout: 10)
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let open = app.buttons["home.sessions"]
        XCTAssertTrue(open.waitForExistence(timeout: 10))
        open.tap()
        let single = app.buttons["sessions.row.conv:image-strip-1"]
        XCTAssertTrue(single.waitForExistence(timeout: 8))
        single.tap()

        let transcript = app.scrollViews["conversation.transcript"]
        let thumbnail = transcript.buttons["Image 1.png"]
        XCTAssertTrue(thumbnail.waitForExistence(timeout: 8))
        let besideImage = thumbnail.coordinate(withNormalizedOffset: CGVector(dx: 1, dy: 0.5))
            .withOffset(CGVector(dx: 22, dy: 0))
        besideImage.press(forDuration: 0.01, thenDragTo: besideImage.withOffset(CGVector(dx: 140, dy: 2)),
                          withVelocity: .fast, thenHoldForDuration: 0)
        let close = app.buttons["sessions.close"]
        XCTAssertTrue(close.waitForExistence(timeout: 5), "A right swipe beside the thumbnail should open the sidebar")

        let wide = app.buttons["sessions.row.conv:image-strip-8"]
        XCTAssertTrue(wide.waitForExistence(timeout: 5))
        wide.tap()
        let fourth = transcript.buttons["Image 4.png"]
        XCTAssertTrue(fourth.waitForExistence(timeout: 8))
        let originalX = fourth.frame.midX
        let from = fourth.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.01, thenDragTo: from.withOffset(CGVector(dx: -140, dy: 1)),
                   withVelocity: .slow, thenHoldForDuration: 0.15)
        let shiftedX = fourth.frame.midX
        XCTAssertLessThan(shiftedX, originalX - 80)

        let shifted = fourth.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        shifted.press(forDuration: 0.01, thenDragTo: shifted.withOffset(CGVector(dx: 140, dy: 1)),
                      withVelocity: .slow, thenHoldForDuration: 0.15)
        XCTAssertGreaterThan(fourth.frame.midX, shiftedX + 80)
        XCTAssertFalse(close.exists, "A right swipe on the overflowing image strip should scroll the images")
        fourth.tap()
        let image = app.images["conversation.previewImage"]
        XCTAssertTrue(image.waitForExistence(timeout: 5))
        XCTAssertEqual(image.label, "Image 4.png")
    }

    func testDeviceTabsRestoreTheRunningConversation() async throws {
        let devices: [Fixture]
        do { devices = try await control("fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard devices.count == 2, URL(string: devices[0].address)?.path == "/" else {
            throw XCTSkip("Run the two loopback desktops with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = devices[0].address + "#pair=" + devices[0].code
        app.launch()
        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        let run: Run = try await control("run", method: "POST")
        sidebar.tap()
        let running = app.buttons["sessions.row.conv:" + run.conversation_id]
        let project = app.buttons["sessions.group.project:" + run.project_id]
        XCTAssertTrue(project.waitForExistence(timeout: 10))
        if (project.value as? String)?.contains("已折叠") == true { project.tap() }
        XCTAssertTrue(running.waitForExistence(timeout: 10))
        XCTAssertTrue((running.value as? String)?.contains("正在运行") == true)
        project.tap()
        XCTAssertTrue((project.value as? String)?.contains("正在运行") == true)
        XCTAssertFalse(running.exists)
        project.tap()
        XCTAssertTrue(running.waitForExistence(timeout: 8))
        running.tap()
        let stop = app.buttons["conversation.stop"]
        XCTAssertTrue(stop.waitForExistence(timeout: 8))
        let title = app.staticTexts["home.title"].label
        sidebar.tap()
        app.buttons["sessions.addDevice"].tap()
        pair(devices[1], in: app)
        XCTAssertTrue(sidebar.waitForExistence(timeout: 8))
        sidebar.tap()
        let first = app.buttons["sessions.device." + devices[0].address]
        let second = app.buttons["sessions.device." + devices[1].address]
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "selected == true"), object: second)], timeout: 8)
        XCTAssertEqual(first.label, devices[0].name)
        XCTAssertEqual(second.label, devices[1].name)
        let connected = NSPredicate(format: "value == %@", "已连接")
        for tab in [first, second] {
            await fulfillment(of: [XCTNSPredicateExpectation(predicate: connected, object: tab)], timeout: 20)
        }
        XCTAssertFalse(app.staticTexts["已连接电脑"].exists)
        XCTAssertFalse(running.exists)
        first.tap()
        let selected = NSPredicate(format: "selected == true")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: selected, object: first)], timeout: 8)
        XCTAssertTrue(running.waitForExistence(timeout: 8))
        capture("device-tabs-running-session", app)
        app.buttons["sessions.close"].tap()
        XCTAssertTrue(stop.waitForExistence(timeout: 8))
        XCTAssertEqual(app.staticTexts["home.title"].label, title)
        stop.tap()
        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launchEnvironment.removeValue(forKey: "NARO_UI_TEST_LOOPBACK_PAIRING")
        app.launch()
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        for tab in [first, second] {
            await fulfillment(of: [XCTNSPredicateExpectation(predicate: connected, object: tab)], timeout: 20)
        }
    }

    func testCloudDeviceTabsStayEnabledDuringAccountRefresh() async throws {
        guard let origin = ProcessInfo.processInfo.environment["NARO_ACCOUNT_FIXTURE"],
              URL(string: origin)?.host == "127.0.0.1" else {
            throw XCTSkip("Run the isolated account fixture with ios/tests/run-account-link.mjs")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.appearance", "light",
                               "-naro.ios.selected-device", "unpaired", "-naro.ios.relay-url", origin]
        app.launch()
        let login = app.buttons["使用 GitHub 继续"]
        XCTAssertTrue(login.waitForExistence(timeout: 10))
        login.tap()
        continueWebAuthentication(in: app)

        let firstDevice = app.buttons["devices.saved.mac"]
        XCTAssertTrue(firstDevice.waitForExistence(timeout: 10))
        let enabled = NSPredicate(format: "enabled == true")
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: enabled, object: firstDevice)], timeout: 5)
        firstDevice.tap()
        let sidebar = app.buttons["home.sessions"]
        XCTAssertTrue(sidebar.waitForExistence(timeout: 10))
        sidebar.tap()
        let first = app.buttons["sessions.device.mac"]
        let second = app.buttons["sessions.device.pc"]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        XCTAssertTrue(first.isSelected)
        XCTAssertTrue(second.exists)
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: enabled, object: first)], timeout: 5)
        capture("cloud-tabs-before-refresh", app)
        app.buttons["sessions.close"].tap()

        let _: Empty = try await control("fixture/hold-account", method: "POST", origin: origin)
        sidebar.tap()
        let _: Empty = try await control("fixture/wait-for-account", timeout: 8, origin: origin)
        capture("cloud-tabs-during-refresh", app)
        XCTAssertTrue(first.isEnabled && second.isEnabled)
        second.tap()
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "selected == true"), object: second)], timeout: 8)
        let _: Empty = try await control("fixture/release-account", method: "POST", origin: origin)

        let _: Empty = try await control("fixture/hold-account", method: "POST", origin: origin)
        app.buttons["sessions.addDevice"].tap()
        let row = app.buttons["devices.saved.mac"]
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        let _: Empty = try await control("fixture/wait-for-account", timeout: 8, origin: origin)
        XCTAssertTrue(row.isEnabled)
        row.tap()
        XCTAssertTrue(sidebar.waitForExistence(timeout: 8))
        sidebar.tap()
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        XCTAssertTrue(first.isSelected)
        let _: Empty = try await control("fixture/release-account", method: "POST", origin: origin)
    }

    func testLinkAnotherLoginAndLogout() throws {
        guard let origin = ProcessInfo.processInfo.environment["NARO_ACCOUNT_FIXTURE"],
              URL(string: origin)?.host == "127.0.0.1" else {
            throw XCTSkip("Run the isolated account fixture with ios/tests/run-account-link.mjs")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired",
                               "-naro.ios.relay-url", origin]
        app.launch()
        let login = app.buttons["使用 GitHub 继续"]
        XCTAssertTrue(login.waitForExistence(timeout: 10))
        login.tap()
        continueWebAuthentication(in: app)
        let settings = app.buttons["pairing.settings"]
        XCTAssertTrue(settings.waitForExistence(timeout: 15))
        settings.tap()
        let link = app.buttons["settings.link"]
        XCTAssertTrue(link.waitForExistence(timeout: 10))
        if !link.isHittable { app.swipeUp() }
        link.tap()
        app.buttons["settings.link.google"].tap()
        continueWebAuthentication(in: app)
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH %@ AND label CONTAINS %@", "已绑定", "Google")).firstMatch.waitForExistence(timeout: 15))
        let privacy = app.buttons["settings.privacy"]
        let logout = app.buttons["settings.logout"]
        let deletion = app.buttons["settings.delete"]
        if !logout.isHittable || logout.frame.maxY > app.frame.maxY - 34 { app.swipeUp() }
        XCTAssertGreaterThanOrEqual(deletion.frame.minY, privacy.frame.maxY)
        XCTAssertGreaterThan(logout.frame.minY, deletion.frame.maxY)
        XCTAssertEqual(logout.frame.minX, privacy.frame.minX, accuracy: 1)
        XCTAssertEqual(logout.frame.maxX, privacy.frame.maxX, accuracy: 1)
        XCTAssertGreaterThanOrEqual(logout.frame.height, 44)
        capture("settings-linked-account", app)
        logout.coordinate(withNormalizedOffset: CGVector(dx: 0.96, dy: 0.5)).tap()
        XCTAssertTrue(logout.waitForNonExistence(timeout: 10))
    }

    private func continueWebAuthentication(in app: XCUIApplication) {
        let labels = NSPredicate(format: "label IN %@", ["Continue", "继续"])
        for host in [XCUIApplication(bundleIdentifier: "com.apple.springboard"), app] {
            let proceed = host.buttons.matching(labels).firstMatch
            if proceed.waitForExistence(timeout: 5) {
                proceed.tap()
                return
            }
        }
    }

    func testNewConversationWelcomeKeepsSetupAndEngineInComposer() async throws {
        let device: PairingProxy
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs")
        }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired",
                               "-naro.ios.appearance", "dark"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        let newConversation = app.buttons["home.new"]
        XCTAssertTrue(newConversation.waitForExistence(timeout: 10))

        let greetings = [
            "想让什么跑起来？", "来，把点子做成第一版。", "卡住了？一起看看。",
            "给我一句话，我们开工。", "有个大胆的想法？说来听听。",
            "这次想从哪儿落笔？", "最棘手的是哪一块？", "遇到报错了？从第一行看起。",
            "哪段代码值得再读一遍？", "换个写法试试？", "有张草图？一起做成原型。",
            "哪一步慢了？一起找原因。", "哪件重复的事可以自动做？", "先试个最小的办法。",
            "把需求摊开，我们理一理。", "要不要先写个测试？", "从你最想改的那处开始。",
            "想给项目添点什么？", "有个猜想？来验证一下。", "把没做完的接着做吧。",
        ]
        let welcome = app.staticTexts["conversation.welcome"]
        XCTAssertTrue(welcome.waitForExistence(timeout: 5))
        let initialGreeting = welcome.label
        let initialIndex = try XCTUnwrap(greetings.firstIndex(of: initialGreeting))
        for offset in 1...greetings.count {
            newConversation.tap()
            let expected = greetings[(initialIndex + offset) % greetings.count]
            await fulfillment(of: [XCTNSPredicateExpectation(
                predicate: NSPredicate(format: "label == %@", expected), object: welcome
            )], timeout: 5)
        }
        XCTAssertEqual(welcome.frame.midX, app.frame.midX, accuracy: 2)
        XCTAssertFalse(app.staticTexts["工作目录"].exists)
        XCTAssertFalse(app.staticTexts["引擎"].exists)
        XCTAssertFalse(app.buttons["conversation.destination"].exists)
        XCTAssertFalse(app.buttons["conversation.engine.codex"].exists)

        let models = app.buttons["conversation.models"]
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        XCTAssertTrue(composer.isHittable)
        models.tap()
        let engines = app.segmentedControls["conversation.modelPanel.engine"]
        XCTAssertTrue(engines.waitForExistence(timeout: 5))
        XCTAssertEqual(engines.buttons.allElementsBoundByIndex.map(\.label), ["Codex", "Claude Code", "Antigravity", "Grok Build"])
        let codex = engines.buttons["conversation.modelPanel.engine.codex"]
        if !codex.isSelected { codex.tap() }
        XCTAssertTrue(codex.isSelected)
        models.tap()
        XCTAssertTrue(engines.waitForNonExistence(timeout: 5))
        capture("naro-new-conversation-greeting", app)
        composer.tap()
        composer.typeText("Keep this draft")
        XCTAssertEqual(welcome.label, initialGreeting)
        chooseComposerEngine("antigravity", in: app)
        chooseComposerEngine("claude", in: app)

        app.buttons["conversation.attach"].tap()
        app.buttons["conversation.setup"].tap()
        let folder = app.buttons["setup.destination"]
        XCTAssertTrue(folder.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["setup.files.pick"].waitForExistence(timeout: 5))
        folder.tap()
        let devices: [Fixture] = try await control("fixture")
        let cwd = try XCTUnwrap(devices.first).cwd
        chooseCustomFolder(cwd, in: app)
        app.buttons["setup.done"].tap()
        XCTAssertTrue(app.buttons["home.git"].waitForExistence(timeout: 5))

        openSidebarItem("sessions.settings", in: app)
        let settings = app.navigationBars["设置"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        settings.buttons.firstMatch.tap()
        XCTAssertTrue(settings.waitForNonExistence(timeout: 5))
        app.buttons["sessions.close"].tap()
        XCTAssertEqual(composer.value as? String, "Keep this draft")
        XCTAssertEqual(welcome.label, initialGreeting)
        models.tap()
        let claude = engines.buttons["conversation.modelPanel.engine.claude"]
        XCTAssertTrue(claude.waitForExistence(timeout: 5))
        XCTAssertTrue(claude.isSelected)
        capture("conversation-model-engine-picker-dark", app)
    }

    func testQuotaProviderPickerUsesNativeSegments() async throws {
        let device: PairingProxy
        do { device = try await control("history/fixture") }
        catch { throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs") }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code

        for appearance in ["light", "dark"] {
            app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired",
                                   "-naro.ios.appearance", appearance]
            app.launch()
            XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
            openSidebarItem("sessions.usage", in: app)
            let quotaTab = app.buttons["usage.page.quota"]
            let tokensTab = app.buttons["usage.page.tokens"]
            XCTAssertLessThan(quotaTab.frame.midX, tokensTab.frame.midX)
            XCTAssertTrue(quotaTab.isSelected)
            tokensTab.tap()
            XCTAssertTrue(tokensTab.isSelected)
            quotaTab.tap()
            XCTAssertTrue(quotaTab.isSelected)

            let picker = app.segmentedControls["usage.provider"]
            XCTAssertTrue(picker.waitForExistence(timeout: 5))
            let codex = picker.buttons["usage.provider.codex"]
            let claude = picker.buttons["usage.provider.claude"]
            let antigravity = picker.buttons["usage.provider.antigravity"]
            let grok = picker.buttons["usage.provider.grok"]
            XCTAssertEqual([codex.label, claude.label, antigravity.label, grok.label],
                           ["Codex", "Claude Code", "Antigravity", "Grok Build"])
            if !codex.isSelected { codex.tap() }
            XCTAssertTrue(codex.isSelected)
            XCTAssertTrue(app.staticTexts["Other model"].waitForExistence(timeout: 8))
            claude.tap()
            XCTAssertTrue(claude.isSelected)
            XCTAssertTrue(app.staticTexts["套餐额度"].waitForExistence(timeout: 8))
            antigravity.tap()
            XCTAssertTrue(antigravity.isSelected)
            XCTAssertTrue(app.staticTexts["Gemini Models"].waitForExistence(timeout: 10))
            capture("usage-quota-provider-" + appearance, app)
            codex.tap()
            XCTAssertTrue(codex.isSelected)
            XCTAssertTrue(app.staticTexts["Other model"].waitForExistence(timeout: 8))
            app.terminate()
        }
    }

    func testUsageReportsStayVisibleWhenReopenedAndRefreshed() async throws {
        let device: PairingProxy
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs")
        }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        openSidebarItem("sessions.usage", in: app)
        let quotaTab = app.buttons["usage.page.quota"]
        let tokensTab = app.buttons["usage.page.tokens"]
        let codexQuota = app.buttons["usage.provider.codex"]
        let tokens = app.descendants(matching: .any)["usage.total"].firstMatch
        let loading = app.descendants(matching: .any)["usage.loading"].firstMatch
        let quota = app.staticTexts["Other model"].firstMatch
        let updated = app.staticTexts["usage.updated"].firstMatch
        XCTAssertTrue(quotaTab.isSelected)
        tokensTab.tap()
        XCTAssertTrue(tokens.waitForExistence(timeout: 10))
        XCTAssertTrue(updated.waitForExistence(timeout: 4))
        let tokenValue = tokens.label
        let tokenDate = updated.label
        let emptyEngine = app.staticTexts["0 Tokens"].firstMatch
        if !emptyEngine.isHittable { app.swipeUp() }
        XCTAssertTrue(emptyEngine.isHittable)
        XCTAssertFalse(app.staticTexts["暂无 Token 记录。"].exists)
        if !quotaTab.isHittable { app.swipeDown() }
        quotaTab.tap()
        if !codexQuota.isSelected { codexQuota.tap() }
        XCTAssertTrue(quota.waitForExistence(timeout: 8))
        let resetTime = Date(timeIntervalSince1970: 1796154084).formatted(
            Date.FormatStyle(locale: Locale(identifier: "zh-CN"), timeZone: .current).month().day().hour().minute()
        )
        let reset = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "\(resetTime) 重置")).firstMatch
        XCTAssertTrue(reset.waitForExistence(timeout: 4))
        let quotaDate = updated.label
        app.buttons["关闭"].tap()

        let _: Empty = try await control("usage/hold", method: "POST")
        addTeardownBlock {
            var request = URLRequest(url: URL(string: "http://127.0.0.1:19743/usage/release")!)
            request.httpMethod = "POST"
            request.timeoutInterval = 2
            _ = try await URLSession.shared.data(for: request)
        }
        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launchEnvironment = [:]
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 10))
        openSidebarItem("sessions.usage", in: app)
        XCTAssertTrue(quotaTab.isSelected)
        if !codexQuota.isSelected { codexQuota.tap() }
        XCTAssertTrue(quota.waitForExistence(timeout: 4))
        XCTAssertFalse(loading.exists)
        XCTAssertEqual(updated.label, quotaDate)
        tokensTab.tap()
        XCTAssertTrue(tokens.waitForExistence(timeout: 4))
        XCTAssertFalse(loading.exists)
        XCTAssertEqual(tokens.label, tokenValue)
        XCTAssertEqual(updated.label, tokenDate)

        func heldRequests() async throws -> [String] {
            var held: [String] = []
            for _ in 0..<30 {
                let requests: [String] = try await control("usage/held")
                held = requests.filter { $0 == "usage" || $0 == "quotas/codex" }
                if held.count >= 2 { break }
                try await Task.sleep(for: .milliseconds(100))
            }
            return held.sorted()
        }
        // Disk-restored cache must trigger automatic revalidation, not skip the load.
        let automaticRequests = try await heldRequests()
        XCTAssertEqual(automaticRequests, ["quotas/codex", "usage"])
        app.buttons["刷新用量"].tap()
        XCTAssertTrue(tokens.exists)
        XCTAssertFalse(loading.exists)
        quotaTab.tap()
        app.buttons["刷新额度"].tap()
        XCTAssertTrue(quota.exists)
        XCTAssertFalse(loading.exists)
        XCUIDevice.shared.press(.home)
        app.activate()
        XCTAssertTrue(quota.waitForExistence(timeout: 4))
        let coalesced = try await heldRequests()
        XCTAssertEqual(coalesced, ["quotas/codex", "usage"])
        app.buttons["刷新额度"].tap()
        XCTAssertTrue(app.buttons["刷新额度"].waitForNonExistence(timeout: 3))
        let _: Empty = try await control("usage/release", method: "POST")
        XCTAssertTrue(app.buttons["刷新额度"].waitForExistence(timeout: 8))

        // With no in-flight load left, foreground resume itself must start a new one.
        let _: Empty = try await control("usage/hold", method: "POST")
        let successfulDate = updated.label
        XCUIDevice.shared.press(.home)
        app.activate()
        XCTAssertTrue(quota.waitForExistence(timeout: 4))
        var resumed: [String] = []
        for _ in 0..<30 {
            resumed = try await control("usage/held")
            if !resumed.isEmpty { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(resumed, ["quotas/codex"])
        XCTAssertEqual(updated.label, successfulDate)
        XCTAssertFalse(loading.exists)
        // The existing fixture can hold a read until URLSession times out (42 seconds).
        let failed = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "无法连接电脑")).firstMatch
        XCTAssertTrue(failed.waitForExistence(timeout: 55))
        XCTAssertTrue(quota.exists)
        XCTAssertEqual(updated.label, successfulDate)
        XCTAssertFalse(loading.exists)
        let _: Empty = try await control("usage/release", method: "POST")
        app.buttons["刷新额度"].tap()
        XCTAssertTrue(app.buttons["刷新额度"].waitForExistence(timeout: 8))
        XCTAssertTrue(failed.waitForNonExistence(timeout: 8))
        XCTAssertTrue(quota.exists)
    }

    func testReasoningEffortDisplayCanSwitchBetweenColorAndText() async throws {
        let devices: [PairingProxy]
        do {
            devices = try await control("fixture")
        } catch {
            throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs")
        }
        let device = try XCTUnwrap(devices.first)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let models = app.buttons["conversation.models"]
        XCTAssertTrue(models.waitForExistence(timeout: 15))
        openSidebarItem("sessions.settings", in: app)
        let settings = app.navigationBars["设置"]
        XCTAssertTrue(settings.waitForExistence(timeout: 5))
        let display = app.buttons["settings.effortDisplay"]
        XCTAssertTrue(display.waitForExistence(timeout: 5))

        display.tap()
        app.buttons["settings.effortDisplay.text"].tap()
        XCTAssertEqual(display.value as? String, "文字")
        settings.buttons.firstMatch.tap()
        XCTAssertTrue(settings.waitForNonExistence(timeout: 5))
        app.buttons["sessions.close"].tap()
        capture("reasoning-effort-text", app)

        openSidebarItem("sessions.settings", in: app)
        XCTAssertEqual(display.value as? String, "文字")
        display.tap()
        app.buttons["settings.effortDisplay.color"].tap()
        XCTAssertEqual(display.value as? String, "颜色")
        settings.buttons.firstMatch.tap()
        XCTAssertTrue(settings.waitForNonExistence(timeout: 5))
        app.buttons["sessions.close"].tap()
        capture("reasoning-effort-color", app)
    }

    func testSettingsPageReturnsToTheSameConversationAndDraft() async throws {
        let device: PairingProxy
        do {
            device = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local fixture with ios/tests/run-smoke.mjs")
        }
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let sessions = app.buttons["home.sessions"]
        XCTAssertTrue(sessions.waitForExistence(timeout: 10))
        sessions.tap()
        let row = app.buttons["sessions.row.codex:d637f227-050d-484d-bfa7-d43678be869a"]
        XCTAssertTrue(row.waitForExistence(timeout: 8))
        row.tap()
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        XCTAssertTrue(composer.waitForExistence(timeout: 8))
        let title = app.staticTexts["home.title"].label
        composer.tap()
        composer.typeText("Keep this draft")

        openSidebarItem("sessions.settings", in: app, captureFooter: true)
        let settingsBar = app.navigationBars["设置"]
        XCTAssertTrue(settingsBar.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["sessions.settings"].isHittable)
        XCTAssertFalse(sessions.isHittable)
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))
        let appearance = app.buttons["settings.appearance"]
        appearance.tap()
        let light = app.buttons["settings.appearance.light"]
        XCTAssertTrue(light.waitForExistence(timeout: 5))
        light.tap()
        XCTAssertEqual(appearance.value as? String, "浅色")
        capture("settings-page-light", app)
        appearance.tap()
        app.buttons["settings.appearance.dark"].tap()
        XCTAssertEqual(appearance.value as? String, "深色")
        capture("settings-page-dark", app)
        appearance.tap()
        app.buttons["settings.appearance.system"].tap()

        settingsBar.buttons.firstMatch.tap()
        XCTAssertTrue(settingsBar.waitForNonExistence(timeout: 5))
        app.buttons["sessions.close"].tap()
        XCTAssertEqual(app.staticTexts["home.title"].label, title)
        XCTAssertEqual(composer.value as? String, "Keep this draft")

        openSidebarItem("sessions.settings", in: app)
        XCTAssertTrue(settingsBar.waitForExistence(timeout: 5))
        let leftEdge = app.coordinate(withNormalizedOffset: CGVector(dx: 0.005, dy: 0.6))
        let rightSide = app.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.6))
        leftEdge.press(forDuration: 0.05, thenDragTo: rightSide)
        XCTAssertTrue(settingsBar.waitForNonExistence(timeout: 5))
        app.buttons["sessions.close"].tap()
        XCTAssertEqual(composer.value as? String, "Keep this draft")
    }

    func testRemoteFileAndGitAccessShowSeparateHostSettings() async throws {
        let devices: [Fixture]
        do {
            devices = try await control("fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let device = try XCTUnwrap(devices.dropFirst().first)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "en", "-naro.ios.selected-device", "unpaired"]
        app.launch()
        pair(device, in: app)

        let attach = app.buttons["conversation.attach"]
        XCTAssertTrue(attach.waitForExistence(timeout: 8))
        attach.tap()
        app.buttons["conversation.setup"].tap()
        let location = app.buttons["setup.destination"]
        XCTAssertTrue(location.waitForExistence(timeout: 8))
        location.tap()
        chooseCustomFolder(device.cwd, in: app)

        let settingsPath = "Settings → Privacy → Allow remote file access"
        let instruction = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", settingsPath))
        app.buttons["setup.files.pick"].tap()
        let fileContext = app.navigationBars["File context"]
        XCTAssertTrue(fileContext.waitForExistence(timeout: 8))
        XCTAssertTrue(instruction.firstMatch.waitForExistence(timeout: 8))

        app.buttons["setup.files.browse"].tap()
        let browser = app.navigationBars["Browse computer files"]
        XCTAssertTrue(browser.waitForExistence(timeout: 8))
        XCTAssertTrue(instruction.firstMatch.waitForExistence(timeout: 8))
        XCTAssertFalse(app.staticTexts["README.md"].exists)

        let _: Empty = try await control("second-device/enable-file-access", method: "POST")
        app.buttons["Retry"].tap()
        XCTAssertTrue(app.staticTexts["README.md"].waitForExistence(timeout: 8))
        XCTAssertTrue(instruction.firstMatch.waitForNonExistence(timeout: 5))

        browser.buttons.firstMatch.tap()
        fileContext.buttons.firstMatch.tap()
        app.buttons["setup.done"].tap()

        app.buttons["home.git"].tap()
        let gitSettingsPath = "Settings → Privacy → Allow remote Git access"
        let gitInstruction = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", gitSettingsPath)).firstMatch
        XCTAssertTrue(gitInstruction.waitForExistence(timeout: 8))
        let edited = app.descendants(matching: .any)["git.file.unstaged.README.md"].firstMatch
        XCTAssertFalse(edited.exists)

        let _: Empty = try await control("second-device/enable-git-access", method: "POST")
        app.buttons["git.actions"].tap()
        app.buttons["Refresh"].tap()
        XCTAssertTrue(edited.waitForExistence(timeout: 8))
        XCTAssertTrue(gitInstruction.waitForNonExistence(timeout: 5))
    }

    func testFirstMessageStartsAtTopAndStaysThereWhileStreaming() async throws {
        let devices: [Fixture]
        do {
            devices = try await control("fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let device = try XCTUnwrap(devices.first)
        guard URL(string: device.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = device.address + "#pair=" + device.code
        app.launch()

        let toolbarButton = app.buttons["home.sessions"]
        XCTAssertTrue(toolbarButton.waitForExistence(timeout: 8))
        chooseComposerEngine("antigravity", in: app)

        let prompt = "Keep the first reply short"
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        composer.tap()
        composer.typeText(prompt)
        let send = app.buttons["conversation.send"]
        await fulfillment(
            of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: send)],
            timeout: 8
        )
        send.tap()
        XCTAssertTrue(app.buttons["destination.location"].waitForExistence(timeout: 8))
        chooseCustomFolder(device.cwd, in: app)
        XCTAssertEqual(composer.value as? String, prompt)
        send.tap()
        let message = app.scrollViews["conversation.transcript"].staticTexts[prompt].firstMatch
        XCTAssertTrue(message.waitForExistence(timeout: 8))
        XCTAssertFalse(app.staticTexts["conversation.welcome"].exists)
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))

        let initialGap = message.frame.minY - toolbarButton.frame.maxY
        XCTAssertGreaterThanOrEqual(initialGap, 0)
        XCTAssertLessThan(initialGap, 55)

        let _: Empty = try await control("ios-short-reply-first", method: "POST")
        XCTAssertTrue(app.staticTexts["Here is the first line."].firstMatch.waitForExistence(timeout: 8))
        await fulfillment(
            of: [XCTNSPredicateExpectation(
                predicate: NSPredicate(format: "label == %@", "A short conversation"), object: app.staticTexts["home.title"]
            )], timeout: 8
        )
        XCTAssertEqual(message.frame.minY - toolbarButton.frame.maxY, initialGap, accuracy: 2)

        let _: Empty = try await control("ios-short-reply-second", method: "POST")
        XCTAssertTrue(app.staticTexts["Here is the second line."].firstMatch.waitForExistence(timeout: 8))
        XCTAssertEqual(message.frame.minY - toolbarButton.frame.maxY, initialGap, accuracy: 2)
        let stop = app.buttons["conversation.stop"]
        XCTAssertTrue(stop.isHittable)
        stop.tap()
        XCTAssertTrue(stop.waitForNonExistence(timeout: 8))
    }

    func testLiveActivityAppearsBeforeTheRunIsAcknowledged() async throws {
        let devices: [Fixture]
        let proxy: PairingProxy
        do {
            devices = try await control("fixture")
            proxy = try await control("history/fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        let fixture = try XCTUnwrap(devices.first)
        guard URL(string: proxy.address)?.path == "/" else {
            throw XCTSkip("Run the loopback fixture with NARO_IOS_SMOKE_LOCAL=1")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launchEnvironment["NARO_UI_TEST_LOOPBACK_PAIRING"] = proxy.address + "#pair=" + proxy.code
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 8))
        chooseComposerEngine("antigravity", in: app)
        openWorkingFolder(in: app)
        chooseCustomFolder(fixture.cwd, in: app)
        app.buttons["setup.done"].tap()

        let _: Empty = try await control("send/hold", method: "POST")
        addTeardownBlock {
            let _: Empty = try await self.control("send/accept", method: "POST")
        }
        let prompt = "Keep the first reply short"
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        composer.tap()
        composer.typeText(prompt)
        let send = app.buttons["conversation.send"]
        await fulfillment(
            of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: send)],
            timeout: 8
        )
        send.tap()
        var heldSends = 0
        for _ in 0..<30 {
            heldSends = try await control("send/held")
            if heldSends != 0 { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(heldSends, 1)

        XCUIDevice.shared.press(.home)
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let top = springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.17, dy: 0.003))
        let center = springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.17, dy: 0.65))
        top.press(forDuration: 0.1, thenDragTo: center)
        for label in ["始终允许", "Always Allow", "允许", "Allow"] {
            let allow = springboard.buttons[label].firstMatch
            if allow.exists {
                allow.tap()
                break
            }
        }
        let starting = activityStatus("正在提交", in: springboard)
        XCTAssertTrue(starting.waitForExistence(timeout: 5), "The activity must appear while the send is still held")
        XCTAssertTrue(activityStatus(prompt, in: springboard).exists, "The pending activity must identify the task")
        capture("live-activity-before-run-acknowledgement", springboard)

        let _: Empty = try await control("send/accept", method: "POST")
        let running = activityStatus(["正在启动", "正在思考", "运行中"], in: springboard)
        XCTAssertTrue(running.waitForExistence(timeout: 8), "The same activity must begin running in the background")
        XCTAssertFalse(starting.exists)

        let _: Empty = try await control("ios-short-reply-first", method: "POST")
        let writing = activityStatus("正在生成回复", in: springboard)
        XCTAssertTrue(writing.waitForExistence(timeout: 8), "The activity must show that a reply is being written")
        XCTAssertTrue(activityStatus(["A short conversation", prompt], in: springboard).exists,
                      "The activity must identify the conversation while its title syncs")
        capture("live-activity-task-and-operation", springboard)

        let _: Empty = try await control("ios-short-reply-finish", method: "POST")
        let completed = activityStatus("已完成", in: springboard)
        XCTAssertTrue(completed.waitForExistence(timeout: 8), "The activity must complete before Naro returns to the foreground")
        XCTAssertNotEqual(app.state, .runningForeground)
        capture("live-activity-completed-in-background", springboard)
        completed.tap()
        XCTAssertTrue(app.scrollViews["conversation.transcript"].staticTexts[prompt].waitForExistence(timeout: 8))
        XCTAssertTrue(app.staticTexts["Here is the first line."].waitForExistence(timeout: 8))
    }

    func testPairSwitchResumeAndInspectWorkspace() async throws {
        let devices: [Fixture]
        do {
            devices = try await control("fixture")
        } catch {
            throw XCTSkip("Start the local Rust and Go fixture with ios/tests/run-smoke.mjs")
        }
        XCTAssertEqual(devices.count, 2)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launch()
        guard app.textFields["pairing.address"].waitForExistence(timeout: 5) else {
            XCTFail("Run this fixture test on a simulator without an existing Naro pairing")
            return
        }
        capture("01-pairing", app)
        pair(devices[0], in: app)
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 8))
        capture("02-native-composer", app)
        let composer = app.descendants(matching: .any)["conversation.composer"].firstMatch
        composer.tap()
        composer.typeText("Keep this draft")
        chooseComposerEngine("claude", in: app)
        XCTAssertEqual(composer.value as? String, "Keep this draft")
        openWorkingFolder(in: app)
        chooseCustomFolder(devices[0].cwd, in: app)
        app.buttons["setup.done"].tap()
        XCTAssertEqual(composer.value as? String, "Keep this draft")

        app.terminate()
        app.launchArguments = ["-naro.ios.language", "zh-CN"]
        app.launch()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 8))
        let run: Run = try await control("run", method: "POST")
        app.buttons["home.sessions"].tap()
        let running = app.buttons["sessions.row.conv:" + run.conversation_id]
        let project = app.buttons["sessions.group.project:" + run.project_id]
        XCTAssertTrue(project.waitForExistence(timeout: 10))
        if (project.value as? String)?.contains("已折叠") == true { project.tap() }
        XCTAssertTrue(running.waitForExistence(timeout: 12))
        let sidebar = app.buttons["sessions.close"]
        XCTAssertTrue(sidebar.exists)
        let list = app.scrollViews["sessions.list"]
        XCTAssertGreaterThan(list.frame.width, app.frame.width * 0.9)
        XCTAssertEqual(list.frame.midX, app.frame.midX, accuracy: 2)
        XCTAssertFalse(app.buttons["home.sessions"].isHittable)
        capture("03-native-sidebar", app)
        running.tap()
        XCTAssertTrue(app.buttons["conversation.stop"].waitForExistence(timeout: 10))
        XCTAssertFalse(sidebar.isHittable)
        let speed = app.buttons["conversation.fast"]
        XCTAssertTrue(speed.waitForExistence(timeout: 8))
        XCTAssertEqual(speed.label, "快速模式")
        speed.tap()
        XCTAssertEqual(speed.label, "标准速度")
        speed.tap()
        XCTAssertEqual(speed.label, "快速模式")
        let title = app.staticTexts["home.title"]
        let longTitle = "验证 Naro 的长会话标题在 iPhone 上会在末尾截断并为两侧按钮留出空间"
        await fulfillment(
            of: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", longTitle), object: title)],
            timeout: 8
        )
        XCTAssertGreaterThanOrEqual(title.frame.minX, app.buttons["home.sessions"].frame.maxX)
        XCTAssertLessThanOrEqual(title.frame.maxX, app.buttons["home.git"].frame.minX)
        let _: Empty = try await control("delta", method: "POST")
        let reply = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "第二段")).firstMatch
        XCTAssertTrue(reply.waitForExistence(timeout: 10))
        let transcript = app.scrollViews["conversation.transcript"].firstMatch
        XCTAssertTrue(transcript.exists)
        let center = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.33, dy: 0.76))
        center.press(forDuration: 0.01, thenDragTo: transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.68, dy: 0.36)))
        XCTAssertFalse(sidebar.isHittable)
        let shortDrag = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.45, dy: 0.76))
        center.press(forDuration: 0.01, thenDragTo: shortDrag, withVelocity: .slow, thenHoldForDuration: 0.7)
        XCTAssertFalse(sidebar.isHittable)
        let replyStart = reply.coordinate(withNormalizedOffset: CGVector(dx: 0.4, dy: 0.5))
        let replyEnd = replyStart.withOffset(CGVector(dx: 104, dy: 30))
        replyStart.press(forDuration: 0.01, thenDragTo: replyEnd, withVelocity: .slow, thenHoldForDuration: 0.7)
        await expectSidebar(sidebar, visible: true)
        let expandedSidebarButtonX = sidebar.frame.minX
        XCTAssertTrue(list.exists)
        let sidebarStart = list.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.55))
        let diagonalClose = list.coordinate(withNormalizedOffset: CGVector(dx: 0.50, dy: 0.15))
        sidebarStart.press(forDuration: 0.01, thenDragTo: diagonalClose)
        XCTAssertTrue(sidebar.isHittable)
        let shortClose = list.coordinate(withNormalizedOffset: CGVector(dx: 0.55, dy: 0.55))
        sidebarStart.press(forDuration: 0.01, thenDragTo: shortClose, withVelocity: .slow, thenHoldForDuration: 0.7)
        try await Task.sleep(for: .milliseconds(450))
        XCTAssertTrue(sidebar.isHittable)
        XCTAssertEqual(sidebar.frame.minX, expandedSidebarButtonX, accuracy: 2)
        let longClose = list.coordinate(withNormalizedOffset: CGVector(dx: 0.20, dy: 0.55))
        sidebarStart.press(forDuration: 0.01, thenDragTo: longClose, withVelocity: .slow, thenHoldForDuration: 0.7)
        await expectSidebar(sidebar, visible: false)

        center.press(forDuration: 0.01, thenDragTo: shortDrag, withVelocity: .fast, thenHoldForDuration: 0)
        await expectSidebar(sidebar, visible: true)
        let rightSide = app.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.65))
        let flickEnd = app.coordinate(withNormalizedOffset: CGVector(dx: 0.66, dy: 0.65))
        rightSide.press(forDuration: 0.01, thenDragTo: flickEnd, withVelocity: .fast, thenHoldForDuration: 0)
        await expectSidebar(sidebar, visible: false)

        let prompt = app.staticTexts["wait until cancelled"].firstMatch
        XCTAssertTrue(prompt.exists)
        let promptFrame = prompt.frame
        XCTAssertTrue(transcript.frame.contains(CGPoint(x: promptFrame.midX, y: promptFrame.midY)))
        let promptStart = prompt.coordinate(withNormalizedOffset: CGVector(dx: 0.15, dy: 0.5))
        let promptEnd = promptStart.withOffset(CGVector(dx: 94, dy: 12))
        promptStart.press(forDuration: 0.01, thenDragTo: promptEnd, withVelocity: .slow, thenHoldForDuration: 0.7)
        await expectSidebar(sidebar, visible: true)
        sidebar.tap()
        capture("03-live-conversation", app)

        if #available(iOS 27, *) {
            promptStart.press(forDuration: 0.9)
            // Drag the trailing selection handle of the first word, "wait".
            let selectedPromptFrame = prompt.frame
            let selectionHandle = prompt.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(
                dx: selectedPromptFrame.width * 0.21, dy: selectedPromptFrame.height * 1.25
            ))
            selectionHandle.press(
                forDuration: 0.01, thenDragTo: selectionHandle.withOffset(CGVector(dx: 96, dy: 0)),
                withVelocity: .slow, thenHoldForDuration: 0.2
            )
            await expectSidebar(sidebar, visible: false)
        }

        app.buttons["conversation.stop"].tap()
        XCTAssertTrue(app.staticTexts["已停止"].waitForExistence(timeout: 8))

        app.buttons["home.sessionActions"].tap()
        XCTAssertTrue(app.staticTexts["session.menu.title"].waitForExistence(timeout: 5))
        capture("04-session-menu", app)
        app.buttons["关闭"].tap()
        app.buttons["home.git"].tap()
        let edited = app.descendants(matching: .any)["git.file.unstaged.README.md"].firstMatch
        XCTAssertTrue(edited.waitForExistence(timeout: 10))
        capture("04-git", app)
        app.buttons["关闭"].tap()
        openSidebarItem("sessions.usage", in: app)
        app.buttons["usage.page.tokens"].tap()
        let tokens = app.descendants(matching: .any)["usage.total"].firstMatch
        XCTAssertTrue(tokens.waitForExistence(timeout: 10))
        capture("05-usage", app)
        app.buttons["usage.page.quota"].tap()
        app.buttons["usage.provider.antigravity"].tap()
        let quotaLoading = app.descendants(matching: .any)["usage.loading"].firstMatch
        XCTAssertTrue(quotaLoading.waitForExistence(timeout: 5))
        XCTAssertEqual(quotaLoading.frame.midX, app.frame.midX, accuracy: 2)
        XCTAssertEqual(app.navigationBars["用量"].progressIndicators.count, 0)
        capture("05-quota-loading", app)
        XCTAssertTrue(app.staticTexts["Gemini Models"].waitForExistence(timeout: 10))
        XCTAssertTrue(quotaLoading.waitForNonExistence(timeout: 3))
        app.buttons["关闭"].tap()

        openSidebarItem("sessions.addDevice", in: app)
        pair(devices[1], in: app)
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 8))
        openSidebarItem("sessions.addDevice", in: app)
        let deviceID = try XCTUnwrap(URL(string: devices[0].address)).lastPathComponent
        let first = app.buttons["devices.saved." + deviceID]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        first.tap()
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 8))
        openSidebarItem("sessions.addDevice", in: app)
        XCTAssertTrue(app.navigationBars["设备列表"].waitForExistence(timeout: 8))
    }

    private func expectSidebar(_ sidebar: XCUIElement, visible: Bool) async {
        let predicate = NSPredicate(format: "hittable == %@", NSNumber(value: visible))
        await fulfillment(of: [XCTNSPredicateExpectation(predicate: predicate, object: sidebar)], timeout: 5)
    }

    private func pair(_ device: Fixture, in app: XCUIApplication) {
        let address = app.textFields["pairing.address"]
        XCTAssertTrue(address.waitForExistence(timeout: 6))
        address.tap()
        let link = device.address + "#pair=" + device.code
        address.typeText(link)
        XCTAssertEqual(address.value as? String, link)
        app.buttons["pairing.connect"].tap()
    }

    private func chooseComposerEngine(_ engine: String, in app: XCUIApplication) {
        let models = app.buttons["conversation.models"]
        XCTAssertTrue(models.waitForExistence(timeout: 8))
        models.tap()
        let pickerID = "conversation.modelPanel.engine"
        let picker = app.buttons[pickerID]
        XCTAssertTrue(picker.waitForExistence(timeout: 8))
        picker.tap()
        let option = app.buttons[pickerID + "." + engine]
        XCTAssertTrue(option.waitForExistence(timeout: 8))
        let name = option.label
        option.tap()
        XCTAssertTrue(option.waitForNonExistence(timeout: 5))
        XCTAssertEqual(picker.value as? String, name)
        models.tap()
        XCTAssertTrue(picker.waitForNonExistence(timeout: 5))
    }

    private func openWorkingFolder(in app: XCUIApplication) {
        app.buttons["conversation.attach"].tap()
        app.buttons["conversation.setup"].tap()
        let folder = app.buttons["setup.destination"]
        XCTAssertTrue(folder.waitForExistence(timeout: 8))
        folder.tap()
    }

    private func chooseCustomFolder(_ cwd: String, in app: XCUIApplication) {
        let location = app.buttons["destination.location"]
        XCTAssertTrue(location.waitForExistence(timeout: 8))
        location.tap()
        app.buttons["destination.custom"].tap()
        let path = app.descendants(matching: .any)["destination.path"].firstMatch
        XCTAssertTrue(path.waitForExistence(timeout: 8))
        if path.value as? String != cwd {
            path.tap()
            if let prior = path.value as? String, prior != path.placeholderValue, !prior.isEmpty {
                path.typeKey("a", modifierFlags: .command)
            }
            path.typeText(cwd)
            XCTAssertEqual(path.value as? String, cwd)
        }
        let done = app.buttons["destination.done"]
        done.tap()
        XCTAssertTrue(done.waitForNonExistence(timeout: 5))
    }

    private func activityStatus(_ status: String, in springboard: XCUIApplication) -> XCUIElement {
        activityStatus([status], in: springboard)
    }

    private func activityStatus(_ statuses: [String], in springboard: XCUIApplication) -> XCUIElement {
        let predicates = statuses.map { NSPredicate(format: "label CONTAINS %@", $0) }
        return springboard.descendants(matching: .any)
            .matching(NSCompoundPredicate(orPredicateWithSubpredicates: predicates)).firstMatch
    }

    private func openSidebarItem(_ id: String, in app: XCUIApplication, captureFooter: Bool = false) {
        app.buttons["home.sessions"].tap()
        let item = app.buttons[id]
        XCTAssertTrue(item.waitForExistence(timeout: 5))
        if captureFooter {
            let usage = app.buttons["sessions.usage"]
            let settings = app.buttons["sessions.settings"]
            XCTAssertTrue(usage.isHittable && settings.isHittable)
            XCTAssertEqual(usage.label, "用量")
            XCTAssertEqual(settings.label, "设置")
            capture("sidebar-footer", app)
        }
        item.tap()
    }

    private func capture(_ name: String, _ app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private struct Empty: Decodable {}

    private func control<T: Decodable>(
        _ endpoint: String, method: String = "GET", timeout: TimeInterval = 2, origin: String? = nil
    ) async throws -> T {
        let port = ProcessInfo.processInfo.environment["NARO_IOS_FIXTURE_PORT"] ?? "19743"
        let base = origin ?? "http://127.0.0.1:" + port
        var request = URLRequest(url: URL(string: base + "/" + endpoint)!)
        request.httpMethod = method
        request.timeoutInterval = timeout
        let (data, response) = try await URLSession.shared.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            throw NSError(domain: "Fixture", code: 1, userInfo: [
                NSLocalizedDescriptionKey: String(decoding: data, as: UTF8.self)
            ])
        }
        return try JSONDecoder().decode(T.self, from: data)
    }
}
