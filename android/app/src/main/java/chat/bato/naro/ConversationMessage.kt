package chat.bato.naro

import android.net.Uri
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.text.HtmlCompat
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun ChatModelChangeNotice(change: ChatModelChange) {
    val p = NaroTheme.colors
    BoxWithConstraints(Modifier.fillMaxWidth().padding(vertical = 4.dp), contentAlignment = Alignment.Center) {
        val lineWidth = minOf(64.dp, maxWidth * .1f)
        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            HorizontalDivider(Modifier.width(lineWidth), color = p.line)
            Text(
                tr(change.pattern).replace("{from}", change.from).replace("{to}", change.to),
                Modifier.weight(1f, fill = false).testTag("conversation.modelChange"),
                color = p.muted,
                fontSize = 12.sp,
                textAlign = TextAlign.Center,
            )
            HorizontalDivider(Modifier.width(lineWidth), color = p.line)
        }
    }
}

@Composable
internal fun ChatMessage(
    s: ChatState,
    turn: ChatTurn,
    term: String,
    onImage: (ChatImage) -> Unit,
    onFile: (String) -> Unit,
    onRetry: (ChatOutgoing) -> Unit,
    onEdit: (ChatOutgoing) -> Unit,
    unavailableReferences: Collection<String> = emptyList(),
    onReference: ((ChatReference) -> Unit)? = null,
) {
    if (s.teamMember && turn.outgoing == null) {
        val clientMessageId = turn.entry.s("client_message_id")
        val master = remember(turn.role, turn.text, clientMessageId) {
            TeamMasterMessage.parse(turn.role, turn.text, clientMessageId)
        }
        if (master != null) {
            TeamMasterMessageCard(master, term)
            return
        }
    }
    val wake = remember(turn.role, turn.text) { TeamWakeReport.parse(turn.role, turn.text) }
    if (wake != null) {
        val run = s.teams.run(s.baseProvider, s.id, s.run)
        TeamWakeCard(wake, run?.dispatches.orEmpty(), term)
        return
    }
    val p = NaroTheme.colors
    val jobs = rememberCoroutineScope()
    val user = turn.role == "user"
    val entry = turn.entry
    val work = entry.optJSONObject("work")
    val text = turn.text
    Column(
        Modifier.fillMaxWidth().padding(start = if (user) 26.dp else 0.dp),
        horizontalAlignment = if (user) Alignment.End else Alignment.Start,
        verticalArrangement = Arrangement.spacedBy(if (user) 5.dp else 9.dp),
    ) {
        if (user) {
            val files = entry.rows("local_files")
            if (files.isNotEmpty())
                ChatLabel(files.joinToString(" · ") { it.s("name") }, 13, color = p.muted)
            if (turn.images.isNotEmpty()) ChatImageStrip(s, turn.images, onImage)
            if (onReference != null) {
                val references = turn.outgoing?.draft?.references ?: entry.chatReferences()
                references.forEach { reference ->
                    ChatReferenceLink(reference, reference.id in unavailableReferences) { onReference(reference) }
                }
            }
            if (
                text.isNotBlank() ||
                    turn.outgoing != null ||
                    entry.s("delivery") in listOf("pending", "unsent")
            ) {
                Column(
                    Modifier.clip(
                            RoundedCornerShape(
                                topStart = 17.dp,
                                topEnd = 17.dp,
                                bottomStart = 17.dp,
                                bottomEnd = 5.dp,
                            )
                        )
                        .background(p.soft)
                        .padding(horizontal = 15.dp, vertical = 11.dp),
                    horizontalAlignment = Alignment.End,
                ) {
                    if (text.isNotBlank())
                        SelectionContainer {
                            Text(
                                chatHighlight(text.trimEnd(), term, p),
                                fontSize = 16.sp,
                                lineHeight = 23.sp,
                                color = p.ink,
                            )
                        }
                    turn.outgoing?.let { msg ->
                        if (msg.error != null) {
                            ChatLabel(
                                tr(if (msg.unconfirmed) "发送未确认" else "发送失败"),
                                12,
                                true,
                                p.danger,
                            )
                            ChatLabel(tr(msg.error), 12, color = p.muted)
                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                ChatChip(tr("重试"), enabled = !s.sending) { onRetry(msg) }
                                ChatChip(tr("编辑消息"), enabled = !s.sending) { onEdit(msg) }
                            }
                        }
                    }
                    when (entry.s("delivery")) {
                        "pending" -> ChatLabel(tr("正在引导"), 12, color = p.muted)
                        "unsent" -> {
                            ChatLabel(
                                tr(if (entry.s("mode") == "steer") "引导未确认" else "未发送"),
                                12,
                                true,
                                p.danger,
                            )
                            if (entry.s("error").isNotBlank())
                                ChatLabel(tr(entry.s("error")), 12, color = p.muted)
                            ChatChip(tr("编辑消息"), enabled = !s.acting && !s.sending) {
                                jobs.launch { s.editUnsent(turn) }
                            }
                        }
                    }
                }
            }
        } else {
            work.rows("plan").forEach { step ->
                ChatLabel(
                    (if (step.s("status") == "completed") "✓  " else "○  ") + step.s("step"),
                    14,
                    color = p.muted,
                )
            }
            val rendered = entry.optJSONObject("rendered")
            val links = rendered?.optJSONObject("file_links")
            val references = rendered.rows("references")
            val steps = work.rows("steps")
            val agents = work.rows("agents")
            // The host reports offsets in Unicode scalars; preserve command and reasoning placement
            // in the text.
            val ordered =
                remember(text, work) {
                    val length = text.codePointCount(0, text.length)
                    val offsets =
                        steps.groupBy {
                            text.offsetByCodePoints(0, it.optInt("text_offset").coerceIn(0, length))
                        }
                    offsets.toSortedMap()
                }
            var cursor = 0
            ordered.forEach { (offset, group) ->
                if (offset > cursor)
                    ChatReplyMarkdown(s.api, text, cursor, offset, references, links, term, onFile)
                cursor = offset
                var index = 0
                while (index < group.size) {
                    val first = group[index]
                    val start = index++
                    if (first.s("kind") == "note") {
                        ChatMarkdown(first.s("text"), links, term, onFile)
                    } else {
                        while (index < group.size && group[index].s("kind") != "note") index++
                        key(first.s("id").ifBlank { "$offset:$start" }) {
                            ChatWorkSteps(group.subList(start, index), links, term, onFile)
                        }
                    }
                }
            }
            if (cursor < text.length) ChatReplyMarkdown(s.api, text, cursor, text.length, references, links, term, onFile)
            agents.forEach { a ->
                ChatDisclosure(
                    a.s("name").ifBlank { tr("智能体") } + " · " + tr(a.s("status")),
                    listOf(a.s("description"), a.s("last_message"))
                        .filter { it.isNotBlank() }
                        .joinToString("\n"),
                )
            }
            val changes = work.rows("changes")
            if (changes.isNotEmpty()) ChatFileChanges(changes)
            if (turn.images.isNotEmpty()) ChatImageStrip(s, turn.images, onImage)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (turn.outgoing?.error == null && turn.outgoing != null) {
                CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp)
                Spacer(Modifier.width(4.dp))
                ChatLabel(tr("发送中"), 12, color = p.muted)
            }
            if (text.isNotBlank()) ChatCopy(text)
        }
    }
}

