package chat.bato.naro

import android.content.Context
import android.content.ContextWrapper
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.Closeable
import java.net.InetAddress
import java.net.ServerSocket
import java.util.UUID
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Exercises the same authenticated URL builder and JSON payloads as the normal Android composer.
 */
@RunWith(AndroidJUnit4::class)
class ConversationContractTest {
    private val context: Context
        get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun switchEnginePreservesSessionOwnerAndTargetBinding(): Unit = runBlocking {
        var sent: JSONObject? = null
        ChatFixture { path, body ->
                when {
                    path.startsWith("/api/sessions/codex/original") ->
                        Reply(
                            data =
                                chatJson(
                                    "session" to
                                        chatJson(
                                            "id" to "original",
                                            "cwd" to "/work",
                                            "bindings" to chatJson("claude" to "native-claude"),
                                        ),
                                    "transcript" to chatJson("messages" to JSONArray()),
                                )
                        )
                    path.startsWith("/api/models/claude") ->
                        Reply(
                            data =
                                chatJson(
                                    "default_model" to "claude-sonnet",
                                    "models" to
                                        JSONArray(
                                            listOf(
                                                chatJson(
                                                    "id" to "claude-sonnet",
                                                    "fast_mode" to true,
                                                )
                                            )
                                        ),
                                )
                        )
                    path == "/api/permissions/claude?session_id=native-claude" ->
                        Reply(data = "acceptEdits")
                    path == "/api/runs" -> {
                        sent = body
                        Reply(
                            data =
                                chatJson(
                                    "id" to "run-1",
                                    "session_id" to "original",
                                    "active_provider" to "claude",
                                    "title" to "Latest",
                                )
                        )
                    }
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s = host.chat(context, ConversationTarget("codex", "original", "/work"))
                    s.loadHistory()
                    s.draft = "Continue here"
                    s.chooseProvider("claude")
                    s.loadCatalog(true)
                    s.fast = true
                    s.send("queue")
                    assertEquals("run-1", s.run)
                    assertEquals("codex", sent?.s("conversation_provider"))
                    assertEquals("original", sent?.s("conversation_session_id"))
                    assertEquals("native-claude", sent?.s("session_id"))
                    assertEquals("claude", sent?.s("provider"))
                    assertEquals("acceptEdits", sent?.s("permission_mode"))
                    assertEquals("claude-sonnet", sent?.s("model"))
                    assertTrue(sent!!.getBoolean("fast_mode"))
                    assertTrue(s.outgoing.isEmpty())
                }
            }
    }

    @Test
    fun queuedCrossEngineMessageCanBeWithdrawnWithoutLosingOtherDraft(): Unit = runBlocking {
        var request: JSONObject? = null
        var withdrawn = false
        val follow =
            chatJson(
                "id" to "later",
                "delivery" to "pending",
                "mode" to "queue",
                "prompt" to "Next",
                "provider" to "claude",
            )
        ChatFixture { path, body ->
                when {
                    path == "/api/permissions/claude" -> Reply(data = JSONObject.NULL)
                    path == "/api/runs/r/messages" -> {
                        request = body
                        follow.put("client_message_id", body.s("client_message_id"))
                        Reply()
                    }
                    path == "/api/runs/r/messages/later/withdraw" -> {
                        withdrawn = true
                        Reply(
                            data =
                                chatJson(
                                    "prompt" to "Next",
                                    "provider" to "claude",
                                    "images" to
                                        JSONArray(
                                            listOf(
                                                chatJson("name" to "image.png", "data" to "AQID")
                                            )
                                        ),
                                )
                        )
                    }
                    path == "/api/runs/r" ->
                        Reply(
                            data =
                                chatJson(
                                    "id" to "r",
                                    "status" to "running",
                                    "provider" to "codex",
                                    "active_provider" to "codex",
                                    "session_id" to "old",
                                    "follow_ups" to
                                        if (withdrawn) JSONArray() else JSONArray(listOf(follow)),
                                )
                        )
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s =
                        host.chat(
                            context,
                            ConversationTarget("codex", "old", "/work", liveId = "r"),
                        )
                    s.chooseProvider("claude")
                    s.draft = "Next"
                    s.send("steer")
                    assertEquals("queue", request?.s("mode"))
                    assertEquals("claude", request?.s("provider"))
                    assertNotNull(request?.optJSONObject("options"))
                    assertTrue(s.outgoing.isEmpty())
                    s.draft = "Already typing"
                    s.withdraw(follow)
                    assertEquals("Next", s.draft)
                    assertTrue(s.withdrawn)
                    assertArrayEquals(byteArrayOf(1, 2, 3), s.images.single().data)
                    assertEquals("Already typing", s.parked.single().text)
                    assertTrue(s.snapshot.rows("follow_ups").isEmpty())
                }
            }
    }

