package chat.bato.naro

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

@Composable
internal fun ChatChoice(
    text: String,
    selected: Boolean = false,
    sub: String = "",
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (selected) p.tint else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(horizontal = 11.dp, vertical = 9.dp)
            .heightIn(min = 25.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            ChatLabel(text, 14, selected)
            if (sub.isNotEmpty()) ChatLabel(sub, 12, color = p.muted)
        }
        if (selected) ChatIcon("check", p.accent)
    }
}

@Composable
internal fun ChatModels(s: ChatState) {
    val p = NaroTheme.colors
    val jobs = rememberCoroutineScope()
    var choose by remember { mutableStateOf(false) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        ChatLabel(tr("模型设置"), 16, true, modifier = Modifier.weight(1f))
        ChatGlyph("refresh", tr("刷新模型")) { jobs.launch { s.loadCatalog(false) } }
    }
    ChatLabel(tr("引擎"), 13, true, p.muted)
    ChatEnginePicker(s.provider, onSelect = s::chooseProvider)
    if (s.models.isNotEmpty()) {
        ChatLabel(tr("模型"), 13, true, p.muted)
        Box {
            Row(
                Modifier.fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(p.tint)
                    .clickable { choose = true }
                    .padding(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ChatLabel(
                    s.choice.s("label").ifBlank { s.selectedModel.ifBlank { tr("选择模型") } },
                    14,
                    true,
                    modifier = Modifier.weight(1f),
                )
                ChatIcon("down", p.accent, 14.dp)
            }
            DropdownMenu(
                choose,
                { choose = false },
                containerColor = p.paper,
                modifier = Modifier.heightIn(max = 360.dp),
            ) {
                s.models.forEach { row ->
                    DropdownMenuItem(
                        text = {
                            ChatLabel(
                                row.s("label").ifBlank { row.s("id") },
                                14,
                                s.selectedModel == row.s("id"),
                            )
                        },
                        onClick = {
                            s.model = row.s("id")
                            s.effort = ""
                            s.fast = null
                            s.saveModel()
                            choose = false
                        },
                    )
                }
            }
        }
    }
    val modes = s.catalog.strings("collaboration_modes")
    if (modes.isNotEmpty()) {
        ChatLabel(tr("协作模式"), 13, true, p.muted)
        Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
            modes.forEach { value ->
                ChatChip(
                    tr(if (value == "plan") "计划模式" else "执行"),
                    value == s.collaboration.ifBlank { "default" },
                ) {
                    s.collaboration = value
                }
            }
        }
    }
    val efforts = s.choice.rows("reasoning_efforts")
    if (efforts.isNotEmpty()) {
        HorizontalDivider(color = p.line)
        Row {
            ChatLabel(tr("思考强度"), 13, true, p.muted, Modifier.weight(1f))
            ChatLabel(
                tr(efforts.firstOrNull { it.s("id") == s.effectiveEffort }.s("label")),
                13,
                true,
                p.accent,
            )
        }
        fun chooseEffort(i: Int) {
            s.effort = efforts[i].s("id")
            s.saveModel()
        }
        if (efforts.size > 1)
            Slider(
                value =
                    efforts
                        .indexOfFirst { it.s("id") == s.effectiveEffort }
                        .coerceAtLeast(0)
                        .toFloat(),
                onValueChange = { chooseEffort(kotlin.math.round(it).toInt()) },
                valueRange = 0f..efforts.lastIndex.toFloat(),
                steps = (efforts.size - 2).coerceAtLeast(0),
            )
        Row {
            efforts.forEachIndexed { i, it ->
                Box(
                    Modifier.weight(1f).clickable { chooseEffort(i) }.padding(vertical = 4.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    ChatLabel(
                        tr(it.s("label").ifBlank { it.s("id") }),
                        12,
                        s.effectiveEffort == it.s("id"),
                        lines = 1,
                    )
                }
            }
        }
    }
}

@Composable
internal fun ChatPermissions(s: ChatState) {
    val p = NaroTheme.colors
    val scope = rememberCoroutineScope()
    val chosen = s.permission.ifBlank { s.catalog.s("default_permission_mode") }
    ChatLabel(tr(if (s.provider == "antigravity") "CLI 执行模式" else "权限"), 16, true)
    if (s.run.isNotBlank()) ChatLabel(tr("下条开启新回复的消息使用此设置。"), 13, color = p.muted)
    if (s.provider != "codex" && s.catalog.s("default_permission_mode").isBlank())
        ChatChoice(tr("跟随会话"), chosen.isEmpty()) { scope.launch { s.choosePermission("") } }
    s.catalog.rows("permission_modes").forEach { opt ->
        ChatChoice(tr(opt.s("label")), chosen == opt.s("id")) {
            scope.launch { s.choosePermission(opt.s("id")) }
        }
    }
    s.catalog
        .rows("permission_modes")
        .firstOrNull { it.s("id") == chosen }
        ?.s("description")
        ?.takeIf { it.isNotEmpty() }
        ?.let { ChatLabel(tr(it), 13, color = p.muted) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatSheet(
    title: String,
    onDismiss: () -> Unit,
    action: String = "",
    onAction: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val p = NaroTheme.colors
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = p.canvas,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        contentColor = p.ink,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 18.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ChatLabel(title, 20, true, modifier = Modifier.weight(1f))
            if (onAction != null)
                TextButton(onClick = onAction) { ChatLabel(action, 15, true, p.accent) }
            else ChatGlyph("close", tr("关闭"), onClick = onDismiss)
        }
        Column(
            Modifier.fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 18.dp, vertical = 12.dp)
                .navigationBarsPadding()
                .imePadding(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            content = content,
        )
    }
}

@Composable
internal fun ChatDestination(s: ChatState, dismiss: () -> Unit) {
    var engine by remember { mutableStateOf(s.provider) }
    var path by remember { mutableStateOf(s.cwd) }
    var project by remember { mutableStateOf(s.project) }
    var browse by remember { mutableStateOf(false) }
    var term by remember { mutableStateOf("") }
    var records by remember { mutableStateOf(emptyList<Pair<String, JSONObject>>()) }
    var error by remember { mutableStateOf("") }
    var loading by remember { mutableStateOf(true) }
    LaunchedEffect(s.api) {
        records = coroutineScope {
            chatEngines
                .map { key ->
                    async {
                        try {
                            key to s.api.get("/api/sessions/$key")
                        } catch (e: Exception) {
                            error = chatFailure(e)
                            key to JSONObject()
                        }
                    }
                }
                .awaitAll()
        }
        loading = false
    }
    if (browse) {
        ChatBrowse(
            s,
            path,
            true,
            { browse = false },
            {
                path = it
                project = ""
                browse = false
            },
        )
        return
    }
    val p = NaroTheme.colors
    ChatSheet(
        tr("新建会话"),
        dismiss,
        tr("完成", "Done", "完了"),
        {
            s.chooseProvider(engine)
            s.destination(path.trim(), project)
            dismiss()
        },
    ) {
        ChatLabel(tr("引擎"), 13, true, p.muted)
        ChatEnginePicker(engine) {
            engine = it
            if (it != "codex") project = ""
        }
        ChatLabel(tr("项目或文件夹"), 13, true, p.muted)
        OutlinedTextField(
            path,
            {
                path = it
                project = ""
            },
            modifier = Modifier.fillMaxWidth(),
            label = { Text(tr("电脑上的文件夹路径")) },
            singleLine = true,
        )
        ChatChoice(tr("浏览电脑文件夹…")) { browse = true }
        OutlinedTextField(
            term,
            { term = it },
            Modifier.fillMaxWidth(),
            singleLine = true,
            label = { Text(tr("搜索")) },
        )
        if (loading) CircularProgressIndicator(Modifier.size(20.dp))
        if (error.isNotBlank()) ChatLabel(tr(error), 13, color = p.danger)
        val roots = mutableSetOf<String>()
        if (engine == "codex")
            records
                .firstOrNull { it.first == "codex" }
                ?.second
                .rows("projects")
                .forEach { item ->
                    item.strings("roots").forEach { root ->
                        roots += root
                        if (
                            term.isBlank() ||
                                root.contains(term, true) ||
                                item.s("name").contains(term, true)
                        )
                            ChatChoice(
                                item.s("name"),
                                project == item.s("id") && path == root,
                                root,
                            ) {
                                path = root
                                project = item.s("id")
                            }
                    }
                }
        records
            .flatMap { it.second.rows("sessions") }
            .map { it.s("cwd") }
            .distinct()
            .filter { it.isNotBlank() && it !in roots && it.contains(term, true) }
            .forEach { root ->
                ChatChoice(chatFolder(root), path == root, root) {
                    path = root
                    project = ""
                }
            }
    }
}

@Composable
private fun ChatBrowse(
    s: ChatState,
    initial: String,
    onlyDirs: Boolean,
    dismiss: () -> Unit,
    onChoose: (String) -> Unit,
) {
    val p = NaroTheme.colors
    var path by remember { mutableStateOf(initial) }
    var res by remember { mutableStateOf<JSONObject?>(null) }
    var hidden by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var term by remember { mutableStateOf("") }
    LaunchedEffect(path, hidden) {
        res = null
        error = ""
        try {
            res =
                s.api.get(
                    "/api/fs/list?only_dirs=$onlyDirs&include_hidden=$hidden&path=${segmentChat(path)}"
                )
        } catch (e: Exception) {
            error = chatFailure(e)
        }
    }
    ChatSheet(tr(if (onlyDirs) "选择电脑上的目录" else "选择电脑上的文件"), dismiss) {
        ChatLabel(res.s("path").ifBlank { path }, 13, color = p.muted)
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            res.s("parent")
                .takeIf { it.isNotBlank() }
                ?.let { parent ->
                    ChatChip(tr("上一级")) {
                        path = parent
                        term = ""
                    }
                }
            ChatChip(tr("隐藏文件"), hidden) { hidden = !hidden }
        }
        if (onlyDirs && res.s("path").isNotBlank())
            ChatChip(tr("选择此文件夹"), true) { onChoose(res.s("path")) }
        OutlinedTextField(
            term,
            { term = it },
            Modifier.fillMaxWidth(),
            singleLine = true,
            label = { Text(tr("搜索")) },
        )
        if (error.isNotBlank()) ChatLabel(tr(error), 13, color = p.danger)
        else if (res == null) CircularProgressIndicator(Modifier.size(20.dp))
        res.rows("entries")
            .filter { it.s("name").contains(term, true) }
            .forEach { item ->
                ChatChoice(
                    item.s("name"),
                    sub = if (item.optBoolean("dir")) tr("文件夹") else "${item.optLong("size")} B",
                ) {
                    if (item.optBoolean("dir")) {
                        path = item.s("path")
                        term = ""
                    } else if (!item.optBoolean("too_large")) onChoose(item.s("path"))
                }
            }
    }
}

