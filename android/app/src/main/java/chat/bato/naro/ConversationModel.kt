package chat.bato.naro

import android.content.Context
import android.net.Uri
import android.util.AtomicFile
import androidx.compose.runtime.*
import java.io.File
import java.security.MessageDigest
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

internal fun JSONObject?.s(key: String): String =
    if (this == null || isNull(key)) "" else optString(key)

internal fun JSONObject?.rows(key: String): List<JSONObject> {
    val a = this?.optJSONArray(key) ?: return emptyList()
    return (0 until a.length()).mapNotNull(a::optJSONObject)
}

internal fun JSONObject?.strings(key: String): List<String> {
    val a = this?.optJSONArray(key) ?: return emptyList()
    return (0 until a.length()).mapNotNull { a.opt(it) as? String }
}

internal fun chatJson(vararg pairs: Pair<String, Any?>) =
    JSONObject().apply { pairs.forEach { (k, v) -> put(k, v ?: JSONObject.NULL) } }

internal fun segmentChat(value: String): String = Uri.encode(value)

internal val chatEngines = listOf("codex", "claude", "antigravity")

internal fun chatEngine(id: String) =
    when (id) {
        "codex" -> "Codex"
        "claude" -> "Claude Code"
        "antigravity" -> "Antigravity"
        else -> id
    }

internal fun chatFolder(path: String) =
    path.trimEnd('/', '\\').substringAfterLast('/').substringAfterLast('\\').ifBlank { path }

internal fun chatFailure(error: Exception): String {
    if (error is CancellationException) throw error
    return error.localizedMessage ?: "无法连接电脑"
}

internal data class ChatImage(val name: String, val url: String = "", val data: ByteArray? = null)

internal data class ChatDraft(
    val text: String,
    val images: List<ChatImage>,
    val withdrawn: Boolean = false,
)

internal data class ChatOutgoing(
    val id: String,
    val draft: ChatDraft,
    val engine: String,
    val options: JSONObject,
    val setup: JSONObject,
    val runId: String = "",
    val previousFollowUps: Set<String> = emptySet(),
    val acknowledged: Boolean = false,
    val unconfirmed: Boolean = false,
    val error: String? = null,
)

internal data class ChatTurn(
    val role: String,
    val text: String,
    val entry: JSONObject,
    val images: List<ChatImage> = emptyList(),
    val outgoing: ChatOutgoing? = null,
)

internal class ChatState(val api: NaroApi, val context: Context, target: ConversationTarget?) {
    private val prefs = context.getSharedPreferences("naro-chat", Context.MODE_PRIVATE)
    val scope = api.cacheScope
    var baseProvider by mutableStateOf(target?.provider ?: "codex")
    var provider by mutableStateOf(target?.activeProvider?.ifBlank { null } ?: baseProvider)
    private var chosenProvider = false
    var id by mutableStateOf(target?.id.orEmpty())
    var run by mutableStateOf(target?.liveId.orEmpty())
    var title by mutableStateOf(target?.title.orEmpty())
    var cwd by mutableStateOf(target?.directory ?: prefs.getString("$scope.cwd", "").orEmpty())
    var project by
        mutableStateOf(target?.projectId ?: prefs.getString("$scope.project", "").orEmpty())
    var draft by mutableStateOf("")
    var images = mutableStateListOf<ChatImage>()
    var withdrawn by mutableStateOf(false)
    val parked = mutableStateListOf<ChatDraft>()
    val outgoing = mutableStateListOf<ChatOutgoing>()
    var setupDirectories by mutableStateOf(emptyList<String>())
    var setupFiles by mutableStateOf(emptyList<String>())
    var setupAgent by mutableStateOf("")
    var worktree by mutableStateOf("")
    var helpers by mutableStateOf<JSONObject?>(null)
    var session by mutableStateOf<JSONObject?>(null)
    var history by mutableStateOf<JSONObject?>(null)
    private val unsentFollowUps = linkedMapOf<Pair<String, String>, JSONObject>()
    val questionChoices = mutableStateMapOf<String, List<String>>()
    val questionCustom = mutableStateMapOf<String, String>()
    var submittedQuestion by mutableStateOf("")
    val question: JSONObject?
        get() =
            activeSnapshot?.optJSONObject("question")?.takeUnless {
                it.s("id") == submittedQuestion
            }