@Composable
private fun TeamMasterMessageCard(message: TeamMasterMessage, term: String) {
    val p = NaroTheme.colors
    val shape = RoundedCornerShape(16.dp)
    val status = when (message.kind) {
        TeamMasterMessageKind.Dispatch -> tr("Master 派发任务", "Task assigned by Master", "Master がタスクを割り当て")
        TeamMasterMessageKind.Rework -> tr("Master 打回返工", "Master requested rework", "Master が差し戻し")
        TeamMasterMessageKind.Instruction -> tr("Master 追加指令", "Additional instructions from Master", "Master からの追加指示")
        TeamMasterMessageKind.Answer -> tr("Master 回复提问", "Master answered a question", "Master が質問に回答")
    }
    val rework = message.kind == TeamMasterMessageKind.Rework
    val statusColor = if (rework) p.warning else p.accent
    var expanded by rememberSaveable(message) { mutableStateOf(false) }
    val canExpand = message.body.isNotBlank()
    val toggle = if (canExpand) {
        val state = if (expanded) tr("已展开", "Expanded", "展開済み") else tr("已折叠", "Collapsed", "折りたたみ済み")
        Modifier.clickable(role = Role.Button) { expanded = !expanded }
            .semantics { stateDescription = state }
    } else Modifier
    Column(
        Modifier.fillMaxWidth().clip(shape).background(p.soft)
            .border(1.dp, if (rework) p.warning.copy(alpha = .32f) else p.line, shape)
            .testTag("team.masterMessage"),
    ) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp).then(toggle).padding(12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ChatIcon("team", statusColor, 16.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                ChatLabel(tr("Master → 成员", "Master → Member", "Master → メンバー"), 12, color = p.muted)
                ChatLabel(status, 14, true, statusColor)
                if (message.title.isNotBlank()) {
                    Text(
                        chatHighlight(message.title, term, p),
                        fontSize = 14.sp,
                        lineHeight = 19.sp,
                        color = p.ink,
                    )
                }
            }
            if (canExpand) ChatIcon(if (expanded) "down" else "right", p.muted, 14.dp)
        }
        AnimatedVisibility(expanded && canExpand, enter = expandVertically(), exit = shrinkVertically()) {
            SelectionContainer(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp)) {
                Text(chatHighlight(message.body, term, p), fontSize = 14.sp, lineHeight = 20.sp, color = p.ink)
            }
        }
    }
}

