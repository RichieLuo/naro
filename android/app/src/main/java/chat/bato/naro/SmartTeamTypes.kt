package chat.bato.naro

import org.json.JSONObject

internal data class TeamMemberPreset(
    val id: String,
    val name: String,
    val provider: String,
    val model: String,
    val effort: String,
    val permission: String,
    val fast: Boolean?,
    val manager: Boolean,
) {
    constructor(value: JSONObject) : this(
        value.s("id"), value.s("name"), value.s("provider"), value.s("model"),
        value.s("reasoning_effort"), value.s("permission_mode"),
        value.optBoolean("fast_mode").takeUnless { value.isNull("fast_mode") },
        value.optBoolean("is_manager"),
    )
}

internal data class TeamPreset(
    val id: String,
    val name: String,
    val description: String,
    val members: List<TeamMemberPreset>,
) {
    val master get() = members.firstOrNull { it.manager }

    constructor(value: JSONObject) : this(
        value.s("id"), value.s("name"), value.s("description"),
        value.rows("members").sortedBy { it.optInt("sort_order") }.map(::TeamMemberPreset),
    )
}

internal data class TeamPlanItem(
    val id: String, val memberId: String, val title: String, val spec: String,
    val dependencies: List<String>, val workspacePolicy: String,
) {
    constructor(value: JSONObject) : this(
        value.s("task_key"), value.s("member_id"), value.s("title"), value.s("spec"),
        value.strings("deps"), value.s("workspace_policy"),
    )
}

internal data class TeamPlan(
    val id: String, val teamId: String, val summary: String, val status: String,
    val items: List<TeamPlanItem>, val feedback: String,
) {
    constructor(value: JSONObject) : this(
        value.s("id"), value.s("team_id"), value.s("summary"), value.s("status"),
        value.rows("items").map(::TeamPlanItem), value.s("feedback"),
    )
}

internal data class TeamTask(
    val id: String, val title: String, val status: String, val spec: String = "",
    val result: String = "", val files: List<String> = emptyList(),
    val dependencies: List<String> = emptyList(), val reworkCount: Int = 0, val memberId: String = "",
) {
    val awaitingDispatch get() = status == "waiting_deps" || status == "ready" || status == "pending"
    val executing get() = status == "working" || status == "reworking"

    constructor(value: JSONObject) : this(
        value.s("task_id").ifBlank { value.s("id") }, value.s("title"), value.s("status"),
        value.s("spec"), value.s("result_summary"), value.strings("files_modified"),
        value.strings("deps_titles").ifEmpty { value.strings("deps") },
        value.optInt("rework_count"), value.s("member_id"),
    )
}

internal data class TeamDispatch(
    val id: String, val taskId: String, val provider: String, val sessionId: String, val workerRunId: String,
    val status: String, val cleared: Boolean = false, val title: String = "", val model: String = "",
    val effort: String = "", val permission: String = "", val memberId: String = "", val memberName: String = "",
    val spec: String = "", val summary: String = "", val files: List<String> = emptyList(),
    val worktreePath: String = "", val branch: String = "", val progress: String = "",
    val approval: JSONObject? = null, val question: JSONObject? = null,
) {
    val sessionKey get() = "$provider:$sessionId".takeIf { !cleared && sessionId.isNotBlank() && provider.isNotBlank() }
    val live get() = status in setOf("starting", "running", "waiting_approval", "waiting_user", "waiting_answer")
    val attention get() = status in setOf("waiting_approval", "waiting_user", "waiting_answer", "failed", "circuit_broken") ||
        approval != null || question != null

    constructor(value: JSONObject) : this(
        value.s("id"), value.s("task_id"), value.s("provider"), value.s("worker_session_id"),
        value.s("worker_run_id"), value.s("status"), value.optBoolean("cleared"),
        value.s("title"), value.s("reported_model").ifBlank { value.s("model") },
        value.s("reasoning_effort"), value.s("permission_mode"),
        value.s("member_id"), value.s("member_name"), value.s("spec"),
        value.s("summary").ifBlank { value.s("error").ifBlank { value.s("output") } },
        value.strings("files_modified"), value.s("worktree_path"), value.s("worktree_branch"),
        value.s("progress_note"), value.optJSONObject("approval"), value.optJSONObject("question"),
    )
}

internal data class TeamRole(
    val id: String, val name: String, val provider: String, val status: String,
    val dispatchId: String = "", val conversationId: String = "", val model: String = "",
    val effort: String = "", val branch: String = "", val reworkCount: Int = 0,
    val attention: Boolean = false, val tasks: List<TeamTask> = emptyList(),
) {
    val executing get() = status in setOf("working", "reworking")

    constructor(value: JSONObject) : this(
        value.s("member_id"), value.s("name"), value.s("provider"), value.s("status"),
        value.s("dispatch_id"), value.s("conversation_id"), value.s("model"), value.s("reasoning_effort"),
        value.s("worktree_branch"), value.optInt("rework_count"), value.optBoolean("needs_attention"),
        value.rows("tasks").map(::TeamTask),
    )
}

