package chat.bato.naro

import android.os.SystemClock
import androidx.compose.runtime.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

internal fun matchesTeamMemberSession(target: ConversationTarget, memberSessionKeys: Set<String>): Boolean {
    if (target.id.isEmpty()) return false
    return if (target.provider.isBlank()) {
        memberSessionKeys.any { it.substringAfter(':') == target.id }
    } else {
        "${target.provider}:${target.id}" in memberSessionKeys
    }
}

internal class SmartTeamStore(private val api: NaroApi) {
    private val scope = api.cacheScope
    private val runReads = Mutex()
    private val teamReads = Mutex()
    private var bindingRevision = 0
    private var tracker = TeamPulseTracker()
    private data class MemberIdentity(val sessionKey: String?, val runId: String)
    // Keep only sidebar suppression IDs while team access is revoked.
    private var knownMembers by mutableStateOf(emptyMap<String, MemberIdentity>())
    private var bindings by mutableStateOf(emptyMap<Pair<String, String>, String>())
    val orgTabs = mutableStateMapOf<String, Boolean>()
    private val pendingBindings = mutableStateMapOf<Pair<String, String>, String>()
    var runs by mutableStateOf(emptyList<TeamRun>())
        private set
    var presets by mutableStateOf(emptyList<TeamPreset>())
        private set
    var pulseDeadlines by mutableStateOf(emptyMap<Pair<String, String>, Long>())
        private set
    var taskPulseDeadlines by mutableStateOf(emptyMap<Pair<String, String>, Long>())
        private set
    var accessRevision by mutableIntStateOf(0)
        private set
    var denied by mutableStateOf(false)
        private set
    var presetsError by mutableStateOf("")
        private set
    var busy by mutableStateOf(false)
        private set

    val memberSessionKeys get() = knownMembers.values.mapNotNull { it.sessionKey }.toSet()
    val memberRunIds get() = knownMembers.values.mapNotNull { it.runId.takeIf(String::isNotBlank) }.toSet()

    fun isMember(target: ConversationTarget): Boolean =
        (target.liveId.isNotEmpty() && target.liveId in memberRunIds) ||
            matchesTeamMemberSession(target, memberSessionKeys)

    fun run(provider: String, id: String, runId: String = "") =
        runs.firstOrNull { it.teamId.isNotEmpty() && it.matches(provider, id, runId) }

    fun teamId(provider: String, id: String, runId: String = "") =
        pendingBindings[provider to id] ?: bindings[provider to id] ?: run(provider, id, runId)?.teamId
            ?: bindings.filterKeys { it.second == id }.values.distinct().singleOrNull()

    fun preset(teamId: String?) = presets.firstOrNull { it.id == teamId } ?:
        runs.firstNotNullOfOrNull { it.team?.takeIf { team -> team.id == teamId } }

    private fun current(revision: Int) = revision == accessRevision && scope == api.cacheScope

    fun handleFailure(error: Exception) {
        if (!error.toolAccessDenied || denied) return
        denied = true
        accessRevision++
        presets = emptyList()
        runs = emptyList()
        bindings = emptyMap()
        pendingBindings.clear()
        orgTabs.clear()
        tracker = TeamPulseTracker()
        pulseDeadlines = emptyMap()
        taskPulseDeadlines = emptyMap()
        presetsError = chatFailure(error)
    }

    suspend fun refreshRuns() = runReads.withLock {
        val revision = accessRevision
        try {
            val response = api.get("/api/orchestration/runs")
            if (!current(revision) || denied || response.optJSONArray("value") == null) return@withLock
            val snapshots = response.rows("value").map(TeamRun::from).filter { it.id.isNotBlank() }
            val merged = mergeTeamRuns(runs, snapshots)
            runs = merged
            val known = knownMembers.toMutableMap()
            merged.forEach { run ->
                run.dispatches.filter { it.id.isNotEmpty() }.forEach {
                    if (it.cleared) known.remove(it.id)
                    else known[it.id] = MemberIdentity(
                        it.sessionKey ?: known[it.id]?.sessionKey,
                        it.workerRunId.ifBlank { known[it.id]?.runId.orEmpty() },
                    )
                }
                run.org?.roles.orEmpty().filter { it.conversationId.isNotBlank() && it.dispatchId.isNotBlank() }.forEach { role ->
                    if (known[role.dispatchId]?.sessionKey == null &&
                        run.dispatches.none { it.id == role.dispatchId && it.cleared }) {
                        known[role.dispatchId] = MemberIdentity(
                            "${role.provider}:${role.conversationId}", known[role.dispatchId]?.runId.orEmpty(),
                        )
                    }
                }
            }
            knownMembers = known
            tracker.track(merged, SystemClock.elapsedRealtime())
            pulseDeadlines = tracker.deadlines
            taskPulseDeadlines = tracker.taskDeadlines
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            if (current(revision)) handleFailure(error)
        }
    }