@Composable
private fun TeamWakeCard(report: TeamWakeReport, dispatches: List<TeamDispatch>, term: String) {
    val p = NaroTheme.colors
    val shape = RoundedCornerShape(16.dp)
    var expanded by rememberSaveable(report) { mutableStateOf(false) }
    val canExpand = report.unlocked.isNotEmpty() || report.items.size > 1 || report.items.any {
        it.body.isNotBlank() || it.files.isNotEmpty() || it.branch.isNotBlank()
    }
    val expansionState = if (expanded) tr("已展开", "Expanded", "展開済み") else tr("已折叠", "Collapsed", "折りたたみ済み")
    val toggle = if (canExpand) Modifier.clickable(role = Role.Button) { expanded = !expanded }
        .semantics { stateDescription = expansionState } else Modifier
    Column(
        Modifier.fillMaxWidth().clip(shape).background(p.soft).border(1.dp, p.line, shape)
            .testTag("team.wakeReport"),
    ) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp)
                .then(toggle)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ChatIcon("team", p.muted, 16.dp)
            ChatLabel(tr("成员汇报 → Master", "Member updates → Master", "メンバー報告 → Master"), 14, true,
                modifier = Modifier.weight(1f))
            ChatLabel(tr("${report.items.size} 条", "${report.items.size} updates", "${report.items.size} 件"), 12, color = p.muted)
            if (canExpand) ChatIcon(if (expanded) "down" else "right", p.muted, 14.dp)
        }
        Column(
            Modifier.padding(start = 12.dp, end = 12.dp, bottom = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val entries = if (expanded) report.items else report.items.take(1)
            entries.forEachIndexed { index, item ->
                if (index > 0) HorizontalDivider(color = p.line)
                val member = item.member.ifBlank {
                    dispatches.firstOrNull { it.id == item.dispatchId }?.memberName.orEmpty()
                }
                val status = when (item.kind) {
                    TeamWakeKind.Completed -> tr("已完成", "Completed", "完了") to p.online
                    TeamWakeKind.Failed -> tr("执行失败", "Failed", "実行失敗") to p.danger
                    TeamWakeKind.Question -> tr("成员提问", "Question", "メンバーの質問") to p.accent
                    TeamWakeKind.Escalation -> tr("异常上报", "Escalation", "問題報告") to p.warning
                    TeamWakeKind.PlanRejected -> tr("方案驳回", "Plan rejected", "計画の差し戻し") to p.warning
                    TeamWakeKind.Intervention -> tr("用户插话", "User intervention", "ユーザーの介入") to p.accent
                    TeamWakeKind.Timeout -> tr("超时提醒", "Timeout alert", "タイムアウト通知") to p.warning
                    TeamWakeKind.Update -> tr("成员更新", "Member update", "メンバーの更新") to p.muted
                }
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) {
                        ChatLabel(status.first, 11, true, status.second,
                            Modifier.background(status.second.copy(alpha = .10f), CircleShape)
                                .padding(horizontal = 7.dp, vertical = 2.dp))
                        if (member.isNotBlank()) ChatLabel(member, 12, color = p.muted, lines = 1)
                    }
                    if (item.title.isNotBlank()) ChatLabel(item.title, 14, true, lines = if (expanded) Int.MAX_VALUE else 2)
                    if (item.body.isNotBlank()) {
                        val preview = if (expanded) item.body else item.body.lineSequence().first()
                        if (expanded) SelectionContainer {
                            Text(chatHighlight(preview, term, p), fontSize = 13.sp, lineHeight = 18.sp, color = p.ink)
                        } else ChatLabel(preview, 13, color = p.muted, lines = 2)
                    }
                    if (expanded && item.branch.isNotBlank()) ChatLabel(
                        "${tr("Worktree 分支", "Worktree branch", "Worktree ブランチ")} · ${item.branch}", 12, color = p.muted,
                    )
                    if (expanded && item.files.isNotEmpty()) {
                        ChatLabel(tr("改动文件", "Changed files", "変更ファイル"), 12, true, p.muted)
                        SelectionContainer {
                            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                item.files.forEach { ChatLabel(it, 12, color = p.muted) }
                            }
                        }
                    }
                }
            }
            if (report.unlocked.isNotEmpty()) ChatLabel(
                tr("已解锁：", "Unlocked: ", "解放済み：") + report.unlocked.joinToString(" · "),
                12, color = p.muted, lines = if (expanded) Int.MAX_VALUE else 1,
            )
        }
    }
}

