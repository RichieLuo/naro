package chat.bato.naro

import android.animation.ValueAnimator
import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import org.json.JSONObject

internal data class TeamMemberRoute(val runId: String, val roleId: String, val dispatchId: String, val locator: TeamTaskLocator?)

@Composable
private fun teamStatus(status: String) = when (status) {
    "working", "running", "starting", "in_progress" -> tr("工作中", "Working", "作業中")
    "reworking" -> tr("返工中", "Reworking", "再作業中")
    "waiting_approval" -> tr("待审批", "Awaiting approval", "承認待ち")
    "waiting_user", "waiting_answer" -> tr("待回答", "Awaiting answer", "回答待ち")
    "waiting_deps", "blocked", "pending" -> tr("等待前置", "Waiting for dependencies", "依存タスク待ち")
    "ready" -> tr("就绪", "Ready", "準備完了")
    "failed", "circuit_broken" -> tr("异常", "Failed", "エラー")
    "completed", "succeeded", "done" -> tr("已完成", "Completed", "完了")
    "stopped", "cancelled" -> tr("已停止", "Stopped", "停止")
    "planning" -> tr("规划中", "Planning", "計画中")
    "coordinating" -> tr("协调中", "Coordinating", "調整中")
    else -> tr("空闲", "Idle", "待機中")
}

@Composable
private fun statusColor(status: String, attention: Boolean = false): Color {
    val p = NaroTheme.colors
    return when (SmartTeamStatusKind.resolve(status, attention)) {
        SmartTeamStatusKind.Working, SmartTeamStatusKind.Reworking -> p.accent
        SmartTeamStatusKind.Waiting -> p.warning
        SmartTeamStatusKind.Failed -> p.danger
        SmartTeamStatusKind.Completed -> p.online
        SmartTeamStatusKind.Idle -> p.muted
    }
}

@Composable
internal fun TeamPresetChips(state: ChatState) {
    val presets = state.teams.presets.filter { it.master?.provider in state.api.activeEngines }
    if (presets.isEmpty()) return
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 14.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        presets.forEach { preset ->
            FilterChip(
                selected = state.selectedTeamId == preset.id,
                enabled = !state.sending,
                onClick = { state.chooseTeam(preset.takeUnless { state.selectedTeamId == it.id }) },
                label = { Text(preset.name) },
                leadingIcon = { ChatIcon("team", NaroTheme.colors.accent, 16.dp) },
                modifier = Modifier.testTag("team.preset.${preset.id}"),
            )
        }
    }
}

@Composable
internal fun TeamTakeoverSheet(state: ChatState, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    val store = state.teams
    var issue by remember { mutableStateOf("") }
    var choice by remember { mutableStateOf<String?>(null) }
    var submitting by remember { mutableStateOf(false) }
    LaunchedEffect(store) { store.refreshPresets() }
    ChatSheet(tr("团队接管", "Team takeover", "チームに引き継ぐ"), { if (!submitting) close() }) {
        store.presets.forEach { preset ->
            ChatChoice(
                preset.name, selected = choice == preset.id,
                sub = listOf(preset.description, preset.master?.let { "Master · ${chatEngine(it.provider)}" }.orEmpty())
                    .filter(String::isNotBlank).joinToString("\n"),
            ) { if (!submitting) choice = preset.id }
        }
        if (store.presets.isEmpty()) Text(tr("没有可用团队", "No teams available", "利用可能なチームがありません"))
        val message = issue.ifBlank { store.presetsError }
        if (message.isNotBlank()) Text(message, color = NaroTheme.colors.danger)
        Button(
            enabled = !store.busy && !submitting && choice != null && state.run.isBlank() && !state.sending && !store.denied,
            onClick = {
                val id = choice ?: return@Button
                submitting = true
                issue = ""
                scope.launch {
                    try {
                        store.bind(state.baseProvider, state.id, id)
                        close()
                    } catch (error: CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        issue = chatFailure(error)
                    } finally {
                        submitting = false
                    }
                }
            },
        ) { Text(tr("确认接管", "Confirm takeover", "引き継ぎを確認")) }
    }
}