    private var activeSnapshot by mutableStateOf<JSONObject?>(null)
    var snapshot: JSONObject?
        get() = activeSnapshot
        set(value) {
            val previous = activeSnapshot
            if (
                previous.s("id") != value.s("id") ||
                    previous?.optJSONObject("question").s("id") !=
                        value?.optJSONObject("question").s("id")
            ) {
                questionChoices.clear()
                questionCustom.clear()
                submittedQuestion = ""
            }
            if (previous.s("id") != value.s("id")) rememberUnsent(previous)
            activeSnapshot = value
        }

    private fun rememberUnsent(value: JSONObject?) {
        val runId = value.s("id")
        for (entry in value.rows("follow_ups")) {
            if (entry.s("delivery") == "unsent" && entry.s("id").isNotEmpty())
                unsentFollowUps[runId to entry.s("id")] = entry
        }
    }

    var catalog by mutableStateOf<JSONObject?>(null)
    var permission by mutableStateOf("")
    var permissionReady by mutableStateOf(false)
    var model by mutableStateOf("")
    var effort by mutableStateOf("")
    var fast by mutableStateOf<Boolean?>(null)
    var collaboration by mutableStateOf("")
    var sending by mutableStateOf(false)
    var acting by mutableStateOf(false)
    var loading by mutableStateOf(false)
    var notice by mutableStateOf("")
    var readError by mutableStateOf("")
    var historyRevision by mutableIntStateOf(0)
    var finishedCount by mutableIntStateOf(0)
    private val retiredRuns = mutableSetOf<String>()
    private var historyBaseline: Int? = null
    val fresh
        get() = id.isEmpty() && run.isEmpty() && snapshot == null

    val models
        get() =
            catalog.rows("models").filter {
                it.s("id").isNotBlank() && !it.s("id").equals("default", true)
            }

    val selectedModel: String
        get() {
            if (model.isNotEmpty()) return model
            val nativeProvider =
                snapshot.s("active_provider").ifBlank {
                    session.s("active_provider").ifBlank { baseProvider }
                }
            val choices =
                if (provider == nativeProvider && !fresh)
                    listOf(snapshot.s("model"), history.s("model"), session.s("model"))
                else listOf(catalog.s("default_model"))
            return choices.firstOrNull { it.isNotBlank() && !it.equals("default", true) }.orEmpty()
        }

    val choice
        get() = models.firstOrNull { it.s("id") == selectedModel }

    val supportsFast
        get() = choice?.optBoolean("fast_mode") == true

    val effectiveFast
        get() = fast ?: (choice?.optBoolean("default_fast_mode") == true)

    val effectiveEffort
        get() = effort.ifBlank { choice.s("default_reasoning_effort") }

    val canSend
        get() =
            (draft.isNotBlank() || images.isNotEmpty()) &&
                (cwd.isNotEmpty() || id.isNotEmpty() || run.isNotEmpty()) &&
                !sending &&
                !acting

    fun toTarget() =
        ConversationTarget(
            baseProvider,
            id,
            cwd,
            title,
            run,
            projectId = project,
            activeProvider = provider,
            selectedModel = selectedModel,
        )

    fun destination(path: String, projectId: String) {
        if (path != cwd) {
            helpers = null
            setupDirectories = emptyList()
            setupFiles = emptyList()
            worktree = ""
            setupAgent = ""
        }
        cwd = path
        project = projectId
        prefs.edit().putString("$scope.cwd", path).putString("$scope.project", projectId).apply()
    }