@Composable
internal fun ChatSetup(s: ChatState, dismiss: () -> Unit) {
    val p = NaroTheme.colors
    var browse by remember { mutableStateOf("") }
    var availableAgents by remember { mutableStateOf(emptyList<JSONObject>()) }
    var agentError by remember { mutableStateOf("") }
    if (browse.isNotBlank()) {
        ChatBrowse(s, s.cwd, browse == "dir", { browse = "" }) { path ->
            if (browse == "dir")
                s.setupDirectories = (s.setupDirectories + path).distinct().take(16)
            else s.setupFiles = (s.setupFiles + path).distinct().take(16)
            browse = ""
        }
        return
    }
    LaunchedEffect(s.provider, s.cwd) {
        if (s.provider != "codex")
            try {
                availableAgents =
                    s.api.get("/api/agents/${s.provider}?cwd=${segmentChat(s.cwd)}").rows("agents")
            } catch (e: Exception) {
                agentError = chatFailure(e)
            }
    }
    ChatSheet(tr("会话配置"), dismiss, tr("完成", "Done", "完了"), dismiss) {
        listOf(true, false).forEach { dir ->
            ChatLabel(tr(if (dir) "附加目录" else "文件上下文"), 13, true, p.muted)
            (if (dir) s.setupDirectories else s.setupFiles).forEach { path ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ChatLabel(path, 14, modifier = Modifier.weight(1f))
                    ChatGlyph("close", tr("移除")) {
                        if (dir) s.setupDirectories -= path else s.setupFiles -= path
                    }
                }
            }
            ChatChoice(tr(if (dir) "选择电脑上的目录" else "选择电脑上的文件")) {
                browse = if (dir) "dir" else "file"
            }
        }
        if (s.provider != "codex") {
            ChatLabel(tr("Agent 名称"), 13, true, p.muted)
            OutlinedTextField(
                s.setupAgent,
                { s.setupAgent = it },
                Modifier.fillMaxWidth(),
                singleLine = true,
                label = { Text(tr("Agent")) },
            )
            availableAgents.forEach { a ->
                val name = a.s("name")
                ChatChoice(name, s.setupAgent == name) { s.setupAgent = name }
            }
            if (agentError.isNotBlank()) ChatLabel(tr(agentError), 13, color = p.danger)
        }
        if (s.provider == "claude" && s.fresh)
            OutlinedTextField(
                s.worktree,
                { s.worktree = it },
                Modifier.fillMaxWidth(),
                singleLine = true,
                label = { Text(tr("独立 Worktree")) },
            )
    }
}

