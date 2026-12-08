package chat.bato.naro

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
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
    engine: String = "",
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
        if (engine in chatEngines)
            EngineLogo(engine, Modifier.padding(end = 7.dp), contentDescription = chatEngine(engine))
        Column(Modifier.weight(1f)) {
            ChatLabel(text, 14, selected)
            if (sub.isNotEmpty()) ChatLabel(sub, 12, color = p.muted)
        }
        if (selected) ChatIcon("check", p.accent)
    }
}

@Composable
internal fun ChatModels(s: ChatState) {
    val jobs = rememberCoroutineScope()
    ChatModelPicker(
        s.provider, s.catalog, s.selectedModel, s::chooseProvider,
        onModel = { if (it != null) s.chooseModel(it) },
        onRefresh = { jobs.launch { s.loadCatalog(false) } },
        missing = s.needsModelReselect,
        availableProviders = s.api.activeEngines,
    )
    val efforts = s.choice.availableChatEfforts()
    if (efforts.isNotEmpty()) {
        HorizontalDivider(color = NaroTheme.colors.line)
        ChatEffortControl(efforts, s.effectiveEffort, s::chooseEffort)
    }
}

@Composable
internal fun ChatModelPicker(
    provider: String,
    catalog: JSONObject?,
    selected: String,
    onProvider: (String) -> Unit,
    onModel: (String?) -> Unit,
    onRefresh: () -> Unit,
    automatic: Boolean = false,
    loading: Boolean = false,
    error: String = "",
    missing: String = "",
    availableProviders: List<String> = sidebarProviders,
) {
    val p = NaroTheme.colors
    val models = catalog.availableChatModels()
    Row(verticalAlignment = Alignment.CenterVertically) {
        if (automatic) ChatLabel(tr("引擎"), 13, true, p.muted, Modifier.weight(1f))
        else ChatLabel(tr("模型设置"), 16, true, modifier = Modifier.weight(1f))
        ChatGlyph("refresh", tr("刷新模型"), enabled = !loading, onClick = onRefresh)
    }
    if (!automatic) ChatLabel(tr("引擎"), 13, true, p.muted)
    EngineSegments(provider, providers = availableProviders, onSelect = onProvider)
    if (error.isNotEmpty()) ChatLabel(tr(error), 13, color = p.danger)
    val unavailable = missing.ifBlank {
        selected.takeIf { automatic && catalog != null && models.none { row -> row.s("id") == selected } }.orEmpty()
    }
    if (unavailable.isNotEmpty()) {
        ChatLabel(
            tr("模型「{model}」当前不可用，请重新选择模型。").replace("{model}", unavailable),
            13, color = p.danger,
        )
    }
    if (models.isNotEmpty() || automatic) {
        ChatLabel(tr("模型"), 13, true, p.muted)
        val choices = buildList {
            if (automatic) add("" to tr("自动选择"))
            models.forEach { row ->
                val id = row.s("id")
                add(id to row.s("label").ifBlank { id })
            }
        }
        key(provider) {
            SettingsDropdown(selected, choices, placeholder = tr("选择模型")) { id ->
                onModel(id.takeIf(String::isNotEmpty))
            }
        }
    }
}