    fun chooseProvider(value: String) {
        if (value == provider) return
        chosenProvider = true
        provider = value
        helpers = null
        if (fresh) baseProvider = value
        catalog = null
        permissionReady = false
        permission = ""
        model = ""
        effort = ""
        fast = null
        collaboration = ""
    }

    suspend fun loadCatalog(restore: Boolean) {
        val key = provider
        try {
            val value = api.get("/api/models/$key?settings=true&refresh=true")
            if (provider != key) return
            catalog = value
            if (restore && (fresh || key != baseProvider)) {
                val saved = prefs.getString("$scope.$key.model", null)
                if (models.any { it.s("id") == saved }) {
                    model = saved.orEmpty()
                    effort = prefs.getString("$scope.$key.effort", "").orEmpty()
                    fast =
                        if (prefs.contains("$scope.$key.fast"))
                            prefs.getBoolean("$scope.$key.fast", false)
                        else null
                }
            }
        } catch (e: Exception) {
            notice = chatFailure(e)
        }
    }

    fun saveModel() {
        prefs
            .edit()
            .apply {
                putString("$scope.$provider.model", selectedModel)
                putString("$scope.$provider.effort", effort)
                if (fast == null) remove("$scope.$provider.fast")
                else putBoolean("$scope.$provider.fast", fast == true)
            }
            .apply()
    }

    fun permissionKey(): Pair<String, String>? {
        val bound = session?.optJSONObject("bindings").s(provider)
        return when {
            bound.isNotBlank() -> "session_id" to bound
            provider != baseProvider -> null
            id.isNotBlank() -> "session_id" to id
            run.isNotBlank() -> "run_id" to run
            else -> null
        }
    }

    suspend fun loadPermission() {
        val key = provider
        val location = permissionKey()
        permissionReady = false
        try {
            val result =
                api.get(
                    "/api/permissions/$key" +
                        (location?.let { "?${it.first}=${segmentChat(it.second)}" } ?: "")
                )
            if (key == provider && location == permissionKey()) {
                permission = result.s("value")
                permissionReady = true
            }
        } catch (e: Exception) {
            notice = chatFailure(e)
        }
    }

    suspend fun choosePermission(value: String) = action {
        val key = provider
        val where = permissionKey()
        val payload = chatJson("permission_mode" to value.ifBlank { null })
        where?.let { payload.put(it.first, it.second) }
        api.post("/api/permissions/$key", payload)
        if (provider == key && permissionKey() == where) {
            permission = value
            permissionReady = true
        }
    }

    private fun cacheFile(): File? {
        if (id.isBlank()) return null
        val hash =
            MessageDigest.getInstance("SHA-256")
                .digest("$scope\n$baseProvider\n$id".toByteArray())
                .joinToString("") { "%02x".format(it) }
        return File(context.cacheDir, "naro-device/$scope/history/$hash.json")
    }