@Composable
internal fun ChatReferenceLink(reference: ChatReference, unavailable: Boolean, open: () -> Unit) {
    val palette = NaroTheme.colors
    val label = tr("打开引用的会话 {name}").replace("{name}", reference.title)
    val status = tr(unavailableConversationReference)
    Row(
        Modifier.widthIn(min = 200.dp, max = 310.dp).heightIn(min = 52.dp)
            .clip(RoundedCornerShape(12.dp)).background(palette.soft)
            .clickable(enabled = !unavailable, role = Role.Button, onClick = open)
            .testTag("conversation.reference.${reference.id}")
            .semantics {
                contentDescription = label
                if (unavailable) stateDescription = status
            }
            .padding(horizontal = 11.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val ink = if (unavailable) palette.muted else palette.accent
        Column(Modifier.weight(1f)) {
            ChatLabel(reference.title, 14, color = if (unavailable) palette.muted else palette.ink, lines = 1)
            ChatLabel(if (unavailable) status else reference.deviceName.ifBlank { tr("引用会话") },
                11, color = palette.muted, lines = 1)
        }
        if (!unavailable) ChatLabel("↗", 13, color = ink)
    }
}

private fun JSONObject.isEditStep() = s("kind") == "tool" && s("text").startsWith("已编辑")

private fun JSONObject.isThinkingStep() = s("kind") == "reasoning" || s("kind") == "thinking"

@Composable
private fun ChatWorkSteps(
    group: List<JSONObject>,
    links: JSONObject?,
    term: String,
    onFile: (String) -> Unit,
) {
    val steps =
        group.filter { step ->
            if (step.isThinkingStep()) step.s("text").isNotBlank()
            else step.s("text").isNotEmpty() || step.s("status") == "running"
        }
    if (steps.isEmpty()) return
    val running = steps.lastOrNull { it.s("status") == "running" }
    val commandsOnly = steps.all { it.s("kind") == "command" }
    val edited = steps.any { it.isEditStep() }
    val summary =
        when (running?.s("kind")) {
            "command" -> "正在运行命令"
            "tool" -> "正在使用工具"
            "thinking",
            "reasoning" -> "正在思考"
            else ->
                when {
                    edited && steps.any { it.s("kind") == "command" } -> "编辑了文件运行了命令"
                    edited && steps.all { it.s("kind") != "command" && !it.isThinkingStep() } -> "编辑了文件"
                    commandsOnly -> "运行了命令"
                    steps.all { it.isThinkingStep() } -> "思考"
                    else -> "工作过程"
                }
        }
    var expanded by rememberSaveable { mutableStateOf(false) }
    val p = NaroTheme.colors
    val pill = RoundedCornerShape(50)
    val outline = if (running == null) Modifier.clip(pill).border(1.dp, p.line, pill) else Modifier
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Box(
            Modifier.heightIn(min = 44.dp).clickable(role = Role.Button) { expanded = !expanded },
            contentAlignment = Alignment.CenterStart,
        ) {
            Row(
                outline.padding(horizontal = 10.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ChatIcon(if (expanded) "down" else "right", p.muted, 12.dp)
                if (running != null)
                    CircularProgressIndicator(
                        Modifier.size(12.dp),
                        color = p.accent,
                        strokeWidth = 1.5.dp,
                    )
                ChatLabel(
                    tr(summary),
                    13,
                    bold = true,
                    color = if (running != null) p.ink else p.muted,
                )
                if (steps.size > 1)
                    ChatLabel(
                        tr("{count} 项").replace("{count}", steps.size.toString()),
                        12,
                        color = p.muted,
                        modifier =
                            Modifier.clip(pill)
                                .background(p.soft)
                                .padding(horizontal = 7.dp, vertical = 1.dp),
                    )
            }
        }
        if (expanded) {
            val scroll = rememberScrollState()
            val followThinking by rememberUpdatedState(running?.isThinkingStep() == true)
            val scope = rememberCoroutineScope()
            LaunchedEffect(scroll) {
                var previousMax = -1
                var previousOffset = 0
                snapshotFlow { scroll.value to scroll.maxValue }.collect { (offset, max) ->
                    if (max == Int.MAX_VALUE) return@collect
                    val grewAtBottom = max > previousMax && previousOffset == previousMax && offset >= previousOffset
                    if (followThinking && (previousMax < 0 || grewAtBottom)) {
                        // This offset correction belongs to the inner scroll, outside nested gestures.
                        scroll.dispatchRawDelta((max - offset).toFloat())
                    }
                    previousMax = max
                    previousOffset = scroll.value
                }
            }
            Box(Modifier.fillMaxWidth()) {
                Column(
                    Modifier.fillMaxWidth()
                        .heightIn(max = 200.dp)
                        .verticalScroll(scroll)
                        .drawBehind {
                            val x = 1.dp.toPx()
                            drawLine(p.line, Offset(x, 0f), Offset(x, size.height), 2.dp.toPx())
                        }
                        .padding(start = 14.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    steps.forEach { step -> ChatWorkStep(step, links, term, onFile) }
                }
                if (followThinking && scroll.maxValue != Int.MAX_VALUE && scroll.canScrollForward) {
                    ChatGlyph(
                        "down",
                        tr("回到底部"),
                        Modifier.align(Alignment.BottomEnd).padding(end = 8.dp, bottom = 6.dp),
                        filled = true,
                    ) {
                        scope.launch { scroll.scrollTo(scroll.maxValue) }
                    }
                }
            }
        }
    }
}

@Composable
private fun ChatWorkStep(
    step: JSONObject,
    links: JSONObject?,
    term: String,
    onFile: (String) -> Unit,
) {
    val p = NaroTheme.colors
    val text = step.s("text")
    if (step.isThinkingStep()) {
        if (text.isNotBlank()) ChatMarkdown(text, links, term, onFile)
        return
    }
    if (text.isEmpty()) return
    val color =
        when (step.s("status")) {
            "failed" -> p.danger
            "interrupted" -> p.warning
            else -> p.muted
        }
    var open by rememberSaveable(step.s("id")) { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
    Row(Modifier.fillMaxWidth().clickable { open = !open },
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        androidx.compose.foundation.Canvas(Modifier.size(15.dp)) {
            val w = 1.4.dp.toPx()
            val cap = androidx.compose.ui.graphics.StrokeCap.Round
            val stroke = androidx.compose.ui.graphics.drawscope.Stroke(width = w, cap = cap, join = androidx.compose.ui.graphics.StrokeJoin.Round)
            drawRoundRect(color, Offset(w / 2, size.height * .16f), androidx.compose.ui.geometry.Size(size.width - w, size.height * .68f), androidx.compose.ui.geometry.CornerRadius(size.width * .16f), style = stroke)
            val path = androidx.compose.ui.graphics.Path().apply {
                moveTo(size.width * .28f, size.height * .38f)
                lineTo(size.width * .43f, size.height * .5f)
                lineTo(size.width * .28f, size.height * .62f)
            }
            drawPath(path, color, style = stroke)
            drawLine(color, Offset(size.width * .54f, size.height * .64f), Offset(size.width * .72f, size.height * .64f), w, cap)
        }
        Text(
            chatHighlight(text.lineSequence().firstOrNull { it.isNotBlank() }?.trim().orEmpty(), term, p),
            Modifier.weight(1f),
            fontFamily = FontFamily.Monospace,
            fontSize = 12.sp,
            maxLines = 1,
            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
            color = color,
        )
        Text(if (open) "⌃" else "⌄", fontSize = 12.sp, color = p.muted)
    }
    if (open) {
        val shape = RoundedCornerShape(10.dp)
        val edit = step.isEditStep()
        val statusText =
            when (step.s("status")) {
                "running" -> "进行中"
                "complete" -> "已完成"
                "failed" -> "未成功"
                "interrupted" -> "已中断"
                else -> ""
            } + (step.optInt("exit_code", 0).let { if (it != 0) " · $it" else "" })
        Column(
            Modifier.fillMaxWidth().clip(shape).background(p.soft).border(1.dp, p.line, shape)
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            ChatLabel(if (edit) tr("文件") else "Shell", 12, color = p.muted)
            SelectionContainer {
                Text(
                    chatHighlight(if (edit) text else "$ " + text, term, p),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    lineHeight = 18.sp,
                    color = p.ink,
                )
            }
            if (statusText.isNotBlank())
                Text(tr(statusText), Modifier.fillMaxWidth(), color = color, fontSize = 12.sp, textAlign = androidx.compose.ui.text.style.TextAlign.End)
        }
    }
    }
}

@Composable
private fun ChatDisclosure(title: String, body: String) {
    var open by remember(title) { mutableStateOf(false) }
    val p = NaroTheme.colors
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(p.soft.copy(alpha = .7f))
    ) {
        ChatChoice(title) { open = !open }
        if (open && body.isNotBlank())
            SelectionContainer {
                Text(
                    body,
                    Modifier.padding(start = 11.dp, end = 11.dp, bottom = 9.dp),
                    fontSize = 13.sp,
                    lineHeight = 19.sp,
                    color = p.ink,
                )
            }
    }
}

@Composable
private fun ChatCopy(text: String) {
    val p = NaroTheme.colors
    val clipboard = LocalClipboardManager.current
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1200)
            copied = false
        }
    }
    ChatGlyph(
        if (copied) "check" else "copy",
        tr("复制"),
        Modifier.size(width = 34.dp, height = 28.dp),
        color = p.muted,
    ) {
        clipboard.setText(AnnotatedString(text))
        copied = true
    }
}