@Composable
internal fun TeamPlanCard(store: SmartTeamStore, run: TeamRun, plan: TeamPlan, modifier: Modifier = Modifier) {
    var rejecting by rememberSaveable(plan.id) { mutableStateOf(false) }
    var feedback by rememberSaveable(plan.id) { mutableStateOf("") }
    var submitted by rememberSaveable(plan.id) { mutableStateOf(false) }
    var issue by remember(plan.id) { mutableStateOf("") }
    val jobs = rememberCoroutineScope()
    val p = NaroTheme.colors
    if (submitted) return
    fun submit(reject: Boolean) {
        if (store.busy) return
        issue = ""
        jobs.launch {
            try {
                store.action(
                    if (reject) "reject_plan" else "approve_plan", run.id,
                    null, *if (reject) arrayOf("plan_id" to plan.id, "message" to feedback.trim())
                    else arrayOf("plan_id" to plan.id),
                )
                submitted = true
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                issue = chatFailure(error)
            }
        }
    }
    val shape = RoundedCornerShape(18.dp)
    Column(
        modifier.fillMaxWidth().clip(shape).background(p.paper).border(1.dp, p.line, shape)
            .verticalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        ChatLabel(tr("方案审批", "Dispatch plan approval", "計画の承認"), 16, true)
        if (plan.summary.isNotBlank()) ChatLabel(plan.summary, 13)
        plan.items.forEach { item ->
            val role = run.team?.members?.firstOrNull { it.id == item.memberId }
                ?: store.preset(run.teamId)?.members?.firstOrNull { it.id == item.memberId }
            ChatLabel(listOf(item.title, role?.name.orEmpty()).filter(String::isNotBlank).joinToString(" · "), 14, true)
            if (item.spec.isNotBlank()) ChatLabel(item.spec, 13, color = p.muted)
            val prerequisites = item.dependencies.map { dependency ->
                plan.items.firstOrNull { it.id == dependency }?.title ?: dependency
            }
            if (prerequisites.isNotEmpty()) ChatLabel(prerequisites.joinToString(" · "), 12, color = p.muted)
        }
        if (rejecting) OutlinedTextField(
            feedback, { feedback = it }, Modifier.fillMaxWidth(), maxLines = 3,
            enabled = !store.busy, label = { Text(tr("驳回意见", "Revision feedback", "修正の指示")) },
        )
        if (issue.isNotBlank()) Text(issue, color = p.danger)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (rejecting) {
                OutlinedButton(onClick = { rejecting = false }, enabled = !store.busy) { Text(tr("取消")) }
                Button(onClick = { submit(true) }, enabled = !store.busy && feedback.isNotBlank()) {
                    Text(tr("提交驳回", "Request revision", "修正を依頼"))
                }
            } else {
                OutlinedButton(onClick = { rejecting = true }, enabled = !store.busy) { Text(tr("驳回", "Reject", "差し戻す")) }
                Button(onClick = { submit(false) }, enabled = !store.busy) { Text(tr("通过", "Approve", "承認")) }
            }
        }
    }
}

@Composable
internal fun TeamTabs(orgSelected: Boolean, run: TeamRun?, select: (Boolean) -> Unit) {
    val status = if (run?.pendingPlan != null) teamStatus("waiting_approval")
    else when (val tab = SmartTeamOrgTabStatus.resolve(run?.org)) {
        is SmartTeamOrgTabStatus.Waiting -> "${tab.count} · " + tr("待处理", "Waiting", "対応待ち")
        is SmartTeamOrgTabStatus.Working -> "${tab.count} · " + teamStatus("working")
        SmartTeamOrgTabStatus.Completed -> teamStatus("completed")
        SmartTeamOrgTabStatus.Coordinating -> teamStatus("coordinating")
        SmartTeamOrgTabStatus.Planning -> teamStatus("planning")
    }
    val labels = listOf("Master", tr("团队架构", "Team chart", "チーム構成"))
    SingleChoiceSegmentedButtonRow(Modifier.padding(bottom = 4.dp)) {
        labels.forEachIndexed { index, label ->
            SegmentedButton(
                selected = orgSelected == (index == 1),
                onClick = { select(index == 1) },
                shape = SegmentedButtonDefaults.itemShape(index, labels.size),
                modifier = Modifier.testTag(if (index == 0) "team.master" else "team.org"),
                icon = {},
            ) {
                Text(if (index == 1 && orgSelected) "$label · $status" else label)
                if (index == 1 && (run?.attention == true || run?.org?.roles?.any { it.attention } == true))
                    TeamAlertDot(Modifier.padding(start = 7.dp))
            }
        }
    }
}

@Composable
internal fun TeamAlertDot(modifier: Modifier = Modifier) {
    Box(modifier.size(8.dp).background(NaroTheme.colors.warning, CircleShape))
}