    suspend fun loadHistory(refresh: Boolean = false) {
        if (id.isBlank() || loading) return
        val forId = id
        val file = cacheFile()
        loading = true
        try {
            if (history == null && file != null)
                history =
                    withContext(Dispatchers.IO) {
                        runCatching {
                                JSONObject(
                                    AtomicFile(file).openRead().bufferedReader().use {
                                        it.readText()
                                    }
                                )
                            }
                            .getOrNull()
                    }
            val rev = history.s("revision")
            val query =
                when {
                    refresh -> "?refresh=true"
                    rev.isNotBlank() -> "?since=${segmentChat(rev)}"
                    else -> ""
                }
            val result = api.get("/api/sessions/$baseProvider/${segmentChat(forId)}$query")
            if (id != forId) return
            readError = ""
            session = result.optJSONObject("session")
            session.s("title").takeIf { it.isNotBlank() }?.let { title = it }
            session.s("cwd").takeIf { it.isNotBlank() }?.let { cwd = it }
            val active = result.optJSONObject("active")
            val activeId = active.s("id")
            if (activeId.isNotBlank() && activeId !in retiredRuns && run.isBlank()) {
                run = activeId
                historyBaseline = null
            }
            if (!chosenProvider) {
                val engine = active.s("active_provider").ifBlank { session.s("active_provider") }
                if (engine in chatEngines && engine != provider) {
                    provider = engine
                    catalog = null
                    model = ""
                    effort = ""
                    fast = null
                }
            }
            result.optJSONObject("transcript")?.let { report ->
                readError = report.s("warning")
                if (
                    report.rows("messages").isNotEmpty() ||
                        report.s("revision").isNotEmpty() ||
                        (active == null && readError.isEmpty())
                ) {
                    history = report
                    if (file != null && scope == api.cacheScope)
                        withContext(Dispatchers.IO) {
                            runCatching {
                                file.parentFile?.mkdirs()
                                val atomic = AtomicFile(file)
                                val out = atomic.startWrite()
                                try {
                                    out.write(report.toString().toByteArray())
                                    atomic.finishWrite(out)
                                } catch (e: Exception) {
                                    atomic.failWrite(out)
                                    throw e
                                }
                                val files =
                                    file.parentFile
                                        ?.listFiles()
                                        ?.sortedByDescending { it.lastModified() }
                                        .orEmpty()
                                var size = 0L
                                files.forEach {
                                    size += it.length()
                                    if (size > 48L * 1024 * 1024) it.delete()
                                }
                            }
                        }
                }
            }
        } catch (e: Exception) {
            readError = chatFailure(e)
            if (e is NaroHttpError && e.status in listOf(401, 404, 410)) {
                history = null
                if (file != null) withContext(Dispatchers.IO) { AtomicFile(file).delete() }
            }
        } finally {
            loading = false
        }
    }

    fun turns(): List<ChatTurn> {
        fun asTurn(entry: JSONObject): ChatTurn {
            val user = entry.s("role") == "user"
            val refs =
                if (user) entry.rows("attachments")
                else entry.optJSONObject("rendered").rows("previews")
            return ChatTurn(
                if (user) "user" else "assistant",
                entry.s("text"),
                entry,
                refs.map { ChatImage(it.s("name"), it.s("url")) },
            )
        }
        val old = history.rows("messages").map(::asTurn)
        val live = snapshot
        val result = mutableListOf<ChatTurn>()
        fun promptTurn(entry: JSONObject, runId: String): ChatTurn {
            val images =
                entry.strings("images").mapIndexed { i, name ->
                    ChatImage(
                        name,
                        "/api/runs/${segmentChat(runId)}/images/${entry.optInt("image_start")+i}",
                    )
                }
            return ChatTurn("user", entry.s("prompt"), entry, images)
        }
        if (live == null) result += old
        else {
            val first = live.s("prompt")
            val replies = live.rows("replies")
            val follows = live.rows("follow_ups").filter { it.s("delivery") == "sent" }
            val beginning = (historyBaseline ?: 0).coerceAtMost(old.size)
            val match =
                (beginning until old.size).lastOrNull {
                    old[it].role == "user" && old[it].text.trim() == first.trim()
                }
            val recorded =
                match != null &&
                    run.isBlank() &&
                    replies.all { reply ->
                        reply.s("text").isNotBlank() &&
                            old.drop(match + 1).any {
                                it.role == "assistant" && it.text.trim() == reply.s("text").trim()
                            }
                    }
            if (recorded) result += old
            else {
                result += old.take(match ?: old.size)
                fun append(entry: JSONObject, after: String) {
                    result += promptTurn(entry, live.s("id"))
                    val reply = replies.firstOrNull { it.s("after") == after }
                    if (reply != null) result += asTurn(reply)
                    else if (after.isBlank() && live.s("output").isNotBlank())
                        result += ChatTurn("assistant", live.s("output"), live)
                }
                append(live, "")
                follows.forEach { append(it, it.s("id")) }
            }
        }
        for ((key, entry) in unsentFollowUps) if (key.first != live.s("id"))
            result += promptTurn(entry, key.first)
        for (entry in live.rows("follow_ups")) {
            if (
                entry.s("delivery") == "unsent" ||
                    (entry.s("mode") == "steer" && entry.s("delivery") == "pending")
            )
                result += promptTurn(entry, live.s("id"))
        }
        outgoing.forEach {
            result += ChatTurn("user", it.draft.text, JSONObject(), it.draft.images, it)
        }
        return result
    }

