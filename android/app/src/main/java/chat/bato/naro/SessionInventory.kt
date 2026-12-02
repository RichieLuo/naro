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
import org.json.JSONObject

internal data class SideProject(val id: String, val name: String, val paths: List<String>)

internal data class SideSession(
    val target: ConversationTarget,
    val updated: Long = 0,
    val engines: List<String> = listOf(target.activeProvider.ifBlank { target.provider }),
) {
    val key
        get() =
            if (target.id.isEmpty()) "run:" + target.liveId else target.provider + ":" + target.id
}

internal data class SideGroup(
    val key: String,
    val title: String,
    val path: String,
    val projectId: String,
    val rows: MutableList<SideSession> = mutableListOf(),
)

internal data class SideMemberIds(val sessions: Set<String>, val runs: Set<String>) {
    fun contains(row: SideSession) = row.key in sessions || row.target.liveId in runs
}

internal val LocalSessionInventory = staticCompositionLocalOf<SidebarInventory?> { null }

internal class SidebarInventory(private val api: NaroApi) {
    private val nativeBusy = mutableStateMapOf<String, Set<String>>()

    fun isNativeBusy(target: ConversationTarget) =
        nativeBusy[target.provider]?.contains(target.id) == true

    private val sources = mutableStateMapOf<String, List<SideSession>>()
    var teamRecords by mutableStateOf(emptyList<JSONObject>())
        private set

    var teamAccessRevision by mutableIntStateOf(0)
        private set

    private var teamPayload: String? = null
    private var teamDenied = false
    val warnings = mutableStateMapOf<String, String>()
    var projects by mutableStateOf(emptyList<SideProject>())
    var activity by mutableStateOf(JSONObject())
    var online by mutableStateOf(false)
        private set

    private var checkedConnection by mutableStateOf(false)
    val offline
        get() = checkedConnection && !online

    var loading by mutableStateOf(true)
    var memberIds by mutableStateOf(SideMemberIds(emptySet(), emptySet()))
    val sessions by derivedStateOf {
        sidebarProviders
            .flatMap { sources[it].orEmpty() }
            .distinctBy { it.key }
            .filterNot(memberIds::contains)
            .sortedByDescending { it.updated }
    }

    suspend fun load(force: Boolean) = coroutineScope {
        loading = true
        try {
            sidebarProviders
                .map { provider ->
                    async {
                        try {
                            val response =
                                api.get(
                                    "/api/sessions/" + provider + if (force) "?refresh=true" else ""
                                )
                            nativeBusy[provider] =
                                response
                                    .toolObjects("native_sessions")
                                    .filter { it.toolString("status") == "busy" }
                                    .map { it.toolString("sessionId") }
                                    .toSet()
                            sources[provider] =
                                response.toolObjects("sessions").mapNotNull { session ->
                                    val id = session.toolString("id")
                                    if (id.isBlank()) return@mapNotNull null
                                    val target =
                                        ConversationTarget(
                                            session.toolString("provider").ifBlank { provider },
                                            id,
                                            session.toolString("cwd"),
                                            session.toolString("title"),
                                            projectId = session.toolString("project_id"),
                                            activeProvider = session.toolString("active_provider"),
                                        )
                                    val linked = session.toolStrings("linked_providers")
                                    SideSession(
                                        target,
                                        session.optLong("updated"),
                                        linked.ifEmpty {
                                            listOf(
                                                target.activeProvider.ifBlank { target.provider }
                                            )
                                        },
                                    )
                                }
                            if (provider == "codex")
                                projects =
                                    response.toolObjects("projects").map {
                                        SideProject(
                                            it.toolString("id"),
                                            it.toolString("name"),
                                            it.toolStrings("roots"),
                                        )
                                    }
                            warnings[provider] = response.toolString("warning")
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            if (e.toolAccessDenied) {
                                sources.remove(provider)
                                nativeBusy.remove(provider)
                                if (provider == "codex") projects = emptyList()
                            }
                            warnings[provider] = e.localizedMessage.orEmpty()
                        }
                    }
                }
                .awaitAll()
        } finally {
            loading = false
        }
    }