private fun AnnotatedString.Builder.highlight(term: String, p: WorkspaceColors) {
    if (term.isEmpty()) return
    val original = toString()
    var offset = 0
    while (offset < original.length) {
        val i = original.indexOf(term, offset, true)
        if (i < 0) break
        addStyle(SpanStyle(background = p.tint, color = p.accent), i, i + term.length)
        offset = i + term.length
    }
}

private fun chatHighlight(text: String, term: String, p: WorkspaceColors) = buildAnnotatedString {
    append(text)
    highlight(term, p)
}

private sealed interface ChatBlock {
    data class P(val line: String, val level: Int = 0) : ChatBlock

    data class Code(val lang: String, val text: String) : ChatBlock

    data class Table(val rows: List<List<String>>) : ChatBlock

    data object Rule : ChatBlock
}

private val mdRule = Regex("^\\s*(?:-{3,}|\\*{3,}|_{3,})\\s*$")
private val dividerCell = Regex("^:?-{2,}:?$")

private fun cells(line: String) = line.trim().trim('|').split('|').map { it.trim() }

private fun chatBlocks(source: String): List<ChatBlock> {
    val lines = source.lines()
    val blocks = mutableListOf<ChatBlock>()
    var i = 0
    while (i < lines.size) {
        val line = lines[i]
        when {
            line.startsWith("```") || line.startsWith("~~~") -> {
                val fence = line.take(3)
                val start = ++i
                while (i < lines.size && !lines[i].startsWith(fence)) i++
                blocks +=
                    ChatBlock.Code(line.drop(3).trim(), lines.subList(start, i).joinToString("\n"))
                if (i < lines.size) i++
            }
            line.contains('|') &&
                i + 1 < lines.size &&
                lines[i + 1].contains('|') &&
                cells(lines[i + 1]).all { it.matches(dividerCell) } -> {
                val result = mutableListOf(cells(line))
                i += 2
                while (i < lines.size && lines[i].contains('|')) result += cells(lines[i++])
                blocks += ChatBlock.Table(result)
            }
            line.isBlank() -> i++
            line.matches(mdRule) -> {
                blocks += ChatBlock.Rule
                i++
            }
            else -> {
                val hashes = line.takeWhile { it == '#' }.length
                val heading = hashes in 1..6 && line.getOrNull(hashes) == ' '
                val value =
                    if (heading) line.drop(hashes + 1)
                    else line.replace(Regex("^(\\s*)[-*+]\\s+"), "$1•  ")
                blocks += ChatBlock.P(value, if (heading) hashes else 0)
                i++
            }
        }
    }
    return blocks
}