    private fun accept(value: JSONObject) {
        if (value.s("id") != run || run.isBlank()) return
        val previous = snapshot
        snapshot = value
        if (id.isBlank()) id = value.s("session_id")
        value.s("title").takeIf { it.isNotBlank() }?.let { title = it }
        val acknowledged =
            (value.rows("follow_ups").map { it.s("client_message_id") } +
                    value.s("client_message_id"))
                .toSet()
        outgoing.removeAll {
            it.id in acknowledged ||
                (it.runId == run &&
                    value.rows("follow_ups").any { follow -> matchesFollow(it, follow) })
        }
        if (value.s("status") in listOf("complete", "failed", "stopped")) {
            if (value.s("status") == "complete" && previous?.s("status") == "running")
                finishedCount++
            retiredRuns += run
            run = ""
            historyRevision++
        }
    }

    private fun delta(change: JSONObject) {
        val old = snapshot ?: return
        // Replace only the changed objects; Compose observers retain immutable prior snapshots.
        fun copy(obj: JSONObject) = JSONObject(obj, obj.keys().asSequence().toList().toTypedArray())
        val next = copy(old)
        next.put("activity", change.opt("activity"))
        val replies = old.rows("replies").toMutableList()
        val i = replies.indexOfFirst { it.s("after") == change.s("after") }
        val reply = if (i >= 0) copy(replies[i]) else chatJson("after" to change.opt("after"))
        reply.put("text", reply.s("text") + change.s("text"))
        if (i >= 0) replies[i] = reply else replies += reply
        next.put("replies", JSONArray(replies))
        snapshot = next
    }

    suspend fun watch(runId: String) {
        if (runId.isBlank()) return
        val path = "/api/runs/${segmentChat(runId)}"
        while (currentCoroutineContext().isActive && run == runId) {
            try {
                accept(api.get(path))
                if (run != runId) break
                api.events("$path/events").first { packet ->
                    packet.optJSONObject("data")?.let { data ->
                        when (packet.s("event")) {
                            "snapshot" -> accept(data)
                            "delta" -> delta(data)
                        }
                    }
                    run != runId
                }
            } catch (e: Exception) {
                chatFailure(e)
                if (e is NaroHttpError && e.status in listOf(401, 403, 404, 410)) {
                    if (run == runId) {
                        retiredRuns += runId
                        run = ""
                        notice = e.localizedMessage.orEmpty()
                        historyRevision++
                    }
                    break
                }
            }
            if (run == runId) delay(850)
        }
    }

    suspend fun action(block: suspend () -> Unit) {
        if (acting) return
        acting = true
        try {
            block()
            notice = ""
        } catch (e: Exception) {
            notice = chatFailure(e)
        } finally {
            acting = false
        }
    }

    fun currentDraft() = ChatDraft(draft, images.toList(), withdrawn)

    fun restoreDraft(value: ChatDraft, park: Boolean = true) {
        if (park && (draft.isNotBlank() || images.isNotEmpty())) parked += currentDraft()
        draft = value.text
        images.clear()
        images.addAll(value.images)
        withdrawn = value.withdrawn
    }

    private fun createOutgoing(): ChatOutgoing {
        val options =
            chatJson(
                "model" to selectedModel.ifBlank { null },
                "reasoning_effort" to effort.ifBlank { null },
                "fast_mode" to fast.takeIf { supportsFast },
                "permission_mode" to effectiveSendPermission(),
                "collaboration_mode" to
                    collaboration.takeIf { provider == "codex" && it.isNotBlank() },
            )
        val setup =
            chatJson(
                "cwd" to cwd,
                "additional_directories" to JSONArray(setupDirectories),
                "context_files" to JSONArray(setupFiles),
            )
        if (provider != "codex" && setupAgent.isNotBlank()) setup.put("agent", setupAgent)
        if (provider == "claude" && id.isBlank() && worktree.isNotBlank())
            setup.put("worktree", worktree)
        return ChatOutgoing(UUID.randomUUID().toString(), currentDraft(), provider, options, setup)
    }