@Composable
internal fun TeamOrgChart(
    state: ChatState, run: TeamRun?, modifier: Modifier, active: Boolean, open: (TeamMemberRoute) -> Unit,
) {
    val org = run?.org
    val preset = state.teams.preset(state.effectiveTeamId)
    val roles = org?.roles.orEmpty()
    val p = NaroTheme.colors
    var origin by remember(run?.id) { mutableStateOf(Offset.Zero) }
    var masterBounds by remember(run?.id) { mutableStateOf<Rect?>(null) }
    val roleBounds = remember(run?.id) { mutableStateMapOf<String, Rect>() }
    val taskPoints = remember(run?.id) { mutableStateMapOf<Pair<String, String>, Offset>() }
    var expandedRoles by rememberSaveable(run?.id) { mutableStateOf(emptyList<String>()) }
    val visibleTasks = remember(roles, expandedRoles) {
        roles.associate { it.id to if (it.id in expandedRoles) it.tasks else it.tasks.take(3) }
    }
    var taskDetail by remember(run?.id) { mutableStateOf<SmartTeamTaskDetail?>(null) }
    val deadlines = state.teams.pulseDeadlines
    val taskDeadlines = state.teams.taskPulseDeadlines
    val tasks = visibleTasks.values.flatten()
    val down = roles.any { it.executing } || tasks.any { it.executing }
    val returnUntil = maxOf(
        roles.maxOfOrNull { deadlines[run?.id to it.id] ?: 0L } ?: 0L,
        tasks.maxOfOrNull { taskDeadlines[run?.id to it.id] ?: 0L } ?: 0L,
    )
    var clock by remember { mutableLongStateOf(0) }
    LaunchedEffect(run?.id, active, down, returnUntil) {
        if (!active || (!down && returnUntil <= SystemClock.elapsedRealtime())) return@LaunchedEffect
        val motionScale = coroutineContext[MotionDurationScale]
        snapshotFlow { (motionScale?.scaleFactor ?: 1f) > 0f }.collectLatest { motionEnabled ->
            if (motionEnabled) try {
                while (ValueAnimator.areAnimatorsEnabled() && (down || SystemClock.elapsedRealtime() < returnUntil)) {
                    withFrameNanos { clock = SystemClock.elapsedRealtime() }
                }
            } finally {
                clock = 0
            }
        }
    }
    key(run?.id) {
        Box(modifier.verticalScroll(rememberScrollState()).padding(start = 14.dp, end = 14.dp, bottom = 16.dp)) {
            Box(Modifier.fillMaxWidth().onGloballyPositioned { origin = it.positionInRoot() }.drawWithCache {
                val master = masterBounds?.translate(-origin)
                val trunk = 14.dp.toPx()
                val taskInset = 10.dp.toPx()
                val stroke = 1.5.dp.toPx()
                val rolePulseRadius = 3.5.dp.toPx()
                val taskPulseRadius = 3.dp.toPx()
                val links = roles.mapNotNull { role ->
                    val bounds = roleBounds[role.id]?.translate(-origin) ?: return@mapNotNull null
                    val rolePath = teamRolePath(master ?: return@mapNotNull null, bounds, trunk)
                    val taskLinks = visibleTasks[role.id].orEmpty().mapNotNull taskLink@{ task ->
                        val end = taskPoints[role.id to task.id]?.minus(origin) ?: return@taskLink null
                        task to teamTaskPath(bounds, end, taskInset)
                    }
                    Triple(role, rolePath, taskLinks)
                }
                onDrawBehind {
                    val now = clock.takeIf { active } ?: 0L
                    links.firstOrNull()?.second?.let { path ->
                        drawLine(p.line, path[0], path[1], stroke)
                        val lastBranch = links.maxBy { it.second[2].y }.second[2]
                        drawLine(p.line, path[1], lastBranch, stroke)
                    }
                    links.forEachIndexed { roleIndex, (role, rolePath, taskLinks) ->
                        drawLine(p.line, rolePath[2], rolePath[3], stroke)
                        taskLinks.lastOrNull()?.second?.let { drawLine(p.line, it[0], it[1], stroke) }
                        taskLinks.forEach { (_, path) -> drawLine(p.line, path[1], path[2], stroke) }
                        if (now == 0L) return@forEachIndexed

                        if (role.executing) drawCircle(p.accent, rolePulseRadius,
                            teamPulsePoint(rolePath, TeamPulseTracker.executionPhase(now, roleIndex)))
                        TeamPulseTracker.completionPhase(now, deadlines[run?.id to role.id] ?: 0L)?.let { phase ->
                            drawCircle(p.online, rolePulseRadius, teamPulsePoint(rolePath, phase))
                        }
                        taskLinks.forEachIndexed { taskIndex, (task, path) ->
                            if (task.executing) {
                                val phase = TeamPulseTracker.executionPhase(now, roleIndex + taskIndex + 1)
                                val color = if (task.status == "reworking") p.warning else p.accent
                                drawCircle(color, taskPulseRadius, teamPulsePoint(path, phase))
                            }
                            TeamPulseTracker.completionPhase(now, taskDeadlines[run?.id to task.id] ?: 0L)?.let { phase ->
                                drawCircle(p.online, taskPulseRadius, teamPulsePoint(path, phase))
                            }
                        }
                    }
                }
            }) {
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    val masterProvider = org?.provider.orEmpty().ifBlank { preset?.master?.provider ?: state.provider }
                    val masterModel = org?.model.orEmpty().ifBlank { preset?.master?.model.orEmpty() }
                    val status = org?.masterStatus.orEmpty().ifBlank { if (state.run.isEmpty()) "idle" else "planning" }
                    Box(Modifier.absolutePadding(left = 30.dp)) {
                        TeamCard(
                            "Master", masterProvider, masterModel, status,
                            subtitle = org?.teamName.orEmpty().ifBlank { preset?.name.orEmpty() },
                            modifier = Modifier.onGloballyPositioned {
                                val topLeft = it.positionInRoot()
                                masterBounds = Rect(topLeft, topLeft + Offset(it.size.width.toFloat(), it.size.height.toFloat()))
                            },
                        )
                    }
                    roles.forEach { role ->
                        key(role.id) {
                            val expanded = role.id in expandedRoles
                            val dispatch = run?.dispatches?.lastOrNull { !it.cleared && it.id == role.dispatchId }
                            val canOpen = run != null && dispatch != null &&
                                (dispatch.sessionId.isNotEmpty() || dispatch.workerRunId.isNotEmpty() || role.conversationId.isNotEmpty())
                            Column(Modifier.absolutePadding(left = 30.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                                TeamCard(
                                    role.name, role.provider, role.model, role.status,
                                    subtitle = listOf(role.effort, role.branch, dispatch?.progress.orEmpty())
                                        .filter(String::isNotBlank).joinToString(" · "),
                                    attention = role.attention,
                                    modifier = Modifier.onGloballyPositioned {
                                        val topLeft = it.positionInRoot()
                                        roleBounds[role.id] = Rect(topLeft, topLeft + Offset(it.size.width.toFloat(), it.size.height.toFloat()))
                                    },
                                    onClick = if (canOpen) {
                                        { open(TeamMemberRoute(requireNotNull(run).id, role.id, requireNotNull(dispatch).id, null)) }
                                    } else null,
                                )
                                if (role.tasks.isNotEmpty()) Column(
                                    Modifier.absolutePadding(left = 24.dp), verticalArrangement = Arrangement.spacedBy(5.dp),
                                ) {
                                    visibleTasks[role.id].orEmpty().forEach { task ->
                                        key(task.id) {
                                            val pointKey = role.id to task.id
                                            DisposableEffect(pointKey) { onDispose { taskPoints.remove(pointKey) } }
                                            Row(
                                                Modifier.fillMaxWidth().onGloballyPositioned {
                                                    taskPoints[pointKey] = it.positionInRoot() + Offset(0f, it.size.height / 2f)
                                                }.clip(RoundedCornerShape(12.dp)).background(p.soft)
                                                    .clickable { taskDetail = SmartTeamTaskDetail(role, task) }
                                                    .heightIn(min = 44.dp).padding(horizontal = 11.dp, vertical = 6.dp),
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                ChatLabel(task.title, 13, modifier = Modifier.weight(1f), lines = 2)
                                                ChatLabel(teamStatus(task.status), 12, color = statusColor(task.status))
                                                ChatIcon("right", p.muted, 14.dp)
                                            }
                                        }
                                    }
                                    if (role.tasks.size > 3) TextButton(onClick = {
                                        expandedRoles = if (expanded) expandedRoles - role.id else expandedRoles + role.id
                                    }) {
                                        Text(if (expanded) tr("收起") else tr("查看更多", "Show more", "もっと見る"))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    taskDetail?.let { selected ->
        val role = roles.firstOrNull { it.id == selected.role.id } ?: selected.role
        val task = role.tasks.firstOrNull { it.id == selected.task.id } ?: selected.task
        val dispatch = SmartTeamTaskDetail(role, task).dispatch(run?.dispatches.orEmpty())
        val exact = dispatch?.taskId == task.id
        ChatSheet(tr("任务交付详情", "Task delivery details", "タスクの詳細"), { taskDetail = null }) {
            SelectionContainer {
                Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
                    ChatLabel(task.title, 18, true)
                    ChatLabel("${role.name} · ${teamStatus(task.status)}", 14, color = p.muted)
                    if (task.reworkCount > 0) ChatLabel("${tr("返工轮次", "Revision rounds", "再作業回数")} · ${task.reworkCount}", 13)
                    val spec = task.spec.ifBlank { dispatch?.spec.orEmpty().takeIf { exact }.orEmpty() }
                    val result = task.result.ifBlank { dispatch?.summary.orEmpty().takeIf { exact }.orEmpty() }
                    if (spec.isNotBlank()) ChatLabel(spec, 14)
                    if (task.dependencies.isNotEmpty()) ChatLabel(task.dependencies.joinToString(" · "), 13)
                    if (result.isNotBlank()) ChatLabel(result, 14)
                    task.files.ifEmpty { dispatch?.files.orEmpty().takeIf { exact }.orEmpty() }
                        .forEach { ChatLabel(it, 13, color = p.muted) }
                }
            }
            val route = if (run != null && dispatch != null &&
                (dispatch.sessionId.isNotBlank() || dispatch.workerRunId.isNotBlank() || role.conversationId.isNotBlank())
            ) TeamMemberRoute(run.id, role.id, dispatch.id, TeamTaskLocator(task.id, task.title)) else null
            if (route != null || task.awaitingDispatch) {
                Button(enabled = route != null, onClick = {
                    route?.let {
                        taskDetail = null
                        open(it)
                    }
                }) { Text(tr("在会话中定位此任务", "Find task in chat", "会話でタスクを表示")) }
            }
            if (route == null) {
                val hint = if (task.awaitingDispatch) tr(
                    "该任务尚未派发，正等待前置任务完成",
                    "This task will be dispatched after its prerequisites finish.",
                    "このタスクは前提タスクの完了後に割り当てられます。",
                ) else tr(
                    "暂无可定位的成员会话记录",
                    "No member conversation is available to locate this task.",
                    "このタスクを表示できるメンバー会話がありません。",
                )
                ChatLabel(hint, 13, color = p.muted)
            }
        }
    }
}

internal fun teamRolePath(master: Rect, role: Rect, trunkX: Float): List<Offset> = listOf(
    master.centerLeft, Offset(trunkX, master.center.y), Offset(trunkX, role.center.y), role.centerLeft,
)

internal fun teamTaskPath(role: Rect, task: Offset, inset: Float): List<Offset> {
    val stemX = role.left + inset
    return listOf(Offset(stemX, role.bottom), Offset(stemX, task.y), task)
}

internal fun teamPulsePoint(points: List<Offset>, fraction: Float): Offset {
    var distance = 0f
    for (index in 1..points.lastIndex) distance += (points[index] - points[index - 1]).getDistance()
    var remaining = distance * fraction
    for (index in 1..points.lastIndex) {
        val from = points[index - 1]
        val vector = points[index] - from
        val length = vector.getDistance()
        if (length > 0f && remaining <= length) return from + vector * (remaining / length)
        remaining -= length
    }
    return points.last()
}

@Composable
private fun TeamCard(
    name: String, provider: String, model: String, status: String, subtitle: String,
    modifier: Modifier = Modifier, attention: Boolean = false, onClick: (() -> Unit)? = null,
) {
    val p = NaroTheme.colors
    val shape = RoundedCornerShape(16.dp)
    Row(
        modifier.fillMaxWidth().clip(shape).background(p.paper).border(1.dp, p.line, shape)
            .then(if (onClick == null) Modifier else Modifier.clickable(onClick = onClick))
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        EngineLogo(provider)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            ChatLabel(name.ifBlank { chatEngine(provider) }, 16, true, lines = 1)
            if (model.isNotBlank()) ChatLabel(model, 13, color = p.muted, lines = 1)
            if (subtitle.isNotBlank()) ChatLabel(subtitle, 12, color = p.muted, lines = 2)
        }
        if (attention) TeamAlertDot()
        ChatLabel(teamStatus(status), 12, color = statusColor(status, attention))
        if (onClick != null) ChatIcon("right", p.muted, 14.dp)
    }
}

@Composable
internal fun TeamMemberActions(
    store: SmartTeamStore, runId: String, dispatch: TeamDispatch, close: () -> Unit,
) {
    val jobs = rememberCoroutineScope()
    var action by remember { mutableStateOf("") }
    var issue by remember { mutableStateOf("") }
    var feedback by remember { mutableStateOf("") }
    var diff by remember { mutableStateOf<JSONObject?>(null) }
    var loadingDiff by remember { mutableStateOf(false) }
    fun submit(name: String, vararg fields: Pair<String, Any?>) {
        val readOnly = name == "worktree_diff"
        if (if (readOnly) loadingDiff else store.busy) return
        if (readOnly) loadingDiff = true
        issue = ""
        jobs.launch {
            try {
                val reply = store.action(name, runId, dispatch.id, *fields)
                if (readOnly) diff = reply else action = ""
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                issue = chatFailure(error)
            } finally {
                if (readOnly) loadingDiff = false
            }
        }
    }
    ChatSheet(tr("成员操作", "Member actions", "メンバー操作"), { if (!store.busy) close() }) {
        dispatch.approval?.let { approval ->
            ChatLabel(approval.s("title").ifBlank { tr("审批详情") }, 16, true)
            if (approval.s("details").isNotBlank()) ChatLabel(approval.s("details"), 14)
            val choices = approval.rows("options")
            if (choices.isEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ChatChip(tr("允许一次"), true, !store.busy) {
                    submit("approve", "approval_id" to approval.s("id"), "allow" to true)
                }
                ChatChip(tr("拒绝"), enabled = !store.busy) {
                    submit("approve", "approval_id" to approval.s("id"), "allow" to false)
                }
            } else choices.forEach { option ->
                ChatChip(option.s("label"), enabled = !store.busy) {
                    submit("approve", "approval_id" to approval.s("id"), "option_id" to option.s("id"))
                }
            }
        }
        if (dispatch.status in setOf("completed", "failed", "stopped", "circuit_broken"))
            ChatChip(tr("打回重做", "Request rework", "やり直しを依頼"), enabled = !store.busy) { action = "reject_member" }
        if (dispatch.live) ChatChip(tr("停止成员", "Stop member", "メンバーを停止"), enabled = !store.busy) { action = "stop_worker" }
        if (dispatch.worktreePath.isNotBlank()) {
            ChatChip("Worktree Diff", enabled = !loadingDiff) { submit("worktree_diff") }
            if (!dispatch.live) {
                ChatChip(tr("合并 Worktree", "Merge Worktree", "Worktree をマージ"), enabled = !store.busy) { action = "merge_worktree" }
                ChatChip(tr("清理 Worktree", "Clean up Worktree", "Worktree を削除"), enabled = !store.busy) { action = "cleanup_worktree" }
            }
        }
        if (action == "reject_member") OutlinedTextField(
            feedback, { feedback = it }, label = { Text(tr("返工意见", "Rework feedback", "修正の指示")) },
            modifier = Modifier.fillMaxWidth(), enabled = !store.busy,
        )
        if (action.isNotEmpty()) {
            val label = when (action) {
                "merge_worktree" -> tr("确认合并 Worktree", "Confirm Worktree merge", "Worktree のマージを確認")
                "cleanup_worktree" -> tr("确认清理 Worktree", "Confirm Worktree cleanup", "Worktree の削除を確認")
                "stop_worker" -> tr("确认停止成员", "Confirm stop", "停止を確認")
                else -> tr("提交返工意见", "Submit rework feedback", "修正を依頼")
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { action = "" }, enabled = !store.busy) { Text(tr("取消")) }
                Button(
                    onClick = {
                        when (action) {
                            "reject_member" -> submit(action, "message" to feedback.trim())
                            "cleanup_worktree" -> submit(action, "delete_branch" to true)
                            else -> submit(action)
                        }
                    },
                    enabled = !store.busy && (action != "reject_member" || feedback.isNotBlank()),
                ) { Text(label) }
            }
        }
        if (store.busy || loadingDiff) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (issue.isNotBlank()) Text(issue, color = NaroTheme.colors.danger)
        diff?.let { value ->
            SelectionContainer {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    ChatLabel("+${value.optInt("added")} / −${value.optInt("removed")}", 14, true)
                    value.strings("files").forEach { ChatLabel(it, 13) }
                    if (value.optBoolean("truncated")) ChatLabel(tr("差异已截断", "Diff truncated", "差分は途中まで表示されています"), 13)
                    Text(value.s("diff"), fontFamily = FontFamily.Monospace)
                }
            }
        }
    }
}