@Composable
internal fun ChatAgents(s: ChatState, agents: List<JSONObject>) {
    ChatLabel(tr("智能体"), 16, true)
    var detail by remember { mutableStateOf<JSONObject?>(null) }
    agents.forEach { a ->
        ChatChoice(a.s("name").ifBlank { a.s("id") }, sub = a.s("status")) { detail = a }
    }
    detail?.let { a ->
        ChatSheet(a.s("name").ifBlank { tr("智能体") }, { detail = null }) {
            listOf("description", "status", "provider", "model", "last_message", "result")
                .forEach { key -> a.s(key).takeIf { it.isNotEmpty() }?.let { ChatLabel(it) } }
        }
    }
}

@Composable
internal fun ChatRunStatus(s: ChatState, sendMode: String, show: (String) -> Unit) {
    val snapshot = s.snapshot ?: return
    val p = NaroTheme.colors
    val scope = rememberCoroutineScope()
    val active = s.run.isNotBlank() && snapshot.s("status") == "running"
    val error = snapshot.s("error")
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        val baseElapsed = snapshot.optLong("turn_elapsed_ms", -1)
        var sec by remember(active, baseElapsed) { mutableLongStateOf(baseElapsed / 1000L) }
        LaunchedEffect(active, baseElapsed) {
            while (active && baseElapsed >= 0) {
                delay(1000)
                sec++
            }
        }
        if (active || baseElapsed >= 0 || snapshot.s("status") == "stopped")
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                if (active) CircularProgressIndicator(Modifier.size(13.dp), strokeWidth = 1.5.dp)
                ChatLabel(
                    if (active) tr(snapshot.s("activity").ifBlank { "正在回复" })
                    else if (snapshot.s("status") == "stopped") tr("已停止") else tr("已完成"),
                    13,
                    color = p.muted,
                )
                if (baseElapsed >= 0)
                    ChatLabel(
                        "${sec/60}:${(sec%60).toString().padStart(2,'0')}",
                        12,
                        color = p.muted,
                    )
            }
        if (error.isNotBlank()) SelectionContainer { ChatLabel(tr(error), 13, color = p.danger) }
        snapshot.optJSONObject("approval")?.let { approval ->
            Column(
                Modifier.fillMaxWidth()
                    .background(p.tint, RoundedCornerShape(16.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                ChatLabel(tr(approval.s("title").ifBlank { "确认操作" }), 16, true)
                ChatChoice(tr("查看审批详情"), sub = approval.s("details").take(180)) { show("approval") }
                val choices = approval.rows("options")
                fun decide(key: String, value: Any) {
                    scope.launch {
                        s.action {
                            s.api.post(
                                "/api/runs/${segmentChat(s.run)}/approval",
                                chatJson("approval_id" to approval.s("id"), key to value),
                            )
                        }
                    }
                }
                if (choices.isEmpty())
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ChatChip(tr("允许一次"), true, !s.acting) { decide("allow", true) }
                        ChatChip(tr("拒绝"), enabled = !s.acting) { decide("allow", false) }
                    }
                else
                    choices.forEach { option ->
                        ChatChip(
                            tr(option.s("label")),
                            option.s("kind") == "allow_once",
                            !s.acting,
                        ) {
                            decide("option_id", option.s("id"))
                        }
                    }
            }
        }
        s.question?.let { ChatChip(tr("回答问题"), true) { show("question") } }
        val queue =
            snapshot.rows("follow_ups").filter {
                it.s("mode") == "queue" && it.s("delivery") == "pending"
            }
        if (queue.isNotEmpty())
            Column(
                Modifier.fillMaxWidth()
                    .border(1.dp, p.line, RoundedCornerShape(20.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                ChatLabel(tr("发送队列"), 15, true)
                queue.forEach { msg ->
                    ChatLabel(msg.s("prompt").ifBlank { msg.strings("images").joinToString() })
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ChatChip(tr("撤回"), enabled = !s.acting) { scope.launch { s.withdraw(msg) } }
                        if (
                            msg.s("provider").ifBlank { s.baseProvider } ==
                                snapshot.s("active_provider").ifBlank { s.baseProvider }
                        )
                            ChatChip(tr("引导会话"), enabled = !s.acting) {
                                scope.launch {
                                    s.action {
                                        s.api.post(
                                            "/api/runs/${segmentChat(s.run)}/messages/${segmentChat(msg.s("id"))}/steer"
                                        )
                                    }
                                }
                            }
                    }
                }
            }
    }
}

