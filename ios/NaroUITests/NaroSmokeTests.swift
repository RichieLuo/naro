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

    func testSessionListSearchAndBackButtonOrder() async throws {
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
        let search = app.buttons["sessions.openSearch"]
        let back = app.buttons["sessions.close"]
        XCTAssertLessThan(app.buttons["sessions.new"].frame.midX, search.frame.midX)
        XCTAssertLessThan(search.frame.midX, back.frame.midX)
        search.tap()
        XCTAssertTrue(app.textFields["sessions.search"].isHittable)
        app.buttons["sessions.cancelSearch"].tap()
        back.tap()
        await expectSidebar(open, visible: true)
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

    func testNewConversationWelcomeOffersWorkspaceAndEngineSelection() async throws {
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
        let newConversation = app.buttons["home.new"]
        XCTAssertTrue(newConversation.waitForExistence(timeout: 10))
        newConversation.tap()

        XCTAssertTrue(app.buttons["conversation.destination"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.segmentedControls.buttons["Claude Code"].exists)
        XCTAssertFalse(app.buttons["更多设置"].exists)
        app.buttons["conversation.attach"].tap()
        app.buttons["会话配置"].tap()
        XCTAssertTrue(app.buttons["setup.files.pick"].waitForExistence(timeout: 5))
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
        let tokens = app.descendants(matching: .any)["usage.total"].firstMatch
        let loading = app.descendants(matching: .any)["usage.loading"].firstMatch
        let quota = app.staticTexts["Other model"].firstMatch
        let updated = app.staticTexts["usage.updated"].firstMatch
        XCTAssertTrue(tokens.waitForExistence(timeout: 10))
        XCTAssertTrue(updated.waitForExistence(timeout: 4))
        let tokenValue = tokens.label
        let tokenDate = updated.label
        app.buttons["usage.page.quota"].tap()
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
        XCTAssertTrue(tokens.waitForExistence(timeout: 4))
        XCTAssertFalse(loading.exists)
        XCTAssertEqual(tokens.label, tokenValue)
        XCTAssertEqual(updated.label, tokenDate)
        app.buttons["usage.page.quota"].tap()
        XCTAssertTrue(quota.waitForExistence(timeout: 4))
        XCTAssertFalse(loading.exists)
        XCTAssertEqual(updated.label, quotaDate)

        func heldRequests() async throws -> [String] {
            var held: [String] = []
            for _ in 0..<30 {
                held = try await control("usage/held")
                if held.count >= 2 { break }
                try await Task.sleep(for: .milliseconds(100))
            }
            return held.sorted()
        }
        // Disk-restored cache must trigger automatic revalidation, not skip the load.
        let automaticRequests = try await heldRequests()
        XCTAssertEqual(automaticRequests, ["quotas/codex", "usage"])
        app.buttons["usage.page.tokens"].tap()
        app.buttons["刷新用量"].tap()
        XCTAssertTrue(tokens.exists)
        XCTAssertFalse(loading.exists)
        app.buttons["usage.page.quota"].tap()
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

        let location = app.buttons["conversation.destination"]
        XCTAssertTrue(location.waitForExistence(timeout: 8))
        location.tap()
        app.buttons["destination.location"].tap()
        app.buttons["destination.custom"].tap()
        let path = app.descendants(matching: .any)["destination.path"].firstMatch
        XCTAssertTrue(path.waitForExistence(timeout: 8))
        path.tap()
        path.typeText(device.cwd)
        app.buttons["destination.done"].tap()

        let settingsPath = "Settings → Privacy → Allow remote file access"
        let instruction = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", settingsPath))
        app.buttons["conversation.attach"].tap()
        app.buttons["Session setup"].tap()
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
        app.buttons["Done"].tap()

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
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launch()
        let device = try XCTUnwrap(devices.first)
        pair(device, in: app)

        let toolbarButton = app.buttons["home.sessions"]
        XCTAssertTrue(toolbarButton.waitForExistence(timeout: 8))
        chooseAntigravityWorkspace(device.cwd, in: app)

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
        let message = app.scrollViews["conversation.transcript"].staticTexts[prompt].firstMatch
        XCTAssertTrue(message.waitForExistence(timeout: 8))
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
        let device = Fixture(name: fixture.name, address: proxy.address, code: proxy.code, cwd: fixture.cwd)
        let app = XCUIApplication()
        app.launchArguments = ["-naro.ios.language", "zh-CN", "-naro.ios.selected-device", "unpaired"]
        app.launch()
        pair(device, in: app)
        XCTAssertTrue(app.buttons["home.sessions"].waitForExistence(timeout: 8))
        chooseAntigravityWorkspace(device.cwd, in: app)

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
        let claude = app.buttons["conversation.engine.claude"]
        XCTAssertTrue(claude.waitForExistence(timeout: 8))
        claude.tap()
        XCTAssertEqual(composer.value as? String, "Keep this draft")
        app.buttons["conversation.destination"].tap()
        XCTAssertTrue(app.buttons["destination.done"].waitForExistence(timeout: 5))
        app.buttons["destination.done"].tap()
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

    private func chooseAntigravityWorkspace(_ cwd: String, in app: XCUIApplication) {
        app.buttons["conversation.destination"].tap()
        let provider = app.buttons["destination.engine.antigravity"]
        XCTAssertTrue(provider.waitForExistence(timeout: 8))
        provider.tap()
        app.buttons["destination.location"].tap()
        app.buttons["destination.custom"].tap()
        let path = app.descendants(matching: .any)["destination.path"].firstMatch
        XCTAssertTrue(path.waitForExistence(timeout: 8))
        path.tap()
        path.typeText(cwd)
        app.buttons["destination.done"].tap()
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

    private func control<T: Decodable>(_ endpoint: String, method: String = "GET") async throws -> T {
        var request = URLRequest(url: URL(string: "http://127.0.0.1:19743/" + endpoint)!)
        request.httpMethod = method
        request.timeoutInterval = 2
        let (data, response) = try await URLSession.shared.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            throw NSError(domain: "Fixture", code: 1, userInfo: [
                NSLocalizedDescriptionKey: String(decoding: data, as: UTF8.self)
            ])
        }
        return try JSONDecoder().decode(T.self, from: data)
    }
}
