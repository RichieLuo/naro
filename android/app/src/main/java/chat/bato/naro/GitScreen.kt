package chat.bato.naro

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private data class GitDiff(
    val scope: String,
    val path: String = "",
    val commit: String = "",
    val title: String = path,
)

private data class Discard(val path: String, val untracked: Boolean)

@Composable
internal fun GitScreen(
    api: NaroApi,
    cwd: String,
    provider: String,
    model: String,
    onBack: () -> Unit,
) {
    val p = NaroTheme.colors
    val language = LocalPrefs.current.language
    val scope = rememberCoroutineScope()
    var tab by rememberSaveable(cwd) { mutableIntStateOf(0) }
    var status by remember(api, cwd) { mutableStateOf<JSONObject?>(null) }
    var busy by remember { mutableStateOf(false) }
    var refresh by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf("") }
    var notice by remember { mutableStateOf("") }
    var menu by remember { mutableStateOf(false) }
    var message by rememberSaveable(cwd) { mutableStateOf("") }
    var amend by rememberSaveable(cwd) { mutableStateOf(false) }
    var name by rememberSaveable(cwd) { mutableStateOf("") }
    var discard by remember { mutableStateOf<Discard?>(null) }
    var diff by remember { mutableStateOf<GitDiff?>(null) }
    fun showError(e: Exception) {
        error = e.localizedMessage.orEmpty()
        if (e.toolAccessDenied) {
            status = null
            notice = ""
            discard = null
            diff = null
        }
    }
    fun perform(action: String, fields: JSONObject = JSONObject()) {
        if (busy) return
        busy = true
        error = ""
        notice = ""
        scope.launch {
            try {
                val result =
                    api.post("/api/git/action", fields.put("action", action).put("cwd", cwd))
                status = result.optJSONObject("status")
                notice = result.toolString("summary")
                if (action == "commit") {
                    message = ""
                    amend = false
                }
                if (action == "create_branch") name = ""
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                showError(e)
                if (!e.toolAccessDenied) refresh++
            } finally {
                busy = false
            }
        }
    }
    fun generate() {
        if (busy) return
        busy = true
        error = ""
        notice = ""
        scope.launch {
            try {
                message =
                    api.post(
                            "/api/git/commit-message",
                            toolJson(
                                "cwd" to cwd,
                                "amend" to amend,
                                "provider" to provider.ifBlank { null },
                                "model" to model.ifBlank { null },
                                "language" to language,
                            ),
                        )
                        .toolString("message")
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                showError(e)
            } finally {
                busy = false
            }
        }
    }
    val foreground = LocalAppActive.current
    LaunchedEffect(api, cwd, refresh, foreground) {
        if (!foreground || cwd.isEmpty()) return@LaunchedEffect
        busy = true
        try {
            status = api.get(toolUrl("/api/git/status", "cwd" to cwd))
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            status = null
            showError(e)
        } finally {
            busy = false
        }
    }
    diff?.let { chosen ->
        BackHandler { diff = null }
        GitDiffScreen(api, cwd, chosen, onAccessDenied = ::showError) { diff = null }
        return
    }
    val groups =
        listOf("conflicted" to "合并冲突", "staged" to "已暂存", "unstaged" to "更改", "untracked" to "未跟踪")
    val changes = groups.sumOf { status.toolObjects(it.first).size }
    val staged = status.toolObjects("staged")
    val commits = status.toolObjects("commits")
    Column(Modifier.fillMaxSize().background(p.canvas)) {
        ToolHeader(status.toolString("repo_name").ifBlank { "Git" }, onBack) {
            if (busy) CircularProgressIndicator(Modifier.size(19.dp), strokeWidth = 2.dp)
            Box {
                ToolButton("more", tr("Git 操作", "Git actions", "Git 操作"), { menu = true })
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(tr("刷新")) },
                        enabled = !busy,
                        onClick = {
                            menu = false
                            error = ""
                            refresh++
                        },
                    )
                    if (status.toolObjects("remotes").isNotEmpty())
                        for ((id, label) in
                            listOf("fetch" to "获取", "pull" to "拉取", "push" to "推送")) {
                            DropdownMenuItem(
                                text = { Text(tr(label)) },
                                enabled = !busy,
                                onClick = {
                                    menu = false
                                    perform(id)
                                },
                            )
                        }
                }
            }
        }
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            if (error.isNotBlank()) item { Text(error, color = p.danger) }
            if (notice.isNotBlank()) item { ToolLabel(notice) }
            if (status?.optBoolean("is_repo") != true) {
                item {
                    ToolCard {
                        ToolLabel(
                            when {
                                cwd.isBlank() -> tr("请先选择工作目录。")
                                busy -> tr("正在读取 Git 状态…")
                                status != null -> tr("当前工作目录不是 Git 仓库。")
                                else -> ""
                            }
                        )
                    }
                }
            } else {
                item {
                    ToolCard {
                        val branch =
                            if (status?.optBoolean("detached") == true)
                                "HEAD " + status.toolString("head_short")
                            else status.toolString("branch")
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(branch, fontWeight = FontWeight.SemiBold)
                            ToolLabel(branchTracking(status))
                        }
                        SelectionContainer { ToolLabel(status.toolString("root")) }
                        ToolSegments(listOf(tr("变更"), tr("分支"), tr("历史")), tab) { tab = it }
                    }
                }
                when (tab) {
                    0 -> {
                        item {
                            ToolCard {
                                ToolInput(message, { message = it }, tr("输入提交信息…"), true)
                                Row(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(tr("修正上次提交"))
                                    Switch(
                                        amend,
                                        { amend = it },
                                        enabled = !busy && commits.isNotEmpty(),
                                    )
                                }
                                Row(
                                    Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    ToolAction(
                                        tr("AI 生成"),
                                        !busy && (changes > 0 || amend && commits.isNotEmpty()),
                                    ) {
                                        generate()
                                    }
                                    ToolAction(
                                        tr("提交"),
                                        !busy &&
                                            (amend || staged.isNotEmpty() && message.isNotBlank()),
                                    ) {
                                        perform(
                                            "commit",
                                            toolJson("message" to message, "amend" to amend),
                                        )
                                    }
                                }
                            }
                        }
                        if (staged.isEmpty() && !amend && changes > 0)
                            item { ToolLabel(tr("暂存更改后再提交。")) }
                        if (changes == 0) item { ToolLabel(tr("工作区干净，没有未提交更改。")) }
                        if (status?.optBoolean("truncated") == true)
                            item { ToolLabel(tr("更改文件较多，仅显示部分条目。")) }
                        for ((group, label) in groups) {
                            val files = status.toolObjects(group)
                            if (files.isEmpty()) continue
                            item { ToolLabel(tr(label) + " (" + files.size + ")") }
                            items(files) { file ->
                                val path = file.toolString("path")
                                val title =
                                    file
                                        .toolString("orig_path")
                                        .takeIf { it.isNotEmpty() }
                                        ?.let { "$it → $path" } ?: path
                                GitChangeRow(
                                    file,
                                    group,
                                    title,
                                    busy,
                                    onDiff = {
                                        diff =
                                            GitDiff(
                                                if (group == "conflicted") "unstaged" else group,
                                                path,
                                                title = title,
                                            )
                                    },
                                    onStage = {
                                        perform(
                                            if (group == "staged") "unstage" else "stage",
                                            toolJson("paths" to listOf(path)),
                                        )
                                    },
                                    onDiscard = { discard = Discard(path, group == "untracked") },
                                )
                            }
                            if (group != "conflicted")
                                item {
                                    ToolAction(
                                        tr(if (group == "staged") "全部取消暂存" else "全部暂存"),
                                        !busy,
                                    ) {
                                        perform(
                                            if (group == "staged") "unstage" else "stage",
                                            toolJson(
                                                "paths" to
                                                    if (group == "staged") emptyList()
                                                    else files.map { it.toolString("path") }
                                            ),
                                        )
                                    }
                                }
                        }
                    }
                    1 -> {
                        item {
                            ToolLabel(tr("新建分支"))
                            ToolCard {
                                ToolInput(name, { name = it }, tr("输入新分支名称"))
                                ToolAction(tr("创建并切换"), !busy && name.isNotBlank()) {
                                    perform(
                                        "create_branch",
                                        toolJson("name" to name.trim(), "checkout" to true),
                                    )
                                }
                            }
                        }
                        item { ToolLabel(tr("分支")) }
                        items(status.toolObjects("branches")) { branch ->
                            ToolCard {
                                Row(
                                    Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(Modifier.weight(1f)) {
                                        Text(
                                            branch.toolString("name"),
                                            fontWeight = FontWeight.SemiBold,
                                        )
                                        ToolLabel(
                                            branch.toolString("commit_short") +
                                                " " +
                                                branchTracking(branch)
                                        )
                                        ToolLabel(branch.toolString("subject"))
                                    }
                                    if (branch.optBoolean("current")) ToolIcon("check", p.green)
                                    else
                                        ToolAction(tr("切换"), !busy) {
                                            perform(
                                                "checkout",
                                                toolJson("branch" to branch.toolString("name")),
                                            )
                                        }
                                }
                            }
                        }
                    }
                    2 -> {
                        if (commits.isEmpty()) item { ToolLabel(tr("暂无提交记录。")) }
                        items(commits) { commit ->
                            Column(
                                Modifier.fillMaxWidth()
                                    .clip(RoundedCornerShape(13.dp))
                                    .background(p.paper)
                                    .clickable {
                                        diff =
                                            GitDiff(
                                                "commit",
                                                commit = commit.toolString("hash"),
                                                title = commit.toolString("short_hash"),
                                            )
                                    }
                                    .padding(14.dp)
                            ) {
                                Text(commit.toolString("subject"))
                                ToolLabel(
                                    listOf("short_hash", "author", "relative_date")
                                        .map { commit.toolString(it) }
                                        .filter(String::isNotBlank)
                                        .joinToString(" · ")
                                )
                            }
                        }
                    }
                }
            }
        }
    }
    discard?.let { choice ->
        AlertDialog(
            onDismissRequest = { discard = null },
            title = { Text(tr("丢弃更改")) },
            text = { Text(choice.path) },
            confirmButton = {
                ToolAction(tr("确认丢弃"), danger = true) {
                    discard = null
                    perform(
                        "discard",
                        toolJson("paths" to listOf(choice.path), "untracked" to choice.untracked),
                    )
                }
            },
            dismissButton = { ToolAction(tr("取消")) { discard = null } },
        )
    }
}

