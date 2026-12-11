package chat.bato.naro

import android.content.ClipboardManager
import android.content.Context
import android.content.ContextWrapper
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.activity.compose.setContent
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.lifecycle.ViewModelProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.text.DateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val QUOTA_RESET_AT = 1_796_154_084L

@RunWith(AndroidJUnit4::class)
class SidebarToolsTest {
    @get:Rule val app = createAndroidComposeRule<MainActivity>()

    @Test
    fun startsTeamApprovesPlanAndLocatesMemberTask() {
        SidebarServer().use { server ->
            server.smartTeamFixture = true
            val activity = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(activity), { null }, false)
            val prefs = Preferences(activity)
            val previousLanguage = prefs.language
            try {
                app.activityRule.scenario.onActivity { host ->
                    prefs.change("language", "zh-CN")
                    val inventory = SidebarInventory(api, teams = ViewModelProvider(host)[ChatSessionsViewModel::class.java].teams(api))
                    host.setContent {
                        NaroAppearance(prefs) {
                            var target by remember { mutableStateOf(ConversationTarget("codex", "", "/fixture/code")) }
                            LaunchedEffect(inventory) { inventory.teams.poll() }
                            CompositionLocalProvider(LocalSessionInventory provides inventory) {
                                Box(Modifier.fillMaxSize().safeDrawingPadding()) {
                                    ConversationScreen(api, target, {}, {}, { target = it }, "queue")
                                }
                            }
                        }
                    }
                }
                awaitText("工程团队")
                app.onNodeWithTag("team.preset.team-engineering").performClick()
                app.onNodeWithContentDescription("消息").performTextInput("请检查变更")
                app.onNodeWithContentDescription("发送").performClick()
                awaitText("方案审批")
                val turn = JSONObject(server.bodies.getValue("/api/runs"))
                assertEquals("team-engineering", turn.getString("team_id"))
                assertTrue(turn.getJSONObject("orchestration").getBoolean("enabled"))
                assertFalse(turn.getBoolean("routing_enabled"))
                assertEquals("fixture-model", turn.getString("model"))
                assertEquals("high", turn.getString("reasoning_effort"))
                assertEquals("default", turn.getString("permission_mode"))
                app.waitUntil(10000) { server.bodies.containsKey("/api/orchestration/teams/bind") }
                val binding = JSONObject(server.bodies.getValue("/api/orchestration/teams/bind"))
                assertEquals("linked", binding.getString("session_id"))
                assertEquals("linked", binding.getString("conversation_id"))
                app.onNodeWithText("通过").performClick()
                app.onNodeWithTag("team.org").performClick()
                awaitText("核对变更")
                app.onNodeWithText("核对变更").performClick()
                app.onNodeWithText("在会话中定位此任务").performClick()
                awaitText("对「审阅」发言 · 完成后自动汇报 Master")
                app.waitUntil(8000) { app.onAllNodesWithTag("team.task.highlight").fetchSemanticsNodes().isNotEmpty() }
                app.onNodeWithTag("team.task.highlight").assertIsDisplayed()
                app.onNodeWithText("Master 派发任务").assertIsDisplayed().performClick()
                app.onNodeWithText("核对变更范围。").assertIsDisplayed()
                app.onNodeWithText("Dispatch ID", substring = true).assertDoesNotExist()
                app.onNodeWithText("Master 派发任务").performClick()
                app.onNodeWithText("核对变更范围。").assertDoesNotExist()
                app.onNodeWithText("我会查看历史记录。").assertIsDisplayed()
                awaitText("Master 追加指令")
                app.onNodeWithText("Master 追加指令").assertIsDisplayed().performClick()
                app.onNodeWithText("检查最新结果。").assertIsDisplayed()
                app.onNodeWithText("naro_worker_done", substring = true).assertDoesNotExist()
                app.onNodeWithContentDescription("消息").performTextInput("再核对权限")
                app.onNodeWithContentDescription("发送").performClick()
                app.waitUntil(8000) { server.bodies["/api/orchestration/actions"]?.contains("send_message") == true }
                val message = JSONObject(server.bodies.getValue("/api/orchestration/actions"))
                assertEquals("dispatch-review", message.getString("dispatch_id"))
                assertEquals("再核对权限", message.getString("message"))
            } finally {
                InstrumentationRegistry.getInstrumentation().runOnMainSync { prefs.change("language", previousLanguage) }
            }
        }
    }

    @Test
    fun sessionToolbarKeepsMoreBetweenGitAndNewAndOpensTheSessionActions() {
        SidebarServer().use { server ->
            val activity = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(activity), { null }, false)
            var target by mutableStateOf(ConversationTarget("codex", "linked", "/fixture/code", "会话工具对齐"))
            val prefs = Preferences(activity)
            val previousLanguage = prefs.language
            val previousAppearance = prefs.appearance
            lateinit var state: ChatState
            try {
                app.activityRule.scenario.onActivity { host ->
                    prefs.change("language", "zh-CN")
                    prefs.change("appearance", "light")
                    state = ViewModelProvider(host)[ChatSessionsViewModel::class.java].conversation(api, host, target, 0)
                    host.setContent {
                        NaroAppearance(prefs) {
                            var tool by remember { mutableStateOf("") }
                            Box(Modifier.fillMaxSize().background(NaroTheme.colors.background).safeDrawingPadding()) {
                                if (tool.isBlank())
                                    ConversationScreen(api, target, {}, { tool = it }, { target = it }, "queue")
                                else ToolScreen(tool, api, target) { tool = "" }
                            }
                        }
                    }
                }
                awaitText("已对齐按钮位置和会话操作。")
                val more = app.onNodeWithContentDescription("更多会话操作")
                val toolbar = listOf("打开会话列表", "Git 管理", "更多会话操作", "新建会话").map {
                    app.onNodeWithContentDescription(it).getUnclippedBoundsInRoot()
                }
                for (bounds in toolbar) {
                    assertEquals(44f, (bounds.right - bounds.left).value, .6f)
                    assertEquals(44f, (bounds.bottom - bounds.top).value, .6f)
                    assertEquals(toolbar.first().top, bounds.top)
                }
                assertTrue(toolbar.zipWithNext().all { (left, right) -> left.right < right.left })
                assertEquals(8f, (toolbar[2].left - toolbar[1].right).value, 1f)
                assertEquals(8f, (toolbar[3].left - toolbar[2].right).value, 1f)

                val idleOnly = listOf("重命名", "归档", "删除会话", "本轮设置")
                val rows = listOf("上下文用量") + idleOnly + "工作目录"
                more.performClick()
                val bounds = rows.map { app.onNodeWithText(it).assertIsEnabled().getUnclippedBoundsInRoot() }
                assertTrue(bounds.zipWithNext().all { (first, next) -> first.bottom <= next.top })
                app.onNodeWithText("重命名").performClick()
                val name = "Updated conversation"
                app.onNodeWithContentDescription("会话名称").performTextReplacement(name)
                app.onNodeWithText("保存").performClick()
                app.waitUntil(8000) {
                    app.onAllNodesWithContentDescription("会话名称").fetchSemanticsNodes().isEmpty()
                }
                awaitText(name)
                val rename = JSONObject(server.bodies.getValue("/api/conversations/linked"))
                assertEquals(name, rename.getString("title"))

                more.performClick()
                app.onNodeWithText("本轮设置").performClick()
                app.onNodeWithText("会话配置").assertIsDisplayed()
                app.onNodeWithText("完成").performClick()

                app.runOnIdle {
                    prefs.change("appearance", "dark")
                    state.sending = true
                }
                more.performClick()
                for (title in idleOnly) app.onNodeWithText(title).assertIsNotEnabled()
                app.onNodeWithText("工作目录").assertIsEnabled()
                app.onNodeWithText("运行结束后可用").assertIsDisplayed()
                app.onNodeWithText("上下文用量").assertIsEnabled().performClick()
                app.onNodeWithText("24000").assertIsDisplayed()
                app.onNodeWithText("压缩上下文").assertDoesNotExist()
                app.onNodeWithContentDescription("关闭").performClick()

                app.runOnIdle { state.sending = false }
                more.performClick()
                app.onNodeWithText("工作目录").performClick()
                app.onNodeWithText("工作目录").assertIsDisplayed()
                app.onNodeWithContentDescription("返回").performClick()
                app.runOnIdle { target = target.copy(archived = true) }
                more.performClick()
                app.onNodeWithText("恢复归档").assertIsEnabled()
                app.onNodeWithText("归档").assertDoesNotExist()
                app.onNodeWithText("恢复归档").performClick()
                app.waitUntil(8000) {
                    app.onAllNodesWithText("恢复归档").fetchSemanticsNodes().isEmpty() &&
                        server.bodies["/api/conversations/linked"]?.contains("\"archived\":false") == true
                }
            } finally {
                app.runOnUiThread {
                    prefs.change("language", previousLanguage)
                    prefs.change("appearance", previousAppearance)
                }
            }
        }
    }

    @Test
    fun conversationScrollWithRightwardDriftKeepsSidebarClosed() {
        val scroll = ScrollState(0)
        app.activityRule.scenario.onActivity { activity ->
            activity.setContent {
                NaroAppearance(Preferences(activity)) {
                    var open by remember { mutableStateOf(false) }
                    PhoneSidebar(open, true, { open = it }, panel = { Text("Sessions") }) {
                        Column(Modifier.fillMaxSize().sidebarTranscript(!open).verticalScroll(scroll)) {
                            Text("Transcript")
                            Spacer(Modifier.height(2000.dp))
                        }
                    }
                }
            }
        }
        for (direction in listOf(-1f, 1f)) {
            app.onRoot().performTouchInput {
                val start = Offset(width * .22f, height * .56f)
                down(start)
                moveTo(start + Offset(width * .07f, 0f))
                moveTo(start + Offset(width * .16f, height * .20f * direction))
                up()
            }
            app.onNodeWithText("Sessions").assertDoesNotExist()
        }
        app.onRoot().performTouchInput {
            swipe(Offset(width * .25f, height * .75f), Offset(width * .32f, height * .30f), 180)
        }
        app.runOnIdle { assertTrue(scroll.value > 0) }
        app.onNodeWithText("Sessions").assertDoesNotExist()
        app.onRoot().performTouchInput { swipeRight() }
        app.onNodeWithText("Sessions").assertIsDisplayed()
        app.onRoot().performTouchInput { swipeLeft() }
        app.onNodeWithText("Sessions").assertDoesNotExist()
    }

    @Test
    fun linkedSessionsSearchAttentionAndUsage() {
        SidebarServer().use { server ->
            val context = app.activity
            val link = requireNotNull(PairingLink.parse(server.origin))
            val vault = PairingVault(context)
            vault.write("cookie:" + link.address, json("cookie" to "naro_session=fixture"))
            val api = NaroApi(link, vault, { null })
            val inventory = SidebarInventory(api)
            runBlocking {
                inventory.load(false)
                inventory.teams.refreshRuns()
                inventory.poll()
            }
            assertTrue(inventory.online)
            val linked = inventory.groups("claude", "Mock Project")
            assertEquals(listOf("Seed chat"), linked.single().rows.map { it.target.title })
            assertEquals("claude", linked.single().rows.single().target.activeProvider)
            assertFalse(inventory.sessions.any { it.target.title == "Private helper" })

            var opened: ConversationTarget? = null
            app.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    NaroAppearance(Preferences(activity)) {
                        var page by remember { mutableStateOf("") }
                        if (page == "")
                            SessionSidebar(api, null, { opened = it }, {}, {}, {}, { page = it },
                                (activity.application as NaroApplication).directory)
                        else ToolScreen(page, api, null) { page = "" }
                    }
                }
            }
            awaitText("Mock Project")
            app.onNodeWithText("Seed chat").performClick()
            assertEquals("linked", opened?.id)
            app.onNodeWithContentDescription("未读回复", useUnmergedTree = true).assertExists()
            if (app.onAllNodesWithContentDescription("搜索会话").fetchSemanticsNodes().isNotEmpty()) app.onNodeWithContentDescription("搜索会话").performClick()
            app.onNodeWithContentDescription("搜索会话或目录").performTextReplacement("needle")
            app.onNodeWithText("在 Codex 消息中搜索").performClick()
            awaitText("Found chat")
            app.onNodeWithText("Found chat").performClick()
            app.waitUntil(5000) { opened?.turnId == "turn-1" }
            assertEquals("needle", opened?.searchTerm)
            app.onNodeWithContentDescription("用量").performClick()
            app.onNodeWithText("Token 用量").performClick()
            awaitText("9,000")
            app.onNodeWithText("最近 7 天").performClick()
            awaitText("12,000")
            app.onNodeWithText("账号额度").performClick()
            awaitText("测试额度")
            api.forget()
        }
    }

    @Test
    fun sidebarProviderLogosKeepOrderDateAndAccessibleNamesInBothThemes() {
        SidebarServer().use { server ->
            server.brandedChats = true
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val inventory = SidebarInventory(api)
            runBlocking { inventory.load(false) }
            val prefs = Preferences(host)
            val previousLanguage = prefs.language
            val previousAppearance = prefs.appearance
            try {
                app.activityRule.scenario.onActivity { activity ->
                    prefs.change("language", "en")
                    prefs.change("appearance", "light")
                    activity.setContent {
                        NaroAppearance(prefs) {
                            CompositionLocalProvider(LocalSessionInventory provides inventory) {
                                SessionSidebar(api, null, {}, {}, {}, {}, {},
                                    (activity.application as NaroApplication).directory)
                            }
                        }
                    }
                }
                awaitText("Multi-brand chat")
                for (appearance in listOf("light", "dark")) {
                    app.runOnIdle { prefs.change("appearance", appearance) }
                    val multi = app.onNodeWithText("Multi-brand chat")
                    val names = listOf("Claude Code", "Codex", "Antigravity", "Grok Build")
                    names.forEach { multi.assert(hasContentDescription(it)) }
                    val row = hasAnyAncestor(hasTestTag("sessions.row.conv:brands"))
                    val logos = listOf("claude", "codex", "antigravity", "grok").map { provider ->
                        app.onAllNodes(hasTestTag("sessions.provider.$provider") and row, useUnmergedTree = true)
                            .assertCountEquals(1)[0].assertIsDisplayed()
                    }
                    val bounds = logos.map { it.getUnclippedBoundsInRoot() }
                    bounds.forEach {
                        assertEquals(14f, (it.right - it.left).value, .6f)
                        assertEquals(14f, (it.bottom - it.top).value, .6f)
                    }
                    assertTrue(bounds.zipWithNext().all { (left, right) -> left.right < right.left })
                    val pattern = android.text.format.DateFormat.getBestDateTimePattern(java.util.Locale.ENGLISH, "MMMd")
                    val date = java.text.SimpleDateFormat(pattern, java.util.Locale.ENGLISH).format(java.util.Date(100_000L))
                    val dateBounds = app.onNode(hasText(date) and row, useUnmergedTree = true)
                        .assertIsDisplayed().getUnclippedBoundsInRoot()
                    assertTrue(dateBounds.left >= bounds.last().right)
                    assertEquals(bounds.first().top.value + 7f,
                        (dateBounds.top.value + dateBounds.bottom.value) / 2f, 1f)
                    names.forEach { app.onNodeWithText(it, useUnmergedTree = true).assertDoesNotExist() }
                    app.onNodeWithText("Active provider chat").assert(hasContentDescription("Antigravity"))
                    app.onNodeWithText("No date chat").assert(hasContentDescription("Codex"))
                    app.onNodeWithText("custom-provider", useUnmergedTree = true).assertIsDisplayed()
                    val unknown = hasAnyAncestor(hasTestTag("sessions.row.conv:unknown"))
                    listOf("claude", "codex", "antigravity", "grok").forEach {
                        app.onNode(hasTestTag("sessions.provider.$it") and unknown, useUnmergedTree = true)
                            .assertDoesNotExist()
                    }
                }
            } finally {
                app.runOnUiThread {
                    prefs.change("language", previousLanguage)
                    prefs.change("appearance", previousAppearance)
                }
            }
        }
    }

    @Test
    fun pinnedSessionsStayFirstWithoutSubgroupsAndExposePinState() {
        SidebarServer().use { server ->
            server.pinnedChats = true
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val inventory = SidebarInventory(api)
            runBlocking { inventory.load(false) }
            assertTrue(inventory.projects.first { it.id == "proj" }.pinned)
            assertEquals(setOf("pinned-newer", "pinned-older"), inventory.sessions.filter { it.pinned }.map { it.target.id }.toSet())
            val prefs = Preferences(host)
            val previousLanguage = prefs.language
            var opened: ConversationTarget? = null
            try {
                app.activityRule.scenario.onActivity { activity ->
                    prefs.change("language", "zh-CN")
                    activity.setContent {
                        NaroAppearance(prefs) {
                            CompositionLocalProvider(LocalSessionInventory provides inventory) {
                                SessionSidebar(api, null, { opened = it }, {}, {}, {}, {},
                                    (activity.application as NaroApplication).directory)
                            }
                        }
                    }
                }
                awaitText("Pinned newer chat")
                val titles = listOf("Pinned newer chat", "Pinned older chat", "Regular chat")
                val rows = titles.map { app.onNodeWithText(it).assertIsDisplayed() }
                val bounds = rows.map { it.getUnclippedBoundsInRoot() }
                assertTrue(bounds.zipWithNext().all { (first, next) -> first.bottom <= next.top })
                val pinnedState = SemanticsMatcher.expectValue(
                    androidx.compose.ui.semantics.SemanticsProperties.StateDescription, "已置顶"
                )
                rows.take(2).forEach { it.assert(pinnedState) }
                rows.last().assert(SemanticsMatcher.keyNotDefined(
                    androidx.compose.ui.semantics.SemanticsProperties.StateDescription
                ))
                val pins = app.onAllNodesWithTag("sessions.pin", useUnmergedTree = true)
                pins.assertCountEquals(3)
                for ((index, id) in listOf("pinned-newer", "pinned-older").withIndex()) {
                    val pinBounds = app.onNode(
                        hasTestTag("sessions.pin") and hasAnyAncestor(hasTestTag("sessions.row.conv:$id")),
                        useUnmergedTree = true,
                    ).getUnclippedBoundsInRoot()
                    val titleBounds = app.onNodeWithText(titles[index], useUnmergedTree = true).getUnclippedBoundsInRoot()
                    assertTrue(pinBounds.right <= titleBounds.left)
                    assertTrue(pinBounds.top >= titleBounds.top && pinBounds.bottom <= titleBounds.bottom)
                }
                val project = app.onNodeWithTag("sessions.group.project:proj").assert(pinnedState)
                val otherProject = app.onNodeWithTag("sessions.group.project:other").assert(
                    SemanticsMatcher.keyNotDefined(androidx.compose.ui.semantics.SemanticsProperties.StateDescription)
                )
                assertTrue(project.getUnclippedBoundsInRoot().bottom <= otherProject.getUnclippedBoundsInRoot().top)
                val projectPin = app.onNode(
                    hasTestTag("sessions.pin") and hasAnyAncestor(hasTestTag("sessions.group.project:proj")),
                    useUnmergedTree = true,
                ).assertIsDisplayed()
                val pinBounds = projectPin.getUnclippedBoundsInRoot()
                val titleBounds = app.onNodeWithText("Mock Project", useUnmergedTree = true).getUnclippedBoundsInRoot()
                val folderBounds = app.onNode(
                    hasTestTag("sessions.folder") and hasAnyAncestor(hasTestTag("sessions.group.project:proj")),
                    useUnmergedTree = true,
                ).getUnclippedBoundsInRoot()
                assertTrue(pinBounds.right <= folderBounds.left)
                assertTrue(folderBounds.right <= titleBounds.left)
                val pinCenter = (pinBounds.top.value + pinBounds.bottom.value) / 2
                val folderCenter = (folderBounds.top.value + folderBounds.bottom.value) / 2
                assertTrue(kotlin.math.abs(pinCenter - folderCenter) <= 1f)
                app.onNodeWithText("已置顶会话").assertDoesNotExist()
                app.onNodeWithText("其他会话").assertDoesNotExist()
                app.onNodeWithText("已置顶项目").assertDoesNotExist()
                app.onNodeWithText("其他项目").assertDoesNotExist()
                rows.first().performClick()
                app.runOnIdle {
                    assertEquals("pinned-newer", opened?.id)
                    assertEquals(titles.first(), opened?.title)
                }
                project.performClick()
                titles.forEach { app.onNodeWithText(it).assertDoesNotExist() }
                pins.assertCountEquals(1)
                projectPin.assertIsDisplayed()
                app.onNodeWithText("Other Project").assertIsDisplayed()
                project.performClick()
                titles.forEach { app.onNodeWithText(it).assertIsDisplayed() }
                pins.assertCountEquals(3)

                val gate = CountDownLatch(1)
                server.pinGate = gate
                try {
                    app.onNodeWithTag("sessions.row.conv:pinned-older").performTouchInput { longClick() }
                    app.onNodeWithText("取消置顶").assertIsDisplayed().performClick()
                    app.onNodeWithText("确认").performClick()
                    rows[1].assert(SemanticsMatcher.keyNotDefined(
                        androidx.compose.ui.semantics.SemanticsProperties.StateDescription
                    ))
                    assertFalse(server.savedPins.containsKey("pinned-older"))
                } finally { gate.countDown() }
                project.performTouchInput { longClick() }
                app.onNodeWithText("确认").performClick()
                project.assert(SemanticsMatcher.keyNotDefined(
                    androidx.compose.ui.semantics.SemanticsProperties.StateDescription
                ))

                app.waitUntil(5000) { server.savedPins["proj"] == false && server.savedPins["pinned-older"] == false }
                val reopened = SidebarInventory(api)
                runBlocking { reopened.load(false) }
                assertFalse(reopened.projects.first { it.id == "proj" }.pinned)
                assertEquals(false, reopened.session("codex", "pinned-older")?.pinned)
                assertEquals(true, reopened.session("codex", "pinned-newer")?.pinned)
                assertTrue("PATCH /api/projects/proj" in server.requests)
                assertTrue("PATCH /api/conversations/pinned-older" in server.requests)
            } finally {
                app.runOnUiThread { prefs.change("language", previousLanguage) }
            }
        }
    }

    @Test
    fun sidebarRenamesArchivesRestoresAndDeletesASession() {
        SidebarServer().use { server ->
            server.manageChats = true
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val inventory = SidebarInventory(api)
            val prefs = Preferences(host)
            val previousLanguage = prefs.language
            try {
                app.activityRule.scenario.onActivity { activity ->
                    prefs.change("language", "zh-CN")
                    activity.setContent {
                        NaroAppearance(prefs) {
                            CompositionLocalProvider(LocalSessionInventory provides inventory) {
                                SessionSidebar(api, null, {}, {}, {}, {}, {},
                                    (activity.application as NaroApplication).directory)
                            }
                        }
                    }
                }
                awaitText("Seed chat")
                val row = app.onNodeWithTag("sessions.row.conv:linked")
                fun choose(label: String) {
                    row.assertIsDisplayed().performTouchInput { longClick() }
                    app.onNodeWithText(label).performClick()
                }
                fun confirm(label: String) {
                    app.onNode(hasText(label) and hasClickAction()).assertIsEnabled().performClick()
                }
                fun awaitHidden() {
                    app.waitUntil(8000) { app.onAllNodesWithTag("sessions.row.conv:linked").fetchSemanticsNodes().isEmpty() }
                }

                choose("重命名")
                val name = app.onNodeWithContentDescription("会话名称")
                name.assertTextContains("Seed chat").performTextReplacement("  ")
                app.onNode(hasText("保存") and hasClickAction()).assertIsNotEnabled()
                confirm("取消")
                awaitText("Seed chat")
                assertFalse("PATCH /api/conversations/linked" in server.requests)

                choose("重命名")
                name.assertTextContains("Seed chat").performTextReplacement("  Revised session  ")
                confirm("保存")
                awaitText("Revised session")
                choose("归档")
                awaitHidden()
                app.onNodeWithText("已归档").performClick()
                awaitText("Revised session")
                choose("恢复归档")
                awaitHidden()
                app.onNodeWithText("项目").performClick()
                awaitText("Revised session")
                choose("删除会话")
                app.onNodeWithText("「Revised session」将从 Naro 中删除。").assertIsDisplayed()
                confirm("取消")
                row.assertIsDisplayed()
                assertFalse("DELETE /api/conversations/linked" in server.requests)
                choose("删除会话")
                confirm("确认删除")
                awaitHidden()
                app.onNodeWithText("已归档").performClick()
                awaitText("暂无归档会话")
                assertEquals(3, server.requests.count { it == "PATCH /api/conversations/linked" })
                assertTrue("DELETE /api/conversations/linked" in server.requests)
            } finally {
                app.runOnUiThread { prefs.change("language", previousLanguage) }
            }
        }
    }

    @Test
    fun archivedTabShowsOneInitialSpinnerAndReusesTheLastList() {
        SidebarServer().use { server ->
            server.manageChats = true
            server.archivedChatTitle = "Cached archive chat"
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val prefs = Preferences(host)
            val previousLanguage = prefs.language
            val cold = CountDownLatch(1)
            val refresh = CountDownLatch(1)
            try {
                app.activityRule.scenario.onActivity { activity ->
                    prefs.change("language", "zh-CN")
                    activity.setContent {
                        NaroAppearance(prefs) {
                            SessionSidebar(api, null, {}, {}, {}, {}, {},
                                (activity.application as NaroApplication).directory)
                        }
                    }
                }
                awaitText("Seed chat")
                app.waitUntil(8000) { "GET /api/activity" in server.requests }
                // A title update causes an automatic inventory refresh before opening the archive.
                runBlocking { api.patch("/api/conversations/linked", json("title" to "Active chat renamed")) }
                awaitText("Active chat renamed")

                val spinners = app.onAllNodes(SemanticsMatcher.expectValue(
                    SemanticsProperties.ProgressBarRangeInfo, ProgressBarRangeInfo.Indeterminate,
                ))
                server.archiveGate = cold
                app.onNodeWithText("已归档").performClick()
                app.waitUntil(8000) { server.archiveRequests.get() > 0 }
                spinners.assertCountEquals(1)
                cold.countDown()
                awaitText("Cached archive chat")

                app.onNodeWithText("项目").performClick()
                awaitText("Active chat renamed")
                runBlocking { api.patch("/api/conversations/linked", json("title" to "Projects refreshed")) }
                awaitText("Projects refreshed")

                val previousRequests = server.archiveRequests.get()
                server.archivedChatTitle = "Refreshed archive chat"
                server.archiveGate = refresh
                app.onNodeWithText("已归档").performClick()
                app.waitUntil(8000) { server.archiveRequests.get() > previousRequests }
                app.onNodeWithText("Cached archive chat").assertIsDisplayed()
                spinners.assertCountEquals(0)
                refresh.countDown()
                awaitText("Refreshed archive chat")
            } finally {
                cold.countDown()
                refresh.countDown()
                app.runOnUiThread { prefs.change("language", previousLanguage) }
            }
        }
    }

    @Test
    fun projectHeadersStayAtTheTopWhileConversationsScroll() {
        SidebarServer().use { server ->
            server.scrollableProjects = true
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val inventory = SidebarInventory(api)
            runBlocking { inventory.load(false) }
            app.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    NaroAppearance(Preferences(activity)) {
                        CompositionLocalProvider(LocalSessionInventory provides inventory) {
                            SessionSidebar(api, null, {}, {}, {}, {}, {},
                                (activity.application as NaroApplication).directory)
                        }
                    }
                }
            }
            val list = app.onNodeWithTag("sessions.list")
            val first = app.onNodeWithText("First project").assertIsDisplayed()
            val second = app.onNodeWithText("Second project")
            val top = first.getUnclippedBoundsInRoot().top
            list.performScrollToIndex(6)
            assertEquals(top, first.assertIsDisplayed().getUnclippedBoundsInRoot().top)
            list.performScrollToIndex(25)
            second.assertIsDisplayed().performClick()
            list.performScrollToIndex(31)
            assertEquals(top, second.assertIsDisplayed().getUnclippedBoundsInRoot().top)
            first.assertIsNotDisplayed()
            list.performScrollToIndex(6)
            assertEquals(top, first.assertIsDisplayed().getUnclippedBoundsInRoot().top)
        }
    }

    @Test
    fun newConversationsRotateGreetingsAndAskForMissingDirectoryOnSend() {
        SidebarServer().use { server ->
            val activity = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(activity), { null }, false)
            val prefs = Preferences(activity)
            val language = prefs.language
            try {
                app.activityRule.scenario.onActivity { host ->
                    prefs.change("language", "zh-CN")
                    host.setContent {
                        var draftEpoch by remember { mutableIntStateOf(0) }
                        NaroAppearance(prefs) {
                            ConversationScreen(api, null, {}, { if (it == "new") draftEpoch++ }, {}, "queue",
                                draftEpoch = draftEpoch)
                        }
                    }
                }
                val greetings = listOf(
                    "想让什么跑起来？", "来，把点子做成第一版。", "卡住了？一起看看。",
                    "给我一句话，我们开工。", "有个大胆的想法？说来听听。",
                    "这次想从哪儿落笔？", "最棘手的是哪一块？", "遇到报错了？从第一行看起。",
                    "哪段代码值得再读一遍？", "换个写法试试？", "有张草图？一起做成原型。",
                    "哪一步慢了？一起找原因。", "哪件重复的事可以自动做？", "先试个最小的办法。",
                    "把需求摊开，我们理一理。", "要不要先写个测试？", "从你最想改的那处开始。",
                    "想给项目添点什么？", "有个猜想？来验证一下。", "把没做完的接着做吧。",
                )
                val welcome = app.onNodeWithTag("conversation.welcome").assertIsDisplayed()
                val first = welcome.fetchSemanticsNode().config[androidx.compose.ui.semantics.SemanticsProperties.Text]
                    .single().text
                val index = greetings.indexOf(first)
                assertTrue(index >= 0)
                for (offset in 1..greetings.size) {
                    app.onNodeWithContentDescription("新建会话").performClick()
                    welcome.assertTextEquals(greetings[(index + offset) % greetings.size])
                }
                app.onNodeWithText("工作目录").assertDoesNotExist()
                app.onNodeWithText("引擎").assertDoesNotExist()

                val composer = app.onNodeWithContentDescription("消息")
                composer.performTextInput("Keep this draft")
                app.onNodeWithContentDescription("发送").performClick()
                awaitText("Mock Project")
                app.onNodeWithText("Mock Project").performClick()
                app.onNodeWithText("完成").performClick()
                welcome.assertTextEquals(first)
                composer.assertTextContains("Keep this draft")

                app.onNodeWithTag("conversation.models").performClick()
                app.onNodeWithText("Claude Code").assertIsDisplayed()
            } finally {
                app.activityRule.scenario.onActivity { prefs.change("language", language) }
            }
        }
    }

    @Test
    fun runningChatStaysInItsProjectWhenCollapsed() {
        SidebarServer().use { server ->
            server.activeChats = true
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val inventory = SidebarInventory(api)
            runBlocking {
                inventory.load(false)
                inventory.poll()
            }
            assertEquals(emptyMap<String, String>(), inventory.warnings)
            assertEquals(2, inventory.activity.toolObjects("running").size)
            var opened: ConversationTarget? = null
            app.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    NaroAppearance(Preferences(activity)) {
                        CompositionLocalProvider(LocalSessionInventory provides inventory) {
                            SessionSidebar(api, null, { opened = it }, {}, {}, {}, {},
                                (activity.application as NaroApplication).directory)
                        }
                    }
                }
            }
            val project = app.onNodeWithText("Mock Project")
            val running = app.onAllNodesWithContentDescription("正在运行", useUnmergedTree = true)
            awaitText("New running chat")
            running.assertCountEquals(2)
            project.performClick()
            app.onNodeWithText("Seed chat").assertDoesNotExist()
            app.onNodeWithText("New running chat").assertDoesNotExist()
            running.assertCountEquals(1)
            app.onNodeWithText("运行中").assertDoesNotExist()
            app.onNodeWithContentDescription("新建会话 · Mock Project").performClick()
            app.runOnIdle { assertEquals("proj", opened?.projectId) }
            app.onNodeWithText("New running chat").performClick()
            app.runOnIdle { assertEquals("new-run", opened?.liveId) }
            server.activeChats = false
            app.waitUntil(7000) { running.fetchSemanticsNodes().isEmpty() }
            app.onNodeWithText("Seed chat").assertIsDisplayed()
        }
    }

    @Test
    fun cachedUsageRevalidatesOnReentryAndResumeWithoutHidingValues() {
        SidebarServer().use { server ->
            val host = app.activity
            val prefix = "usage-test-${UUID.randomUUID()}."
            val context = object : ContextWrapper(host) {
                override fun getSharedPreferences(name: String, mode: Int) =
                    host.getSharedPreferences(prefix + name, mode)
            }
            val vault = PairingVault(context)
            val link = requireNotNull(PairingLink.parse(server.origin))
            val cookieKey = "cookie:${link.address}"
            vault.write(
                cookieKey,
                json("cookie" to "narolink=usage-test", "expires" to System.currentTimeMillis() + 600_000L),
            )
            val seed = NaroApi(link, vault, { null })
            val key = seed.cacheScope
            val paths = listOf("/api/usage", "/api/quotas/codex")
            runBlocking { paths.forEach { seed.loadUsageReport(it, key) } }
            // No TTL: even an arbitrarily old successful report remains visible.
            val cached = seed.cachedUsageReports(key).mapValues { (_, value) ->
                value.copy(updated = 1_000L)
            }
            cached.forEach { (path, value) ->
                assertTrue(vault.rememberUsageReport(seed.address, key, path, value))
            }
            val api = NaroApi(link, PairingVault(context), { null })
            server.requests.clear()
            server.usageGate = CountDownLatch(1)
            val visible = mutableStateOf(true)
            val foreground = mutableStateOf(true)
            val zone = mutableStateOf(TimeZone.getTimeZone("Asia/Shanghai"))
            try {
                app.activityRule.scenario.onActivity { activity ->
                    activity.setContent {
                        NaroAppearance(Preferences(context)) {
                            CompositionLocalProvider(
                                LocalAppActive provides foreground.value,
                                LocalDeviceTimeZone provides zone.value,
                            ) {
                                if (visible.value) UsageScreen(api, "codex") { visible.value = false }
                            }
                        }
                    }
                }
                fun count(path: String) = server.requests.count { it == "GET $path" }
                fun updatedLabel(): String = app.onNodeWithText("最近更新", substring = true)
                    .fetchSemanticsNode().config[androidx.compose.ui.semantics.SemanticsProperties.Text]
                    .joinToString { it.text }
                fun localTime(millis: Long): String =
                    DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT, Locale.SIMPLIFIED_CHINESE)
                        .apply { timeZone = zone.value }.format(Date(millis))
                awaitText("测试额度")
                val quotaTab = app.onNodeWithText("账号额度").assertIsSelected()
                val tokensTab = app.onNodeWithText("Token 用量")
                assertTrue(
                    quotaTab.fetchSemanticsNode().boundsInRoot.center.x <
                        tokensTab.fetchSemanticsNode().boundsInRoot.center.x,
                )
                app.waitUntil(5000) { count(paths[1]) == 1 }
                server.usageGate!!.countDown()
                app.waitUntil(5000) { api.cachedUsageReports(key)[paths[1]]!!.updated > 1_000L }
                server.usageGate = CountDownLatch(1)
                tokensTab.performClick().assertIsSelected()
                awaitText("9,000")
                app.onNodeWithText("Claude Code").assertExists()
                app.onAllNodesWithText("0").assertCountEquals(7)
                app.onNodeWithText("暂无 Token 记录。").assertDoesNotExist()
                app.onNodeWithText("部分 Token 记录暂不可用。").assertDoesNotExist()
                app.onNodeWithText("最近 30 天").performClick()
                app.onAllNodesWithText("0").assertCountEquals(10)
                app.onNodeWithText("最近 24 小时").performClick()
                app.waitUntil(5000) { count(paths[0]) == 1 }
                val tokenDate = updatedLabel()
                assertEquals("最近更新 ${localTime(1_000L)}", tokenDate)
                app.onNodeWithContentDescription("刷新").performClick()
                app.onNodeWithText("9,000").assertIsDisplayed()
                app.runOnIdle { foreground.value = false }
                app.runOnIdle { foreground.value = true }
                app.waitForIdle()
                // Manual refresh and resume join the held Token request.
                assertEquals(1, count(paths[0]))
                assertEquals(tokenDate, updatedLabel())
                server.usageGate!!.countDown()
                app.waitUntil(5000) { api.cachedUsageReports(key)[paths[0]]!!.updated > 1_000L }
                app.waitUntil(5000) {
                    app.onAllNodesWithContentDescription("刷新").fetchSemanticsNodes().isNotEmpty()
                }

                server.usageGate = CountDownLatch(1)
                quotaTab.performClick().assertIsSelected()
                awaitText("测试额度")
                app.waitUntil(5000) { count(paths[1]) == 2 }
                val resetTime = QUOTA_RESET_AT * 1_000L
                app.onNodeWithText("${localTime(resetTime)} 重置").assertIsDisplayed()
                app.runOnIdle { zone.value = TimeZone.getTimeZone("America/Los_Angeles") }
                val quotaUpdated = api.cachedUsageReports(key)[paths[1]]!!.updated
                val quotaDate = updatedLabel()
                assertEquals("最近更新 ${localTime(quotaUpdated)}", quotaDate)
                app.onNodeWithText("${localTime(resetTime)} 重置").assertIsDisplayed()
                assertEquals(2, count(paths[1]))
                app.onNodeWithText("剩余 60%").assertIsDisplayed()
                server.usageFailure = true
                server.usageGate!!.countDown()
                awaitText("Usage temporarily unavailable")
                app.onNodeWithText("测试额度").assertIsDisplayed()
                assertEquals(quotaDate, updatedLabel())
                assertEquals(quotaUpdated, api.cachedUsageReports(key)[paths[1]]!!.updated)

                // Failed automatic requests keep both reports and retry on the next lifecycle event.
                app.runOnIdle { foreground.value = false }
                app.runOnIdle { foreground.value = true }
                app.waitUntil(5000) { count(paths[1]) == 3 }
                awaitText("Usage temporarily unavailable")
                assertEquals(quotaDate, updatedLabel())
                tokensTab.performClick().assertIsSelected()
                app.waitUntil(5000) { count(paths[0]) == 2 }
                awaitText("Usage temporarily unavailable")
                val successful = api.cachedUsageReports(key)[paths[0]]!!
                val successfulDate = updatedLabel()
                app.runOnIdle { visible.value = false }
                app.runOnIdle { visible.value = true }
                quotaTab.assertIsSelected()
                tokensTab.performClick()
                awaitText("9,000")
                app.waitUntil(5000) { count(paths[0]) == 3 }
                awaitText("Usage temporarily unavailable")
                assertEquals(successful.updated, api.cachedUsageReports(key)[paths[0]]!!.updated)
                assertEquals(successfulDate, updatedLabel())

                server.usageFailure = false
                app.onNodeWithContentDescription("刷新").performClick()
                app.waitUntil(5000) { count(paths[0]) == 4 }
                app.waitUntil(5000) {
                    api.cachedUsageReports(key)[paths[0]]!!.updated > successful.updated
                }
                app.onNodeWithText("9,000").assertIsDisplayed()

                app.onNodeWithText("账号额度").performClick()
                var selectedProvider = "codex"
                for (provider in listOf("claude", "antigravity")) {
                    app.onNode(hasText(sidebarEngineName(selectedProvider)) and hasClickAction()).performClick()
                    app.onNode(hasText(sidebarEngineName(provider)) and hasClickAction()).performClick()
                    app.waitUntil(5000) { "GET /api/quotas/$provider" in server.requests }
                    selectedProvider = provider
                }
            } finally {
                server.usageGate?.countDown()
                vault.write(cookieKey, null)
                app.runOnIdle { visible.value = false }
            }
        }
    }

    @Test
    fun gitAndFilePermissionsUseSeparateEndpoints() {
        SidebarServer().use { server ->
            val ctx = app.activity
            val api =
                NaroApi(
                    requireNotNull(PairingLink.parse(server.origin)),
                    PairingVault(ctx),
                    { null },
                    false,
                )
            app.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    NaroAppearance(Preferences(activity)) {
                        var page by remember { mutableStateOf("git") }
                        ToolScreen(
                            page,
                            api,
                            ConversationTarget("codex", "linked", "/fixture/code"),
                        ) {
                            page = "files"
                        }
                    }
                }
            }
            awaitText("topic-branch")
            val change = app.onNodeWithText("file.kt")
            change.performTouchInput { swipeLeft() }
            app.onNodeWithText("丢弃更改").performClick()
            app.onNodeWithText("确认丢弃").assertIsDisplayed()
            app.onNodeWithText("取消").performClick()
            assertFalse(server.requests.any { it == "POST /api/git/action" })
            change.performClick()
            awaitText("+new text")
            app.onNodeWithContentDescription("返回").performClick()
            awaitText("topic-branch")
            app.onNodeWithText("历史").performClick()
            awaitText("Initial import")
            app.onNodeWithContentDescription("返回").performClick()
            awaitText("Files disabled by device")
            assertFalse(server.requests.any { it.startsWith("POST /api/") })
        }
    }

    @Test
    fun readReceiptRequiresTheRightVisibleCompletion() {
        SidebarServer().use { server ->
            val activity = app.activity
            val api =
                NaroApi(
                    requireNotNull(PairingLink.parse(server.origin)),
                    PairingVault(activity),
                    { null },
                    false,
                )
            val target = ConversationTarget("codex", "linked", "/fixture/code")
            val state = ChatState(api, activity, target)
            val atLatest = mutableStateOf(false)
            app.activityRule.scenario.onActivity { host ->
                host.setContent {
                    SessionReadReceipt(api, state, atLatest.value)
                    Text(state.snapshot.toolString("output").ifBlank { "Older reply" })
                }
            }
            awaitText("Older reply")
            assertFalse(server.requests.any { it.endsWith("/attention") })
            app.runOnUiThread { atLatest.value = true }
            app.waitUntil(5000) { "GET /api/runs/old" in server.requests }
            app.onNodeWithText("Older reply").assertIsDisplayed()
            assertFalse(server.requests.any { it.endsWith("/attention") })
            server.runSession = "linked"
            awaitText("Matching reply")
            app.waitUntil(5000) { "POST /api/conversations/linked/attention" in server.requests }
        }
    }

    @Test
    fun openingConversationClearsUnreadBeforeTheReceiptCompletes() {
        SidebarServer().use { server ->
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val inventory = SidebarInventory(api)
            runBlocking { inventory.poll() }
            assertTrue(inventory.hasUnreadAttention("linked"))
            val gate = CountDownLatch(1)
            server.readGate = gate
            try {
                app.runOnIdle {
                    inventory.readOnOpen(ConversationTarget("codex", "linked", "/fixture/code"))
                    assertFalse(inventory.hasUnreadAttention("linked"))
                    inventory.readOnOpen(ConversationTarget("codex", "another", "/fixture/code"))
                }
                app.waitUntil(5000) { "POST /api/conversations/linked/attention" in server.requests }
                assertFalse(server.replyRead)
                assertFalse("GET /api/runs/old" in server.requests)
            } finally { gate.countDown() }
            app.waitUntil(5000) { server.replyRead }
            assertEquals("old", JSONObject(checkNotNull(server.bodies["/api/conversations/linked/attention"])).getString("unread_reply"))
        }
    }

    @Test
    fun reopeningUnreadConversationReadsSavedReplyAfterRunExpires() {
        SidebarServer().use { server ->
            val host = app.activity
            val api = NaroApi(requireNotNull(PairingLink.parse(server.origin)), PairingVault(host), { null }, false)
            val latestRevision = mutableIntStateOf(0)
            var target by mutableStateOf(ConversationTarget("codex", "linked", "/fixture/code"))
            server.longHistory = true
            host.runOnUiThread {
                host.setContent {
                    NaroAppearance(Preferences(host)) {
                        ConversationScreen(
                            api, target, {}, {}, { target = it }, "queue",
                            showLatestRevision = latestRevision.intValue,
                        )
                    }
                }
            }
            awaitText("Saved reply 30")
            app.onNode(hasScrollAction() and hasAnyDescendant(hasText("Saved reply 30")))
                .performTouchInput { swipeDown() }
            app.waitUntil(5000) { !app.onNodeWithText("Saved reply 30").isDisplayed() }
            server.expiredReply = true
            app.runOnIdle { latestRevision.intValue++ }
            awaitText("Saved reply 31")
            app.waitUntil(8000) {
                server.bodies["/api/conversations/linked/attention"]
                    ?.let { JSONObject(it).optString("unread_reply") } == "old"
            }
        }
    }

    @Test
    fun gitGeneratesForSelectedModelAndHidesStatusOnRevocation() {
        SidebarServer().use { server ->
            val host = app.activity
            val api =
                NaroApi(
                    requireNotNull(PairingLink.parse(server.origin)),
                    PairingVault(host),
                    { null },
                    false,
                )
            app.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    NaroAppearance(Preferences(activity)) {
                        ToolScreen(
                            "git",
                            api,
                            ConversationTarget(
                                "codex",
                                "linked",
                                "/fixture/code",
                                activeProvider = "claude",
                                selectedModel = "fixture-model",
                            ),
                        ) {}
                    }
                }
            }
            awaitText("topic-branch")
            app.onNodeWithText("AI 生成").performClick()
            awaitText("Fixture commit message")
            val payload = JSONObject(server.bodies.getValue("/api/git/commit-message"))
            assertEquals("claude", payload.getString("provider"))
            assertEquals("fixture-model", payload.getString("model"))
            app.onNodeWithText("全部暂存").performClick()
            awaitText("Git access revoked")
            app.onAllNodesWithText("topic-branch").assertCountEquals(0)
            app.onAllNodesWithText("file.kt").assertCountEquals(0)
            assertTrue(server.requests.contains("POST /api/git/action"))
        }
    }

    @Test
    fun markdownPreviewNavigatesToImageAndCopiesOnlyThatImage() {
        SidebarServer().use { server ->
            val host = app.activity
            val api =
                NaroApi(
                    requireNotNull(PairingLink.parse(server.origin)),
                    PairingVault(host),
                    { null },
                    false,
                )
            val colors = WorkspaceColors(false)
            val highlighted =
                WorkspaceMarkup.parse("val <span class='tok-string'>\"sample\"</span>\n")!!.inline(
                    colors,
                    true,
                ) {}
            assertEquals("val \"sample\"\n", highlighted.text)
            assertTrue(highlighted.spanStyles.any { it.item.color == colors.online })
            app.activityRule.scenario.onActivity { activity ->
                activity.setContent {
                    NaroAppearance(Preferences(activity)) {
                        ToolScreen("file:/api/file-previews/abc", api, null) {}
                    }
                }
            }
            awaitText("Document heading")
            app.onNodeWithText("原始内容").performClick()
            awaitText("# Document heading")
            app.onNodeWithText("预览").performClick()
            app.onNodeWithText("Screenshot").performClick()
            app.waitUntil(5000) {
                app.onAllNodesWithContentDescription("复制图片").fetchSemanticsNodes().isNotEmpty()
            }
            app.onNodeWithContentDescription("复制图片").performClick()
            val clipboard = host.getSystemService(ClipboardManager::class.java)
            app.waitUntil(5000) {
                clipboard.primaryClip?.getItemAt(0)?.uri?.authority ==
                    host.packageName + ".clipboard"
            }
            val uri = clipboard.primaryClip!!.getItemAt(0).uri
            val bitmap =
                host.contentResolver.openInputStream(uri)!!.use(BitmapFactory::decodeStream)
            assertEquals(3, bitmap.width)
            assertEquals(2, bitmap.height)
            app.onNodeWithContentDescription("返回").performClick()
            awaitText("Document heading")
        }
    }

    @Test
    fun teamRevocationClearsDetailsOnceAndKeepsMembersExcluded() {
        SidebarServer().use { server ->
            val host = app.activity
            val api =
                NaroApi(
                    requireNotNull(PairingLink.parse(server.origin)),
                    PairingVault(host),
                    { null },
                    false,
                )
            val inventory = SidebarInventory(api)
            runBlocking {
                inventory.teams.refreshRuns()
                assertEquals("run-team", inventory.teams.runs.single().id)
                server.denyTeams = true
                inventory.teams.refreshRuns()
                assertEquals(1, inventory.teams.accessRevision)
                assertTrue(inventory.teams.runs.isEmpty())
                assertTrue("codex:helper" in inventory.teams.memberSessionKeys)
                inventory.teams.refreshRuns()
                assertEquals(1, inventory.teams.accessRevision)
                server.denyTeams = false
                inventory.teams.refreshPresets()
                inventory.teams.refreshRuns()
                assertEquals("run-team", inventory.teams.runs.single().id)
            }
        }
    }

    @Test
    fun referencePickerGroupsSearchesAndAttachesFromOtherDevice() {
        SidebarServer().use { server ->
            val prefix = "references-${UUID.randomUUID()}-"
            val context = object : ContextWrapper(app.activity.applicationContext) {
                override fun getApplicationContext(): Context = this
                override fun getSharedPreferences(name: String, mode: Int) =
                    baseContext.getSharedPreferences(prefix + name, mode)
            }
            val origin = server.origin
            val current = "$origin/devices/${"a".repeat(32)}/"
            val source = "$origin/devices/${"b".repeat(32)}/"
            val vault = PairingVault(context)
            vault.write("account", json("relay" to origin, "user_id" to "owner", "token" to "fixture"))
            for (address in listOf(current, source)) {
                vault.write("cookie:$address", json("cookie" to "naro_device_v2=fixture", "expires" to Long.MAX_VALUE))
            }
            val saved = JSONArray(listOf(
                json("address" to current, "name" to "我的 MacBook"),
                json("address" to source, "name" to "工作室 Mac"),
            ))
            context.getSharedPreferences("naro.directory", Context.MODE_PRIVATE).edit()
                .putString("selected", current).putString("devices", saved.toString())
                .putString("owner:$current", "owner").putString("owner:$source", "owner").apply()

            val directory = DeviceDirectory(context)
            val state = ChatState(requireNotNull(directory.client), context,
                ConversationTarget("codex", "current", "/fixture/naro", projectId = "naro"))
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val capture = InstrumentationRegistry.getArguments().getString("captureReferencePicker")
            var attached by mutableStateOf<ChatReference?>(null)
            try {
                app.activityRule.scenario.onActivity { activity ->
                    val prefs = Preferences(context)
                    prefs.change("appearance", if (capture == "dark") "dark" else "light")
                    activity.setContent {
                        NaroAppearance(prefs) {
                            Box(Modifier.fillMaxSize().background(NaroTheme.colors.paper)) {
                                ChatReferencePicker(state, directory, dismiss = {}) { attached = it }
                            }
                        }
                    }
                }
                val first = "优化移动端会话卡片和项目分组"
                awaitText(first)
                val multiEngineRow = hasAnyAncestor(hasTestTag("conversation.referenceOption.picker"))
                for (provider in listOf("codex", "claude")) {
                    app.onAllNodes(multiEngineRow and hasTestTag("conversation.referenceEngine.$provider"), useUnmergedTree = true)
                        .assertCountEquals(1)
                        .onFirst().assertIsDisplayed()
                }
                val project = app.onNodeWithText("Naro")
                val otherProject = app.onNodeWithText("我们是一家人")
                if (capture != null) {
                    app.waitForIdle()
                    File(app.activity.filesDir, "reference-picker-$capture.png").outputStream().use {
                        instrumentation.uiAutomation.takeScreenshot().compress(Bitmap.CompressFormat.PNG, 100, it)
                    }
                }
                assertTrue(project.getUnclippedBoundsInRoot().top < otherProject.getUnclippedBoundsInRoot().top)
                project.performClick()
                app.onNodeWithText(first).assertDoesNotExist()
                val search = app.onNodeWithTag("conversation.referenceSearch")
                search.performClick().performTextInput("字体")
                app.onNodeWithText("排查字体回退与图片长按").assertIsDisplayed()
                search.performTextClearance()
                app.onNodeWithText(first).assertDoesNotExist()
                search.performImeAction()
                project.performClick()
                app.onNodeWithText(first).assertIsDisplayed()

                val searchTop = search.getUnclippedBoundsInRoot().top
                val results = app.onNodeWithTag("conversation.referenceList")
                val reports = "conversation.referenceProject.reports"
                results.performScrollToNode(hasTestTag(reports))
                app.onNodeWithTag(reports).performClick()
                results.performScrollToNode(hasText("运营工具会话 18"))
                assertEquals(searchTop.value, search.getUnclippedBoundsInRoot().top.value, 4f)
                search.assertIsDisplayed()

                app.onNodeWithText("工作室 Mac").performClick()
                awaitText("核对跨设备消息记录")
                app.onNode(hasAnyAncestor(hasTestTag("conversation.referenceOption.studio")) and
                    hasTestTag("conversation.referenceEngine.codex"), useUnmergedTree = true).assertIsDisplayed()
                app.onNodeWithText("核对跨设备消息记录").performClick()
                app.waitUntil(8000) { attached?.id == "remote-studio" }
                assertEquals("studio", attached?.conversationId)
                assertTrue(server.requests.contains("POST /devices/${"b".repeat(32)}/api/conversation-references/studio/grant"))
            } finally {
                directory.close()
                for (name in listOf("naro.directory", "naro.pairing", "naro.settings")) {
                    context.getSharedPreferences(name, Context.MODE_PRIVATE).edit().clear().apply()
                }
            }
        }
    }

    private fun awaitText(value: String) {
        app.waitUntil(8000) { app.onAllNodesWithText(value).fetchSemanticsNodes().isNotEmpty() }
    }
}

