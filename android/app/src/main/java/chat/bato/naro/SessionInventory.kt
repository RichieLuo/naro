package chat.bato.naro

import android.net.Uri
import androidx.compose.runtime.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

internal data class SideProject(
    val id: String,
    val name: String,
    val paths: List<String>,
    val pinned: Boolean,
    val updatedAt: Long,
)

internal enum class SidebarPin { Project, Conversation }

internal data class SideSession(
    val target: ConversationTarget,
    val updated: Long = 0,
    val pinned: Boolean = false,
    val engines: List<String> = listOf(target.activeProvider.ifBlank { target.provider }),
    val bindingKeys: Set<String> = emptySet(),
    val sending: Boolean = false,
) {
    val key
        get() = when {
            target.id.isNotEmpty() -> "conv:" + target.id
            target.localId.isNotEmpty() -> "local:" + target.localId
            else -> "run:" + target.liveId
        }

    fun isSelected(selected: ConversationTarget?): Boolean =
        (selected?.id?.isNotEmpty() == true && selected.id == target.id) ||
            (selected?.localId?.isNotEmpty() == true && selected.localId == target.localId) ||
            (selected?.liveId?.isNotEmpty() == true && selected.liveId == target.liveId)

    companion object {
        fun from(session: JSONObject?, fallbackProvider: String = "codex"): SideSession? {
            val id = session.toolString("id")
            if (id.isBlank()) return null
            val provider =
                session.toolString("last_provider")
                    .ifBlank { session.toolString("provider") }
                    .ifBlank { fallbackProvider }
            val archived = session?.optBoolean("archived", false) == true
            val target =
                ConversationTarget(
                    provider,
                    id,
                    session.toolString("cwd"),
                    session.toolString("title"),
                    projectId = session.toolString("project_id"),
                    activeProvider = provider,
                    archived = archived,
                )
            val updated =
                (session?.optLong("updated_at") ?: 0L).takeIf { it > 0L }
                    ?: (session?.optLong("updated") ?: 0L)
            return SideSession(
                target = target,
                updated = updated,
                pinned = session?.optBoolean("pinned") == true,
                engines = session.toolStrings("linked_providers").ifEmpty { listOf(provider) },
                bindingKeys = emptySet(),
            )
        }
    }
}

internal data class SideGroup(
    val key: String,
    val title: String,
    val path: String,
    val projectId: String,
    val rows: MutableList<SideSession> = mutableListOf(),
    val pinned: Boolean = false,
)

internal val LocalSessionInventory = staticCompositionLocalOf<SidebarInventory?> { null }

internal data class SidebarAttentionRead(
    val sessionId: String,
    val runId: String,
    val reply: String,
    val errorRun: String,
    val errorMessage: String,
) {
    fun matches(target: ConversationTarget): Boolean =
        if (sessionId.isNotEmpty()) target.id == sessionId else runId.isNotEmpty() && target.liveId == runId

    val endpoint: String
        get() = if (sessionId.isNotEmpty()) "/api/conversations/${Uri.encode(sessionId)}/attention"
        else "/api/runs/${Uri.encode(runId)}/attention"

    fun hideFrom(item: JSONObject) {
        if (sessionId != item.attentionSessionId() || sessionId.isEmpty() && runId != item.toolString("run_id")) return
        if (reply.isNotEmpty() && reply == item.toolString("unread_reply")) item.remove("unread_reply")
        if (errorRun.isNotEmpty() && errorRun == item.optJSONObject("unread_error").toolString("run_id")) {
            item.remove("unread_error")
        }
    }
}

private fun JSONObject.attentionSessionId() = toolString("conversation_id").ifBlank { toolString("session_id") }

