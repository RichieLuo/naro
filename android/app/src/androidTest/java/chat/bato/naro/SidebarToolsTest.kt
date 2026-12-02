package chat.bato.naro

import android.content.ClipboardManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.activity.compose.setContent
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SidebarToolsTest {
    @get:Rule val app = createAndroidComposeRule<MainActivity>()

    @Test
    fun linkedSessionsSearchAttentionAndUsage() {
        SidebarServer().use { server ->
            val context = app.activity
            val api =
                NaroApi(
                    requireNotNull(PairingLink.parse(server.origin)),
                    PairingVault(context),
                    { null },
                    false,
                )
            val inventory = SidebarInventory(api)
            runBlocking {
                inventory.load(false)
                inventory.loadMembers()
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
                            SessionSidebar(api, null, { opened = it }, {}, {}, {}, { page = it })
                        else ToolScreen(page, api, null) { page = "" }
                    }
                }
            }
            awaitText("Mock Project")
            app.onNodeWithText("Seed chat").performClick()
            assertEquals("linked", opened?.id)
            app.onNodeWithContentDescription("未读回复", useUnmergedTree = true).assertExists()
            app.onNodeWithContentDescription("搜索会话或目录").performTextReplacement("needle")
            app.onNodeWithText("在 Codex 消息中搜索").performClick()
            awaitText("Found chat")
            app.onNodeWithText("Found chat").performClick()
            app.waitUntil(5000) { opened?.turnId == "turn-1" }
            assertEquals("needle", opened?.searchTerm)
            app.onNodeWithContentDescription("用量").performClick()
            awaitText("9,000")
            app.onNodeWithText("最近 7 天").performClick()
            awaitText("12,000")
            app.onNodeWithText("账号额度").performClick()
            awaitText("测试额度")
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
            app.waitUntil(5000) { "POST /api/sessions/codex/linked/attention" in server.requests }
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
                inventory.loadMembers()
                assertEquals("team", inventory.teamRecords.single().toolString("id"))
                server.denyTeams = true
                inventory.loadMembers()
                assertEquals(1, inventory.teamAccessRevision)
                assertTrue(inventory.teamRecords.isEmpty())
                assertTrue("codex:helper" in inventory.memberIds.sessions)
                inventory.loadMembers()
                assertEquals(1, inventory.teamAccessRevision)
                server.denyTeams = false
                inventory.loadMembers()
                assertEquals("team", inventory.teamRecords.single().toolString("id"))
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
    val bodies = java.util.concurrent.ConcurrentHashMap<String, String>()
    val requests = java.util.concurrent.CopyOnWriteArrayList<String>()
    @Volatile var runSession = "other-session"
    private val worker =
        thread(isDaemon = true, name = "Naro sidebar fixture") {
            while (!socket.isClosed) {
                val peer = runCatching { socket.accept() }.getOrNull() ?: break
                peer.use {
                    val reader = it.getInputStream().bufferedReader()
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
                        bodies[path] = String(body, 0, count)
                    }
                    val status =
                        if (
                            path in listOf("/api/git/action", "/api/fs/list") ||
                                path == "/api/collaborations" && denyTeams
                        )
                            "403 Forbidden"
                        else "200 OK"
                    val bytes =
                        if (path == "/api/previews/abc")
                            ByteArrayOutputStream().use { data ->
                                Bitmap.createBitmap(3, 2, Bitmap.Config.ARGB_8888)
                                    .compress(Bitmap.CompressFormat.PNG, 100, data)
                                data.toByteArray()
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

    private fun response(path: String): String =
        when (path) {
            "/api/sessions/codex" ->
                """{"sessions":[{"provider":"codex","id":"linked","title":"Seed chat","cwd":"/fixture/code","project_id":"proj","active_provider":"claude","linked_providers":["codex","claude"],"updated":100},{"provider":"codex","id":"helper","title":"Private helper","cwd":"/fixture/code"}],"projects":[{"id":"proj","name":"Mock Project","roots":["/fixture/code"]}]}"""
            "/api/collaborations" ->
                """[{"id":"team","helpers":[{"profile":{"provider":"codex"},"session_id":"helper"}]}]"""
            "/api/activity" ->
                """{"attention":[{"provider":"codex","session_id":"linked","run_id":"old","unread_reply":"old"}],"running":[]}"""
            "/api/runs/old" ->
                """{"id":"old","provider":"codex","session_id":"$runSession","status":"complete","output":"Matching reply"}"""
            "/api/search/codex" ->
                """{"data":[{"thread":{"id":"found","name":"Found chat","cwd":"/fixture/code"},"snippet":"match"}]}"""
            "/api/sessions/codex/found/occurrences" -> """{"data":[{"turnId":"turn-1"}]}"""
            "/api/usage" ->
                """{"windows":[{"period":"24h","total":{"input_tokens":8000,"output_tokens":1000}},{"period":"7d","total":{"input_tokens":11000,"output_tokens":1000}}]}"""
            "/api/quotas/codex" ->
                """{"limits":[{"name":"测试额度","windows":[{"label":"24 h","remaining_percent":60}]}]}"""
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