    @Test
    fun retryUsesSameMessageIdAndRetainsImageWhileFailureIsVisible(): Unit = runBlocking {
        val attempts = mutableListOf<JSONObject>()
        ChatFixture { path, body ->
                when (path) {
                    "/api/permissions/codex" -> Reply(data = JSONObject.NULL)
                    "/api/runs" -> {
                        attempts += body
                        if (attempts.size == 1) Reply(400, chatJson("error" to "fixture rejection"))
                        else Reply(data = chatJson("id" to "retry", "session_id" to "saved"))
                    }
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s = host.chat(context, ConversationTarget("codex", "", "/work"))
                    val bytes = byteArrayOf(7, 8, 9)
                    s.images += ChatImage("photo.png", data = bytes)
                    s.helpers = chatJson("enabled" to true, "scope" to "turn")
                    s.send("queue")
                    val failed = s.outgoing.single()
                    assertEquals("fixture rejection", failed.error)
                    assertArrayEquals(bytes, s.turns().single().images.single().data)
                    s.send("queue", failed)
                    assertEquals("saved", s.id)
                    assertTrue(s.outgoing.isEmpty())
                    assertEquals(
                        attempts[0].s("client_message_id"),
                        attempts[1].s("client_message_id"),
                    )
                    assertTrue(attempts[0].has("collaboration"))
                    assertFalse(attempts[1].has("collaboration"))
                    assertEquals("photo.png", attempts[1].rows("images").single().s("name"))
                }
            }
    }

    @Test
    fun lostInitialAcknowledgementAttachesToMatchedRun(): Unit = runBlocking {
        var token = ""
        ChatFixture { path, body ->
                when (path) {
                    "/api/permissions/codex" -> Reply(data = JSONObject.NULL)
                    "/api/runs" -> {
                        token = body.getString("client_message_id")
                        Reply(504, chatJson("error" to "ack unavailable"))
                    }
                    "/api/activity" ->
                        Reply(
                            data =
                                chatJson(
                                    "running" to
                                        JSONArray(
                                            listOf(
                                                chatJson(
                                                    "id" to "recovered",
                                                    "provider" to "codex",
                                                    "session_id" to "bound",
                                                    "client_message_id" to token,
                                                )
                                            )
                                        )
                                )
                        )
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s = host.chat(context, ConversationTarget("codex", "", "/work"))
                    s.draft = "one send"
                    s.send("queue")
                    assertEquals("recovered", s.run)
                    assertEquals("bound", s.id)
                    assertTrue(s.outgoing.isEmpty())
                }
            }
    }