@Composable
internal fun ChatApprovalDetails(s: ChatState, dismiss: () -> Unit) {
    val approval = s.snapshot?.optJSONObject("approval")
    ChatSheet(tr("审批详情"), dismiss) {
        SelectionContainer {
            Column {
                ChatLabel(tr(approval.s("title")), 17, true)
                ChatLabel(approval.s("details"), 14)
            }
        }
    }
}

@Composable
internal fun ChatQuestion(s: ChatState, dismiss: () -> Unit) {
    val q = s.question
    if (q == null) {
        LaunchedEffect(Unit) { dismiss() }
        return
    }
    val scope = rememberCoroutineScope()
    val questions = q.rows("questions")
    val answers = s.questionChoices
    val custom = s.questionCustom
    var error by remember { mutableStateOf("") }
    val p = NaroTheme.colors
    ChatSheet(tr("回答问题"), dismiss) {
        questions.forEach { item ->
            val id = item.s("id")
            ChatLabel(item.s("header").ifBlank { item.s("text") }, 16, true)
            if (item.s("header").isNotEmpty() && item.s("text") != item.s("header"))
                ChatLabel(item.s("text"), 14)
            item.rows("options").forEach { opt ->
                val label = opt.s("label")
                val selected = answers[id].orEmpty()
                ChatChoice(label, label in selected, opt.s("description")) {
                    if (item.optBoolean("multiple"))
                        answers[id] = if (label in selected) selected - label else selected + label
                    else {
                        answers[id] = listOf(label)
                        custom.remove(id)
                    }
                }
            }
            if (item.optBoolean("allow_custom"))
                OutlinedTextField(
                    custom[id].orEmpty(),
                    {
                        custom[id] = it
                        if (!item.optBoolean("multiple") && it.isNotBlank()) answers.remove(id)
                    },
                    Modifier.fillMaxWidth(),
                    label = { Text(tr("自定义答案")) },
                    visualTransformation =
                        if (item.optBoolean("secret")) PasswordVisualTransformation()
                        else VisualTransformation.None,
                )
        }
        if (error.isNotBlank()) ChatLabel(tr(error), 13, color = p.danger)
        ChatChip(
            tr("提交回答"),
            true,
            !s.acting &&
                questions.all {
                    answers[it.s("id")].orEmpty().isNotEmpty() ||
                        custom[it.s("id")].orEmpty().isNotBlank()
                },
        ) {
            scope.launch {
                s.acting = true
                try {
                    val payload = JSONObject()
                    questions.forEach { v ->
                        val id = v.s("id")
                        payload.put(
                            id,
                            JSONArray(
                                answers[id].orEmpty() +
                                    listOfNotNull(custom[id]?.trim()?.takeIf { it.isNotEmpty() })
                            ),
                        )
                    }
                    s.api.post(
                        "/api/runs/${segmentChat(s.run)}/answer",
                        chatJson("question_id" to q.s("id"), "answers" to payload),
                    )
                    s.submittedQuestion = q.s("id")
                    dismiss()
                } catch (e: Exception) {
                    error = chatFailure(e)
                } finally {
                    s.acting = false
                }
            }
        }
    }
}
