package chat.bato.naro

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectTransformGestures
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.*
import androidx.core.content.FileProvider
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

@Composable
fun ToolScreen(tool: String, api: NaroApi, session: ConversationTarget?, onBack: () -> Unit) {
    when {
        tool.startsWith("file:") -> ToolFilePreview(api, tool.removePrefix("file:"), onBack)
        tool == "usage" ->
            UsageScreen(
                api,
                session?.activeProvider?.ifBlank { session.provider }
                    ?: session?.provider
                    ?: "codex",
                onBack,
            )
        tool == "git" && !session?.directory.isNullOrBlank() ->
            GitScreen(
                api,
                session!!.directory,
                session.activeProvider.ifBlank { session.provider },
                session.selectedModel,
                onBack,
            )
        tool == "files" -> ToolDirectoryBrowser(api, session?.directory.orEmpty(), onBack)
        else -> WorkspaceFolders(api, session, onBack)
    }
}

@Composable
private fun WorkspaceFolders(api: NaroApi, session: ConversationTarget?, onBack: () -> Unit) {
    val p = NaroTheme.colors
    val shared = LocalSessionInventory.current
    val inventory = shared ?: remember(api) { SidebarInventory(api) }
    var search by remember { mutableStateOf("") }
    var path by remember { mutableStateOf(session?.directory.orEmpty()) }
    var selected by remember { mutableStateOf("") }
    LaunchedEffect(inventory) { if (shared == null) inventory.load(false) }
    if (selected.isNotEmpty()) {
        BackHandler { selected = "" }
        GitScreen(
            api,
            selected,
            session?.activeProvider?.ifBlank { session.provider } ?: "codex",
            session?.selectedModel.orEmpty(),
        ) {
            selected = ""
        }
        return
    }
    val projects =
        if (session == null || session.provider == "codex") inventory.projects else emptyList()
    val roots = projects.flatMap { it.paths }.toSet()
    val recent =
        inventory.sessions
            .map { it.target.directory }
            .distinct()
            .filter { it.isNotBlank() && it !in roots && it.contains(search, true) }
    Column(Modifier.fillMaxSize().background(p.canvas)) {
        ToolHeader(tr("工作目录"), onBack)
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item {
                ToolInput(
                    search,
                    { search = it },
                    tr("搜索项目和文件夹", "Search projects and folders", "プロジェクトとフォルダーを検索"),
                )
            }
            item {
                ToolLabel(tr("电脑上的文件夹路径"))
                ToolCard {
                    ToolInput(path, { path = it }, tr("输入文件夹路径"))
                    if (path.isNotBlank()) ToolAction("Git") { selected = path.trim() }
                }
            }
            for (project in
                projects.filter {
                    it.name.contains(search, true) ||
                        it.paths.any { root -> root.contains(search, true) }
                }) {
                item { ToolLabel(project.name) }
                items(project.paths) { folder -> WorkspaceRow(folder) { selected = folder } }
            }
            if (recent.isNotEmpty()) item { ToolLabel(tr("最近的文件夹", "Recent folders", "最近のフォルダー")) }
            items(recent) { folder -> WorkspaceRow(folder) { selected = folder } }
            if (inventory.loading) item { CircularProgressIndicator(Modifier.size(22.dp)) }
            for (notice in inventory.warnings.values.filter(String::isNotEmpty)) item {
                ToolLabel(notice)
            }
        }
    }
}

@Composable
private fun WorkspaceRow(path: String, onClick: () -> Unit) {
    val p = NaroTheme.colors
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(13.dp))
            .background(p.paper)
            .clickable(onClick = onClick)
            .padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ToolIcon("folder", p.green)
        Column(Modifier.weight(1f)) {
            Text(toolFolder(path))
            Text(path, color = p.muted, fontSize = 12.sp)
        }
        ToolIcon("right", p.muted, 13.dp)
    }
}