    suspend fun refreshPresets() = teamReads.withLock {
        val revision = accessRevision
        val previousBindings = bindingRevision
        try {
            val response = api.get("/api/orchestration/teams")
            if (!current(revision)) return@withLock
            check(response.optJSONArray("teams") != null) { "电脑端返回的智能团队列表无效。" }
            presets = response.rows("teams").map(::TeamPreset).filter { it.id.isNotBlank() }
            if (previousBindings == bindingRevision && response.optJSONArray("bindings") != null) {
                bindings = response.rows("bindings").mapNotNull {
                    val id = it.s("conversation_id").ifBlank { it.s("session_id") }
                    val provider = it.s("provider")
                    val team = it.s("team_id")
                    if (id.isBlank() || provider.isBlank() || team.isBlank()) null else (provider to id) to team
                }.toMap()
            }
            denied = false
            presetsError = ""
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            if (current(revision)) {
                handleFailure(error)
                presetsError = chatFailure(error)
            }
        }
    }

    suspend fun poll() = coroutineScope {
        launch {
            while (true) {
                refreshPresets()
                if (!denied && pendingBindings.isNotEmpty() && !busy) {
                    val (key, id) = pendingBindings.entries.first()
                    try {
                        bind(key.first, key.second, id)
                    } catch (error: CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        if (error is NaroHttpError && error.status in 400..499 && error.status != 408)
                            pendingBindings.remove(key)
                    }
                }
                delay(5000)
            }
        }
        launch {
            while (true) {
                if (!denied) refreshRuns()
                delay(1000)
            }
        }
    }

    fun queueBinding(provider: String, conversationId: String, teamId: String) {
        if (!denied && conversationId.isNotEmpty()) pendingBindings[provider to conversationId] = teamId
    }

    suspend fun bind(provider: String, conversationId: String, teamId: String) = performOperation { revision ->
        val response = api.post(
            "/api/orchestration/teams/bind",
            chatJson("provider" to provider, "conversation_id" to conversationId,
                "session_id" to conversationId, "team_id" to teamId),
        )
        if (!current(revision)) throw CancellationException("Team access changed")
        check(response.optJSONObject("binding").s("team_id") == teamId) { "电脑端未确认团队绑定。" }
        val key = provider to conversationId
        bindingRevision++
        bindings = bindings + (key to teamId)
        if (pendingBindings[key] == teamId) pendingBindings.remove(key)
    }

    suspend fun action(
        name: String, runId: String, dispatchId: String? = null,
        vararg fields: Pair<String, Any?>,
    ): JSONObject {
        val readOnly = name == "worktree_diff"
        return performOperation(readOnly) { revision ->
            val body = chatJson(*fields).put("action", name).put("run_id", runId)
            dispatchId?.let { body.put("dispatch_id", it) }
            val response = api.post("/api/orchestration/actions", body)
            if (!readOnly && current(revision)) refreshRuns()
            response
        }
    }

    private suspend fun <T> performOperation(readOnly: Boolean = false, block: suspend (Int) -> T): T {
        check((readOnly || !busy) && !denied && scope == api.cacheScope) { "暂时无法执行团队操作，请稍后重试。" }
        val revision = accessRevision
        if (!readOnly) busy = true
        try {
            val result = block(revision)
            if (!current(revision)) throw CancellationException("Team access changed")
            return result
        } catch (error: Exception) {
            if (current(revision)) handleFailure(error)
            throw error
        } finally {
            if (!readOnly) busy = false
        }
    }
}