internal data class TeamOrg(
    val teamId: String, val teamName: String, val stage: String, val provider: String, val model: String,
    val masterStatus: String, val roles: List<TeamRole>,
) {
    constructor(value: JSONObject) : this(
        value.s("team_id"), value.s("team_name"), value.s("stage"),
        value.optJSONObject("manager").s("provider"), value.optJSONObject("manager").s("model"),
        value.optJSONObject("manager").s("status"), value.rows("roles").map(::TeamRole),
    )
}

internal data class TeamRun(
    val id: String, val revision: Long, val provider: String, val nativeSessionId: String,
    val conversationId: String, val coordinatorRunId: String, val cwd: String, val status: String,
    val teamId: String, val team: TeamPreset?, val plan: TeamPlan?, val tasks: List<TeamTask>,
    val dispatches: List<TeamDispatch>, val org: TeamOrg?,
) {
    val pendingPlan get() = plan?.takeIf { it.status == "pending" }
    val attention get() = pendingPlan != null || dispatches.any { !it.cleared && it.attention }
    val working get() = dispatches.any { !it.cleared && it.live } ||
        (coordinatorRunId.isNotEmpty() && status in setOf("active", "running"))
    val name get() = team?.name.orEmpty().ifBlank { org?.teamName.orEmpty() }

    fun matches(provider: String, conversationId: String, runId: String = "") =
        (conversationId.isNotEmpty() && (this.conversationId == conversationId ||
            (this.provider == provider && nativeSessionId == conversationId))) ||
            (runId.isNotEmpty() && coordinatorRunId == runId)

    companion object {
        fun from(value: JSONObject): TeamRun {
            val run = value.optJSONObject("run")
            val team = value.optJSONObject("team")?.let(::TeamPreset)
            val plan = value.optJSONObject("pending_plan")?.let(::TeamPlan)
            val org = value.optJSONObject("live_org")?.let(::TeamOrg)
            return TeamRun(
                run.s("id"), run?.optLong("revision") ?: 0, run.s("coordinator_provider"),
                run.s("coordinator_session_id"), run.s("coordinator_conversation_id"),
                run.s("coordinator_run_id"), run.s("cwd"), run.s("status"),
                listOf(run.s("team_id"), team?.id, org?.teamId, plan?.teamId)
                    .firstOrNull { !it.isNullOrBlank() }.orEmpty(),
                team, plan, value.rows("tasks").map(::TeamTask),
                value.rows("dispatches").map(::TeamDispatch), org,
            )
        }
    }
}

internal fun mergeTeamRuns(previous: List<TeamRun>, incoming: List<TeamRun>): List<TeamRun> {
    val old = previous.associateBy { it.id }
    return incoming.groupBy { it.id }.values.map { candidates ->
        val newest = candidates.maxBy { it.revision }
        old[newest.id]?.takeIf { it.revision > newest.revision } ?: newest
    }
}

internal enum class SmartTeamStatusKind {
    Working, Reworking, Waiting, Failed, Completed, Idle;

    companion object {
        fun resolve(status: String, attention: Boolean = false) = when {
            status in setOf("failed", "circuit_broken") -> Failed
            attention || status in setOf("waiting_approval", "waiting_answer", "waiting_user") -> Waiting
            status in setOf("working", "running", "starting") -> Working
            status == "reworking" -> Reworking
            status in setOf("completed", "succeeded", "done") -> Completed
            else -> Idle
        }
    }
}

internal sealed interface SmartTeamOrgTabStatus {
    data class Waiting(val count: Int) : SmartTeamOrgTabStatus
    data class Working(val count: Int) : SmartTeamOrgTabStatus
    data object Completed : SmartTeamOrgTabStatus
    data object Coordinating : SmartTeamOrgTabStatus
    data object Planning : SmartTeamOrgTabStatus

    companion object {
        fun resolve(org: TeamOrg?): SmartTeamOrgTabStatus {
            val roles = org?.roles.orEmpty()
            val waiting = roles.count { it.attention || SmartTeamStatusKind.resolve(it.status) == SmartTeamStatusKind.Waiting }
            val working = roles.count { it.executing }
            return when {
                waiting > 0 -> Waiting(waiting)
                org?.stage == "completed" -> Completed
                working > 0 -> Working(working)
                roles.isNotEmpty() -> Coordinating
                else -> Planning
            }
        }
    }
}

internal data class SmartTeamTaskDetail(val role: TeamRole, val task: TeamTask) {
    fun dispatch(dispatches: List<TeamDispatch>): TeamDispatch? {
        val visible = dispatches.filter { !it.cleared && it.id.isNotEmpty() }
        visible.lastOrNull { task.id.isNotEmpty() && it.taskId == task.id }?.let { return it }
        if (task.awaitingDispatch) return null
        return visible.firstOrNull {
            it.id == role.dispatchId && it.sessionKey != null &&
                (role.conversationId.isEmpty() || it.sessionId == role.conversationId) &&
                (it.memberId.isEmpty() || it.memberId == role.id)
        }
    }
}