    @Test
    fun retryAfterRunCompletionStartsNextTurnWithSameId(): Unit = runBlocking {
        var initial: JSONObject? = null
        var next: JSONObject? = null
        ChatFixture { path, body ->
                when (path) {
                    "/api/permissions/codex?session_id=stable" -> Reply(data = JSONObject.NULL)
                    "/api/runs/oldrun/messages" -> {
                        initial = body
                        Reply(400, chatJson("error" to "could not queue"))
                    }
                    "/api/runs/oldrun" ->
                        Reply(
                            data =
                                chatJson(
                                    "id" to "oldrun",
                                    "session_id" to "stable",
                                    "status" to "complete",
                                    "follow_ups" to JSONArray(),
                                )
                        )
                    "/api/runs" -> {
                        next = body
                        Reply(
                            data =
                                chatJson(
                                    "id" to "next-run",
                                    "provider" to "codex",
                                    "session_id" to "stable",
                                )
                        )
                    }
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s =
                        host.chat(
                            context,
                            ConversationTarget("codex", "stable", "/work", liveId = "oldrun"),
                        )
                    s.draft = "follow-up"
                    s.send("queue")
                    val failed = s.outgoing.single()
                    s.send("queue", failed)
                    assertEquals("next-run", s.run)
                    assertEquals("stable", next?.s("conversation_session_id"))
                    assertEquals(initial!!.s("client_message_id"), next!!.s("client_message_id"))
                    assertEquals("follow-up", next?.s("prompt"))
                    assertTrue(s.outgoing.isEmpty())
                }
            }
    }

    @Test
    fun manualReturnReenablesStreamingFollowOnlyAtBottom() {
        val scroll = ChatScrollPolicy()
        scroll.layout(true)
        assertTrue(scroll.follow)
        scroll.userScroll(32f)
        scroll.layout(false)
        assertFalse(scroll.follow)
        // Layout-only changes during streaming do not take a reader out of scrollback.
        scroll.layout(true)
        assertFalse(scroll.follow)
        scroll.userScroll(-28f)
        scroll.layout(false)
        assertFalse(scroll.follow)
        scroll.layout(true)
        assertTrue(scroll.follow)
        scroll.layout(false)
        assertTrue(scroll.follow)
        scroll.pause()
        scroll.resume()
        assertTrue(scroll.follow)
    }

    @Test
    fun unresolvedFollowUpsAndQuestionDraftSurviveSnapshots() {
        ChatFixture { _, _ -> Reply() }
            .use { host ->
                val s =
                    host.chat(
                        context,
                        ConversationTarget("codex", "original", "/work", liveId = "r"),
                    )
                val pending =
                    chatJson(
                        "id" to "steer",
                        "mode" to "steer",
                        "delivery" to "pending",
                        "prompt" to "Unconfirmed",
                    )
                val run =
                    chatJson(
                        "id" to "r",
                        "status" to "running",
                        "prompt" to "Start",
                        "question" to chatJson("id" to "q"),
                        "follow_ups" to JSONArray(listOf(pending)),
                    )
                s.snapshot = run
                assertEquals(
                    "pending",
                    s.turns().single { it.text == "Unconfirmed" }.entry.s("delivery"),
                )
                s.questionChoices["choice"] = listOf("One")
                s.questionCustom["free"] = "typing"
                s.snapshot = JSONObject(run.toString())
                assertEquals("typing", s.questionCustom["free"])
                s.snapshot =
                    JSONObject(run.toString()).apply {
                        getJSONArray("follow_ups").getJSONObject(0).put("delivery", "unsent")
                    }
                s.snapshot =
                    chatJson(
                        "id" to "next",
                        "prompt" to "Next",
                        "question" to chatJson("id" to "q2"),
                    )
                assertEquals(
                    "unsent",
                    s.turns().single { it.text == "Unconfirmed" }.entry.s("delivery"),
                )
                assertTrue(s.questionChoices.isEmpty())
                assertTrue(s.questionCustom.isEmpty())
            }
    }

