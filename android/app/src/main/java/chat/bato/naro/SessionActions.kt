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
    Archive("归档"),
    Unarchive("恢复归档"),
    Delete("删除会话"),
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
    val items = listOf(
        SessionCommand.Context,
        SessionCommand.Rename,
        if (target.archived) SessionCommand.Unarchive else SessionCommand.Archive,
        SessionCommand.Delete,
    )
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
    val base = "/api/conversations/${Uri.encode(target.id)}"
    var context by remember { mutableStateOf(contextUsage) }
    var pending by remember { mutableStateOf(false) }
    var issue by remember { mutableStateOf("") }
    var name by remember { mutableStateOf(if (kind == SessionCommand.Rename) target.title else "") }
    val canAct = !busy && !pending
    val inventory = LocalSessionInventory.current
    fun submit(
        op: suspend () -> Unit,
        done: () -> Unit = { close() },
    ) {
        if (!canAct) return
        pending = true
        issue = ""
        scope.launch {
            try {
                op()
                done()
                inventory?.load(true)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (e.toolAccessDenied) {
                    context = null
                    name = ""
                }
                issue = e.localizedMessage.orEmpty()
            } finally {
                pending = false
            }
        }
    }
    LaunchedEffect(api, target.id, kind) {
        if (kind != SessionCommand.Context || context != null) return@LaunchedEffect
        pending = true
        try {
            val transcript = api.get(base)
            context =
                transcript
                    .optJSONObject("transcript")
                    .toolObjects("messages")
                    .asReversed()
                    .firstNotNullOfOrNull {
                        it.optJSONObject("work")?.optJSONObject("context")
                    }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e.toolAccessDenied) context = null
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
                if (target.provider != "antigravity")
                    ToolAction(tr("压缩上下文"), canAct) {
                        close()
                        onCommand("/compact")
                    }
            }
            SessionCommand.Rename -> {
                ToolInput(name, { name = it.take(150) }, tr("会话名称"))
                ToolAction(tr("保存"), canAct && name.isNotBlank()) {
                    val trimmed = name.trim()
                    submit({ api.patch(base, toolJson("title" to trimmed)) }) {
                        close()
                        onSelect(target.copy(title = trimmed))
                    }
                }
            }
            SessionCommand.Archive,
            SessionCommand.Unarchive -> {
                val archive = kind == SessionCommand.Archive
                ToolLabel(tr(if (archive) "归档后可从侧栏的全文搜索中找到并恢复。" else "恢复后，此会话将重新出现在历史列表中。"))
                ToolAction(tr(kind.title), canAct) {
                    submit({ api.patch(base, toolJson("archived" to archive)) }) {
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
            SessionCommand.Delete -> {
                ToolLabel(tr("仅从 Naro 中移除该会话记录，不会删除电脑上的项目代码或 CLI 原始记录。"))
                ToolAction(tr("删除会话"), canAct, true) {
                    submit({ api.delete(base) }) {
                        close()
                        onSelect(
                            ConversationTarget(
                                target.provider,
                                "",
                                target.directory,
                                projectId = target.projectId,
                            )
                        )
                    }
                }
            }
        }
    }
}