/**
 * Loopback fixtures exercise the production network paths without touching personal sessions or
 * repositories.
 */
private class SidebarServer : Closeable {
    private val socket = ServerSocket(0, 10, InetAddress.getByName("127.0.0.1"))
    val origin = "http://127.0.0.1:" + socket.localPort
    @Volatile var denyTeams = false
    @Volatile var smartTeamFixture = false
    @Volatile var usageGate: CountDownLatch? = null
    @Volatile var usageFailure = false
    val bodies = java.util.concurrent.ConcurrentHashMap<String, String>()
    val requests = java.util.concurrent.CopyOnWriteArrayList<String>()
    @Volatile var runSession = "other-session"
    @Volatile var longHistory = false
    @Volatile var expiredReply = false
    @Volatile var activeChats = false
    @Volatile var pinnedChats = false
    @Volatile var pinGate: CountDownLatch? = null
    val savedPins = java.util.concurrent.ConcurrentHashMap<String, Boolean>()
    @Volatile var readGate: CountDownLatch? = null
    @Volatile var replyRead = false
    @Volatile var brandedChats = false
    @Volatile var scrollableProjects = false
    @Volatile var manageChats = false
    @Volatile var archivedChatTitle: String? = null
    @Volatile var archiveGate: CountDownLatch? = null
    val archiveRequests = AtomicInteger()
    private var chat = JSONObject("""{"id":"linked","title":"Seed chat","cwd":"/fixture/code","project_id":"proj","last_provider":"claude","archived":false}""")
    private var deleted = false
    private var titleRevision = 0
    private val worker =
        thread(isDaemon = true, name = "Naro sidebar fixture") {
            while (!socket.isClosed) {
                val peer = runCatching { socket.accept() }.getOrNull() ?: break
                peer.use {
                    val reader = it.getInputStream().bufferedReader(Charsets.ISO_8859_1)
                    val request = reader.readLine()?.split(" ") ?: return@use
                    val path = request[1].substringBefore('?')
                    requests += request[0] + " " + path
                    var length = 0
                    while (true) {
                        val header = reader.readLine().orEmpty()
                        if (header.isEmpty()) break
                        if (header.startsWith("Content-Length:", ignoreCase = true))
                            length = header.substringAfter(':').trim().toInt()
                    }
                    if (length > 0) {
                        val body = CharArray(length)
                        var count = 0
                        while (count < length) {
                            val read = reader.read(body, count, length - count)
                            if (read < 0) break
                            count += read
                        }
                        bodies[path] = String(body, 0, count).toByteArray(Charsets.ISO_8859_1).toString(Charsets.UTF_8)
                    }
                    val usage = path == "/api/usage" || path.startsWith("/api/quotas/")
                    if (usage) usageGate?.await(15, TimeUnit.SECONDS)
                    val pin = pinnedChats && request[0] == "PATCH"
                    if (pin) pinGate?.await(15, TimeUnit.SECONDS)
                    if (request[0] == "POST" && path == "/api/conversations/linked/attention") {
                        readGate?.await(15, TimeUnit.SECONDS)
                        if (JSONObject(bodies.getValue(path)).optString("unread_reply") == "old") replyRead = true
                    }
                    val failedUsage = usage && usageFailure
                    val status =
                        if (failedUsage) "503 Service Unavailable"
                        else if (path == "/api/runs/old" && expiredReply) "404 Not Found"
                        else if (
                            path in listOf("/api/git/action", "/api/fs/list") ||
                                path in setOf("/api/orchestration/runs", "/api/orchestration/teams") && denyTeams
                        )
                            "403 Forbidden"
                        else if (manageChats && request[0] == "DELETE" && path == "/api/conversations/linked")
                            "204 No Content"
                        else "200 OK"
                    val bytes =
                        if (failedUsage) """{"error":"Usage temporarily unavailable"}""".toByteArray()
                        else if (path == "/api/previews/abc")
                            ByteArrayOutputStream().use { data ->
                                Bitmap.createBitmap(3, 2, Bitmap.Config.ARGB_8888)
                                    .compress(Bitmap.CompressFormat.PNG, 100, data)
                                data.toByteArray()
                            }
                        else if (smartTeamFixture) smartTeamResponse(path).toByteArray()
                        else if (manageChats) managementResponse(request[0], request[1]).toByteArray()
                        else if (pin) {
                            val id = path.substringAfterLast('/')
                            val pinned = JSONObject(bodies.getValue(path)).getBoolean("pinned")
                            savedPins[id] = pinned
                            titleRevision++
                            """{"id":"$id","pinned":$pinned}""".toByteArray()
                        }
                        else response(path).toByteArray()
                    it.getOutputStream().apply {
                        write(
                            "HTTP/1.1 $status\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: ${bytes.size}\r\n\r\n"
                                .toByteArray()
                        )
                        write(bytes)
                        flush()
                    }
                }
            }
        }

