package chat.bato.naro

import android.content.Context
import android.content.ContextWrapper
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.util.Base64
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.net.InetAddress
import java.net.ServerSocket
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.random.Random
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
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
    fun modelChangeNoticesOnlyShowModelNames() {
        val previous = ChatTurnModel("codex", " model-one ")
        val catalogs = mapOf(
            "codex" to chatJson("models" to JSONArray(listOf(
                chatJson("id" to "model-one", "label" to "Model One"),
                chatJson("id" to "model-two", "label" to "Model Two"),
            ))),
            "claude" to chatJson("models" to JSONArray(listOf(
                chatJson("id" to "model-two", "label" to "Claude Two"),
            ))),
        )
        val pattern = "模型已从 {from} 切换为 {to}"
        assertEquals(ChatModelChange(pattern, "Model One", "Model Two"),
            ChatTurnModel("codex", "model-two").changeFrom(previous, catalogs))
        assertEquals(ChatModelChange(pattern, "Model One", "Claude Two"),
            ChatTurnModel("claude", "model-two").changeFrom(previous, catalogs))
        assertEquals(ChatModelChange(pattern, "Model One", "model-two"),
            ChatTurnModel("antigravity", "default", "model-two").changeFrom(previous, catalogs))
        assertNull(ChatTurnModel("claude", "model-one").changeFrom(previous, catalogs))
        assertNull(ChatTurnModel("claude", "default").changeFrom(previous, catalogs))
        assertNull(ChatTurnModel("claude", "model-two").changeFrom(ChatTurnModel("codex", ""), catalogs))
        assertNull(previous.changeFrom(null, catalogs))
    }

    @Test
    fun usageReportsRestoreAcrossClientsAndClearWhenPairingIsRejected(): Unit = runBlocking {
        val endpoints = UsageSnapshot.endpoints
        val responses = mapOf(
            "/api/usage" to chatJson("windows" to JSONArray(listOf(chatJson("period" to "24h")))),
            "/api/quotas/codex" to chatJson("limits" to JSONArray(), "reset_credits" to 2),
            "/api/quotas/claude" to chatJson("limits" to JSONArray()),
            "/api/quotas/antigravity" to chatJson("limits" to JSONArray()),
        )
        val status = java.util.concurrent.atomic.AtomicInteger(200)
        ChatFixture { path, _ ->
            when (status.get()) {
                200 -> responses[path]?.let { Reply(data = it) } ?: Reply(404)
                401 -> Reply(401, chatJson("code" to "device_revoked"))
                else -> Reply(503)
            }
        }.use { host ->
            val link = PairingLink.parse(host.address)!!
            val vault = PairingVault(context)
            val key = "cookie:${host.address}"
            try {
                vault.write(
                    key,
                    chatJson(
                        "cookie" to "narolink=usage-test",
                        "expires" to System.currentTimeMillis() + 60_000,
                    ),
                )
                val api = NaroApi(link, vault, { null })
                val scope = api.cacheScope
                for (path in endpoints) api.loadUsageReport(path, scope)
                val reopened = NaroApi(link, PairingVault(context), { null })
                val restored = reopened.cachedUsageReports(scope)
                assertEquals(endpoints.toSet(), restored.keys)
                assertTrue(restored.values.all { it.updated > 0 })
                assertEquals(2, restored["/api/quotas/codex"]!!.report.optInt("reset_credits"))

                val outdated = reopened.invalidateCodexQuota(scope)!!
                assertEquals(restored["/api/quotas/codex"]!!.updated, outdated.updated)
                assertTrue(outdated.report.isNull("reset_credits"))
                status.set(503)
                assertEquals(503, (runCatching {
                    reopened.loadUsageReport("/api/usage", scope)
                }.exceptionOrNull() as NaroHttpError).status)
                assertTrue(reopened.cachedUsageReports(scope).containsKey("/api/usage"))

                status.set(401)
                assertEquals(401, (runCatching {
                    reopened.loadUsageReport("/api/usage", scope)
                }.exceptionOrNull() as NaroHttpError).status)
                assertFalse(reopened.paired)
                assertTrue(reopened.cachedUsageReports(scope).isEmpty())
            } finally {
                vault.write(key, null)
            }
        }
    }

    @Test
    fun sidebarProjectsLinkedHistoryAndActivityIntoTheOriginalSession(): Unit = runBlocking {
        val original = chatJson(
            "provider" to "codex", "id" to "original", "title" to "Original task",
            "cwd" to "/work", "conversation_id" to "group",
            "linked_providers" to JSONArray(listOf("codex", "claude")),
            "bindings" to chatJson("codex" to "original", "claude" to "native-claude"),
        )
        val secondary = chatJson("provider" to "claude", "id" to "native-claude", "cwd" to "/work")
        val ordinary = chatJson("provider" to "claude", "id" to "independent", "cwd" to "/work")
        val active = chatJson("id" to "run", "provider" to "claude", "session_id" to "native-claude")
        ChatFixture { path, _ ->
            when (path) {
                "/api/sessions/codex" -> Reply(data = chatJson("sessions" to JSONArray(listOf(original))))
                "/api/sessions/claude" -> Reply(data = chatJson("sessions" to JSONArray(listOf(secondary, ordinary))))
                "/api/sessions/antigravity" -> Reply(data = chatJson("sessions" to JSONArray()))
                "/api/activity" -> Reply(data = chatJson("running" to JSONArray(listOf(active))))
                else -> Reply(404)
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                val inventory = SidebarInventory(host.chat(context, null).api)
                inventory.load(force = false)
                inventory.poll()
                val keys = setOf("codex:original", "claude:independent")
                assertEquals(keys, inventory.sessions.map { it.key }.toSet())
                assertEquals(keys, inventory.groups("claude", "").flatMap { it.rows }.map { it.key }.toSet())
                val run = inventory.activityRow(active, running = true)
                assertEquals("codex:original", run.key)
                assertEquals("Original task", run.target.title)
                assertEquals("claude", run.target.activeProvider)
                assertEquals("run", run.target.liveId)
            }
        }
    }

    @Test
    fun savedDefaultModelOnlyInitializesNewConversations(): Unit = runBlocking {
        val catalog = chatJson("default_model" to "engine-default", "models" to JSONArray(listOf(
            chatJson("id" to "engine-default"), chatJson("id" to "saved-model", "reasoning_efforts" to JSONArray(listOf(chatJson("id" to "high")))),
        )))
        var sent: JSONObject? = null
        ChatFixture { path, body ->
            when {
                path.startsWith("/api/models/") -> Reply(data = catalog)
                path.startsWith("/api/permissions/") -> Reply(data = JSONObject.NULL)
                path == "/api/runs" -> {
                    sent = body
                    Reply(data = chatJson("id" to "r-default", "provider" to "claude", "model" to "saved-model"))
                }
                else -> Reply(404)
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                val target = ConversationTarget("codex", "", "/work", projectId = "project")
                val draft = host.chat(context, target)
                val api = draft.api
                val prefsContext = draft.context
                val saved = NewSessionDefaults("claude", mapOf(
                    "claude" to NewSessionModel("saved-model", "high"),
                    "codex" to NewSessionModel("engine-default"),
                ))
                NewSessionDefaults.save(prefsContext, api, saved)
                assertEquals("codex", draft.provider)
                val next = ChatState(api, prefsContext, target)
                next.loadCatalog(true)
                assertEquals("claude", next.provider)
                assertEquals("saved-model", next.selectedModel)
                assertEquals("high", next.effort)
                next.chooseProvider("codex")
                assertEquals("engine-default", next.selectedModel)
                next.chooseProvider("claude")
                assertEquals("saved-model", next.selectedModel)
                next.chooseModel("engine-default")
                assertEquals(saved, NewSessionDefaults.load(prefsContext, api))

                val newDraft = ChatState(api, prefsContext, target)
                newDraft.draft = "Use the saved model"
                newDraft.send("queue")
                assertNotNull(newDraft.notice, sent)
                assertEquals("claude", sent.s("provider"))
                assertEquals("saved-model", sent.s("model"))
                assertEquals("high", sent.s("reasoning_effort"))
                assertEquals("project", sent.s("project_id"))

                val existing = ChatState(api, prefsContext, target.copy(id = "session"))
                existing.history = chatJson("model" to "recorded-model")
                assertEquals("codex", existing.provider)
                assertEquals("recorded-model", existing.selectedModel)

                NewSessionDefaults.save(prefsContext, api, NewSessionDefaults())
                val automatic = ChatState(api, prefsContext, target)
                automatic.loadCatalog(true)
                assertEquals("codex", automatic.provider)
                assertEquals("engine-default", automatic.selectedModel)
            }
        }
    }

    @Test
    fun effortSurvivesFirstSendRunBindingAndReopen(): Unit = runBlocking {
        val efforts = JSONArray(listOf(chatJson("id" to "medium"), chatJson("id" to "ultra")))
        val catalog = chatJson(
            "default_model" to "model-a",
            "models" to JSONArray(listOf("model-a", "model-b", "model-c").map {
                val supported = if (it == "model-c") JSONArray(listOf(chatJson("id" to "medium"))) else efforts
                chatJson("id" to it, "reasoning_efforts" to supported, "default_reasoning_effort" to "medium", "fast_mode" to true)
            }),
        )
        var sent: JSONObject? = null
        ChatFixture { path, body ->
            when {
                path.startsWith("/api/models/codex") -> Reply(data = catalog)
                path.startsWith("/api/permissions/codex") -> Reply(data = JSONObject.NULL)
                path == "/api/runs" -> {
                    sent = body
                    Reply(data = chatJson("id" to "r", "provider" to "codex", "model" to "model-a"))
                }
                else -> Reply(404)
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                val fresh = host.chat(context, ConversationTarget("codex", "", "/work"))
                fresh.loadCatalog(true)
                fresh.chooseEffort("ultra")
                fresh.draft = "Start"
                fresh.send("queue")
                assertEquals("ultra", sent?.s("reasoning_effort"))

                fun reopen(target: ConversationTarget) = ChatState(fresh.api, fresh.context, target)
                val running = reopen(ConversationTarget("codex", "", "/work", liveId = "r"))
                val live = chatJson("id" to "r", "provider" to "codex", "model" to "model-a", "status" to "running")
                running.accept(live)
                running.loadCatalog(true)
                assertEquals("ultra", running.effort)
                running.accept(JSONObject(live.toString()).put("session_id", "s"))

                val reopened = reopen(ConversationTarget("codex", "s", "/work"))
                reopened.loadCatalog(true)
                reopened.history = chatJson("model" to "model-a", "reasoning_effort" to "medium")
                reopened.chooseModel("model-a")
                assertEquals("ultra", reopened.effort)
                reopened.chooseModel("model-b")
                assertEquals("ultra", reopened.effectiveEffort)
                reopened.draft = "Continue"
                reopened.send("queue")
                assertEquals("model-b", sent?.s("model"))
                assertEquals("ultra", sent?.s("reasoning_effort"))

                val other = reopen(ConversationTarget("codex", "other", "/work"))
                other.loadCatalog(true)
                other.history = chatJson("model" to "model-b")
                assertEquals("", other.effort)
                other.fast = true
                other.saveModel()
                val next = reopen(ConversationTarget("codex", "", "/work"))
                next.loadCatalog(true)
                assertEquals("ultra", next.effort)
                other.history = chatJson("model" to "model-b", "reasoning_effort" to "ultra")
                assertEquals("ultra", other.effort)
                other.history = chatJson("model" to "model-b", "reasoning_effort" to "unsupported")
                assertEquals("medium", other.effectiveEffort)

                val switched = reopen(ConversationTarget("codex", "s", "/work"))
                switched.loadCatalog(true)
                switched.history = chatJson("model" to "model-b")
                assertEquals("ultra", switched.effort)
                switched.chooseModel("model-c")
                assertEquals("medium", switched.effectiveEffort)
                switched.draft = "Use the narrower model"
                switched.send("queue")
                assertEquals("model-c", sent?.s("model"))
                assertEquals("", sent?.s("reasoning_effort"))
            }
        }
    }

    @Test
    fun switchingWhileFirstSendWaitsKeepsOriginalOwner(): Unit = runBlocking {
        var first: JSONObject? = null
        ChatFixture { path, body ->
                when (path) {
                    "/api/permissions/codex" -> Reply(data = JSONObject.NULL)
                    "/api/runs" -> {
                        first = body
                        Reply(data = chatJson("id" to "run", "session_id" to "original", "provider" to "codex"))
                    }
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s = host.chat(context, ConversationTarget("codex", "", "/work"))
                    s.loadPermission()
                    s.draft = "Start here"
                    val send = async(start = CoroutineStart.UNDISPATCHED) { s.send("queue") }
                    assertTrue(s.sending)
                    s.chooseProvider("claude")
                    assertEquals("codex", s.toTarget().provider)
                    send.await()
                    assertEquals("codex", first?.s("provider"))
                    assertEquals("codex", s.toTarget().provider)
                    assertEquals("original", s.id)
                    assertEquals("claude", s.provider)
                }
            }
    }

    @Test
    fun firstSendStaysInProjectWhenSwitchingAndRetrying(): Unit = runBlocking {
        val first = CompletableDeferred<JSONObject>()
        val retry = CompletableDeferred<JSONObject>()
        val reject = CountDownLatch(1)
        val accept = CountDownLatch(1)
        val project = chatJson("id" to "project", "name" to "Project", "root_path" to "/work")
        val existing = chatJson("id" to "other", "title" to "Other chat", "project_id" to "project", "cwd" to "/work")
        val saved = chatJson("id" to "saved", "title" to "New chat", "project_id" to "project", "cwd" to "/work")
        ChatFixture { path, body ->
            when (path) {
                "/api/workspace" -> Reply(data = chatJson(
                    "projects" to JSONArray(listOf(project)),
                    "conversations" to JSONArray(if (accept.count == 0L) listOf(existing, saved) else listOf(existing)),
                ))
                "/api/permissions/codex" -> Reply(data = JSONObject.NULL)
                "/api/runs" -> {
                    if (first.complete(body)) {
                        check(reject.await(10, TimeUnit.SECONDS))
                        Reply(400, chatJson("error" to "First send rejected"))
                    } else {
                        retry.complete(body)
                        check(accept.await(10, TimeUnit.SECONDS))
                        Reply(data = chatJson(
                            "id" to "run", "conversation_id" to "saved", "project_id" to "project",
                            "provider" to "codex", "title" to "New chat",
                        ))
                    }
                }
                else -> Reply(404)
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                try {
                    val api = host.chat(context, null).api
                    val store = ChatSessionsViewModel()
                    val inventory = SidebarInventory(
                        api, localSessions = { store.localSessions(api.cacheScope) },
                        onWorkspaceLoaded = { store.confirmLocalSessions(api.cacheScope, it) },
                    )
                    inventory.load(false)
                    val chat = store.conversation(api, context, ConversationTarget("codex", "", "/work", projectId = "project"), 1)
                    chat.draft = "New chat"
                    chat.images += listOf(ChatImage("before.png", data = byteArrayOf(1)), ChatImage("after.png", data = byteArrayOf(2)))
                    store.send(chat, "queue")
                    val original = withTimeout(5_000) { first.await() }
                    val row = inventory.groups("all", "").single().rows.first()
                    assertTrue(row.sending)
                    assertEquals("project", row.target.projectId)
                    val other = inventory.session("codex", "other")!!.target
                    assertNotSame(chat, store.conversation(api, context, other, 1))
                    assertSame(chat, store.conversation(api, context, row.target, 2))

                    reject.countDown()
                    withTimeout(5_000) { while (chat.sending) delay(10) }
                    assertEquals("First send rejected", chat.outgoing.single().error)
                    assertEquals("New chat", chat.outgoing.single().draft.text)
                    assertArrayEquals(byteArrayOf(2), chat.outgoing.single().draft.images.last().data)
                    store.send(chat, "queue", chat.outgoing.single())
                    val retried = withTimeout(5_000) { retry.await() }
                    assertEquals(original.s("client_message_id"), retried.s("client_message_id"))
                    assertEquals(2, retried.rows("images").size)
                    store.conversation(api, context, other, 2)
                    accept.countDown()
                    withTimeout(5_000) { while (chat.sending) delay(10) }
                    inventory.load(false)
                    assertEquals(setOf("conv:other", "conv:saved"), inventory.groups("all", "").single().rows.map { it.key }.toSet())
                    assertSame(chat, store.conversation(api, context, inventory.session("codex", "saved")!!.target, 2))
                    assertEquals(1, chat.turns().count { it.text == "New chat" })
                } finally {
                    reject.countDown()
                    accept.countDown()
                }
            }
        }
    }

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
    fun reopenedEngineBindingUsesCanonicalConversationAndRecordedModel(): Unit = runBlocking {
        var sent: JSONObject? = null
        ChatFixture { path, body ->
                when {
                    path.startsWith("/api/sessions/claude/native-claude") ->
                        Reply(
                            data =
                                chatJson(
                                    "session" to
                                        chatJson(
                                            "id" to "original",
                                            "provider" to "codex",
                                            "active_provider" to "claude",
                                            "model" to "claude-conversation",
                                            "bindings" to chatJson("claude" to "native-claude"),
                                        ),
                                    "transcript" to
                                        chatJson(
                                            "model" to "claude-conversation",
                                            "messages" to JSONArray(
                                                listOf(chatJson("role" to "user", "text" to "Original context"))
                                            ),
                                        ),
                                )
                        )
                    path.startsWith("/api/models/claude") ->
                        Reply(
                            data =
                                chatJson(
                                    "default_model" to "claude-other",
                                    "models" to JSONArray(
                                        listOf(
                                            chatJson("id" to "claude-other"),
                                            chatJson("id" to "claude-conversation"),
                                        )
                                    ),
                                )
                        )
                    path == "/api/permissions/claude?session_id=native-claude" ->
                        Reply(data = "acceptEdits")
                    path == "/api/runs" -> {
                        sent = body
                        Reply(data = chatJson("id" to "run", "session_id" to "original"))
                    }
                    else -> Reply(404)
                }
            }
            .use { host ->
                withContext(Dispatchers.Main) {
                    val s = host.chat(context, ConversationTarget("claude", "native-claude", "/work"))
                    s.model = "claude-other"
                    s.saveModel()
                    s.model = ""
                    s.loadHistory()
                    s.loadCatalog(true)
                    assertEquals("codex", s.toTarget().provider)
                    assertEquals("original", s.id)
                    assertEquals("claude-conversation", s.selectedModel)
                    assertEquals("Original context", s.turns().single().text)
                    s.draft = "Continue"
                    s.send("queue")
                    assertEquals("codex", sent?.s("conversation_provider"))
                    assertEquals("original", sent?.s("conversation_session_id"))
                    assertEquals("native-claude", sent?.s("session_id"))
                    assertEquals("claude-conversation", sent?.s("model"))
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
                    s.chooseTeam(TeamPreset("test-team", "Team", "", listOf(
                        TeamMemberPreset("master", "Master", "codex", "", "", "", null, true),
                    )))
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
                    attempts.forEach {
                        assertEquals("test-team", it.s("team_id"))
                        assertEquals("test-team", it.optJSONObject("orchestration").s("team_id"))
                        assertFalse(it.getBoolean("routing_enabled"))
                    }
                    assertEquals("photo.png", attempts[1].rows("images").single().s("name"))
                }
            }
    }

    @Test
    fun largeImageUploadIsBoundedOnSendAndRetry(): Unit = runBlocking {
        val random = Random(132)
        val pixels = IntArray(1400 * 900) { 0xb0000000.toInt() or random.nextInt(0x1000000) }
        val bitmap = Bitmap.createBitmap(pixels, 1400, 900, Bitmap.Config.ARGB_8888)
        val source = ByteArrayOutputStream()
        assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, source))
        bitmap.recycle()
        val bytes = source.toByteArray()
        assertTrue(bytes.size > 1_000_000)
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
        }.use { host ->
            withContext(Dispatchers.Main) {
                val chat = host.chat(context, ConversationTarget("codex", "", "/work"))
                chat.images += ChatImage("photo.webp", data = bytes, fileExtension = "png")
                chat.send("queue")
                val failed = chat.outgoing.single()
                assertEquals("fixture rejection", failed.error)
                assertArrayEquals(bytes, failed.draft.images.single().data)
                chat.send("queue", failed)
                assertEquals("saved", chat.id)
            }
        }
        assertEquals(2, attempts.size)
        for (attempt in attempts) {
            val upload = attempt.rows("images").single()
            assertEquals("image.png", upload.s("name"))
            assertEquals("photo.webp", upload.s("display_name"))
            val packed = Base64.decode(upload.s("data"), Base64.DEFAULT)
            assertTrue(packed.size in 1 until 1_000_000)
            val decoded = BitmapFactory.decodeByteArray(packed, 0, packed.size)
            assertTrue(Color.alpha(decoded.getPixel(0, 0)) < 255)
            decoded.recycle()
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
    fun expiredRunShowsPersistedReplyWithoutSendingAnotherMessage(): Unit = runBlocking {
        val transcript = chatJson("messages" to JSONArray(listOf(
            chatJson("role" to "user", "text" to "Prompt"),
            chatJson("role" to "assistant", "text" to "Partial and final"),
        )))
        var historyReads = 0
        ChatFixture { path, _ ->
            when (path) {
                "/api/runs/expired", "/api/runs/expired/stop" ->
                    Reply(404, chatJson("error" to "任务已经结束或不存在"))
                "/api/sessions/codex/session?refresh=true" -> when (++historyReads) {
                    1 -> Reply(503)
                    2 -> Reply(data = chatJson("transcript" to chatJson("messages" to JSONArray(listOf(
                        chatJson("role" to "user", "text" to "Older"),
                        chatJson("role" to "assistant", "text" to "Previous answer"),
                    )))))
                    else -> Reply(data = chatJson("transcript" to transcript))
                }
                else -> Reply(400)
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                val state = host.chat(context, ConversationTarget("codex", "session", "/work", liveId = "expired"))
                state.snapshot = chatJson("id" to "expired", "status" to "running", "prompt" to "Prompt",
                    "replies" to JSONArray(listOf(chatJson("text" to "Partial"))))
                state.draft = "Still typing"
                state.watch(state.run)
                assertEquals("", state.run)
                assertEquals("", state.notice)
                assertEquals(1, state.historyRevision)
                repeat(2) {
                    state.loadHistory(refresh = true)
                    assertEquals("Partial", state.turns().last().text)
                }
                state.loadHistory(refresh = true)
                assertNull(state.snapshot)
                assertEquals(listOf("Prompt", "Partial and final"), state.turns().map { it.text })
                assertEquals("Still typing", state.draft)

                val stopped = host.chat(context, ConversationTarget("codex", "session", "/work", liveId = "expired"))
                stopped.stop()
                assertEquals("", stopped.run)
                assertEquals("", stopped.notice)
                assertEquals(1, stopped.historyRevision)
            }
        }
    }

    @Test
    fun expiredUnboundRunKeepsOriginalImageAndNewDraft(): Unit = runBlocking {
        ChatFixture { path, _ ->
            when (path) {
                "/api/runs" -> Reply(data = chatJson("id" to "unbound"))
                "/api/runs/unbound" -> Reply(404, chatJson("error" to "任务已经结束或不存在"))
                else -> Reply()
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                val state = host.chat(context, ConversationTarget("codex", "", "/work"))
                state.draft = "First prompt"
                state.images += ChatImage("photo.png", data = byteArrayOf(8))
                state.send("queue")
                state.draft = "New draft"
                state.watch(state.run)
                assertEquals("New draft", state.draft)
                assertEquals("", state.run)
                assertEquals("任务已经结束或不存在", state.notice)
                assertEquals("First prompt", state.parked.single().text)
                assertArrayEquals(byteArrayOf(8), state.parked.single().images.single().data)
            }
        }
    }

    @Test
    fun unavailableEventsAndTemporarySnapshotFailureStillRecoverTerminalReply(): Unit = runBlocking {
        var reads = 0
        ChatFixture { path, _ ->
            when (path) {
                "/api/runs/r" -> {
                    reads++
                    if (reads == 2) Reply(503) else Reply(data = chatJson("id" to "r",
                        "status" to if (reads == 1) "running" else "complete", "output" to "Final",
                        "prompt" to "Prompt"))
                }
                "/api/runs/r/events" -> Reply(404)
                else -> Reply(400)
            }
        }.use { host ->
            withContext(Dispatchers.Main) {
                val state = host.chat(context, ConversationTarget("codex", "session", "/work", liveId = "r"))
                kotlinx.coroutines.withTimeout(10_000) { state.watch(state.run) }
                assertEquals("", state.run)
                assertEquals("", state.notice)
                assertEquals("Final", state.turns().last().text)
                assertEquals(1, state.finishedCount)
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
    val address: String get() = "http://127.0.0.1:${socket.localPort}/"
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
                PairingLink.parse(address)!!,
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
