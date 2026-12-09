package chat.bato.naro

import android.net.Uri
import androidx.compose.runtime.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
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

internal data class SideMemberIds(val sessions: Set<String>, val runs: Set<String>) {
    fun contains(row: SideSession) = row.key in sessions || row.target.liveId in runs
}

internal val LocalSessionInventory = staticCompositionLocalOf<SidebarInventory?> { null }

internal class SidebarInventory(
    private val api: NaroApi,
    private val localSessions: () -> List<SideSession> = { emptyList() },
    private val onWorkspaceLoaded: (Set<String>) -> Unit = {},
    private val onActivity: (JSONObject) -> Unit = {},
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
    private var conversationPins by mutableStateOf(
        sidebarPins(SidebarPin.Conversation)
    )
    var teamRecords by mutableStateOf(emptyList<JSONObject>())
        private set

    var teamAccessRevision by mutableIntStateOf(0)
        private set

    val warnings = mutableStateMapOf<String, String>()
    var projects by mutableStateOf(emptyList<SideProject>())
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

    var memberIds by mutableStateOf(SideMemberIds(emptySet(), emptySet()))
    val sessions: List<SideSession>
        get() {
            val active = allSessions.filterNot { it.target.archived }
            val local = localSessions()
            if (local.isEmpty()) return active
            val savedIds = allSessions.mapTo(mutableSetOf()) { it.target.id }
            return local.filter { it.target.id !in savedIds }
                .map { it.copy(pinned = it.target.id in conversationPins) } + active
        }

    fun session(provider: String, id: String): SideSession? {
        if (id.isEmpty()) return null
        return allSessions.firstOrNull { it.target.id == id } ?: localSessions().firstOrNull { it.target.id == id }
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
            (remaining + row.copy(pinned = id in conversationPins)).sortedByDescending { it.updated }
        if (row == null || row.target.archived) {
            val attention = activity.toolObjects("attention").filterNot {
                it.toolString("conversation_id").ifBlank { it.toolString("session_id") } == id
            }
            activity = JSONObject(activity.toString()).put("attention", JSONArray(attention))
        }
        onWorkspaceLoaded(setOf(id))
        refreshRequest++
    }

    private fun pinKey(kind: SidebarPin) = api.address + "#" + when (kind) {
        SidebarPin.Project -> "projects"
        SidebarPin.Conversation -> "conversations"
    }

    private fun sidebarPins(kind: SidebarPin): Set<String> =
        api.sidebarPins.getStringSet(pinKey(kind), emptySet()).orEmpty()

    fun setPinned(kind: SidebarPin, id: String, pinned: Boolean) {
        val key = pinKey(kind)
        val ids = sidebarPins(kind).toMutableSet()
        if (pinned) ids.add(id) else ids.remove(id)
        api.sidebarPins.edit().putStringSet(key, ids).apply()
        when (kind) {
            SidebarPin.Project -> projects = projects.map { if (it.id == id) it.copy(pinned = pinned) else it }
            SidebarPin.Conversation -> {
                conversationPins = ids
                allSessions = allSessions.map {
                    if (it.target.id == id) it.copy(pinned = pinned) else it
                }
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
            val projectPins = sidebarPins(SidebarPin.Project)
            conversationPins = sidebarPins(SidebarPin.Conversation)
            projects = response.toolObjects("projects").filterNot { it.optBoolean("archived") }.map { item ->
                val id = item.toolString("id")
                val primary = item.toolString("root_path")
                val extra = item.toolStrings("roots")
                val paths = (listOfNotNull(primary.takeIf { it.isNotBlank() }) + extra).distinct()
                SideProject(id, item.toolString("name"), paths, id in projectPins, item.optLong("updated_at"))
            }.sortedWith(compareByDescending<SideProject> { it.updatedAt }.thenBy { it.name.lowercase() })
            val loaded = response.toolObjects("conversations")
                .mapNotNull { SideSession.from(it) }
            val loadedIds = loaded.mapTo(mutableSetOf()) { it.target.id }
            // The active response omits archive rows. A returned ID takes precedence over its cached version.
            val archived = if (includeArchived) emptyList() else allSessions.filter {
                it.target.archived && it.target.id !in loadedIds
            }
            allSessions = (loaded + archived)
                .map { it.copy(pinned = it.target.id in conversationPins) }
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
                projects = emptyList()
                projectsLoaded = false
                archiveLoaded = false
            }
            if (force || !listLoaded) warnings["workspace"] = e.localizedMessage.orEmpty()
        } finally {
            if (serial == loadSerial) loading = false
        }
    }

    suspend fun loadMembers() {
        // Smart Teams / Orchestration UI hidden for this release.
    }

    suspend fun poll() {
        val revision = refreshRequest
        try {
            val value = api.get("/api/activity")
            if (revision == refreshRequest) {
                onActivity(value)
                if (value.toString() != activity.toString()) activity = value
            }
            online = true
            checkedConnection = true
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e.toolAccessDenied) activity = JSONObject()
            online = false
            checkedConnection = true
        }
    }

    fun groups(provider: String, term: String, running: Collection<SideSession> = emptyList()): List<SideGroup> {
        val byId = projects.associateBy { it.id }
        val owners =
            projects
                .flatMap { project -> project.paths.map { it to project } }
                .groupBy({ it.first }, { it.second })
        val groups = linkedMapOf<String, SideGroup>()
        val listed = if (showingArchive) allSessions.filter { it.target.archived } else sessions
        val knownKeys = listed.mapTo(mutableSetOf()) { it.key }
        val pending = if (showingArchive) emptyList() else running.filter { !it.target.archived && it.key !in knownKeys }
        for (row in listed + pending) {
            val t = row.target
            val project =
                when {
                    t.projectId.isNotEmpty() -> byId[t.projectId]
                    else -> owners[t.directory]?.singleOrNull()
                }
            if (
                term.isNotBlank() &&
                    (listOf(t.title, t.directory, project?.name.orEmpty(), t.provider) +
                            row.engines)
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
        return (known ?: SideSession(target, pinned = id in conversationPins)).copy(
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

/** Acknowledge unread attention once the conversation is open (not gated on scroll position). */
@Composable
internal fun SessionReadReceipt(api: NaroApi, state: ChatState, active: Boolean) {
    val owner = LocalLifecycleOwner.current
    var resumed by
        remember(owner) { mutableStateOf(owner.lifecycle.currentState == Lifecycle.State.RESUMED) }
    DisposableEffect(owner) {
        val observer = LifecycleEventObserver { _, _ ->
            resumed = owner.lifecycle.currentState == Lifecycle.State.RESUMED
        }
        owner.lifecycle.addObserver(observer)
        onDispose { owner.lifecycle.removeObserver(observer) }
    }
    LaunchedEffect(api.cacheScope, state, state.id, state.run, active, resumed) {
        if (!resumed || !active || state.id.isEmpty() && state.run.isEmpty())
            return@LaunchedEffect
        val target = state.toTarget()
        val endpoint =
            if (target.id.isNotEmpty()) "/api/conversations/${Uri.encode(target.id)}"
            else "/api/runs/${Uri.encode(target.liveId)}"
        while (true) {
            try {
                val item =
                    api.get("/api/activity").toolObjects("attention").firstOrNull {
                        val cid = it.toolString("conversation_id").ifBlank { it.toolString("session_id") }
                        (target.id.isNotEmpty() && cid == target.id) ||
                            (target.liveId.isNotEmpty() && it.toolString("run_id") == target.liveId)
                    }
                if (item != null) {
                    val failure = item.optJSONObject("unread_error")
                    val failedRun = failure.toolString("run_id")
                    val completedRun = item.toolString("unread_reply")
                    val receipt = JSONObject()
                    if (failedRun.isNotEmpty() && failure.toolString("message").isNotBlank()) {
                        val message = failure.toolString("message")
                        val liveError =
                            state.snapshot.toolString("id") == failedRun &&
                                state.snapshot.toolString("error") == message
                        if (!liveError) state.notice = message
                        withFrameNanos {}
                        if (liveError || state.notice == message)
                            receipt.put("unread_error", failedRun)
                    } else if (
                        completedRun.isNotEmpty() && displayFinishedReply(api, state, completedRun)
                    ) {
                        withFrameNanos {}
                        receipt.put("unread_reply", completedRun)
                    }
                    if (receipt.length() > 0) api.post("$endpoint/attention", receipt)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {}
            delay(3000)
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
