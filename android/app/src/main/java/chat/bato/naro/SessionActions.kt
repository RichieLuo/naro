package chat.bato.naro

import android.net.Uri
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private enum class SessionCommand(val title: String) {
    Context("上下文用量"),
    Rename("重命名"),
    Fork("创建分支"),
    Goal("目标"),
    Review("审查改动"),
    Archive("归档"),
    Unarchive("恢复归档"),
    Rewind("回退文件"),
    Extensions("MCP 与扩展"),
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SessionActionMenu(
    api: NaroApi,
    target: ConversationTarget,
    busy: Boolean,
    onSelect: (ConversationTarget?) -> Unit,
    onCommand: (String) -> Unit,
    onSetup: () -> Unit,
    onWorkspace: () -> Unit,
    contextUsage: JSONObject? = null,
) {
    val p = NaroTheme.colors
    val unavailable = busy || LocalSessionInventory.current?.isNativeBusy(target) == true
    var open by remember(api, target.id) { mutableStateOf(false) }
    var action by remember(api, target.id) { mutableStateOf<SessionCommand?>(null) }
    val items = buildList {
        add(SessionCommand.Context)
        if (target.provider in listOf("codex", "claude")) {
            add(SessionCommand.Rename)
            add(SessionCommand.Fork)
        }
        when (target.provider) {
            "codex" -> {
                add(SessionCommand.Goal)
                add(SessionCommand.Review)
                add(if (target.archived) SessionCommand.Unarchive else SessionCommand.Archive)
            }
            "claude" -> add(SessionCommand.Rewind)
        }
    }
    ToolButton("more", tr("更多会话操作"), { open = true }, filled = true)
    if (open)
        ModalBottomSheet(
            onDismissRequest = { open = false },
            containerColor = p.paper,
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        ) {
            Column(
                Modifier.fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 16.dp)
            ) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        tr("会话操作"),
                        Modifier.weight(1f),
                        fontSize = 20.sp,
                        fontWeight = FontWeight.Bold,
                    )
                    ToolButton("close", tr("关闭"), { open = false }, filled = true)
                }
                for (item in items) SessionActionRow(
                    tr(item.title),
                    !unavailable || item == SessionCommand.Context,
                ) {
                    open = false
                    action = item
                }
                SessionActionRow(tr("会话设置"), !unavailable) {
                    open = false
                    onSetup()
                }
                HorizontalDivider(color = p.line)
                ToolLabel(tr("高级操作"))
                if (target.provider != "antigravity")
                    SessionActionRow(tr(SessionCommand.Extensions.title), !unavailable) {
                        open = false
                        action = SessionCommand.Extensions
                    }
                SessionActionRow(tr("工作目录"), true) {
                    open = false
                    onWorkspace()
                }
                if (unavailable) ToolLabel(tr("运行结束后可用"))
            }
        }
    action?.let { kind ->
        ModalBottomSheet(
            onDismissRequest = { action = null },
            containerColor = p.paper,
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        ) {
            SessionActionSheet(
                api,
                target,
                kind,
                unavailable,
                onSelect,
                onCommand,
                { action = null },
                contextUsage,
            )
        }
    }
}

@Composable
private fun SessionActionRow(title: String, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .clickable(enabled = enabled, onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            title,
            Modifier.weight(1f),
            color = if (enabled) NaroTheme.colors.ink else NaroTheme.colors.muted,
        )
        ToolIcon("right", NaroTheme.colors.muted, 12.dp)
    }
}

