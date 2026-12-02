package chat.bato.naro

import android.net.Uri
import android.text.format.DateFormat
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SessionSidebar(
    api: NaroApi,
    selected: ConversationTarget?,
    onSelect: (ConversationTarget?) -> Unit,
    onClose: () -> Unit,
    onSettings: () -> Unit,
    onDevices: () -> Unit,
    onOpenTools: (String) -> Unit,
) {
    val p = NaroTheme.colors
    val inventory =
        LocalSessionInventory.current ?: remember(api.cacheScope) { SidebarInventory(api) }
    val foreground = LocalAppActive.current
    var provider by rememberSaveable(api.cacheScope) { mutableStateOf("all") }
    var query by rememberSaveable(api.cacheScope) { mutableStateOf("") }
    val term = query.trim()
    var searching by remember { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    val expanded = remember(api.cacheScope) { mutableStateMapOf<String, Boolean>() }
    var refresh by remember { mutableIntStateOf(0) }
    var searchRequest by remember(term, provider) { mutableIntStateOf(0) }
    var archived by remember(term, provider) { mutableStateOf(false) }
    var cursor by remember(term, provider, archived) { mutableStateOf("") }
    var nextCursor by remember(term, provider, archived) { mutableStateOf("") }
    var hits by remember(term, provider, archived) { mutableStateOf(emptyList<JSONObject>()) }
    var searchBusy by remember(term, provider) { mutableStateOf(false) }
    var searchError by remember(term, provider) { mutableStateOf("") }
    LaunchedEffect(inventory, refresh, foreground) { if (foreground) inventory.load(refresh > 0) }
    LaunchedEffect(inventory, foreground) {
        if (!foreground) return@LaunchedEffect
        var revision: String? = null
        while (true) {
            inventory.poll()
            val changed =
                inventory.activity.optInt("title_revision").toString() +
                    inventory.activity.toolObjects("finished").firstOrNull().toolString("id")
            if (revision != null && changed != revision) refresh++
            revision = changed
            delay(2200)
        }
    }
    LaunchedEffect(inventory, foreground) {
        if (!foreground) return@LaunchedEffect
        while (true) {
            inventory.loadMembers()
            delay(2500)
        }
    }
    LaunchedEffect(api, term, provider, searchRequest, archived, cursor) {
        if (searchRequest == 0 || term.isBlank() || provider !in listOf("all", "codex"))
            return@LaunchedEffect
        searchBusy = true
        searchError = ""
        try {
            val reply =
                api.get(
                    toolUrl(
                        "/api/search/codex",
                        "q" to term,
                        "archived" to archived.toString(),
                        "cursor" to cursor,
                    )
                )
            hits =
                ((if (cursor.isBlank()) emptyList() else hits) + reply.toolObjects("data"))
                    .distinctBy { it.optJSONObject("thread").toolString("id") }
            nextCursor = reply.toolString("nextCursor")
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            searchError = e.localizedMessage.orEmpty()
        } finally {
            searchBusy = false
        }
    }
    fun startSearch() {
        focus.clearFocus()
        cursor = ""
        searchRequest++
    }
    val groups by
        remember(inventory, provider, term) { derivedStateOf { inventory.groups(provider, term) } }
    val byName = remember(groups) { groups.groupBy { it.title } }
    val runs =
        inventory.activity
            .toolObjects("running")
            .map { inventory.activityRow(it, true) }
            .filter {
                !inventory.memberIds.contains(it) &&
                    (provider == "all" || it.target.provider == provider)
            }
    val runBySession = runs.associateBy { it.key }
    val attention =
        inventory.activity.toolObjects("attention").associateBy {
            inventory.activityRow(it, false).key
        }
    val known = inventory.sessions.map { it.key }.toSet()
    val unlisted =
        attention
            .filterKeys { it !in known && it !in runBySession }
            .values
            .map { inventory.activityRow(it, false) }
            .filter {
                !inventory.memberIds.contains(it) &&
                    (provider == "all" || provider == it.target.provider) &&
                    (term.isBlank() ||
                        it.target.title.contains(term, true) ||
                        it.target.provider.contains(term, true))
            }
    val choose: (SideSession) -> Unit = { row ->
        val run = runBySession[row.key]
        onSelect(if (run == null) row.target else row.target.copy(liveId = run.target.liveId))
    }
    Column(
        Modifier.fillMaxSize()
            .background(p.paper)
            .padding(horizontal = 16.dp)
            .padding(top = 7.dp, bottom = 6.dp),
        verticalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Image(
                painterResource(R.drawable.naro_brand),
                null,
                Modifier.size(34.dp).clip(RoundedCornerShape(10.dp)),
            )
            Text(
                "Naro",
                Modifier.weight(1f).padding(start = 4.dp),
                color = p.ink,
                fontSize = 21.sp,
                fontWeight = FontWeight.Bold,
            )
            ToolButton(
                "plus",
                tr("新建会话", "New chat", "新しい会話"),
                {
                    val engine = if (provider == "all") selected?.provider ?: "codex" else provider
                    onSelect(
                        ConversationTarget(
                            engine,
                            "",
                            selected?.directory.orEmpty(),
                            projectId = if (engine == "codex") selected?.projectId.orEmpty() else "",
                        )
                    )
                },
                tinted = true,
            )
            ToolButton("close", tr("收起会话列表", "Close sidebar", "サイドバーを閉じる"), onClose, filled = true)
        }
        val hint = tr("搜索会话或目录", "Search chats or folders", "会話やフォルダーを検索")
        Row(
            Modifier.fillMaxWidth()
                .heightIn(min = 44.dp)
                .background(p.ink.copy(alpha = .06f), CircleShape)
                .padding(horizontal = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(9.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ToolIcon("search", p.muted, 17.dp)
            BasicTextField(
                query,
                { query = it },
                Modifier.weight(1f)
                    .onFocusChanged { searching = it.isFocused }
                    .semantics { contentDescription = hint },
                singleLine = true,
                textStyle = TextStyle(color = p.ink, fontSize = 15.sp),
                cursorBrush = SolidColor(p.green),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions =
                    KeyboardActions(
                        onSearch = {
                            if (term.isNotBlank() && (provider == "all" || provider == "codex"))
                                startSearch()
                            else focus.clearFocus()
                        }
                    ),
                decorationBox = { field ->
                    Box {
                        if (query.isEmpty()) Text(hint, color = p.muted, fontSize = 15.sp)
                        field()
                    }
                },
            )
            if (query.isNotEmpty())
                ToolButton("close", tr("清空搜索", "Clear search", "検索を消去"), { query = "" })
        }
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            for (engine in listOf("all") + sidebarProviders) {
                val active = provider == engine
                Box(
                    Modifier.height(44.dp)
                        .wrapContentHeight()
                        .clip(CircleShape)
                        .background(if (active) p.softGreen else p.ink.copy(alpha = .05f))
                        .clickable(role = Role.Tab) { provider = engine }
                        .semantics { this.selected = active }
                        .heightIn(min = 34.dp)
                        .padding(horizontal = 12.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        if (engine == "all") tr("全部", "All", "すべて")
                        else sidebarEngineName(engine, true),
                        fontSize = 13.sp,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                        color = if (active) p.ink else p.muted,
                    )
                }
            }
        }
        PullToRefreshBox(
            inventory.loading && refresh > 0,
            { if (!inventory.loading) refresh++ },
            Modifier.weight(1f),
        ) {
            LazyColumn(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                if (term.isNotEmpty() && provider in listOf("all", "codex")) {
                    item {
                        ToolAction(
                            tr("在 Codex 消息中搜索", "Search Codex messages", "Codex のメッセージ内を検索"),
                            !searchBusy,
                        ) {
                            startSearch()
                        }
                    }
                    if (searchRequest > 0) {
                        item {
                            Row(
                                Modifier.fillMaxWidth().clickable { archived = !archived },
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                ToolLabel(
                                    tr("仅搜索归档会话", "Search archived sessions", "アーカイブ済みの会話を検索")
                                )
                                Spacer(Modifier.weight(1f))
                                Switch(archived, { archived = it })
                            }
                        }
                        if (searchError.isNotBlank()) item { ToolLabel(searchError) }
                        items(
                            hits.filter {
                                "codex:" + it.optJSONObject("thread").toolString("id") !in
                                    inventory.memberIds.sessions
                            }
                        ) { hit ->
                            val thread = hit.optJSONObject("thread")
                            val id = thread.toolString("id")
                            val title =
                                thread.toolString("name").ifBlank { thread.toolString("preview") }
                            val searchScope = rememberCoroutineScope()
                            Column(
                                Modifier.fillMaxWidth()
                                    .clip(RoundedCornerShape(9.dp))
                                    .clickable {
                                        searchScope.launch {
                                            val result =
                                                try {
                                                    api.get(
                                                        toolUrl(
                                                            "/api/sessions/codex/${Uri.encode(id)}/occurrences",
                                                            "q" to term,
                                                        )
                                                    )
                                                } catch (e: CancellationException) {
                                                    throw e
                                                } catch (_: Exception) {
                                                    null
                                                }
                                            onSelect(
                                                ConversationTarget(
                                                    "codex",
                                                    id,
                                                    thread.toolString("cwd"),
                                                    title,
                                                    projectId = thread.toolString("projectId"),
                                                    turnId =
                                                        result
                                                            .toolObjects("data")
                                                            .firstOrNull()
                                                            .toolString("turnId"),
                                                    searchTerm = term,
                                                    archived = archived,
                                                )
                                            )
                                        }
                                    }
                                    .padding(8.dp)
                            ) {
                                Text(title, fontSize = 15.sp, color = p.ink, maxLines = 2)
                                Text(
                                    hit.toolString("snippet"),
                                    fontSize = 12.sp,
                                    color = p.muted,
                                    maxLines = 3,
                                )
                            }
                        }
                        if (searchBusy)
                            item {
                                CircularProgressIndicator(
                                    Modifier.size(20.dp),
                                    color = p.green,
                                    strokeWidth = 2.dp,
                                )
                            }
                        else if (hits.isEmpty() && searchError.isEmpty())
                            item {
                                ToolLabel(tr("没有匹配的消息", "No matching messages", "一致するメッセージはありません"))
                            }
                        else if (nextCursor.isNotBlank())
                            item {
                                ToolAction(tr("加载更多", "Load more", "さらに読み込む")) {
                                    cursor = nextCursor
                                }
                            }
                    }
                }
                if (runs.isNotEmpty()) {
                    item { ToolLabel(tr("运行中", "Running", "実行中")) }
                    items(runs, key = { "running:" + it.target.liveId }) { row ->
                        SideRow(row, selected, true, attention[row.key]) { choose(row) }
                    }
                }
                if (unlisted.isNotEmpty()) {
                    item { ToolLabel(tr("待查看", "Needs attention", "要確認")) }
                    items(unlisted, key = { "alert:" + it.key }) { row ->
                        SideRow(row, selected, false, attention[row.key]) { choose(row) }
                    }
                }
                val warning =
                    (if (provider == "all") sidebarProviders else listOf(provider))
                        .firstNotNullOfOrNull { inventory.warnings[it]?.takeIf(String::isNotBlank) }
                if (warning != null) item { ToolLabel(warning) }
                if (groups.isEmpty() && runs.isEmpty() && unlisted.isEmpty() && warning == null)
                    item {
                        if (inventory.loading)
                            Box(
                                Modifier.fillMaxWidth().padding(20.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                CircularProgressIndicator(
                                    Modifier.size(22.dp),
                                    color = p.green,
                                    strokeWidth = 2.dp,
                                )
                            }
                        else
                            ToolLabel(
                                if (term.isEmpty())
                                    tr("暂无本机项目或会话", "No projects or chats", "プロジェクトや会話がありません")
                                else
                                    tr(
                                        "没有匹配的项目或会话",
                                        "No matching projects or chats",
                                        "一致するプロジェクトや会話がありません",
                                    )
                            )
                    }
                for ((index, group) in groups.withIndex()) {
                    val open =
                        expanded[group.key]
                            ?: (index == 0 ||
                                term.isNotEmpty() ||
                                group.rows.any {
                                    it.target.id == selected?.id &&
                                        it.target.provider == selected.provider
                                })
                    item(key = "heading:" + group.key) {
                        Row(
                            Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Row(
                                Modifier.weight(1f)
                                    .clip(RoundedCornerShape(9.dp))
                                    .clickable { expanded[group.key] = !open }
                                    .heightIn(min = 44.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(7.dp),
                            ) {
                                ToolIcon(if (open) "down" else "right", p.muted, 12.dp)
                                ToolIcon("folder", p.muted, 17.dp)
                                Column(Modifier.weight(1f)) {
                                    Text(
                                        group.title.ifBlank { tr("会话", "Conversation", "会話") },
                                        fontSize = 15.sp,
                                        color = p.ink,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    val namesakes = byName[group.title].orEmpty()
                                    if (namesakes.size > 1)
                                        Text(
                                            if (namesakes.count { it.path == group.path } > 1) {
                                                tr(
                                                    if (group.projectId.isEmpty()) "目录会话"
                                                    else "Codex 项目"
                                                ) + " · " + group.path
                                            } else group.path,
                                            fontSize = 11.sp,
                                            color = p.muted,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                }
                                if (!open)
                                    AttentionBadges(group.rows.mapNotNull { attention[it.key] })
                                Text(group.rows.size.toString(), fontSize = 12.sp, color = p.muted)
                            }
                            if (group.path.isNotEmpty())
                                ToolButton(
                                    "plus",
                                    tr("新建会话", "New chat", "新しい会話") + " · " + group.title,
                                    {
                                        val engine =
                                            if (group.projectId.isNotEmpty()) "codex"
                                            else if (provider == "all")
                                                selected?.provider ?: "codex"
                                            else provider
                                        onSelect(
                                            ConversationTarget(
                                                engine,
                                                "",
                                                group.path,
                                                projectId = group.projectId,
                                            )
                                        )
                                    },
                                )
                        }
                    }
                    if (open)
                        items(group.rows, key = { "row:" + it.key }) { row ->
                            Row(
                                Modifier.fillMaxWidth()
                                    .padding(start = 10.dp)
                                    .height(IntrinsicSize.Min)
                            ) {
                                Spacer(Modifier.width(1.dp).fillMaxHeight().background(p.line))
                                Spacer(Modifier.width(5.dp))
                                SideRow(
                                    row,
                                    selected,
                                    row.key in runBySession,
                                    attention[row.key],
                                ) {
                                    choose(row)
                                }
                            }
                        }
                }
            }
        }
        if (!searching) {
            HorizontalDivider(color = p.line, thickness = .5.dp)
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                ToolButton(
                    "usage",
                    tr("用量", "Usage", "使用量"),
                    { onOpenTools("usage") },
                    filled = true,
                )
                ToolButton("settings", tr("设置", "Settings", "設定"), onSettings, filled = true)
                Spacer(Modifier.width(7.dp))
                Spacer(
                    Modifier.size(7.dp)
                        .background(if (inventory.online) p.online else p.muted, CircleShape)
                )
                Spacer(Modifier.width(5.dp))
                Text(
                    if (inventory.online) tr("已连接电脑", "Connected", "接続済み")
                    else tr("电脑未连接", "Disconnected", "未接続"),
                    Modifier.weight(1f),
                    fontSize = 13.sp,
                    color = p.ink,
                    maxLines = 1,
                )
                ToolAction(tr("切换设备", "Devices", "デバイス切替"), onClick = onDevices)
            }
        }
    }
}

@Composable
private fun SideRow(
    row: SideSession,
    selected: ConversationTarget?,
    running: Boolean,
    attention: JSONObject?,
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    val active =
        selected?.provider == row.target.provider &&
            (selected.id.isNotEmpty() && selected.id == row.target.id ||
                selected.liveId.isNotEmpty() && selected.liveId == row.target.liveId)
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (active) p.softGreen else Color.Transparent)
            .clickable(onClick = onClick)
            .semantics { this.selected = active }
            .heightIn(min = 44.dp)
            .padding(horizontal = 8.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                row.target.title.ifBlank { tr("未命名会话", "Untitled chat", "無題の会話") },
                color = p.ink,
                fontSize = 15.sp,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val language = LocalPrefs.current.language
            val date =
                remember(row.updated, language) {
                    if (row.updated > 0) {
                        val locale = Locale.forLanguageTag(language)
                        val pattern = DateFormat.getBestDateTimePattern(locale, "MMMd")
                        " · " + SimpleDateFormat(pattern, locale).format(Date(row.updated * 1000L))
                    } else ""
                }
            Text(
                row.engines.joinToString(" · ") { sidebarEngineName(it) } + date,
                color = p.muted,
                fontSize = 12.sp,
                maxLines = 1,
            )
        }
        AttentionBadges(listOfNotNull(attention))
        if (running) {
            val desc = tr("正在运行", "Running", "実行中")
            CircularProgressIndicator(
                Modifier.size(15.dp).semantics { contentDescription = desc },
                strokeWidth = 1.8.dp,
                color = p.green,
            )
        }
    }
}

@Composable
private fun AttentionBadges(items: List<JSONObject>) {
    val p = NaroTheme.colors
    if (items.any { it.toolString("unread_reply").isNotEmpty() }) {
        val label = tr("未读回复", "Unread reply", "未読の返信")
        Spacer(
            Modifier.size(7.dp).background(p.green, CircleShape).semantics {
                contentDescription = label
            }
        )
    }
    if (items.any { it.optJSONObject("unread_error") != null }) {
        val label = tr("会话出错", "Conversation error", "会話エラー")
        Box(Modifier.semantics { contentDescription = label }) {
            ToolIcon("error", p.danger, 14.dp)
        }
    }
    if (items.any { it.optJSONObject("pending_approval") != null }) {
        val label = tr("权限待确认", "Approval required", "承認が必要")
        Box(Modifier.semantics { contentDescription = label }) {
            ToolIcon("lock", p.warning, 14.dp)
        }
    }
}