internal data class TeamTaskLocator(val id: String, val title: String)

internal enum class TeamMasterMessageKind(val header: String, val footer: String? = null) {
    Dispatch("[Naro Dispatched Worker]"),
    Rework("[Master 返工要求]", "请按上述要求修改，完成后重新调用 naro_worker_done 汇报。"),
    Instruction("[Coordinator Message]", "When finished, report via `naro_worker_done`."),
    Answer(
        "[Coordinator Answer to your question]",
        "Continue your task and report via `naro_worker_done` when finished.",
    ),
}

internal data class TeamMasterMessage(
    val kind: TeamMasterMessageKind,
    val body: String,
    val title: String = "",
    val taskId: String = "",
) {
    companion object {
        private const val TASK_LINE = "- Task: "
        private val taskIdSuffix = Regex("""\s+\(`([^`]+)`\)$""")

        fun parse(role: String, text: String, clientMessageId: String = ""): TeamMasterMessage? {
            if (role != "user" || clientMessageId.isNotEmpty()) return null
            val source = text.trim()
            val header = source.substringBefore('\n').trimEnd()
            val kind = TeamMasterMessageKind.entries.firstOrNull { it.header == header } ?: return null
            if (kind == TeamMasterMessageKind.Dispatch) {
                val lines = source.lines()
                val taskStart = lines.indexOfFirst { it.trimEnd() == "=== TASK ===" }
                if (taskStart < 0) return null
                val metadata = lines.subList(1, taskStart).firstOrNull { it.startsWith(TASK_LINE) } ?: return null
                val task = metadata.removePrefix(TASK_LINE).trim()
                val suffix = taskIdSuffix.find(task) ?: return null
                val body = lines.drop(taskStart + 1).joinToString("\n").trim()
                return TeamMasterMessage(
                    kind, body, task.substring(0, suffix.range.first), suffix.groupValues[1],
                )
            }
            val content = source.substringAfter('\n', missingDelimiterValue = "").trim()
            val footer = requireNotNull(kind.footer)
            if (content.substringAfterLast('\n') != footer) return null
            val body = content.substringBeforeLast('\n', missingDelimiterValue = "").trimEnd()
            return TeamMasterMessage(kind, body)
        }
    }
}

internal fun findTeamTaskMessageIndex(messages: List<Pair<String, String>>, taskId: String, title: String): Int? {
    fun userIndex(predicate: (String) -> Boolean) =
        messages.indexOfFirst { (role, text) -> role == "user" && predicate(text) }.takeIf { it >= 0 }
    if (taskId.isNotEmpty()) {
        userIndex { TeamMasterMessage.parse("user", it)?.taskId == taskId }?.let { return it }
        userIndex { "(`$taskId`)" in it }?.let { return it }
        val token = Regex("(?<![\\p{L}\\p{N}_-])${Regex.escape(taskId)}(?![\\p{L}\\p{N}_-])")
        userIndex { token.containsMatchIn(it) }?.let { return it }
    }
    return if (title.isEmpty()) null else userIndex { title in it }
}

internal class TeamPulseTracker {
    private var statuses = emptyMap<Pair<String, String>, String>()
    private var taskStatuses = emptyMap<Pair<String, String>, String>()
    var deadlines = emptyMap<Pair<String, String>, Long>()
        private set
    var taskDeadlines = emptyMap<Pair<String, String>, Long>()
        private set

    fun track(runs: List<TeamRun>, now: Long) {
        val next = runs.flatMap { run -> run.org?.roles.orEmpty().map { (run.id to it.id) to it.status } }.toMap()
        deadlines = next.filterValues { it == "completed" }.mapNotNull { (key, _) ->
            val previous = statuses[key].orEmpty()
            val until = if (previous in setOf("working", "reworking") || previous.startsWith("waiting_"))
                now + DurationMillis else deadlines[key]
            until?.takeIf { it > now }?.let { key to it }
        }.toMap()
        statuses = next

        // The org projection also includes unbound dispatches that have no DAG node.
        val nextTasks = runs.flatMap { run ->
            run.org?.roles.orEmpty().flatMap { role -> role.tasks.map { (run.id to it.id) to it.status } }
        }.toMap()
        taskDeadlines = nextTasks.filterValues { it == "completed" }.mapNotNull { (key, _) ->
            // A poll can skip straight from ready to completion on a short task.
            val until = when (taskStatuses[key]) {
                null -> null
                "completed" -> taskDeadlines[key]
                else -> now + DurationMillis
            }
            until?.takeIf { it > now }?.let { key to it }
        }.toMap()
        taskStatuses = nextTasks
    }

    companion object {
        const val DurationMillis = 2200L

        fun executionPhase(now: Long, index: Int): Float = (now % 1400L / 1400f + index * .19f) % 1f

        fun completionPhase(now: Long, until: Long): Float? {
            val elapsed = DurationMillis - (until - now)
            if (elapsed !in 0 until DurationMillis) return null
            val lap = DurationMillis / 2
            return 1f - (elapsed % lap) / lap.toFloat()
        }
    }
}