private val inlineTokens =
    Regex("(`[^`]+`|\\*\\*.+?\\*\\*|__.+?__|\\*[^*]+\\*|\\[[^]]+]\\([^)]+\\))")

@Composable
private fun ChatInline(
    text: String,
    links: JSONObject?,
    term: String,
    onFile: (String) -> Unit,
    size: Int,
    weight: FontWeight = FontWeight.Normal,
) {
    val p = NaroTheme.colors
    val handler = LocalUriHandler.current
    val annotated =
        remember(text, links, term, p) {
            buildAnnotatedString {
                var i = 0
                inlineTokens.findAll(text).forEach { m ->
                    append(text.substring(i, m.range.first))
                    val token = m.value
                    when {
                        token.startsWith('`') ->
                            withStyle(
                                SpanStyle(fontFamily = FontFamily.Monospace, background = p.soft)
                            ) {
                                append(token.drop(1).dropLast(1))
                            }
                        token.startsWith("**") || token.startsWith("__") ->
                            withStyle(SpanStyle(fontWeight = FontWeight.Bold)) {
                                append(token.drop(2).dropLast(2))
                            }
                        token.startsWith('*') ->
                            withStyle(SpanStyle(fontStyle = FontStyle.Italic)) {
                                append(token.drop(1).dropLast(1))
                            }
                        else -> {
                            val at = token.indexOf("](")
                            val label = HtmlCompat.fromHtml(token.substring(1, at), HtmlCompat.FROM_HTML_MODE_COMPACT).toString()
                            val href = token.substring(at + 2, token.length - 1).removeSurrounding("<", ">")
                            val key = links.s(Uri.decode(href)).ifBlank { links.s(href) }
                            val previewKey = key.removePrefix("/api/previews/")
                            val preview =
                                when {
                                    previewKey.length != 64 ||
                                        previewKey.any { it !in "0123456789abcdefABCDEF" } -> null
                                    previewKey == key -> "/api/file-previews/$key"
                                    else -> key
                                }
                            val uri = Uri.parse(href)
                            val external =
                                uri.scheme in listOf("https", "http") &&
                                    uri.host != null &&
                                    uri.userInfo == null
                            if (preview != null || external)
                                withLink(
                                    LinkAnnotation.Clickable(
                                        href,
                                        TextLinkStyles(
                                            style =
                                                SpanStyle(
                                                    color = p.accent,
                                                    textDecoration = TextDecoration.Underline,
                                                )
                                        ),
                                    ) {
                                        if (preview != null) onFile(preview)
                                        else runCatching { handler.openUri(href) }
                                    }
                                ) {
                                    append(label)
                                }
                            else append(label)
                        }
                    }
                    i = m.range.last + 1
                }
                append(text.substring(i))
                highlight(term, p)
            }
        }
    Text(
        annotated,
        fontSize = size.sp,
        lineHeight = (size * 1.5).sp,
        fontWeight = weight,
        color = p.ink,
    )
}