@Composable
private fun ToolDirectoryBrowser(api: NaroApi, initial: String, onBack: () -> Unit) {
    val p = NaroTheme.colors
    val clipboard = LocalClipboardManager.current
    var stack by remember { mutableStateOf(listOf(initial)) }
    val path = stack.last()
    var hidden by remember { mutableStateOf(false) }
    var filter by remember(path) { mutableStateOf("") }
    var result by remember(api, path, hidden) { mutableStateOf<JSONObject?>(null) }
    var error by remember(api, path, hidden) { mutableStateOf("") }
    var detail by remember(path) { mutableStateOf<JSONObject?>(null) }
    var refresh by remember { mutableIntStateOf(0) }
    val back = { if (stack.size > 1) stack = stack.dropLast(1) else onBack() }
    BackHandler(stack.size > 1, onBack = back)
    val foreground = LocalAppActive.current
    LaunchedEffect(api, path, hidden, refresh, foreground) {
        if (!foreground) return@LaunchedEffect
        try {
            result =
                api.get(
                    toolUrl("/api/fs/list", "path" to path, "include_hidden" to hidden.toString())
                )
            error = ""
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            result = null
            error = e.localizedMessage.orEmpty()
        }
    }
    Column(Modifier.fillMaxSize().background(p.canvas)) {
        ToolHeader(tr("电脑上的文件夹", "Computer files", "コンピューターのファイル"), back) {
            ToolButton("refresh", tr("刷新"), { refresh++ })
        }
        LazyColumn(
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                ToolInput(
                    filter,
                    { filter = it },
                    tr("筛选当前目录", "Filter this folder", "現在のフォルダーを絞り込む"),
                )
            }
            item {
                ToolCard {
                    SelectionContainer { ToolLabel(result.toolString("path").ifBlank { path }) }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(tr("显示隐藏文件", "Show hidden files", "隠しファイルを表示"), Modifier.weight(1f))
                        Switch(hidden, { hidden = it })
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        val parent = result.toolString("parent")
                        val home = result.toolString("home")
                        if (parent.isNotBlank())
                            ToolAction(tr("上一级", "Parent folder", "上の階層")) {
                                stack = stack + parent
                            }
                        if (home.isNotBlank() && home != result.toolString("path"))
                            ToolAction(tr("主目录", "Home folder", "ホーム")) { stack = stack + home }
                    }
                }
            }
            if (error.isNotEmpty()) item { Text(error, color = p.danger) }
            else if (result == null) item { CircularProgressIndicator(Modifier.size(20.dp)) }
            items(
                result.toolObjects("entries").filter {
                    it.toolString("name").contains(filter, true)
                }
            ) { entry ->
                Row(
                    Modifier.fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(p.paper)
                        .clickable {
                            if (entry.optBoolean("dir")) stack = stack + entry.toolString("path")
                            else detail = entry
                        }
                        .padding(13.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(9.dp),
                ) {
                    ToolIcon(if (entry.optBoolean("dir")) "folder" else "doc", p.green)
                    Text(entry.toolString("name"), Modifier.weight(1f), fontSize = 15.sp)
                    if (entry.optBoolean("dir")) ToolIcon("right", p.muted, 13.dp)
                    else
                        ToolLabel(
                            android.text.format.Formatter.formatShortFileSize(
                                androidx.compose.ui.platform.LocalContext.current,
                                entry.optLong("size"),
                            )
                        )
                }
            }
            if (result?.optBoolean("truncated") == true)
                item {
                    ToolLabel(
                        tr("目录条目较多，仅显示部分内容。", "Only some entries are shown.", "項目が多いため一部のみ表示しています。")
                    )
                }
        }
    }
    detail?.let { entry ->
        AlertDialog(
            onDismissRequest = { detail = null },
            title = { Text(entry.toolString("name")) },
            text = { SelectionContainer { Text(entry.toolString("path")) } },
            confirmButton = {
                ToolAction(tr("复制路径", "Copy path", "パスをコピー")) {
                    clipboard.setText(AnnotatedString(entry.toolString("path")))
                    detail = null
                }
            },
            dismissButton = { ToolAction(tr("关闭")) { detail = null } },
        )
    }
}

private val filePreviewPath = Regex("""/api/(file-previews|previews)/[A-Za-z0-9_-]+""")

