package chat.bato.naro

import android.net.Uri
import android.text.format.DateFormat
import android.widget.Toast
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.platform.testTag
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

private data class SidebarPinAction(val kind: SidebarPin, val id: String, val label: String, val pinned: Boolean)

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun SessionSidebar(
    api: NaroApi,
    selected: ConversationTarget?,
    onSelect: (ConversationTarget?) -> Unit,
    onClose: () -> Unit,
    onSettings: () -> Unit,
    onAddDevice: () -> Unit,
    onOpenTools: (String) -> Unit,
    directory: DeviceDirectory,
    open: Boolean = true,
    onSessionAction: (ConversationTarget, ConversationTarget?) -> Unit = { _, _ -> },
) {
    val p = NaroTheme.colors
    val context = LocalContext.current
    val pinError = tr("置顶操作失败")
    val inventory =
        LocalSessionInventory.current ?: remember(api.cacheScope) { SidebarInventory(api) }
    var pinAction by remember(api.cacheScope) { mutableStateOf<SidebarPinAction?>(null) }
    var sessionAction by remember(api.cacheScope) { mutableStateOf<SideSession?>(null) }
    val showingArchive = inventory.showingArchive
    val foreground = LocalAppActive.current
    LaunchedEffect(directory, foreground, open) { if (foreground && open) directory.refresh() }
    var query by rememberSaveable(api.cacheScope) { mutableStateOf("") }
    val phone = LocalConfiguration.current.smallestScreenWidthDp < 600
    var searchExpanded by rememberSaveable(api.cacheScope) { mutableStateOf(false) }
    val requester = remember { FocusRequester() }
    LaunchedEffect(open, phone) {
        if (!open && phone) { searchExpanded = false; query = "" }
    }
    val term = query.trim()
    var searching by remember { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    val expanded = remember(api.cacheScope) { mutableStateMapOf<Pair<Boolean, String>, Boolean>() }
    var refresh by remember(inventory) { mutableIntStateOf(0) }
    var pullRefresh by remember(inventory, showingArchive, foreground, inventory.refreshRequest) {
        mutableStateOf<Int?>(null)
    }
    val refreshingByPull = pullRefresh == refresh
    var searchRequest by remember(term, showingArchive) { mutableIntStateOf(0) }
    var archived by remember(term, showingArchive) { mutableStateOf(false) }
    var hits by remember(term, archived, showingArchive) { mutableStateOf(emptyList<JSONObject>()) }
    var searchBusy by remember(term, showingArchive) { mutableStateOf(false) }
    var searchError by remember(term, showingArchive) { mutableStateOf("") }
    LaunchedEffect(inventory, refresh, foreground, showingArchive, inventory.refreshRequest) {
        if (foreground) inventory.load(force = refreshingByPull)
    }
    LaunchedEffect(inventory, foreground) {
        if (!foreground) return@LaunchedEffect
        var revision: Pair<Long, String>? = null
        while (true) {
            val previousRuns = inventory.activity.toolObjects("running").mapTo(mutableSetOf()) { it.toolString("id") }
            inventory.poll()
            val hasNewConversation = inventory.activity.toolObjects("running").any { run ->
                val id = run.toolString("conversation_id").ifBlank { run.toolString("session_id") }
                run.toolString("id") !in previousRuns && id.isNotEmpty() &&
                    !inventory.hasSavedSession(id)
            }
            val changed =
                inventory.activity.optLong("title_revision") to
                    inventory.activity.toolObjects("finished").firstOrNull().toolString("id")
            if (hasNewConversation || revision != null && changed != revision) refresh++
            revision = changed
            delay(2200)
        }
    }
    LaunchedEffect(api, term, searchRequest, archived, showingArchive, inventory.listRevision) {
        if (searchRequest == 0 || term.isBlank())
            return@LaunchedEffect
        searchBusy = true
        searchError = ""
        try {
            val reply =
                api.get(
                    toolUrl(
                        "/api/conversations/search",
                        "q" to term,
                        "archived" to (showingArchive || archived).toString(),
                        "archived_only" to showingArchive.toString(),
                        "limit" to "50",
                    )
                )
            hits = reply.toolObjects("hits")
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
        searchRequest++
    }
    val runBySession by remember(inventory) {
        derivedStateOf {
            inventory.activity.toolObjects("running")
                .map { inventory.activityRow(it, true) }
                .filterNot { inventory.teams.isMember(it.target) }
                .distinctBy { it.key }
                .associateBy { it.key }
        }
    }
    val groups by remember(inventory, term) {
        derivedStateOf { inventory.groups("all", term, runBySession.values) }
    }
    val byName = remember(groups) { groups.groupBy { it.title } }
    val openGroups =
        groups.mapIndexedNotNull { index, group ->
            val open =
                expanded[showingArchive to group.key]
                    ?: (index == 0 || group.pinned || term.isNotEmpty() || group.rows.any { it.isSelected(selected) })
            group.key.takeIf { open }
        }.toSet()
    val attention =
        inventory.activity.toolObjects("attention").map { item -> inventory.activityRow(item, false) to item }
            .filterNot { inventory.teams.isMember(it.first.target) }
            .associate { (row, item) -> row.key to item }
    val known = inventory.sessions.map { it.key }.toSet()
    val unlisted = if (showingArchive) emptyList() else
        attention
            .filterKeys { it !in known && it !in runBySession }
            .values
            .map { inventory.activityRow(it, false) }
            .filter {
                !it.target.archived && !inventory.teams.isMember(it.target) &&
                    (term.isBlank() ||
                        it.target.title.contains(term, true) ||
                        it.target.provider.contains(term, true))
            }
    val choose: (SideSession) -> Unit = { row ->
        val run = runBySession[row.key]
        onSelect(run?.target ?: row.target)
    }
    val searchResults =
        hits.distinctBy { it.optJSONObject("conversation").toolString("id") }
            .filter {
                val conv = it.optJSONObject("conversation")
                conv.toolString("id").isNotEmpty() && (!showingArchive || conv?.optBoolean("archived") == true) &&
                    SideSession.from(conv)?.let { !inventory.teams.isMember(it.target) } == true
            }
    Column(
        Modifier.fillMaxSize()
            .background(p.paper)
            .padding(horizontal = 16.dp)
            .padding(top = 7.dp, bottom = 6.dp),
        verticalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        if (!phone || !searchExpanded) Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Image(
                NaroTheme.brandPainter(),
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
                    val engine = selected?.activeProvider?.ifBlank { selected.provider } ?: "codex"
                    onSelect(
                        ConversationTarget(
                            engine,
                            "",
                            selected?.directory.orEmpty(),
                            projectId = selected?.projectId.orEmpty(),
                        )
                    )
                },
                tinted = true,
            )
            if (phone) ToolButton("search", tr("搜索会话", "Search chats", "会話を検索"), { searchExpanded = true }, filled = true)
            ToolButton("arrow-left", tr("返回会话", "Back to chat", "チャットに戻る"), onClose, filled = true)
        }
        val hint = tr("搜索会话或目录", "Search chats or folders", "会話やフォルダーを検索")
        if (!phone || searchExpanded) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                Modifier.weight(1f)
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
                        .focusRequester(requester)
                        .onFocusChanged { searching = it.isFocused }
                        .semantics { contentDescription = hint },
                    singleLine = true,
                    textStyle = TextStyle(color = p.ink, fontSize = 15.sp),
                    cursorBrush = SolidColor(p.green),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions =
                        KeyboardActions(
                            onSearch = {
                                if (term.isNotBlank())
                                    startSearch()
                                else focus.clearFocus()
                            }
                        ),
                    decorationBox = { field ->
                        Box {
                            if (query.isEmpty()) Text(hint, color = p.placeholder, fontSize = 15.sp)
                            field()
                        }
                    },
                )
                if (query.isNotEmpty())
                    ToolButton("close", tr("清空搜索", "Clear search", "検索を消去"), { query = "" })
            }
            if (phone) {
                LaunchedEffect(Unit) { requester.requestFocus() }
                ToolButton("close", tr("取消搜索", "Cancel search", "検索を終了"), {
                    focus.clearFocus()
                    query = ""
                    searchExpanded = false
                }, filled = true)
            }
        }
        val devices = directory.devices
        val deviceRowState = rememberLazyListState()
        val activeIndex = devices.indexOfFirst { it.address == api.address }
        LaunchedEffect(activeIndex, open) {
            if (open && activeIndex >= 0 &&
                deviceRowState.layoutInfo.visibleItemsInfo.none { it.index == activeIndex }) {
                deviceRowState.scrollToItem(activeIndex)
            }
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            LazyRow(
                modifier = Modifier.weight(1f).testTag("devices.tabs"),
                state = deviceRowState,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                items(devices, key = { it.address }) { device ->
                    val active = device.address == api.address
                    val online = if (active) inventory.online else device.online
                    val status = if (online) tr("在线", "Online", "オンライン") else tr("离线", "Offline", "オフライン")
                    Row(
                        Modifier.heightIn(min = 44.dp)
                            .wrapContentHeight()
                            .clip(CircleShape)
                            .background(if (active) p.softGreen else p.ink.copy(alpha = .05f))
                            .clickable(enabled = !directory.connecting, role = Role.Tab) {
                                if (!active) {
                                    focus.clearFocus()
                                    directory.connect(device.address)
                                }
                            }
                            .testTag("device." + device.address)
                            .semantics { this.selected = active; stateDescription = status }
                            .heightIn(min = 34.dp)
                            .padding(horizontal = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Spacer(Modifier.size(7.dp).background(if (online) p.online else p.muted, CircleShape))
                        val label = if (devices.count { it.name == device.name } > 1) {
                            val link = PairingLink.parse(device.address)
                            val detail = link?.deviceId?.takeIf { it.isNotEmpty() }?.take(8)
                                ?: android.net.Uri.parse(device.address).authority.orEmpty()
                            if (device.name == android.net.Uri.parse(device.address).host || device.name.isBlank()) detail
                            else "${device.name} · $detail"
                        } else device.name.ifBlank { device.address }
                        Text(
                            label, maxLines = 1, fontSize = 13.sp,
                            fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                            color = if (active) p.ink else p.muted,
                        )
                    }
                }
            }
            ToolButton("plus", tr("添加设备", "Add device", "デバイスを追加"), onAddDevice)
        }
        if (directory.connecting) {
            if (directory.verificationCode != null) {
                Text(tr("请在目标电脑核对验证码", "Confirm the code on the computer", "コンピュータでコードを確認") + " · " + directory.verificationCode)
                ToolAction(tr("取消"), onClick = directory::cancelPairing)
            } else LinearProgressIndicator(Modifier.fillMaxWidth())
        } else if (directory.issue.isNotEmpty()) {
            Text(pairingMessage(directory.issue), color = p.danger, fontSize = 13.sp)
        }
        ToolSegments(listOf(tr("项目"), tr("已归档")), if (showingArchive) 1 else 0) { index ->
            focus.clearFocus()
            inventory.showingArchive = index == 1
        }
        val listState = key(showingArchive) { rememberLazyListState() }
        PullToRefreshBox(
            inventory.loading && refreshingByPull,
            {
                if (foreground && !inventory.loading) {
                    refresh++
                    pullRefresh = refresh
                }
            },
            Modifier.weight(1f),
        ) {
            LazyColumn(
                Modifier.fillMaxSize().testTag("sessions.list"),
                state = listState,
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                if (term.isNotEmpty()) {
                    item {
                        ToolAction(
                            tr("全文搜索对话", "Search all messages", "すべてのメッセージを検索"),
                            !searchBusy,
                        ) {
                            startSearch()
                        }
                    }
                    if (searchRequest > 0) {
                        if (!showingArchive) item {
                            Row(
                                Modifier.fillMaxWidth().clickable { archived = !archived },
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                ToolLabel(
                                    tr("包含已归档会话")
                                )
                                Spacer(Modifier.weight(1f))
                                Switch(archived, { archived = it })
                            }
                        }
                        if (searchError.isNotBlank()) item { ToolLabel(searchError) }
                        items(searchResults) { hit ->
                            val conv = hit.optJSONObject("conversation")
                            val id = conv.toolString("id")
                            val provider = conv.toolString("last_provider").ifBlank { "codex" }
                            val title =
                                conv.toolString("title")
                                    .ifBlank { conv.toolString("preview") }
                                    .ifBlank { tr("未命名会话", "Untitled chat", "無題の会話") }
                            val projectName = hit.toolString("project_name")
                            val searchRow = SideSession.from(conv)
                            val searchScope = rememberCoroutineScope()
                            Column(
                                Modifier.fillMaxWidth()
                                    .clip(RoundedCornerShape(9.dp))
                                    .combinedClickable(
                                        onLongClickLabel = tr("更多会话操作"),
                                        onLongClick = searchRow?.let { row -> { sessionAction = row } },
                                    ) {
                                        searchScope.launch {
                                            val result =
                                                try {
                                                    api.get(
                                                        toolUrl(
                                                            "/api/conversations/${Uri.encode(id)}/occurrences",
                                                            "q" to term,
                                                        )
                                                    )
                                                } catch (e: CancellationException) {
                                                    throw e
                                                } catch (_: Exception) {
                                                    null
                                                }
                                            val turnSeq =
                                                result
                                                    .toolObjects("occurrences")
                                                    .firstOrNull()
                                                    ?.optLong("turn_seq", 0L)
                                                    ?: 0L
                                            val turnId = if (turnSeq > 0L) "turn-$turnSeq" else ""
                                            onSelect(
                                                ConversationTarget(
                                                    provider,
                                                    id,
                                                    conv.toolString("cwd"),
                                                    title,
                                                    projectId = conv.toolString("project_id"),
                                                    activeProvider = provider,
                                                    turnId = turnId,
                                                    searchTerm = term,
                                                    archived = conv?.optBoolean("archived") == true,
                                                )
                                            )
                                        }
                                    }
                                    .padding(8.dp)
                            ) {
                                Text(title, fontSize = 15.sp, color = p.ink, maxLines = 2)
                                if (projectName.isNotBlank()) {
                                    Text(projectName, fontSize = 11.sp, color = p.muted, maxLines = 1)
                                }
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
                        else if (searchResults.isEmpty() && searchError.isEmpty())
                            item {
                                ToolLabel(tr("没有匹配的消息", "No matching messages", "一致するメッセージはありません"))
                            }
                    }
                }
                if (unlisted.isNotEmpty()) {
                    item { ToolLabel(tr("待查看", "Needs attention", "要確認")) }
                    items(unlisted, key = { "alert:" + it.key }) { row ->
                        SideRow(row, selected, false, attention[row.key]) { choose(row) }
                    }
                }
                val warning =
                    inventory.warnings.values.firstOrNull { it.isNotBlank() }
                if (warning != null) item { ToolLabel(warning) }
                if (groups.isEmpty() && unlisted.isEmpty() && warning == null)
                    item {
                        if (inventory.loadingInitialList && !refreshingByPull && searchRequest == 0)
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
                        else if (!inventory.loadingInitialList)
                            ToolLabel(
                                if (showingArchive && term.isEmpty())
                                    tr("暂无归档会话")
                                else if (term.isEmpty())
                                    tr("暂无本机项目或会话", "No projects or chats", "プロジェクトや会話がありません")
                                else
                                    tr(
                                        "没有匹配的项目或会话",
                                        "No matching projects or chats",
                                        "一致するプロジェクトや会話がありません",
                                    )
                            )
                    }
                for (group in groups) {
                    val open = group.key in openGroups
                    stickyHeader(key = "heading:" + group.key) {
                        val pinnedStatus = tr("已置顶")
                        val label = tr(if (group.pinned) "取消置顶" else "置顶项目")
                        val projectPin: (() -> Unit)? =
                            if (showingArchive || group.projectId.isEmpty()) null
                            else ({
                                pinAction = SidebarPinAction(SidebarPin.Project, group.projectId, label, !group.pinned)
                            })
                        Row(
                            Modifier.fillMaxWidth().background(p.paper),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Row(
                                Modifier.weight(1f)
                                    .clip(RoundedCornerShape(9.dp))
                                    .combinedClickable(
                                        onClick = { expanded[showingArchive to group.key] = !open },
                                        onLongClickLabel = label,
                                        onLongClick = projectPin,
                                    )
                                    .testTag("sessions.group." + group.key)
                                    .semantics { if (group.pinned) stateDescription = pinnedStatus }
                                    .heightIn(min = 44.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(7.dp),
                            ) {
                                ToolIcon(if (open) "down" else "right", p.muted, 12.dp)
                                if (group.pinned) SidebarPinIcon(p.muted)
                                Box(Modifier.testTag("sessions.folder")) {
                                    ToolIcon("folder", p.muted, 17.dp)
                                }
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
                                                    else "项目"
                                                ) + " · " + group.path
                                            } else group.path,
                                            fontSize = 11.sp,
                                            color = p.muted,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                }
                                if (!open) {
                                    val teamNames = group.rows.map { inventory.teamName(it.target) }.filter(String::isNotBlank).distinct()
                                    if (teamNames.isNotEmpty()) Text(
                                        teamNames.joinToString(" · "), Modifier.widthIn(max = 100.dp), color = p.muted,
                                        fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                    )
                                    AttentionBadges(group.rows.mapNotNull { attention[it.key] })
                                    if (group.rows.any { inventory.hasTeamAttention(it.target) }) TeamAlertDot()
                                    if (group.rows.any { it.sending || it.key in runBySession || inventory.hasTeamActivity(it.target) })
                                        SidebarRunningIndicator()
                                }
                                Text(group.rows.size.toString(), fontSize = 12.sp, color = p.muted)
                            }
                            if (!showingArchive && group.path.isNotEmpty())
                                ToolButton(
                                    "plus",
                                    tr("新建会话", "New chat", "新しい会話") + " · " + group.title,
                                    {
                                        expanded[showingArchive to group.key] = true
                                        val engine =
                                            selected?.activeProvider?.ifBlank { selected.provider } ?: "codex"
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
                    if (open) {
                        val (pinnedRows, otherRows) = group.rows.partition { it.pinned }
                        for (row in pinnedRows + otherRows) {
                            item(key = "row:" + row.key) {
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
                                        longClickLabel = tr("更多会话操作"),
                                        onLongClick = if (row.target.id.isEmpty()) null else ({ sessionAction = row }),
                                    ) {
                                        choose(row)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if (!searching) {
            HorizontalDivider(color = p.line, thickness = .5.dp)
            Row(
                Modifier.fillMaxWidth().padding(top = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SidebarFooterButton(
                    tr("用量", "Usage", "使用量"),
                    { onOpenTools("usage") },
                    Modifier.weight(1f),
                ) {
                    ToolIcon("usage", p.muted, 16.dp)
                }
                SidebarFooterButton(
                    tr("设置", "Settings", "設定"),
                    onSettings,
                    Modifier.weight(1f),
                ) {
                    Icon(
                        painterResource(R.drawable.sidebar_settings),
                        contentDescription = null,
                        modifier = Modifier.size(16.dp),
                        tint = p.muted,
                    )
                }
            }
        }
    }
    sessionAction?.let { row ->
        val known = inventory.session(row.target.provider, row.target.id) ?: row
        val pinLabel = tr(if (known.pinned) "取消置顶" else "置顶会话")
        SessionActionPopup(
            api, known.target, known.sending || known.key in runBySession,
            onMutation = { updated -> onSessionAction(known.target, updated) },
            close = { sessionAction = null },
            pin = pinLabel to {
                pinAction = SidebarPinAction(SidebarPin.Conversation, known.target.id, pinLabel, !known.pinned)
            },
        )
    }
    pinAction?.let { action ->
        AlertDialog(
            onDismissRequest = { pinAction = null },
            title = { Text(action.label) },
            dismissButton = { TextButton(onClick = { pinAction = null }) { Text(tr("取消")) } },
            confirmButton = {
                TextButton(onClick = {
                    pinAction = null
                    inventory.setPinned(action.kind, action.id, action.pinned) {
                        Toast.makeText(context.applicationContext, pinError, Toast.LENGTH_SHORT).show()
                    }
                }) { Text(tr("确认")) }
            },
        )
    }
}

@Composable
private fun SidebarFooterButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: @Composable () -> Unit,
) {
    val p = NaroTheme.colors
    Row(
        modifier
            .heightIn(min = 44.dp)
            .clip(RoundedCornerShape(8.dp))
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label }
            .padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon()
        Text(label, fontSize = 13.sp, color = p.ink, maxLines = 1)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SideRow(
    row: SideSession,
    selected: ConversationTarget?,
    running: Boolean,
    attention: JSONObject?,
    longClickLabel: String? = null,
    onLongClick: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    val pinnedStatus = tr("已置顶")
    val sendingStatus = tr("发送中")
    val active = row.isSelected(selected)
    val inventory = LocalSessionInventory.current
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (active) p.softGreen else Color.Transparent)
            .combinedClickable(onClick = onClick, onLongClickLabel = longClickLabel, onLongClick = onLongClick)
            .testTag("sessions.row." + row.key)
            .semantics {
                this.selected = active
                if (row.pinned) stateDescription = pinnedStatus
                if (row.sending) stateDescription = sendingStatus
            }
            .heightIn(min = 44.dp)
            .padding(horizontal = 8.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (row.pinned) SidebarPinIcon(p.muted)
                Text(
                    row.target.title.ifBlank { tr("未命名会话", "Untitled chat", "無題の会話") },
                    color = p.ink,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            val language = LocalPrefs.current.language
            val zone = LocalDeviceTimeZone.current
            val date =
                remember(row.updated, language, zone) {
                    if (row.updated > 0) {
                        val locale = Locale.forLanguageTag(language)
                        val pattern = DateFormat.getBestDateTimePattern(locale, "MMMd")
                        SimpleDateFormat(pattern, locale).apply { timeZone = zone }
                            .format(Date(row.updated * 1000L))
                    } else ""
                }
            val providers =
                (if (row.engines.size > 1) row.engines
                else listOf(row.target.activeProvider.ifBlank { row.target.provider }))
                    .filter { it.isNotBlank() }.distinct()
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                for (provider in providers) SidebarProviderLogo(provider)
                val team = inventory?.teamName(row.target).orEmpty()
                if (team.isNotEmpty()) Text(team, color = p.muted, fontSize = 12.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (date.isNotEmpty()) Text(
                    date,
                    color = p.muted,
                    fontSize = 12.sp,
                    maxLines = 1,
                )
            }
        }
        AttentionBadges(listOfNotNull(attention))
        if (inventory?.hasTeamAttention(row.target) == true) TeamAlertDot()
        if (running || row.sending || inventory?.hasTeamActivity(row.target) == true) SidebarRunningIndicator()
    }
}

@Composable
private fun SidebarProviderLogo(provider: String) {
    val p = NaroTheme.colors
    val name = sidebarEngineName(provider)
    if (provider in chatEngines) {
        EngineLogo(
            provider,
            modifier = Modifier.testTag("sessions.provider.$provider"),
            contentDescription = name,
        )
    } else {
        Text(name, color = p.muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
internal fun SidebarPinIcon(color: Color) {
    Canvas(Modifier.size(13.dp).clearAndSetSemantics { testTag = "sessions.pin" }) {
        val unit = size.width / 24f
        withTransform({ scale(unit, unit, Offset.Zero) }) {
            val outline = Path().apply {
                moveTo(8f, 3f)
                lineTo(16f, 3f)
                lineTo(16f, 10f)
                lineTo(20f, 14f)
                lineTo(4f, 14f)
                lineTo(8f, 10f)
                close()
            }
            drawPath(outline, color, style = Stroke(1.9f, cap = StrokeCap.Round, join = StrokeJoin.Round))
            drawLine(color, Offset(12f, 14f), Offset(12f, 21f), 1.9f, StrokeCap.Round)
        }
    }
}

@Composable
private fun SidebarRunningIndicator() {
    val desc = tr("正在运行", "Running", "実行中")
    NaroRunIndicator(
        modifier = Modifier.semantics { contentDescription = desc },
        size = 16.dp,
    )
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