    private fun effectiveSendPermission(): String? =
        permission.ifBlank {
            if (provider == "codex") catalog.s("default_permission_mode").ifBlank { null } else null
        }

    private suspend fun payload(msg: ChatOutgoing, behavior: String): JSONObject {
        val uploads =
            withContext(Dispatchers.Default) {
                JSONArray(
                    msg.draft.images.map {
                        chatJson(
                            "name" to it.name,
                            "data" to
                                android.util.Base64.encodeToString(
                                    it.data,
                                    android.util.Base64.NO_WRAP,
                                ),
                        )
                    }
                )
            }
        val body =
            chatJson(
                "client_message_id" to msg.id,
                "prompt" to msg.draft.text.trim(),
                "images" to uploads,
                "provider" to msg.engine,
            )
        if (msg.runId.isNotEmpty()) {
            val active = snapshot.s("active_provider").ifBlank { baseProvider }
            val mode =
                if (behavior == "steer" && msg.engine == active && !msg.draft.withdrawn) "steer"
                else "queue"
            body.put("mode", mode)
            if (mode == "queue") body.put("options", msg.options)
        } else {
            for (values in listOf(msg.setup, msg.options)) values.keys().forEach { key ->
                body.put(key, values.get(key))
            }
            if (id.isNotBlank()) {
                body.put("conversation_provider", baseProvider)
                body.put("conversation_session_id", id)
                body.put(
                    "session_id",
                    (if (msg.engine == baseProvider) id
                        else session?.optJSONObject("bindings").s(msg.engine))
                        .ifBlank { null } ?: JSONObject.NULL,
                )
                body.remove("worktree")
            } else if (msg.engine == "codex" && project.isNotBlank())
                body.put("project_id", project)
        }
        return body
    }

    private fun adoptSent(msg: ChatOutgoing, result: JSONObject) {
        val runId = result.getString("id")
        historyBaseline = history.rows("messages").size
        run = runId
        snapshot =
            JSONObject(result.toString()).apply {
                put("prompt", msg.draft.text)
                put("images", JSONArray(msg.draft.images.map { it.name }))
                put("status", "running")
            }
        if (id.isBlank()) id = result.s("session_id")
        result.s("title").takeIf { it.isNotBlank() }?.let { title = it }
        outgoing.removeAll { it.id == msg.id }
        RunNotifications.track(context, api, result, baseProvider)
    }

    private fun matchesFollow(msg: ChatOutgoing, entry: JSONObject): Boolean {
        if (entry.s("client_message_id") == msg.id) return true
        // Older hosts expose a server ID only. Match new rows after HTTP acceptance.
        return msg.acknowledged &&
            entry.s("client_message_id").isEmpty() &&
            entry.s("id") !in msg.previousFollowUps &&
            entry.s("prompt") == msg.draft.text.trim().ifBlank { "请查看所附图片。" } &&
            entry.strings("images") == msg.draft.images.map { it.name }
    }

    private suspend fun recover(msg: ChatOutgoing): Boolean {
        if (api.cacheScope != scope) return false
        try {
            if (msg.runId.isEmpty()) {
                val activity = api.get("/api/activity")
                val found =
                    (activity.rows("running") + activity.rows("finished")).firstOrNull {
                        it.s("client_message_id") == msg.id && it.s("id").isNotEmpty()
                    } ?: return false
                adoptSent(msg, found)
            } else {
                val res = api.get("/api/runs/${segmentChat(msg.runId)}")
                rememberUnsent(res)
                val accepted = res.rows("follow_ups").any { matchesFollow(msg, it) }
                if (run == msg.runId) accept(res)
                if (!accepted) return false
                outgoing.removeAll { it.id == msg.id }
            }
            return true
        } catch (e: Exception) {
            chatFailure(e)
            return false
        }
    }