@Composable
private fun ToolFilePreview(api: NaroApi, initial: String, onBack: () -> Unit) {
    val p = NaroTheme.colors
    val uriHandler = LocalUriHandler.current
    val clipboard = LocalClipboardManager.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var paths by remember(initial) { mutableStateOf(listOf(initial)) }
    val current = paths.last()
    var file by remember(current) { mutableStateOf<JSONObject?>(null) }
    var image by remember(current) { mutableStateOf<android.graphics.Bitmap?>(null) }
    var source by remember(current) { mutableStateOf(false) }
    var reload by remember { mutableIntStateOf(0) }
    var error by remember(current) { mutableStateOf("") }
    val invalid = tr("文件预览已失效，请刷新会话。")
    val imageError = tr("图片无法预览。", "This image can’t be previewed.", "この画像はプレビューできません。")
    val back = { if (paths.size > 1) paths = paths.dropLast(1) else onBack() }
    BackHandler(paths.size > 1, onBack = back)
    val foreground = LocalAppActive.current
    LaunchedEffect(api, current, reload, foreground) {
        if (!foreground) return@LaunchedEffect
        error = ""
        if (!filePreviewPath.matches(current)) {
            error = invalid
            return@LaunchedEffect
        }
        try {
            if (current.startsWith("/api/file-previews/")) file = api.get(current)
            else {
                val data = api.bytes(current)
                image =
                    withContext(Dispatchers.Default) {
                        BitmapFactory.decodeByteArray(data, 0, data.size)
                    } ?: throw IllegalStateException(imageError)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            file = null
            image = null
            error = e.localizedMessage.orEmpty()
        }
    }
    Column(Modifier.fillMaxSize().background(p.paper)) {
        ToolHeader(file.toolString("name").ifBlank { tr("文件预览") }, back) {
            if (file != null)
                ToolAction(tr("复制", "Copy", "コピー")) {
                    clipboard.setText(AnnotatedString(file.toolString("text")))
                }
            image?.let { bitmap ->
                ToolButton(
                    "copy",
                    tr("复制图片", "Copy image", "画像をコピー"),
                    {
                        scope.launch {
                            try {
                                copyPreviewImage(context, bitmap)
                            } catch (e: CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                error = e.localizedMessage.orEmpty()
                            }
                        }
                    },
                )
            }
            ToolButton("refresh", tr("刷新"), { reload++ })
        }
        if (error.isNotEmpty()) Text(error, Modifier.padding(16.dp), color = p.danger)
        else if (image != null) {
            var scale by remember(current) { mutableFloatStateOf(1f) }
            var offset by remember(current) { mutableStateOf(Offset.Zero) }
            Box(
                Modifier.fillMaxSize().clip(RoundedCornerShape(0.dp)).pointerInput(current) {
                    detectTransformGestures { _, pan, zoom, _ ->
                        scale = (scale * zoom).coerceIn(1f, 5f)
                        offset = if (scale == 1f) Offset.Zero else offset + pan
                    }
                },
                contentAlignment = Alignment.Center,
            ) {
                Image(
                    image!!.asImageBitmap(),
                    tr("图片预览", "Image preview", "画像プレビュー"),
                    Modifier.fillMaxSize().graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        translationX = offset.x
                        translationY = offset.y
                    },
                )
            }
        } else if (file != null) {
            val markup = file.toolString("html")
            if (markup.isNotEmpty())
                Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp)) {
                    ToolSegments(listOf(tr("预览"), tr("原始内容")), if (source) 1 else 0) {
                        source = it == 1
                    }
                }
            val document =
                remember(markup) {
                    if (markup.isNotEmpty()) WorkspaceMarkup.parse(markup) else null
                }
            val highlight =
                remember(file) {
                    file
                        .toolString("code_html")
                        .takeIf(String::isNotBlank)
                        ?.let(WorkspaceMarkup::parse)
                }
            if (source || document == null)
                SelectionContainer {
                    val raw = file.toolString("text")
                    val highlighted =
                        remember(highlight, p, raw) {
                            highlight?.inline(p, true) {}?.takeIf { it.text == raw }
                                ?: AnnotatedString(raw)
                        }
                    Text(
                        highlighted,
                        Modifier.fillMaxSize()
                            .verticalScroll(rememberScrollState())
                            .horizontalScroll(rememberScrollState())
                            .padding(14.dp),
                        fontSize = 13.sp,
                        lineHeight = 20.sp,
                        fontFamily = FontFamily.Monospace,
                        softWrap = false,
                    )
                }
            else
                Column(
                    Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(15.dp)
                ) {
                    WorkspaceBlock(document) { target ->
                        val uri = Uri.parse(target)
                        when {
                            filePreviewPath.matches(target) -> paths = paths + target
                            uri.scheme in listOf("https", "http") &&
                                uri.host != null &&
                                uri.userInfo == null -> runCatching { uriHandler.openUri(target) }
                        }
                    }
                }
        } else CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
    }
}

/** Export only the image the user chose to copy; recipients receive a scoped content URI. */
internal suspend fun copyPreviewImage(context: Context, bitmap: Bitmap) {
    val uri =
        withContext(Dispatchers.IO) {
            val dir = File(context.cacheDir, "clipboard-images").apply { mkdirs() }
            val file = File.createTempFile("naro-", ".png", dir)
            try {
                file.outputStream().use {
                    check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
                }
                FileProvider.getUriForFile(context, context.packageName + ".clipboard", file)
            } catch (e: Exception) {
                file.delete()
                throw e
            }
        }
    context
        .getSystemService(ClipboardManager::class.java)
        .setPrimaryClip(ClipData.newUri(context.contentResolver, "Naro", uri))
}
