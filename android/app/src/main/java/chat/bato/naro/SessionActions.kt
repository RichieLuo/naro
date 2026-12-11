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
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private enum class SessionCommand(val title: String, val icon: String) {
    Context("上下文用量", "gauge"),
    Rename("重命名", "pencil"),
    Archive("归档", "archive"),
    Unarchive("恢复归档", "unarchive"),
    Delete("删除会话", "trash");

    companion object {
        fun management(archived: Boolean) = listOf(Rename, if (archived) Unarchive else Archive, Delete)
    }
}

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
    onTeamTakeover: (() -> Unit)? = null,
) {
    val focus = LocalFocusManager.current
    var open by remember(api, target.id) { mutableStateOf(false) }
    ConversationToolbarButton("more", tr("更多会话操作"), active = open) {
        focus.clearFocus()
        open = true
    }
    if (open) {
        SessionActionPopup(
            api, target, busy,
            onMutation = { updated -> onSelect(sessionAfterAction(target, updated)) },
            close = { open = false },
            onCommand = onCommand,
            onSetup = onSetup,
            onWorkspace = onWorkspace,
            contextUsage = contextUsage,
            onTeamTakeover = onTeamTakeover,
        )
    }
}

internal fun sessionAfterAction(current: ConversationTarget, updated: ConversationTarget?): ConversationTarget =
    if (updated == null || updated.archived && !current.archived) {
        ConversationTarget(current.provider, "", current.directory, projectId = current.projectId)
    } else current.copy(title = updated.title, archived = updated.archived)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SessionActionPopup(
    api: NaroApi,
    target: ConversationTarget,
    busy: Boolean,
    onMutation: (ConversationTarget?) -> Unit,
    close: () -> Unit,
    pin: Pair<String, () -> Unit>? = null,
    onCommand: ((String) -> Unit)? = null,
    onSetup: (() -> Unit)? = null,
    onWorkspace: (() -> Unit)? = null,
    contextUsage: JSONObject? = null,
    onTeamTakeover: (() -> Unit)? = null,
) {
    val p = NaroTheme.colors
    val inventory = LocalSessionInventory.current
    val unavailable = busy || inventory?.isNativeBusy(target) == true
    val scope = rememberCoroutineScope()
    val endpoint = "/api/conversations/${Uri.encode(target.id)}"
    var action by remember(api, target.id) { mutableStateOf<SessionCommand?>(null) }
    var mutating by remember { mutableStateOf(false) }
    var issue by remember { mutableStateOf("") }
    val dismiss = { if (!mutating) close() }

    fun submit(updated: ConversationTarget?, body: JSONObject? = null) {
        if (unavailable || mutating) return
        issue = ""
        mutating = true
        scope.launch {
            try {
                val response = if (body == null) api.delete(endpoint) else api.patch(endpoint, body)
                val row = updated?.let {
                    SideSession.from(response)
                        ?: inventory?.session(target.provider, target.id)?.copy(target = it)
                        ?: SideSession(it)
                }
                inventory?.applySessionChange(target.id, row)
                close()
                onMutation(row?.target)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                issue = e.localizedMessage ?: "操作失败"
            } finally {
                mutating = false
            }
        }
    }

    val kind = action
    if (kind == SessionCommand.Rename) {
        var name by remember { mutableStateOf(target.title) }
        val label = tr("会话名称")
        AlertDialog(
            onDismissRequest = dismiss,
            title = { Text(tr("重命名")) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it.take(150) },
                        modifier = Modifier.fillMaxWidth().semantics { contentDescription = label },
                        enabled = !mutating,
                        label = { Text(label) },
                        singleLine = true,
                        colors = NaroTheme.outlinedTextFieldColors(),
                    )
                    if (issue.isNotEmpty()) Text(tr(issue), color = p.danger)
                }
            },
            dismissButton = {
                TextButton(onClick = dismiss, enabled = !mutating) { Text(tr("取消")) }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val title = name.trim()
                        submit(target.copy(title = title), toolJson("title" to title))
                    },
                    enabled = !mutating && !unavailable && name.isNotBlank(),
                ) { Text(tr(if (mutating) "正在处理…" else "保存")) }
            },
        )
        return
    }
    if (kind == SessionCommand.Delete) {
        val title = target.title.ifBlank { tr("未命名会话") }
        AlertDialog(
            onDismissRequest = dismiss,
            title = { Text(tr("删除会话")) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(tr("「{title}」将从 Naro 中删除。").replace("{title}", title))
                    if (issue.isNotEmpty()) Text(tr(issue), color = p.danger)
                }
            },
            dismissButton = {
                TextButton(onClick = dismiss, enabled = !mutating) { Text(tr("取消")) }
            },
            confirmButton = {
                TextButton(onClick = { submit(null) }, enabled = !mutating && !unavailable) {
                    Text(tr(if (mutating) "正在处理…" else "确认删除"), color = if (mutating) p.muted else p.danger)
                }
            },
        )
        return
    }
    if (kind == SessionCommand.Archive || kind == SessionCommand.Unarchive) {
        if (issue.isNotEmpty()) {
            AlertDialog(
                onDismissRequest = close,
                title = { Text(tr("操作失败")) },
                text = { Text(tr(issue)) },
                confirmButton = { TextButton(onClick = close) { Text(tr("关闭")) } },
            )
        }
        return
    }
    ModalBottomSheet(
        onDismissRequest = dismiss,
        containerColor = p.paper,
        contentColor = p.ink,
        scrimColor = p.backdrop,
        sheetState = rememberModalBottomSheetState(
            skipPartiallyExpanded = true,
            confirmValueChange = { it != SheetValue.Hidden || !mutating },
        ),
    ) {
        if (kind == null) {
            SessionMenuContent(
                items = listOfNotNull(SessionCommand.Context.takeIf { onCommand != null }) +
                    SessionCommand.management(target.archived),
                unavailable = unavailable,
                onAction = { selected ->
                    if (selected == SessionCommand.Context || !unavailable) {
                        action = selected
                        if (selected == SessionCommand.Archive || selected == SessionCommand.Unarchive) {
                            val archived = selected == SessionCommand.Archive
                            submit(target.copy(archived = archived), toolJson("archived" to archived))
                        }
                    }
                },
                onSetup = onSetup,
                onWorkspace = onWorkspace,
                pin = pin,
                onTeamTakeover = onTeamTakeover,
                close = close,
            )
        } else {
            SessionContextSheet(
                api, target, unavailable,
                onCommand = onCommand ?: {}, close = dismiss, contextUsage = contextUsage,
            )
        }
    }
}