@Composable
internal fun ChatPermissions(s: ChatState) {
    val p = NaroTheme.colors
    val scope = rememberCoroutineScope()
    val chosen = s.permission.ifBlank { s.catalog.s("default_permission_mode") }
    ChatLabel(
        tr(if (s.provider == "antigravity") "CLI 执行模式" else "权限"),
        13,
        true,
        p.muted,
        Modifier.padding(horizontal = 4.dp),
    )
    HorizontalDivider(color = p.line, thickness = 1.dp)
    if (s.run.isNotBlank()) {
        Box(
            Modifier.fillMaxWidth()
                .clip(RoundedCornerShape(9.dp))
                .background(p.soft)
                .padding(horizontal = 10.dp, vertical = 8.dp),
        ) {
            ChatLabel(tr("下条开启新回复的消息使用此设置。"), 12, color = p.muted)
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
        if (s.provider != "codex" && s.catalog.s("default_permission_mode").isBlank()) {
            PermissionChoiceRow(
                icon = "permissions",
                label = tr("跟随会话"),
                description = "",
                selected = chosen.isEmpty(),
                highRisk = false,
            ) {
                scope.launch { s.choosePermission("") }
            }
        }
        s.catalog.rows("permission_modes").forEach { opt ->
            val id = opt.s("id")
            val icon = permissionModeIcon(id)
            val desc = opt.s("description")
            PermissionChoiceRow(
                icon = icon,
                label = tr(opt.s("label")),
                description = if (desc.isNotEmpty()) tr(desc) else "",
                selected = chosen == id,
                highRisk = icon == "unlock",
            ) {
                scope.launch { s.choosePermission(id) }
            }
        }
    }
}

private fun permissionModeIcon(mode: String): String =
    when (mode) {
        "",
        "request-approval",
        "manual",
        "default" -> "lock"
        "full-access",
        "bypassPermissions",
        "turbo" -> "unlock"
        "approve-for-me",
        "auto" -> "shield"
        else -> "permissions"
    }

@Composable
private fun PermissionChoiceRow(
    icon: String,
    label: String,
    description: String,
    selected: Boolean,
    highRisk: Boolean,
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    val shape = RoundedCornerShape(11.dp)
    val badgeBg =
        when {
            highRisk && selected -> p.danger.copy(alpha = .14f)
            selected -> p.accent.copy(alpha = .14f)
            else -> p.soft
        }
    val iconColor =
        when {
            highRisk -> p.danger
            selected -> p.accent
            else -> p.muted
        }
    val rowBg =
        when {
            selected && highRisk -> p.dangerSurface
            selected -> p.tint
            else -> Color.Transparent
        }
    val border =
        when {
            selected && highRisk -> BorderStroke(1.dp, p.danger.copy(alpha = .32f))
            selected -> BorderStroke(1.dp, p.tintLine)
            else -> null
        }
    val checkColor = if (highRisk) p.danger else p.accent
    val rowModifier =
        Modifier.fillMaxWidth()
            .clip(shape)
            .background(rowBg)
            .let { if (border != null) it.border(border, shape) else it }
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 9.dp)

    Row(
        rowModifier,
        verticalAlignment = if (description.isEmpty()) Alignment.CenterVertically else Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(
            Modifier.size(28.dp).clip(RoundedCornerShape(8.dp)).background(badgeBg),
            contentAlignment = Alignment.Center,
        ) {
            ChatIcon(icon, iconColor)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ChatLabel(label, 14, selected)
            if (description.isNotEmpty()) ChatLabel(description, 12, color = p.muted)
        }
        if (selected) ChatIcon("check", checkColor)
    }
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
    var path by remember { mutableStateOf(s.cwd) }
    var project by remember { mutableStateOf(s.project) }
    var browse by remember { mutableStateOf(false) }
    var term by remember { mutableStateOf("") }
    var workspace by remember { mutableStateOf(JSONObject()) }
    var error by remember { mutableStateOf("") }
    var loading by remember { mutableStateOf(true) }
    LaunchedEffect(s.api) {
        try {
            workspace = s.api.get("/api/workspace")
        } catch (e: Exception) {
            error = chatFailure(e)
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
        tr("工作目录"),
        dismiss,
        tr("完成", "Done", "完了"),
        {
            s.destination(path.trim(), project)
            dismiss()
        },
    ) {
        ChatLabel(tr("项目或文件夹"), 13, true, p.muted)
        OutlinedTextField(
            path,
            {
                path = it
                project = ""
            },
            modifier = Modifier.fillMaxWidth(),
            label = { Text(tr("电脑上的文件夹路径")) },
            colors = NaroTheme.outlinedTextFieldColors(),
            singleLine = true,
        )
        ChatChoice(tr("浏览电脑文件夹…")) { browse = true }
        OutlinedTextField(
            term,
            { term = it },
            Modifier.fillMaxWidth(),
            singleLine = true,
            label = { Text(tr("搜索")) },
            colors = NaroTheme.outlinedTextFieldColors(),
        )
        if (loading) CircularProgressIndicator(Modifier.size(20.dp))
        if (error.isNotBlank()) ChatLabel(tr(error), 13, color = p.danger)
        val roots = mutableSetOf<String>()
        workspace
            .rows("projects")
            .forEach { item ->
                val primary = item.s("root_path")
                val allRoots =
                    (listOfNotNull(primary.takeIf { it.isNotBlank() }) + item.strings("roots"))
                        .distinct()
                allRoots.forEach { root ->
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
        workspace
            .rows("conversations")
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
internal fun ChatReferencePicker(
    s: ChatState,
    directory: DeviceDirectory?,
    dismiss: () -> Unit,
    choose: (ChatReference) -> Unit,
) {
    val palette = NaroTheme.colors
    val scope = rememberCoroutineScope()
    val devices = directory?.referenceDevices(s.api).orEmpty()
    var address by remember(s.api.address) { mutableStateOf(s.api.address) }
    val sameDevice = address == s.api.address
    val sourceId = PairingLink.parse(address)?.deviceId.orEmpty()
    var search by remember { mutableStateOf("") }
    var rows by remember(address) { mutableStateOf<List<JSONObject>?>(null) }
    var warning by remember(address) { mutableStateOf("") }
    var linking by remember(address) { mutableStateOf(false) }
    val expanded = remember(address) { mutableStateMapOf<String, Boolean>() }
    val term = search.trim()
    val searchExpanded = remember(address, term) { mutableStateMapOf<String, Boolean>() }
    LaunchedEffect(s, address) {
        try {
            val path = "/api/conversation-references"
            rows = (if (sameDevice) s.api.get(path) else requireNotNull(directory).requestReference(address, path).second)
                .rows("items")
        } catch (error: Exception) {
            warning = if (error is NaroHttpError && error.status == 404) {
                "电脑端版本暂不支持引用会话。"
            } else chatFailure(error)
        }
    }
    val options = rows.orEmpty().filter { row ->
        val id = row.s("id")
        id.isNotEmpty() && (!sameDevice || id != s.id) &&
            s.references.none { if (sameDevice) it.id == id else it.deviceId == sourceId && it.conversationId == id } &&
            (row.s("title").contains(term, ignoreCase = true) || row.s("project").contains(term, ignoreCase = true))
    }
    val groups = options.groupBy { it.s("project_id").ifEmpty { it.s("project") } }.entries
        .sortedBy { if (sameDevice && it.key == s.project) 0 else 1 }
    ChatSheet(tr("引用会话"), dismiss) {
        if (devices.size > 1) {
            Row(
                Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                devices.forEach { device ->
                    FilterChip(
                        selected = device.address == address,
                        onClick = { address = device.address },
                        label = { ChatLabel(device.name.ifBlank { tr("设备 {id}").replace("{id}",
                            PairingLink.parse(device.address)?.deviceId.orEmpty().take(6)) }, 13, lines = 1) },
                        enabled = !linking,
                    )
                }
            }
        }
        OutlinedTextField(
            search, { search = it },
            Modifier.fillMaxWidth().testTag("conversation.referenceSearch"),
            label = { Text(tr("搜索会话或项目")) },
            singleLine = true,
        )
        if (warning.isNotEmpty()) ChatLabel(tr(warning), 14, color = palette.danger)
        when {
            linking -> ChatLabel(tr("正在添加会话引用…"), 14, color = palette.muted)
            rows == null && warning.isEmpty() -> ChatLabel(tr("正在加载会话…"), 14, color = palette.muted)
            groups.isEmpty() && warning.isEmpty() -> ChatLabel(tr(if (term.isEmpty()) "没有可引用的会话" else "没有匹配的会话"), 14, color = palette.muted)
            groups.isNotEmpty() -> LazyColumn(Modifier.fillMaxWidth().heightIn(min = 285.dp, max = 415.dp)) {
                groups.forEachIndexed { index, (id, candidates) ->
                    val expansion = if (term.isEmpty()) expanded else searchExpanded
                    val open = expansion[id] ?: (term.isNotEmpty() || index == 0)
                    item(key = "project:$id") {
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp))
                                .clickable { expansion[id] = !open }.padding(horizontal = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            ChatIcon(if (open) "down" else "right", palette.muted)
                            ChatLabel(candidates.first().s("project"), 13, true, modifier = Modifier.weight(1f).padding(horizontal = 8.dp), lines = 1)
                            ChatLabel(candidates.size.toString(), 12, color = palette.muted)
                        }
                    }
                    if (open) items(candidates, key = { "reference:" + it.s("id") }) { row ->
                        val reference = ChatReference.from(row) ?: return@items
                        ChatChoice(reference.title.ifBlank { tr("未命名会话") }, engine = row.s("provider")) {
                            if (sameDevice) {
                                choose(reference)
                            } else if (!linking) {
                                linking = true
                                warning = ""
                                scope.launch {
                                    try {
                                        val destination = s.api.get("/api/conversation-references/context").getString("device_id")
                                        val (_, auth) = requireNotNull(directory).requestReference(address,
                                            "/api/conversation-references/${segmentChat(reference.id)}/grant",
                                            chatJson("destination_device_id" to destination))
                                        val result = s.api.post("/api/conversation-references/link",
                                            chatJson("device_id" to sourceId, "grant" to auth.getString("grant")))
                                        val linked = ChatReference.from(result)
                                            ?: throw java.io.IOException(unavailableConversationReference)
                                        choose(linked)
                                    } catch (error: Exception) {
                                        warning = chatFailure(error)
                                    } finally {
                                        linking = false
                                    }
                                }
                            }
                        }
                    }
                }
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
            colors = NaroTheme.outlinedTextFieldColors(),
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
    var choosingDestination by remember { mutableStateOf(false) }
    var browse by remember { mutableStateOf("") }
    var availableAgents by remember { mutableStateOf(emptyList<JSONObject>()) }
    var agentError by remember { mutableStateOf("") }
    if (choosingDestination) {
        ChatDestination(s) { choosingDestination = false }
        return
    }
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
        if (s.fresh && s.localCreatedAt == 0L) {
            ChatChoice(tr("工作目录"), sub = s.cwd.ifBlank { tr("选择项目或文件夹") }) {
                choosingDestination = true
            }
        }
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
                colors = NaroTheme.outlinedTextFieldColors(),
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
                colors = NaroTheme.outlinedTextFieldColors(),
            )
    }
}

@Composable
internal fun ChatAgents(s: ChatState, agents: List<JSONObject>) {
    ChatLabel(tr("智能体"), 16, true)
    var detail by remember { mutableStateOf<JSONObject?>(null) }
    agents.forEach { a ->
        ChatChoice(a.s("name").ifBlank { a.s("id") }, sub = a.s("status"), engine = a.s("provider")) {
            detail = a
        }
    }
    detail?.let { a ->
        ChatSheet(a.s("name").ifBlank { tr("智能体") }, { detail = null }) {
            listOf("description", "status", "provider", "model", "last_message", "result")
                .forEach { key ->
                    val value = a.s(key)
                    if (value.isNotEmpty()) {
                        if (key == "provider") Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            EngineLogo(value)
                            ChatLabel(chatEngine(value))
                        } else ChatLabel(value)
                    }
                }
        }
    }
}

@Composable
internal fun ChatRunStatus(
    s: ChatState, sendMode: String, show: (String) -> Unit,
    unavailableReferences: Collection<String>, onReference: (ChatReference) -> Unit,
) {
    val snapshot = s.snapshot ?: return
    if (s.run != snapshot.s("id") && snapshot.s("status") == "running") return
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
                    val references = msg.chatReferences()
                    ChatLabel(msg.s("prompt").ifBlank { msg.strings("images").joinToString() })
                    references.forEach { reference ->
                        ChatReferenceLink(reference, reference.id in unavailableReferences) { onReference(reference) }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ChatChip(tr("撤回"), enabled = !s.acting) { scope.launch { s.withdraw(msg) } }
                        if (
                            references.isEmpty() && supportsSteering(msg.s("provider").ifBlank { s.baseProvider }) &&
                            msg.s("provider").ifBlank { s.baseProvider } ==
                                snapshot.s("provider").ifBlank {
                                    snapshot.s("active_provider").ifBlank { s.baseProvider }
                                }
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
                    colors = NaroTheme.outlinedTextFieldColors(),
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