    @Test
    fun activityRecreationRetainsDraftImagesModelAndFailure() {
        ChatFixture { _, _ -> Reply(400, chatJson("error" to "fixture rejection")) }
            .use { host ->
                val api = host.chat(context, null).api
                ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                    fun retained(activity: MainActivity): ChatSessionsViewModel =
                        ViewModelProvider(activity)
                            .get("conversation-fixture", ChatSessionsViewModel::class.java)
                    scenario.onActivity { activity ->
                        val store = retained(activity)
                        val state =
                            store.conversation(
                                api,
                                context,
                                ConversationTarget("codex", "original", "/work"),
                                0,
                            )
                        state.draft = "Still typing"
                        state.images += ChatImage("photo.png", data = byteArrayOf(3, 4))
                        state.model = "kept-model"
                        state.outgoing +=
                            ChatOutgoing(
                                "failed",
                                ChatDraft("old send", emptyList()),
                                "codex",
                                JSONObject(),
                                JSONObject(),
                                error = "fixture rejection",
                            )
                        store.conversation(api, context, null, 1).draft = "second draft"
                    }
                    scenario.recreate()
                    scenario.onActivity { activity ->
                        val store = retained(activity)
                        val state =
                            store.conversation(
                                api,
                                context,
                                ConversationTarget("codex", "original", "/work"),
                                1,
                            )
                        assertEquals("Still typing", state.draft)
                        assertEquals("kept-model", state.model)
                        assertArrayEquals(byteArrayOf(3, 4), state.images.single().data)
                        assertEquals("old send", state.outgoing.single().draft.text)
                        assertEquals(
                            "second draft",
                            store.conversation(api, context, null, 1).draft,
                        )
                        assertTrue(store.conversation(api, context, null, 2).draft.isEmpty())
                    }
                }
            }
    }
}

private data class Reply(val status: Int = 200, val data: Any = JSONObject())

private class ChatFixture(private val dispatch: (String, JSONObject) -> Reply) : Closeable {
    private val socket = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    private val worker =
        thread(isDaemon = true, name = "Naro conversation test host") {
            while (!socket.isClosed) {
                val client = runCatching { socket.accept() }.getOrNull() ?: break
                client.use { conn ->
                    val input = conn.getInputStream().buffered()
                    fun line(): String = buildString {
                        while (true) {
                            val c = input.read()
                            if (c == -1 || c == 10) break
                            if (c != 13) append(c.toChar())
                        }
                    }
                    val path = line().split(' ').getOrNull(1).orEmpty()
                    var length = 0
                    while (true) {
                        val header = line()
                        if (header.isEmpty()) break
                        if (header.substringBefore(':').equals("content-length", true))
                            length = header.substringAfter(':').trim().toInt()
                    }
                    val bytes = ByteArray(length)
                    var count = 0
                    while (count < length) {
                        val n = input.read(bytes, count, length - count)
                        if (n < 0) break
                        count += n
                    }
                    val reply =
                        dispatch(
                            path,
                            if (bytes.isEmpty()) JSONObject()
                            else JSONObject(bytes.toString(Charsets.UTF_8)),
                        )
                    val result =
                        when (val value = reply.data) {
                            is String -> JSONObject.quote(value)
                            else -> value.toString()
                        }.toByteArray()
                    val headers =
                        "HTTP/1.1 ${reply.status} Fixture\r\nContent-Type: application/json\r\nContent-Length: ${result.size}\r\nConnection: close\r\n\r\n"
                    conn.getOutputStream().apply {
                        write(headers.toByteArray())
                        write(result)
                        flush()
                    }
                }
            }
        }

    fun chat(base: Context, target: ConversationTarget?): ChatState {
        val prefix = UUID.randomUUID().toString()
        val context =
            object : ContextWrapper(base) {
                override fun getSharedPreferences(name: String, mode: Int) =
                    base.getSharedPreferences(prefix + name, mode)

                override fun startForegroundService(
                    service: android.content.Intent
                ): android.content.ComponentName? = null
            }
        val api =
            NaroApi(
                PairingLink.parse("http://127.0.0.1:${socket.localPort}/")!!,
                PairingVault(context),
                { null },
                false,
            )
        return ChatState(api, context, target)
    }

    override fun close() {
        socket.close()
        worker.join(1000)
    }
}