@Composable
private fun SessionMenuContent(
    items: List<SessionCommand>,
    unavailable: Boolean,
    onAction: (SessionCommand) -> Unit,
    onSetup: (() -> Unit)?,
    onWorkspace: (() -> Unit)?,
    pin: Pair<String, () -> Unit>?,
    onTeamTakeover: (() -> Unit)?,
    close: () -> Unit,
) {
    val p = NaroTheme.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 12.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                tr("会话"),
                Modifier.weight(1f).padding(start = 12.dp).semantics { heading() },
                color = p.muted,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold,
            )
            ToolButton("close", tr("关闭"), close, filled = true)
        }
        Column(
            Modifier.verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            for (item in items) SessionActionRow(
                tr(item.title),
                item.icon,
                !unavailable || item == SessionCommand.Context,
            ) { onAction(item) }
            pin?.let { (label, toggle) ->
                SessionActionRow(label, "pin", true) {
                    close()
                    toggle()
                }
            }
            if (onTeamTakeover != null) SessionActionRow(
                tr("团队接管", "Team takeover", "チームに引き継ぐ"), "team", !unavailable,
            ) {
                close()
                onTeamTakeover()
            }
            if (onSetup != null) SessionActionRow(tr("本轮设置"), "settings", !unavailable) {
                close()
                onSetup()
            }
            if (onWorkspace != null) {
                Column(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(top = 4.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    HorizontalDivider(color = p.line)
                    Text(
                        tr("高级操作"),
                        Modifier.semantics { heading() },
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = p.muted,
                    )
                }
                SessionActionRow(tr("工作目录"), "folder", true) {
                    close()
                    onWorkspace()
                }
            }
            if (unavailable) Text(
                tr("运行结束后可用"),
                Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                color = p.muted,
                fontSize = 13.sp,
            )
        }
    }
}

@Composable
private fun SessionActionRow(title: String, icon: String, enabled: Boolean, onClick: () -> Unit) {
    val p = NaroTheme.colors
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = 12.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(22.dp), contentAlignment = Alignment.Center) {
            if (icon == "pin") SidebarPinIcon(p.accent)
            else ToolIcon(icon, if (enabled) p.accent else p.muted, 18.dp)
        }
        Text(
            title,
            Modifier.weight(1f),
            color = if (enabled) p.ink else p.muted,
            fontSize = 15.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

@Composable
private fun SessionContextSheet(
    api: NaroApi,
    target: ConversationTarget,
    busy: Boolean,
    onCommand: (String) -> Unit,
    close: () -> Unit,
    contextUsage: JSONObject?,
) {
    val p = NaroTheme.colors
    val base = "/api/conversations/${Uri.encode(target.id)}"
    var context by remember { mutableStateOf(contextUsage) }
    var loadingContext by remember { mutableStateOf(false) }
    var contextIssue by remember { mutableStateOf("") }
    LaunchedEffect(api, target.id) {
        if (context != null) return@LaunchedEffect
        loadingContext = true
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
            contextIssue = e.localizedMessage.orEmpty()
        } finally {
            loadingContext = false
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
                tr(SessionCommand.Context.title),
                Modifier.weight(1f),
                fontSize = 19.sp,
                fontWeight = FontWeight.SemiBold,
            )
            if (loadingContext) CircularProgressIndicator(Modifier.size(19.dp), strokeWidth = 2.dp)
            ToolButton("close", tr("关闭"), close, filled = true)
        }
        if (contextIssue.isNotEmpty()) Text(tr(contextIssue), color = p.danger)
        for ((field, label) in listOf("used" to "已用", "limit" to "上限", "remaining" to "剩余")) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                ToolLabel(tr(label))
                Text(context.toolString(field).ifBlank { tr("引擎未报告") })
            }
        }
        if (!busy && target.provider in listOf("codex", "claude")) {
            ToolAction(tr("压缩上下文"), !loadingContext) {
                close()
                onCommand("/compact")
            }
        }
    }
}