    private fun smartTeamResponse(path: String): String = when (path) {
        "/api/orchestration/teams" -> """{"teams":[{"id":"team-engineering","name":"工程团队","members":[
            {"id":"master","name":"Master","is_manager":true,"provider":"codex","model":"fixture-model",
                "reasoning_effort":"high","permission_mode":"default"},
            {"id":"review","name":"审阅","provider":"codex"}
        ]}],"bindings":${if (bodies.containsKey("/api/orchestration/teams/bind")) "[${bodies.getValue("/api/orchestration/teams/bind")}]" else "[]"}}"""
        "/api/orchestration/teams/bind" -> """{"binding":${bodies.getValue(path)}}"""
        "/api/runs" -> """{"id":"master-run","conversation_id":"linked","provider":"codex"}"""
        "/api/runs/master-run" -> """{"id":"master-run","conversation_id":"linked","provider":"codex","status":"complete"}"""
        "/api/models/codex" -> """{"models":[{"id":"fixture-model","label":"Fixture model","reasoning_efforts":[{"id":"high"}]}]}"""
        "/api/conversations/worker-chat" -> """{"active":{"id":"worker-run","provider":"codex"},"transcript":{"messages":[
            {"role":"user","text":"[Naro Dispatched Worker]\n- Task: 核对变更 (`task-review`)\n- Dispatch ID: `disp-review`\n\n=== TASK ===\n核对变更范围。"},
            {"role":"user","text":"我会查看历史记录。","client_message_id":"direct"},
            {"role":"assistant","text":"已核对变更。"}
        ]}}"""
        "/api/runs/worker-run" -> """{"id":"worker-run","provider":"codex","status":"complete",
            "prompt":"[Coordinator Message]\n检查最新结果。\n\nWhen finished, report via `naro_worker_done`."}"""
        "/api/orchestration/runs" -> {
            if (!bodies.containsKey("/api/runs")) "[]"
            else {
                val approved = bodies.containsKey("/api/orchestration/actions")
                val plan = if (approved) "null" else
                    """{"id":"plan-review","team_id":"team-engineering","status":"pending","items":[{"task_key":"review","title":"核对变更","member_id":"review"}]}"""
                val roles = if (approved) """[{"member_id":"review","name":"审阅","provider":"codex",
                    "conversation_id":"worker-chat","dispatch_id":"dispatch-review","status":"completed",
                    "tasks":[{"task_id":"task-review","title":"核对变更","status":"completed","result_summary":"完成"}]}]""" else "[]"
                val dispatches = if (approved) """[{"id":"dispatch-review","task_id":"task-review","member_id":"review",
                    "worker_session_id":"worker-chat","provider":"codex","status":"completed"}]""" else "[]"
                """[{"run":{"id":"orch-run","revision":${if (approved) 2 else 1},"team_id":"team-engineering",
                    "coordinator_provider":"codex","coordinator_conversation_id":"linked","status":"active"},
                    "pending_plan":$plan,"dispatches":$dispatches,
                    "live_org":{"stage":"coordinating","team_name":"工程团队","manager":{"provider":"codex"},"roles":$roles}}]"""
            }
        }
        "/api/orchestration/actions" -> """{"ok":true}"""
        else -> response(path)
    }