internal class SidebarInventory(
    private val api: NaroApi,
    private val localSessions: () -> List<SideSession> = { emptyList() },
    private val onWorkspaceLoaded: (Set<String>) -> Unit = {},
    private val onActivity: (JSONObject) -> Unit = {},
    val teams: SmartTeamStore = SmartTeamStore(api),
) {
    fun isNativeBusy(target: ConversationTarget) = false

    private var allSessions by mutableStateOf(emptyList<SideSession>())
    private var projectsLoaded by mutableStateOf(false)
    private var archiveLoaded by mutableStateOf(false)
    var showingArchive by mutableStateOf(false)
    var refreshRequest by mutableIntStateOf(0)
        private set
    var listRevision by mutableIntStateOf(0)
        private set
    private var loadSerial = 0
    private val writes = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val pendingPins = mutableStateMapOf<Pair<SidebarPin, String>, Boolean>()
    private val pendingReads = mutableMapOf<SidebarAttentionRead, Boolean>()
    private var attentionReadRevision = 0
    var lastRead by mutableStateOf<SidebarAttentionRead?>(null)
        private set
    val warnings = mutableStateMapOf<String, String>()
    private var savedProjects by mutableStateOf(emptyList<SideProject>())
    val projects: List<SideProject>
        get() = if (pendingPins.isEmpty()) savedProjects else savedProjects.map { project ->
            pendingPins[SidebarPin.Project to project.id]?.let { project.copy(pinned = it) } ?: project
        }
    var activity by mutableStateOf(JSONObject())
    var online by mutableStateOf(false)
        private set

    private var checkedConnection by mutableStateOf(false)
    val offline
        get() = checkedConnection && !online

    var loading by mutableStateOf(true)
        private set
    private val listLoaded
        get() = if (showingArchive) archiveLoaded else projectsLoaded
    val loadingInitialList
        get() = loading && !listLoaded

    val sessions: List<SideSession>
        get() {
            val active = allSessions.filterNot { it.target.archived || teams.isMember(it.target) }
            val local = localSessions().filterNot { teams.isMember(it.target) }
            if (local.isEmpty()) return active.map(::withPin)
            val savedIds = allSessions.mapTo(mutableSetOf()) { it.target.id }
            return (local.filter { it.target.id !in savedIds } + active).map(::withPin)
        }

    private fun withPin(row: SideSession): SideSession =
        pendingPins[SidebarPin.Conversation to row.target.id]?.let { row.copy(pinned = it) } ?: row

    fun session(provider: String, id: String): SideSession? {
        if (id.isEmpty()) return null
        return (allSessions.firstOrNull { it.target.id == id } ?: localSessions().firstOrNull { it.target.id == id })
            ?.let(::withPin)
    }

    fun hasSavedSession(id: String) = allSessions.any { it.target.id == id }

    fun hasUnreadAttention(id: String): Boolean =
        id.isNotEmpty() && activity.toolObjects("attention").any {
            it.toolString("conversation_id").ifBlank { it.toolString("session_id") } == id &&
                (it.toolString("unread_reply").isNotEmpty() || it.optJSONObject("unread_error") != null)
        }

    fun applySessionChange(id: String, row: SideSession?) {
        loadSerial++
        val remaining = allSessions.filterNot { it.target.id == id }
        allSessions = if (row == null) remaining else
            (remaining + row).sortedByDescending { it.updated }
        if (row == null || row.target.archived) {
            val attention = activity.toolObjects("attention").filterNot {
                it.toolString("conversation_id").ifBlank { it.toolString("session_id") } == id
            }
            activity = JSONObject(activity.toString()).put("attention", JSONArray(attention))
        }
        onWorkspaceLoaded(setOf(id))
        refreshRequest++
    }

    fun setPinned(kind: SidebarPin, id: String, pinned: Boolean, onFailure: () -> Unit = {}) {
        val key = kind to id
        if (pendingPins.put(key, pinned) != null) return
        val collection = if (kind == SidebarPin.Project) "projects" else "conversations"
        writes.launch {
            try {
                do {
                    val desired = pendingPins.getValue(key)
                    val saved = try {
                        val value = api.patch("/api/$collection/${Uri.encode(id)}", JSONObject().put("pinned", desired))
                        (value.opt("pinned") as? Boolean).takeIf { value.toolString("id") == id }
                    } catch (error: CancellationException) {
                        throw error
                    } catch (_: Exception) { null }
                    if (saved != null) {
                        when (kind) {
                            SidebarPin.Project -> savedProjects = savedProjects.map { if (it.id == id) it.copy(pinned = saved) else it }
                            SidebarPin.Conversation -> allSessions = allSessions.map { if (it.target.id == id) it.copy(pinned = saved) else it }
                        }
                    }
                    if (pendingPins[key] != desired) continue
                    if (saved == null) onFailure()
                    loadSerial++
                    refreshRequest++
                    break
                } while (true)
            } finally {
                pendingPins.remove(key)
            }
        }
    }

    fun unreadAttention(target: ConversationTarget): SidebarAttentionRead? =
        activity.toolObjects("attention").firstNotNullOfOrNull { item ->
            val failure = item.optJSONObject("unread_error")
            SidebarAttentionRead(item.attentionSessionId(), item.toolString("run_id"), item.toolString("unread_reply"),
                failure.toolString("run_id"), failure.toolString("message")).takeIf {
                (it.reply.isNotEmpty() || it.errorRun.isNotEmpty()) && it.matches(target)
            }
        }

    fun readOnOpen(target: ConversationTarget) {
        val unread = unreadAttention(target)
        if (unread != null) markRead(unread)
        else if (lastRead?.matches(target) == false) lastRead = null
    }

    fun markRead(read: SidebarAttentionRead) {
        if (pendingReads.putIfAbsent(read, false) != null) return
        lastRead = read
        activity = filterReadMarkers(JSONObject(activity.toString()))
        sendRead(read)
    }

    private fun filterReadMarkers(value: JSONObject): JSONObject {
        if (pendingReads.isEmpty()) return value
        val entries = value.toolObjects("attention").filter { item ->
            for (read in pendingReads.keys) read.hideFrom(item)
            item.has("unread_reply") || item.has("unread_error") || item.has("pending_approval") || item.has("pending_question")
        }
        return value.put("attention", JSONArray(entries))
    }

    private fun sendRead(read: SidebarAttentionRead) {
        if (pendingReads[read] != false) return
        pendingReads[read] = true
        writes.launch {
            try {
                val body = JSONObject()
                if (read.reply.isNotEmpty()) body.put("unread_reply", read.reply)
                if (read.errorRun.isNotEmpty()) body.put("unread_error", read.errorRun)
                api.post(read.endpoint, body)
                pendingReads.remove(read)
                attentionReadRevision++
            } catch (error: CancellationException) {
                pendingReads.remove(read)
                throw error
            } catch (_: Exception) {
                pendingReads[read] = false
            }
        }
    }

    suspend fun load(force: Boolean) {
        val serial = ++loadSerial
        val includeArchived = showingArchive
        loading = true
        warnings.remove("workspace")
        try {
            val response = api.get(if (includeArchived) "/api/workspace?archived=true" else "/api/workspace")
            if (serial != loadSerial) return
            if (response.has("available_engines") && !response.isNull("available_engines")) {
                api.availableEngines = response.toolStrings("available_engines").filter { it in chatEngines }
            }
            savedProjects = response.toolObjects("projects").filterNot { it.optBoolean("archived") }.map { item ->
                val id = item.toolString("id")
                val primary = item.toolString("root_path")
                val extra = item.toolStrings("roots")
                val paths = (listOfNotNull(primary.takeIf { it.isNotBlank() }) + extra).distinct()
                SideProject(id, item.toolString("name"), paths, item.optBoolean("pinned"), item.optLong("updated_at"))
            }.sortedWith(compareByDescending<SideProject> { it.updatedAt }.thenBy { it.name.lowercase() })
            val loaded = response.toolObjects("conversations")
                .mapNotNull { SideSession.from(it) }
            val loadedIds = loaded.mapTo(mutableSetOf()) { it.target.id }
            // The active response omits archive rows. A returned ID takes precedence over its cached version.
            val archived = if (includeArchived) emptyList() else allSessions.filter {
                it.target.archived && it.target.id !in loadedIds
            }
            allSessions = (loaded + archived)
                .sortedByDescending { it.updated }
                .distinctBy { it.key }
            projectsLoaded = true
            if (includeArchived) archiveLoaded = true
            onWorkspaceLoaded(loadedIds)
            warnings.clear()
            listRevision++
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (serial != loadSerial) return
            if (e.toolAccessDenied) {
                allSessions = emptyList()
                savedProjects = emptyList()
                projectsLoaded = false
                archiveLoaded = false
            }
            if (force || !listLoaded) warnings["workspace"] = e.localizedMessage.orEmpty()
        } finally {
            if (serial == loadSerial) loading = false
        }
    }

    suspend fun poll() {
        val revision = refreshRequest
        val readRevision = attentionReadRevision
        try {
            val value = api.get("/api/activity")
            if (revision == refreshRequest) {
                onActivity(value)
                // A GET begun before a receipt finished can still carry its old marker.
                if (readRevision != attentionReadRevision) value.put("attention", activity.optJSONArray("attention") ?: JSONArray())
                else filterReadMarkers(value)
                if (value.toString() != activity.toString()) activity = value
            }
            online = true
            checkedConnection = true
            pendingReads.keys.toList().forEach(::sendRead)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e.toolAccessDenied) activity = JSONObject()
            online = false
            checkedConnection = true
        }
    }

    fun groups(provider: String, term: String, running: Collection<SideSession> = emptyList()): List<SideGroup> {
        val projects = this.projects
        val byId = projects.associateBy { it.id }
        val owners =
            projects
                .flatMap { project -> project.paths.map { it to project } }
                .groupBy({ it.first }, { it.second })
        val groups = linkedMapOf<String, SideGroup>()
        val listed = if (showingArchive) allSessions.filter { it.target.archived }.map(::withPin) else sessions
        val knownKeys = listed.mapTo(mutableSetOf()) { it.key }
        val pending = if (showingArchive) emptyList() else running.filter { !it.target.archived && it.key !in knownKeys }
        for (row in listed + pending) {
            val t = row.target
            if (teams.isMember(t)) continue
            val project =
                when {
                    t.projectId.isNotEmpty() -> byId[t.projectId]
                    else -> owners[t.directory]?.singleOrNull()
                }
            if (
                term.isNotBlank() &&
                    (listOf(t.title, t.directory, project?.name.orEmpty(), t.provider) +
                            row.engines + teamName(t))
                        .none { it.contains(term, true) }
            )
                continue
            val path = project?.paths?.firstOrNull() ?: t.directory
            val key = project?.let { "project:" + it.id } ?: "folder:$path"
            groups
                .getOrPut(key) {
                    SideGroup(key, project?.name ?: toolFolder(path), path, project?.id.orEmpty(),
                        pinned = project?.pinned == true)
                }
                .rows += row
        }
        for (project in projects.takeUnless { showingArchive }.orEmpty()) {
            if (project.paths.isNotEmpty() && project.name.contains(term, true)) {
                val key = "project:" + project.id
                groups.putIfAbsent(
                    key,
                    SideGroup(key, project.name, project.paths.first(), project.id, pinned = project.pinned),
                )
            }
        }
        val projectOrder = projects.mapIndexed { index, project -> project.id to index }.toMap()
        return groups.values.sortedWith(
            compareByDescending<SideGroup> { it.pinned }
                .thenBy { projectOrder[it.projectId] ?: Int.MAX_VALUE },
        )
    }

    fun teamRun(target: ConversationTarget) = teams.run(target.provider, target.id, target.liveId)

    fun teamName(target: ConversationTarget): String {
        val id = teams.teamId(target.provider, target.id, target.liveId) ?: return ""
        return teams.preset(id)?.name ?: teamRun(target)?.name.orEmpty()
    }

    fun hasTeamAttention(target: ConversationTarget): Boolean =
        teamRun(target)?.attention == true || teamActivity(target, activity.rows("attention")).isNotEmpty()

    fun hasTeamActivity(target: ConversationTarget): Boolean =
        teamRun(target)?.working == true || teamActivity(target, activity.rows("running")).isNotEmpty()

    private fun teamActivity(target: ConversationTarget, items: List<JSONObject>): List<JSONObject> {
        val run = teamRun(target) ?: return emptyList()
        val memberIds = run.dispatches.mapNotNull { it.sessionKey?.substringAfter(':') }.toSet() +
            run.org?.roles.orEmpty().map { it.conversationId }.filter(String::isNotEmpty)
        val memberRuns = run.dispatches.filterNot { it.cleared }.map { it.workerRunId }.filter(String::isNotEmpty).toSet()
        return items.filter { it.attentionSessionId() in memberIds || it.s("run_id").ifBlank { it.s("id") } in memberRuns }
    }

    fun activityRow(item: JSONObject, running: Boolean): SideSession {
        val provider = item.toolString("provider").ifBlank { "codex" }
        val id = item.toolString("conversation_id").ifBlank { item.toolString("session_id") }
        val run = item.toolString(if (running) "id" else "run_id")
        val known = if (id.isEmpty()) null else session(provider, id)
        val target = known?.target ?: ConversationTarget(
            provider,
            id,
            directory = item.toolString("cwd"),
            projectId = item.toolString("project_id"),
            activeProvider = provider,
        )
        val live =
            if (running || id.isEmpty()) run
            else item.optJSONObject("pending_approval").toolString("run_id")
        return (known ?: withPin(SideSession(target))).copy(
            target = target.copy(
                liveId = live,
                title =
                    if (known != null && target.title.isNotEmpty()) target.title
                    else item.toolString("title").ifEmpty { target.title },
                activeProvider = provider,
            ),
        )
    }
}