@Composable
private fun ChatReplyMarkdown(
    api: NaroApi,
    text: String,
    start: Int,
    end: Int,
    references: List<JSONObject>,
    links: JSONObject?,
    term: String,
    onFile: (String) -> Unit,
) {
    val parts = remember(text, start, end, references) {
        conversationMarkupParts(text.substring(start, end), text.codePointCount(0, start), references)
    }
    parts.forEach { part ->
        key(part.offset) {
            when (part) {
                is ConversationMarkupPart.Markdown -> ChatMarkdown(part.text, links, term, onFile)
                is ConversationMarkupPart.Visualization -> ConversationVisualization(api, part, onFile)
            }
        }
    }
}

@Composable
private fun ChatMarkdown(
    source: String,
    links: JSONObject?,
    term: String,
    onFile: (String) -> Unit,
) {
    val p = NaroTheme.colors
    val blocks = remember(source) { chatBlocks(source) }
    Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
        blocks.forEach { block ->
            when (block) {
                is ChatBlock.P ->
                    SelectionContainer {
                        ChatInline(
                            block.line,
                            links,
                            term,
                            onFile,
                            when (block.level) {
                                1 -> 23
                                2 -> 20
                                3 -> 18
                                else -> 16
                            },
                            if (block.level > 0) FontWeight.SemiBold else FontWeight.Normal,
                        )
                    }
                is ChatBlock.Code ->
                    Column(
                        Modifier.fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(p.soft)
                            .padding(10.dp)
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            ChatLabel(block.lang, 12, true, p.muted, Modifier.weight(1f))
                            ChatCopy(block.text)
                        }
                        SelectionContainer {
                            Text(
                                chatHighlight(block.text, term, p),
                                Modifier.horizontalScroll(rememberScrollState()),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 13.sp,
                                lineHeight = 19.sp,
                                color = p.ink,
                            )
                        }
                    }
                is ChatBlock.Table ->
                    Column(
                        Modifier.horizontalScroll(rememberScrollState())
                            .border(1.dp, p.line, RoundedCornerShape(6.dp))
                    ) {
                        block.rows.forEachIndexed { index, row ->
                            Row(
                                Modifier.background(if (index == 0) p.soft else Color.Transparent)
                            ) {
                                row.forEach { cell ->
                                    Box(Modifier.width(132.dp).padding(7.dp)) {
                                        SelectionContainer {
                                            ChatInline(
                                                cell,
                                                links,
                                                term,
                                                onFile,
                                                14,
                                                if (index == 0) FontWeight.SemiBold
                                                else FontWeight.Normal,
                                            )
                                        }
                                    }
                                }
                            }
                            HorizontalDivider(color = p.line)
                        }
                    }
                ChatBlock.Rule -> HorizontalDivider(color = p.line)
            }
        }
    }
}