    private fun managementResponse(method: String, url: String): String {
        val path = url.substringBefore('?')
        val archived = chat.optBoolean("archived")
        return when {
            path == "/api/activity" -> """{"running":[],"attention":[],"title_revision":$titleRevision}"""
            path == "/api/workspace" -> {
                val includeArchived = url.endsWith("?archived=true")
                if (includeArchived) {
                    archiveRequests.incrementAndGet()
                    archiveGate?.await(15, TimeUnit.SECONDS)
                }
                val rows = buildList {
                    if (!deleted && (!archived || includeArchived)) add(chat)
                    if (includeArchived) archivedChatTitle?.let { title ->
                        add(json("id" to "archive-fixture", "title" to title, "project_id" to "proj",
                            "last_provider" to "codex", "archived" to true))
                    }
                }.joinToString(",")
                """{"projects":[{"id":"proj","name":"Mock Project","roots":["/fixture/code"]}],"conversations":[$rows]}"""
            }
            path == "/api/conversations/linked" && method == "PATCH" -> {
                val patch = JSONObject(bodies.getValue(path))
                patch.keys().forEach { key -> chat.put(key, patch.get(key)) }
                titleRevision++
                chat.toString()
            }
            path == "/api/conversations/linked" && method == "DELETE" -> {
                deleted = true
                titleRevision++
                ""
            }
            else -> response(path)
        }
    }