    suspend fun recoverUnconfirmed() {
        if (sending) return
        outgoing.filter { it.unconfirmed }.forEach { recover(it) }
    }

    suspend fun send(behavior: String, retry: ChatOutgoing? = null) {
        if (sending || (retry == null && !canSend)) return
        sending = true
        var msg = retry ?: createOutgoing()
        try {
            if (retry != null && (retry.unconfirmed || retry.runId.isNotBlank()) && recover(retry))
                return
            msg =
                msg.copy(
                    runId = run,
                    previousFollowUps = snapshot.rows("follow_ups").map { it.s("id") }.toSet(),
                    acknowledged = false,
                    error = null,
                    unconfirmed = false,
                )
            outgoing.removeAll { it.id == msg.id }
            outgoing += msg
            if (retry == null) restoreDraft(ChatDraft("", emptyList()), false)
            if (!permissionReady && provider == msg.engine) {
                loadPermission()
                if (!permissionReady) throw java.io.IOException(notice)
                msg.options.put("permission_mode", effectiveSendPermission() ?: JSONObject.NULL)
            }
            val body = payload(msg, behavior)
            if (msg.runId.isEmpty() && retry == null)
                helpers?.let {
                    body.put("collaboration", it)
                    if (it.s("scope") == "turn") helpers = null
                }
            val endpoint =
                if (msg.runId.isEmpty()) "/api/runs"
                else "/api/runs/${segmentChat(msg.runId)}/messages"
            val result = api.post(endpoint, body)
            if (msg.runId.isEmpty()) adoptSent(msg, result)
            else {
                msg = msg.copy(acknowledged = true)
                val index = outgoing.indexOfFirst { it.id == msg.id }
                if (index >= 0) outgoing[index] = msg
                recover(msg)
            }
            notice = ""
            if (parked.isNotEmpty() && draft.isBlank() && images.isEmpty())
                restoreDraft(parked.removeAt(0), false)
        } catch (e: Exception) {
            val error = chatFailure(e)
            val uncertain =
                e !is NaroHttpError ||
                    e.status in listOf(408, 502, 504) ||
                    (e.status == 503 && !e.offline)
            msg = msg.copy(error = error, unconfirmed = uncertain)
            val i = outgoing.indexOfFirst { it.id == msg.id }
            if (i >= 0) outgoing[i] = msg
            if (uncertain) recover(msg)
        } finally {
            sending = false
        }
    }

    suspend fun editUnsent(turn: ChatTurn) = action {
        val images =
            turn.images.map { image ->
                if (image.data != null) image else image.copy(url = "", data = api.bytes(image.url))
            }
        turn.entry
            .s("provider")
            .takeIf { it in chatEngines && it != provider }
            ?.let(::chooseProvider)
        restoreDraft(ChatDraft(turn.text, images, true))
    }

    suspend fun withdraw(entry: JSONObject) = action {
        val res =
            api.post(
                "/api/runs/${segmentChat(run)}/messages/${segmentChat(entry.s("id"))}/withdraw"
            )
        val restored =
            res.rows("images").map {
                ChatImage(
                    it.s("display_name").ifBlank { it.s("name") },
                    data = android.util.Base64.decode(it.s("data"), android.util.Base64.DEFAULT),
                )
            }
        res.s("provider").takeIf { it in chatEngines && it != provider }?.let(::chooseProvider)
        res.optJSONObject("options")?.let {
            model = it.s("model")
            effort = it.s("reasoning_effort")
            fast = if (it.isNull("fast_mode")) null else it.optBoolean("fast_mode")
            collaboration = it.s("collaboration_mode")
        }
        restoreDraft(ChatDraft(res.s("prompt"), restored, true))
        accept(api.get("/api/runs/${segmentChat(run)}"))
    }
}