@Composable
private fun SessionActionSheet(
    api: NaroApi,
    target: ConversationTarget,
    kind: SessionCommand,
    busy: Boolean,
    onSelect: (ConversationTarget?) -> Unit,
    onCommand: (String) -> Unit,
    close: () -> Unit,
    contextUsage: JSONObject?,
) {
    val p = NaroTheme.colors
    val scope = rememberCoroutineScope()
    val browser = LocalUriHandler.current
    val base = "/api/sessions/${Uri.encode(target.provider)}/${Uri.encode(target.id)}"
    var result by remember { mutableStateOf<JSONObject?>(null) }
    var context by remember { mutableStateOf(contextUsage) }
    var pending by remember { mutableStateOf(false) }
    var issue by remember { mutableStateOf("") }
    var name by remember { mutableStateOf(if (kind == SessionCommand.Rename) target.title else "") }
    var budget by remember { mutableStateOf("") }
    var checkpoint by remember { mutableStateOf("") }
    var preview by remember { mutableStateOf<JSONObject?>(null) }
    var reviewBranch by remember { mutableStateOf(false) }
    val canAct = !busy && !pending
    val invalidFork = tr("引擎未返回新会话，请刷新历史确认。")
    fun submit(
        method: String,
        body: JSONObject = JSONObject(),
        done: (JSONObject) -> Unit = { close() },
    ) {
        if (!canAct) return
        pending = true
        issue = ""
        scope.launch {
            try {
                val reply = api.post("$base/actions", body.put("action", method))
                done(reply)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (e.toolAccessDenied) {
                    result = null
                    context = null
                    preview = null
                    name = ""
                    budget = ""
                    checkpoint = ""
                }
                issue = e.localizedMessage.orEmpty()
            } finally {
                pending = false
            }
        }
    }
    var reload by remember { mutableIntStateOf(0) }
    LaunchedEffect(api, target.id, kind, reload) {
        pending = true
        try {
            when (kind) {
                SessionCommand.Context ->
                    if (context == null) {
                        val transcript = api.get(base)
                        context =
                            transcript
                                .optJSONObject("transcript")
                                .toolObjects("messages")
                                .asReversed()
                                .firstNotNullOfOrNull {
                                    it.optJSONObject("work")?.optJSONObject("context")
                                }
                    }
                SessionCommand.Goal -> {
                    result = api.post("$base/actions", toolJson("action" to "goal_get"))
                    val goal = result?.optJSONObject("goal")
                    name = goal.toolString("objective")
                    budget = goal.toolString("tokenBudget")
                }
                SessionCommand.Extensions -> {
                    result =
                        api.post(
                            "$base/actions",
                            toolJson(
                                "action" to
                                    if (target.provider == "codex") "extensions" else "mcp_status"
                            ),
                        )
                }
                SessionCommand.Rewind -> {
                    result = api.get(base)
                }
                else -> Unit
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e.toolAccessDenied) {
                result = null
                context = null
                preview = null
            }
            issue = e.localizedMessage.orEmpty()
        } finally {
            pending = false
        }
    }
    Column(
        Modifier.fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp)
            .padding(bottom = 20.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                tr(kind.title),
                Modifier.weight(1f),
                fontSize = 19.sp,
                fontWeight = FontWeight.SemiBold,
            )
            if (pending) CircularProgressIndicator(Modifier.size(19.dp), strokeWidth = 2.dp)
            ToolButton("close", tr("关闭"), close, filled = true)
        }
        if (issue.isNotEmpty()) Text(issue, color = p.danger)
        when (kind) {
            SessionCommand.Context -> {
                for ((field, label) in
                    listOf("used" to "已用", "limit" to "上限", "remaining" to "剩余")) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        ToolLabel(tr(label))
                        Text(context.toolString(field).ifBlank { tr("引擎未报告") })
                    }
                }
                if (target.provider == "claude")
                    ToolAction(tr("刷新上下文"), canAct) {
                        submit("context") { res ->
                            val used = res.optLong("totalTokens")
                            val limit = res.optLong("maxTokens")
                            context =
                                toolJson(
                                    "used" to if (res.isNull("totalTokens")) null else used,
                                    "limit" to if (res.isNull("maxTokens")) null else limit,
                                    "remaining" to
                                        if (res.isNull("maxTokens") || res.isNull("totalTokens"))
                                            null
                                        else (limit - used).coerceAtLeast(0),
                                )
                        }
                    }
                if (target.provider != "antigravity")
                    ToolAction(tr("压缩上下文"), canAct) {
                        close()
                        onCommand("/compact")
                    }
            }
            SessionCommand.Rename -> {
                ToolInput(name, { name = it.take(150) }, tr("会话名称"))
                ToolAction(tr("保存"), canAct && name.isNotBlank()) {
                    submit("rename", toolJson("name" to name.trim())) {
                        close()
                        onSelect(target.copy(title = name.trim()))
                    }
                }
            }
            SessionCommand.Fork -> {
                ToolLabel(
                    tr(
                        "从当前记录创建独立会话。",
                        "Start a separate session from this history.",
                        "現在の履歴から別のセッションを作成します。",
                    )
                )
                val title = tr("会话分支")
                ToolAction(tr("创建分支"), canAct) {
                    submit("fork") { reply ->
                        val id = reply.toolString("session_id")
                        if (id.isBlank()) issue = invalidFork
                        else {
                            close()
                            onSelect(
                                target.copy(
                                    id = id,
                                    liveId = "",
                                    title = title,
                                    archived = false,
                                    turnId = "",
                                    searchTerm = "",
                                )
                            )
                        }
                    }
                }
            }
            SessionCommand.Archive,
            SessionCommand.Unarchive -> {
                val archive = kind == SessionCommand.Archive
                ToolLabel(tr(if (archive) "归档后可从侧栏的 Codex 搜索中找到并恢复。" else "恢复后，此会话将重新出现在历史列表中。"))
                ToolAction(tr(kind.title), canAct) {
                    submit(if (archive) "archive" else "unarchive") {
                        close()
                        onSelect(
                            if (archive)
                                ConversationTarget(
                                    target.provider,
                                    "",
                                    target.directory,
                                    projectId = target.projectId,
                                )
                            else target.copy(archived = false)
                        )
                    }
                }
            }
            SessionCommand.Goal -> {
                ToolInput(name, { name = it }, tr("说明希望达成的结果"), true)
                ToolInput(budget, { budget = it.filter(Char::isDigit) }, tr("Token 预算"))
                val goal = result?.optJSONObject("goal")
                if (goal != null) ToolLabel(tr("目标状态") + "  " + tr(goal.toolString("status")))
                ToolAction(
                    tr("保存目标"),
                    canAct &&
                        name.isNotBlank() &&
                        (budget.isEmpty() || (budget.toIntOrNull() ?: 0) > 0),
                ) {
                    submit(
                        "goal_set",
                        toolJson("objective" to name.trim(), "token_budget" to budget.toIntOrNull()),
                    )
                }
                if (goal != null) ToolAction(tr("清除目标"), canAct, true) { submit("goal_clear") }
            }
            SessionCommand.Review -> {
                ToolSegments(listOf(tr("未提交的改动"), tr("指定分支")), if (reviewBranch) 1 else 0) {
                    reviewBranch = it == 1
                }
                if (reviewBranch) ToolInput(name, { name = it }, tr("分支名称"))
                ToolAction(tr("审查改动"), canAct && (!reviewBranch || name.isNotBlank())) {
                    close()
                    onCommand(if (reviewBranch) "/review " + name.trim() else "/review")
                }
                ToolLabel(tr("返回输入框确认发送"))
            }
            SessionCommand.Rewind -> {
                val turns =
                    result?.optJSONObject("transcript").toolObjects("messages").filter {
                        it.toolString("role") == "user" &&
                            runCatching { UUID.fromString(it.toolString("turn_id")) }.isSuccess
                    }
                if (turns.isEmpty()) ToolLabel(tr("暂无可回退的用户消息"))
                for ((i, turn) in turns.withIndex()) {
                    val id = turn.toolString("turn_id")
                    ToolAction(
                        (if (checkpoint == id) "✓ " else "") +
                            (i + 1) +
                            ". " +
                            turn.toolString("text").take(90),
                        canAct,
                    ) {
                        checkpoint = id
                        preview = null
                    }
                }
                val noCheckpoint = tr("这条消息没有可用的文件检查点。")
                if (preview == null)
                    ToolAction(tr("预览文件回退"), canAct && checkpoint.isNotBlank()) {
                        submit("checkpoint_preview", toolJson("message_id" to checkpoint)) {
                            if (it.optBoolean("canRewind")) preview = it else issue = noCheckpoint
                        }
                    }
                else {
                    preview.toolStrings("filesChanged").forEach { ToolLabel(it) }
                    ToolAction(tr("确认文件回退"), canAct, true) {
                        submit("checkpoint_rewind", toolJson("message_id" to checkpoint)) {
                            close()
                            onSelect(target)
                        }
                    }
                }
            }
            SessionCommand.Extensions -> {
                val mcp =
                    result
                        ?.optJSONObject("mcp")
                        .toolObjects("data")
                        .ifEmpty { result.toolObjects("data") }
                        .ifEmpty { result.toolObjects("mcpServers") }
                if (mcp.isEmpty()) ToolLabel(tr("当前引擎未报告可读条目"))
                for (server in mcp) {
                    val id = server.toolString("name").ifBlank { server.toolString("serverName") }
                    Text(id, fontWeight = FontWeight.SemiBold)
                    ToolLabel(
                        tr(
                            server.toolString("runtimeStatus").ifBlank {
                                server.toolString("status")
                            }
                        )
                    )
                    val tools =
                        server.toolObjects("tools").map { it.toolString("name") } +
                            server.toolStrings("tools") +
                            (server
                                .optJSONObject("tools")
                                ?.keys()
                                ?.asSequence()
                                ?.toList()
                                .orEmpty())
                    if (tools.isNotEmpty()) {
                        var expanded by remember(server) { mutableStateOf(false) }
                        ToolAction(
                            tr("已加载 {count} 个工具").replace("{count}", tools.size.toString())
                        ) {
                            expanded = !expanded
                        }
                        if (expanded) ToolLabel(tools.joinToString(" · "))
                    }
                    if (
                        target.provider == "codex" &&
                            server.toolString("authStatus") in
                                listOf("unauthenticated", "notLoggedIn")
                    ) {
                        val invalidUrl = tr("引擎未返回授权地址")
                        ToolAction(tr("MCP 授权"), canAct) {
                            submit("mcp_authorize", toolJson("name" to id)) {
                                val uri = Uri.parse(it.toolString("authorizationUrl"))
                                if (
                                    uri.scheme in listOf("http", "https") &&
                                        !uri.host.isNullOrBlank()
                                )
                                    browser.openUri(uri.toString())
                                else issue = invalidUrl
                            }
                        }
                    }
                }
                for (key in listOf("hooks", "plugins", "apps")) if (
                    result?.has(key) == true || result?.has(key + "_error") == true
                ) {
                    Text(key.replaceFirstChar { it.uppercase() }, fontWeight = FontWeight.SemiBold)
                    val data = result?.optJSONObject(key)
                    val entries =
                        when (key) {
                            "hooks" -> data.toolObjects("data").flatMap { it.toolObjects("hooks") }
                            "plugins" ->
                                data.toolObjects("marketplaces").flatMap {
                                    it.toolObjects("plugins")
                                }
                            else -> data.toolObjects("data").ifEmpty { data.toolObjects("apps") }
                        }
                    if (entries.isEmpty())
                        ToolLabel(result.toolString(key + "_error").ifBlank { tr("未报告已加载条目") })
                    entries.forEach {
                        ToolLabel(
                            it.toolString("name")
                                .ifBlank { it.toolString("displayName") }
                                .ifBlank { it.toolString("eventName") }
                        )
                    }
                }
                if (target.provider == "codex")
                    ToolAction(tr("重新加载 MCP"), canAct) { submit("mcp_reconnect") { reload++ } }
            }
        }
    }
}