    private fun response(path: String): String =
        when (path) {
            "/devices/${"a".repeat(32)}/api/conversation-references" ->
                """{"items":[
                    {"id":"other","title":"整理员工线体验","project_id":"family","project":"我们是一家人","provider":"claude"},
                    {"id":"current","title":"当前正在聊的会话","project_id":"naro","project":"Naro","provider":"codex"},
                    {"id":"picker","title":"优化移动端会话卡片和项目分组","project_id":"naro","project":"Naro","provider":"claude","linked_providers":["codex","claude","codex"]},
                    {"id":"fonts","title":"排查字体回退与图片长按","project_id":"naro","project":"Naro","provider":"claude"},
                    {"id":"remote","title":"检查跨设备会话的在线状态","project_id":"naro","project":"Naro","provider":"antigravity"},
                    {"id":"router","title":"对齐模型路由与权限设置","project_id":"naro","project":"Naro","provider":"grok"},
                    {"id":"storybook","title":"调整历史记录导出","project_id":"family","project":"我们是一家人","provider":"codex"},
                    {"id":"report","title":"设计月度报告模板","project_id":"reports","project":"运营工具","provider":"claude"},
                    ${(1..18).joinToString(",") {
                        """{"id":"report-$it","title":"运营工具会话 $it","project_id":"reports","project":"运营工具","provider":"codex"}"""
                    }},
                    {"id":"assets","title":"整理素材库","project_id":"assets","project":"设计素材","provider":"codex"}
                ]}"""
            "/devices/${"b".repeat(32)}/api/conversation-references" ->
                """{"items":[{"id":"studio","title":"核对跨设备消息记录","project_id":"shared","project":"跨端联调","provider":"codex"}]}"""
            "/devices/${"a".repeat(32)}/api/conversation-references/context" ->
                """{"device_id":"${"a".repeat(32)}"}"""
            "/devices/${"b".repeat(32)}/api/conversation-references/studio/grant" -> """{"grant":"fixture"}"""
            "/devices/${"a".repeat(32)}/api/conversation-references/link" ->
                """{"id":"remote-studio","conversation_id":"studio","title":"核对跨设备消息记录","device_id":"${"b".repeat(32)}","device_name":"工作室 Mac"}"""
            "/api/conversations/linked" ->
                if (longHistory) {
                    val count = if (expiredReply) 31 else 30
                    val messages = (1..count).joinToString(",") {
                        """{"role":"user","text":"Prompt $it"},{"role":"assistant","text":"Saved reply $it"}"""
                    }
                    """{"transcript":{"messages":[$messages],"revision":"revision-$count"}}"""
                } else
                    """{"transcript":{"messages":[{"role":"user","text":"请核对会话顶部按钮与菜单。"},{"role":"assistant","text":"已对齐按钮位置和会话操作。","work":{"context":{"used":24000,"limit":100000,"remaining":76000}}}]}}"""
            "/api/workspace" ->
                if (scrollableProjects) {
                    val projectIds = listOf("First", "Second")
                    val projects = projectIds.mapIndexed { index, id ->
                        """{"id":"$id","name":"$id project","roots":["/fixture/$id"],"updated_at":${2 - index}}"""
                    }.joinToString(",")
                    val chats = projectIds.flatMap { id ->
                        (1..24).map { index ->
                            """{"id":"$id-$index","title":"$id chat $index","cwd":"/fixture/$id","project_id":"$id","last_provider":"codex"}"""
                        }
                    }.joinToString(",")
                    """{"projects":[$projects],"conversations":[$chats]}"""
                } else if (brandedChats)
                    """{"conversations":[{"id":"brands","title":"Multi-brand chat","cwd":"/fixture/code","project_id":"proj","last_provider":"claude","linked_providers":["claude","codex","claude","antigravity","grok"],"updated":100},{"id":"active","title":"Active provider chat","cwd":"/fixture/code","project_id":"proj","provider":"codex","last_provider":"antigravity","linked_providers":["claude"]},{"id":"no-date","title":"No date chat","cwd":"/fixture/code","project_id":"proj","last_provider":"codex"},{"id":"unknown","title":"Unknown provider chat","cwd":"/fixture/code","project_id":"proj","last_provider":"custom-provider"}],"projects":[{"id":"proj","name":"Mock Project","roots":["/fixture/code"]}]}"""
                else if (pinnedChats)
                    """{"conversations":[{"id":"regular","title":"Regular chat","cwd":"/fixture/code","project_id":"proj","updated":300},{"id":"pinned-older","title":"Pinned older chat","cwd":"/fixture/code","project_id":"proj","pinned":${savedPins["pinned-older"] ?: true},"updated":100},{"id":"pinned-newer","title":"Pinned newer chat","cwd":"/fixture/code","project_id":"proj","pinned":${savedPins["pinned-newer"] ?: true},"updated":200}],"projects":[{"id":"proj","name":"Mock Project","roots":["/fixture/code"],"pinned":${savedPins["proj"] ?: true}},{"id":"other","name":"Other Project","roots":["/fixture/other"],"updated_at":2}]}"""
                else
                    """{"conversations":[{"last_provider":"claude","id":"linked","title":"Seed chat","cwd":"/fixture/code","project_id":"proj","linked_providers":["codex","claude"],"updated":100}],"projects":[{"id":"proj","name":"Mock Project","roots":["/fixture/code"]}]}"""
            "/api/sessions/codex" ->
                """{"sessions":[{"provider":"codex","id":"linked","title":"Seed chat","cwd":"/fixture/code","project_id":"proj","active_provider":"claude","linked_providers":["codex","claude"],"updated":100},{"provider":"codex","id":"helper","title":"Private helper","cwd":"/fixture/code"}],"projects":[{"id":"proj","name":"Mock Project","roots":["/fixture/code"]}]}"""
            "/api/orchestration/runs" ->
                """[{"run":{"id":"run-team","team_id":"team"},"dispatches":[
                    {"id":"dispatch","provider":"codex","worker_session_id":"helper"}
                ]}]"""
            "/api/orchestration/teams" -> """{"teams":[],"bindings":[]}"""
            "/api/activity" ->
                if (scrollableProjects || longHistory && !expiredReply) """{"running":[],"attention":[]}"""
                else {
                    val running = if (activeChats) {
                        """[{"provider":"claude","conversation_id":"linked","project_id":"proj","id":"known-run","title":"Seed chat"},{"provider":"codex","conversation_id":"new-chat","project_id":"proj","id":"new-run","title":"New running chat"}]"""
                    } else "[]"
                    val attention = if (replyRead) "[]" else
                        """[{"provider":"codex","session_id":"linked","run_id":"old","unread_reply":"old"}]"""
                    """{"attention":$attention,"running":$running,"title_revision":$titleRevision}"""
                }
            "/api/runs/old" ->
                if (expiredReply) """{"error":"任务已经结束或不存在"}"""
                else """{"id":"old","provider":"codex","session_id":"$runSession","status":"complete","output":"Matching reply"}"""
            "/api/search/codex" ->
                """{"data":[{"thread":{"id":"found","name":"Found chat","cwd":"/fixture/code"},"snippet":"match"}]}"""
            "/api/sessions/codex/found/occurrences" -> """{"data":[{"turnId":"turn-1"}]}"""
            "/api/usage" ->
                """{"windows":[
                    {"period":"24h","total":{"input_tokens":8000,"output_tokens":1000},"providers":[{"provider":"claude","counts":null,"partial":true}]},
                    {"period":"7d","total":{"input_tokens":11000,"output_tokens":1000}},
                    {"period":"30d","total":null,"providers":[{"provider":"claude","counts":null}]}
                ]}"""
            "/api/quotas/codex" ->
                """{"limits":[{"name":"测试额度","windows":[{"label":"24 h","remaining_percent":60,"resets_at":$QUOTA_RESET_AT}]}]}"""
            "/api/file-previews/abc" ->
                JSONObject()
                    .put("name", "Report.md")
                    .put("text", "# Document heading")
                    .put(
                        "html",
                        "<h1>Document heading</h1><p><a href=\"/api/previews/abc\">Screenshot</a></p>",
                    )
                    .toString()
            "/api/git/commit-message" -> """{"message":"Fixture commit message"}"""
            "/api/git/action" -> """{"error":"Git access revoked"}"""
            "/api/git/status" ->
                """{"is_repo":true,"repo_name":"fixture","branch":"topic-branch","root":"/fixture/code","unstaged":[{"status":"M","path":"file.kt"}],"commits":[{"hash":"abcdef","subject":"Initial import"}]}"""
            "/api/git/diff" ->
                """{"title":"file.kt","added":1,"removed":0,"diff":"@@ -0,0 +1,1 @@\n+new text"}"""
            "/api/fs/list" -> """{"error":"Files disabled by device"}"""
            else -> "{}"
        }

    override fun close() {
        socket.close()
        worker.join(1500)
    }
}