@Composable
internal fun SessionReadReceipt(api: NaroApi, state: ChatState, active: Boolean) {
    val shared = LocalSessionInventory.current
    val inventory = shared ?: remember(api, api.cacheScope) { SidebarInventory(api) }
    LaunchedEffect(inventory, active) {
        if (shared != null || !active) return@LaunchedEffect
        while (true) {
            inventory.poll()
            delay(2200)
        }
    }
    val target = state.toTarget()
    val unread = inventory.unreadAttention(target)
    val read = unread ?: inventory.lastRead?.takeIf { it.matches(target) }
    LaunchedEffect(state, active, read) {
        if (!active || read == null) return@LaunchedEffect
        if (read.errorMessage.isNotBlank() &&
            (state.snapshot.toolString("id") != read.errorRun || state.snapshot.toolString("error") != read.errorMessage)
        ) state.notice = read.errorMessage
        if (read.errorRun.isNotEmpty() && inventory.unreadAttention(target)?.errorRun == read.errorRun) {
            inventory.markRead(read.copy(reply = ""))
        }
        if (read.reply.isEmpty()) return@LaunchedEffect
        while (true) {
            try {
                if (displayFinishedReply(api, state, read.reply)) break
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {}
            delay(3000)
        }
        if (inventory.unreadAttention(target)?.reply == read.reply) {
            inventory.markRead(read.copy(errorRun = "", errorMessage = ""))
        }
    }
}

private suspend fun displayFinishedReply(api: NaroApi, state: ChatState, id: String): Boolean {
    if (state.sending || state.run.isNotEmpty() && state.run != id) return false
    val current = state.snapshot
    if (current.toolString("id") == id && current.toolString("status") == "complete") return true
    try {
        val result = api.get("/api/runs/${Uri.encode(id)}")
        val convId = result.toolString("conversation_id").ifBlank { result.toolString("session_id") }
        if (
            result.toolString("id") != id ||
                result.toolString("status") != "complete" ||
                convId != state.id ||
                state.sending ||
                state.run.isNotEmpty() && state.run != id
        )
            return false
        if (state.run == id) state.accept(result) else state.snapshot = result
        return true
    } catch (e: NaroHttpError) {
        if (e.status !in listOf(404, 410)) return false
        if (state.run == id) {
            state.expireRun(id, e)
            return false
        }
        if (state.run.isNotEmpty() || state.id.isEmpty() || state.loading) return false
        state.loadHistory(refresh = true)
        return state.readError.isEmpty() && state.run.isEmpty() && !state.sending &&
            !(state.snapshot.s("id") == id && state.snapshot.s("status") == "running") &&
            state.history.toolObjects("messages").any { it.toolString("role") == "assistant" }
    }
}