    suspend fun loadMembers() {
        try {
            val response = api.get("/api/collaborations")
            val payload = response.optJSONArray("value")?.toString() ?: return
            teamDenied = false
            if (teamPayload == payload) return
            teamPayload = payload
            val records = response.toolObjects("value")
            teamRecords = records
            val sessions = mutableSetOf<String>()
            val runs = mutableSetOf<String>()
            for (record in records) for (helper in record.toolObjects("helpers")) {
                val provider = helper.optJSONObject("profile").toolString("provider")
                for (attempt in listOf(helper) + helper.toolObjects("attempts")) {
                    attempt
                        .toolString("session_id")
                        .takeIf { it.isNotBlank() }
                        ?.let { sessions += "$provider:$it" }
                    attempt.toolString("run_id").takeIf { it.isNotBlank() }?.let { runs += it }
                    for (agent in attempt.optJSONObject("work").toolObjects("agents")) sessions +=
                        "$provider:" + agent.toolString("id")
                }
            }
            memberIds = SideMemberIds(sessions, runs)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e.toolAccessDenied) {
                if (!teamDenied) teamAccessRevision++
                teamDenied = true
                teamPayload = null
                teamRecords = emptyList()
                // Keep known helper IDs out of the regular history when access changes.
            }
        }
    }

    suspend fun poll() {
        try {
            val value = api.get("/api/activity")
            if (value.toString() != activity.toString()) activity = value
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

    fun groups(provider: String, term: String): List<SideGroup> {
        val byId = projects.associateBy { it.id }
        val owners =
            projects
                .flatMap { project -> project.paths.map { it to project } }
                .groupBy({ it.first }, { it.second })
        val groups = linkedMapOf<String, SideGroup>()
        for (row in sessions) {
            val t = row.target
            if (provider != "all" && t.provider != provider && provider !in row.engines) continue
            val project =
                when {
                    t.projectId.isNotEmpty() -> byId[t.projectId]
                    t.provider == "codex" || provider == "all" ->
                        owners[t.directory]?.singleOrNull()
                    else -> null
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
                    SideGroup(key, project?.name ?: toolFolder(path), path, project?.id.orEmpty())
                }
                .rows += row
        }
        if (provider == "all" || provider == "codex")
            for (project in projects) {
                if (project.paths.isNotEmpty() && project.name.contains(term, true)) {
                    val key = "project:" + project.id
                    groups.putIfAbsent(
                        key,
                        SideGroup(key, project.name, project.paths.first(), project.id),
                    )
                }
            }
        return groups.values.toList()
    }

    fun activityRow(item: JSONObject, running: Boolean): SideSession {
        val provider = item.toolString("provider")
        val id = item.toolString("session_id")
        val run = item.toolString(if (running) "id" else "run_id")
        val known =
            if (id.isEmpty()) null else sources[provider]?.firstOrNull { it.target.id == id }
        val target = known?.target ?: ConversationTarget(provider, id)
        val live =
            if (running || id.isEmpty()) run
            else item.optJSONObject("pending_approval").toolString("run_id")
        return SideSession(
            target.copy(
                liveId = live,
                title = item.toolString("title").ifEmpty { target.title },
                activeProvider =
                    item.toolString("active_provider").ifEmpty { target.activeProvider },
            ),
            engines = known?.engines ?: listOf(provider),
        )
    }
}

/** Read a particular run only after its result is visible on the active conversation. */
@Composable
internal fun SessionReadReceipt(api: NaroApi, state: ChatState, atLatest: Boolean) {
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
    LaunchedEffect(api.cacheScope, state, state.id, state.run, atLatest, resumed) {
        if (!resumed || !atLatest || state.id.isEmpty() && state.run.isEmpty())
            return@LaunchedEffect
        val target = state.toTarget()
        val endpoint =
            if (target.id.isNotEmpty()) "/api/sessions/${target.provider}/${Uri.encode(target.id)}"
            else "/api/runs/${Uri.encode(target.liveId)}"
        while (true) {
            try {
                val item =
                    api.get("/api/activity").toolObjects("attention").firstOrNull {
                        it.toolString("provider") == target.provider &&
                            (target.id.isNotEmpty() && it.toolString("session_id") == target.id ||
                                target.liveId.isNotEmpty() &&
                                    it.toolString("run_id") == target.liveId)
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
        if (
            result.toolString("id") != id ||
                result.toolString("status") != "complete" ||
                result.toolString("provider") != state.baseProvider ||
                result.toolString("session_id") != state.id ||
                state.sending ||
                state.run.isNotEmpty() && state.run != id
        )
            return false
        state.snapshot = result
        return true
    } catch (e: NaroHttpError) {
        if (e.status != 404 || state.id.isEmpty() || state.loading) return false
        state.loadHistory(refresh = true)
        return state.readError.isEmpty() &&
            state.history.toolObjects("messages").any { it.toolString("role") == "assistant" }
    }
}