/** A left drag exposes actions. Discard always requires a second, explicit confirmation. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun GitChangeRow(
    file: JSONObject,
    group: String,
    title: String,
    busy: Boolean,
    onDiff: () -> Unit,
    onStage: () -> Unit,
    onDiscard: () -> Unit,
) {
    val p = NaroTheme.colors
    val discardable = group == "unstaged" || group == "untracked"
    val width = if (discardable) 142.dp else 76.dp
    val pixels = with(LocalDensity.current) { width.toPx() }
    val path = file.toolString("path")
    val stage = tr(if (group == "staged") "取消暂存" else "暂存")
    val discard = tr("丢弃更改")
    var revealed by remember(path, group) { mutableStateOf(false) }
    var dragging by remember(path, group) { mutableStateOf(false) }
    var offset by remember(path, group) { mutableFloatStateOf(0f) }
    var menu by remember(path, group) { mutableStateOf(false) }
    val position by animateFloatAsState(if (revealed) -pixels else 0f, label = "Git file actions")
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(13.dp))) {
        if (revealed || dragging || position != 0f)
            Row(Modifier.align(Alignment.CenterEnd).width(width).height(48.dp)) {
                Box(
                    Modifier.weight(1f).fillMaxHeight().background(p.green).clickable(
                        enabled = !busy
                    ) {
                        revealed = false
                        onStage()
                    },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(stage, fontSize = 13.sp, color = p.onAccent)
                }
                if (discardable)
                    Box(
                        Modifier.weight(1f).fillMaxHeight().background(p.danger).clickable(
                            enabled = !busy
                        ) {
                            revealed = false
                            onDiscard()
                        },
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(discard, fontSize = 13.sp, color = p.onAccent)
                    }
            }
        Row(
            Modifier.fillMaxWidth()
                .offset {
                    IntOffset(if (dragging) offset.roundToInt() else position.roundToInt(), 0)
                }
                .background(p.paper)
                .pointerInput(path, group, pixels, busy) {
                    if (!busy)
                        detectHorizontalDragGestures(
                            onDragStart = {
                                offset = if (revealed) -pixels else 0f
                                dragging = true
                            },
                            onHorizontalDrag = { change, delta ->
                                change.consume()
                                offset = (offset + delta).coerceIn(-pixels, 0f)
                            },
                            onDragEnd = {
                                revealed = offset < -pixels * .35f
                                dragging = false
                            },
                            onDragCancel = { dragging = false },
                        )
                }
                .combinedClickable(
                    onClick = { if (revealed) revealed = false else onDiff() },
                    onLongClick = { menu = true },
                )
                .heightIn(min = 48.dp)
                .padding(start = 12.dp, end = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            Text(
                file.toolString("status"),
                color =
                    when (file.toolString("status")) {
                        "?",
                        "A" -> p.online
                        "D" -> p.danger
                        else -> p.warning
                    },
                fontWeight = FontWeight.Bold,
                fontFamily = FontFamily.Monospace,
            )
            Text(title, Modifier.weight(1f), fontSize = 15.sp, maxLines = 2)
            Box {
                ToolButton(
                    "more",
                    tr("Git 操作", "Git actions", "Git 操作") + " · " + path,
                    { menu = true },
                )
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(stage) },
                        enabled = !busy,
                        onClick = {
                            menu = false
                            revealed = false
                            onStage()
                        },
                    )
                    if (discardable)
                        DropdownMenuItem(
                            text = { Text(discard, color = p.danger) },
                            enabled = !busy,
                            onClick = {
                                menu = false
                                revealed = false
                                onDiscard()
                            },
                        )
                }
            }
        }
    }
}

private fun branchTracking(status: JSONObject?) =
    buildList {
            status.toolString("upstream").takeIf { it.isNotEmpty() }?.let { add(it) }
            status?.optInt("ahead")?.takeIf { it > 0 }?.let { add("↑$it") }
            status?.optInt("behind")?.takeIf { it > 0 }?.let { add("↓$it") }
        }
        .joinToString(" ")

@Composable
private fun GitDiffScreen(
    api: NaroApi,
    cwd: String,
    choice: GitDiff,
    onAccessDenied: (Exception) -> Unit,
    onBack: () -> Unit,
) {
    val p = NaroTheme.colors
    var result by remember { mutableStateOf<JSONObject?>(null) }
    var error by remember { mutableStateOf("") }
    val horizontal = rememberScrollState()
    val foreground = LocalAppActive.current
    LaunchedEffect(api, choice, foreground) {
        if (!foreground) return@LaunchedEffect
        try {
            result =
                api.get(
                    toolUrl(
                        "/api/git/diff",
                        "cwd" to cwd,
                        "scope" to choice.scope,
                        "path" to choice.path,
                        "commit" to choice.commit,
                    )
                )
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            result = null
            if (e.toolAccessDenied) onAccessDenied(e) else error = e.localizedMessage.orEmpty()
        }
    }
    Column(Modifier.fillMaxSize().background(p.paper)) {
        ToolHeader(choice.title, onBack)
        if (error.isNotEmpty()) Text(error, Modifier.padding(15.dp), color = p.danger)
        else if (result == null)
            CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        else {
            Row(
                Modifier.fillMaxWidth().padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(result.toolString("title"), Modifier.weight(1f), fontSize = 14.sp)
                Text("+" + result?.optInt("added"), color = p.online)
                Text("−" + result?.optInt("removed"), color = p.danger)
            }
            if (result?.optBoolean("binary") == true) ToolLabel(tr("二进制文件"))
            if (result?.optBoolean("truncated") == true) ToolLabel(tr("差异较大，仅显示部分内容。"))
            val lines = remember(result) { result.toolString("diff").lines() }
            SelectionContainer {
                LazyColumn(
                    Modifier.fillMaxSize().horizontalScroll(horizontal),
                    contentPadding = PaddingValues(12.dp),
                ) {
                    items(lines) { line ->
                        Text(
                            line,
                            fontSize = 12.sp,
                            lineHeight = 18.sp,
                            fontFamily = FontFamily.Monospace,
                            softWrap = false,
                            color =
                                when {
                                    line.startsWith("+++") ||
                                        line.startsWith("---") ||
                                        line.startsWith("@@") -> p.muted
                                    line.startsWith("+") -> p.online
                                    line.startsWith("-") -> p.danger
                                    else -> p.ink
                                },
                        )
                    }
                }
            }
        }
    }
}
