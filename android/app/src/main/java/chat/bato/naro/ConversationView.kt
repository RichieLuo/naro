package chat.bato.naro

import android.content.Context
import android.content.ContextWrapper
import android.view.HapticFeedbackConstants
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
internal fun ChatLabel(
    value: String,
    size: Int = 15,
    bold: Boolean = false,
    color: Color = NaroTheme.colors.ink,
    modifier: Modifier = Modifier,
    lines: Int = Int.MAX_VALUE,
) {
    Text(
        value,
        modifier = modifier,
        color = color,
        fontSize = size.sp,
        lineHeight = (size * 1.32).sp,
        fontWeight = if (bold) FontWeight.SemiBold else FontWeight.Normal,
        maxLines = lines,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
internal fun ChatChip(
    title: String,
    selected: Boolean = false,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    Box(
        Modifier.heightIn(min = 38.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(if (selected) p.tint else p.soft)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        ChatLabel(
            title,
            14,
            selected,
            if (!enabled) p.muted.copy(alpha = .55f) else if (selected) p.accent else p.ink,
        )
    }
}

@Composable
internal fun ChatGlyph(
    icon: String,
    label: String,
    modifier: Modifier = Modifier,
    filled: Boolean = false,
    enabled: Boolean = true,
    color: Color = NaroTheme.colors.ink,
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    Box(
        modifier
            .size(44.dp)
            .clip(CircleShape)
            .background(if (filled) p.soft else Color.Transparent)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        ChatIcon(icon, if (enabled) color else p.muted.copy(alpha = .6f))
    }
}

@Composable
internal fun ConversationToolbarButton(
    icon: String,
    label: String,
    active: Boolean = false,
    onClick: () -> Unit,
) {
    val p = NaroTheme.colors
    Box(
        Modifier.minimumInteractiveComponentSize()
            .size(44.dp)
            .clip(CircleShape)
            .background(if (active) p.tint else p.paper)
            .border(1.dp, if (active) p.tintLine else p.line, CircleShape)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        ChatIcon(icon, if (active) p.accent else p.ink)
    }
}

@Composable
fun ConversationScreen(
    api: NaroApi,
    session: ConversationTarget?,
    onOpenSidebar: () -> Unit,
    onOpenTools: (String) -> Unit,
    onSession: (ConversationTarget) -> Unit,
    sendMode: String,
    visible: Boolean = true,
    draftEpoch: Int = 0,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    val sessions =
        remember(context) {
            val activity =
                generateSequence(context as Context?) { (it as? ContextWrapper)?.baseContext }
                    .filterIsInstance<ComponentActivity>()
                    .first()
            ViewModelProvider(activity)[ChatSessionsViewModel::class.java]
        }
    val state =
        remember(api, api.cacheScope, session?.provider, session?.id, session?.liveId, draftEpoch) {
            sessions.conversation(api, context, session, draftEpoch)
        }
    LaunchedEffect(state, session?.title) {
        if (session?.id == state.id && !session?.title.isNullOrBlank())
            state.title = session!!.title
    }
    val latestSession by rememberUpdatedState(onSession)
    LaunchedEffect(
        state,
        state.id,
        state.run,
        state.title,
        state.cwd,
        state.provider,
        state.project,
        state.selectedModel,
    ) {
        if (
            state.id.isNotBlank() ||
                state.run.isNotBlank() ||
                state.cwd.isNotBlank() ||
                state.provider != "codex" ||
                state.selectedModel.isNotBlank()
        ) {
            val target =
                state
                    .toTarget()
                    .copy(
                        archived = session?.archived == true,
                        turnId = session?.turnId.orEmpty(),
                        searchTerm = session?.searchTerm.orEmpty(),
                    )
            if (session != target) latestSession(target)
        }
    }
    key(state) {
        val palette = NaroTheme.colors
        val displayedHelpers =
            state.helpers ?: teamReusable(state.baseProvider, state.id, state.run)
        val accessRevision = LocalSessionInventory.current?.teamAccessRevision ?: 0
        var observedAccessRevision by remember(state) { mutableIntStateOf(accessRevision) }
        LaunchedEffect(accessRevision) {
            if (accessRevision != observedAccessRevision) {
                state.helpers = null
                observedAccessRevision = accessRevision
            }
        }
        var panel by remember { mutableStateOf("") }
        var sheet by remember { mutableStateOf("") }
        var gallery by remember { mutableStateOf<Pair<List<ChatImage>, Int>?>(null) }
        val focus = LocalFocusManager.current
        val list = rememberLazyListState()
        val density = LocalDensity.current
        val scrollPolicy = remember { ChatScrollPolicy() }
        val scrollInput =
            remember(scrollPolicy) {
                object : NestedScrollConnection {
                    override fun onPreScroll(
                        available: Offset,
                        source: NestedScrollSource,
                    ): Offset {
                        if (source == NestedScrollSource.UserInput)
                            scrollPolicy.userScroll(available.y)
                        return Offset.Zero
                    }
                }
            }
        val atBottom by remember {
            derivedStateOf {
                list.firstVisibleItemIndex == 0 &&
                    list.firstVisibleItemScrollOffset <= with(density) { 26.dp.roundToPx() }
            }
        }
        val visibleTurns =
            remember(state.history, state.snapshot, state.outgoing.toList()) { state.turns() }
        val (modelChanges, recordedModel) = remember(visibleTurns, state.catalogs.toMap()) {
            var previous: ChatTurnModel? = null
            val changes = visibleTurns.map { turn ->
                val identity = turn.turnModel ?: return@map null
                val change = identity.changeFrom(previous, state.catalogs)
                if (identity.model.isNotBlank() || identity.provider != previous?.provider)
                    previous = identity
                change
            }
            changes to previous
        }
        val agents =
            remember(state.snapshot, state.history) {
                (state.history.rows("agents") +
                        visibleTurns.flatMap { it.entry.optJSONObject("work").rows("agents") })
                    .distinctBy { it.s("id") }
            }
        LaunchedEffect(state, state.id, state.historyRevision) {
            state.loadHistory(state.historyRevision > 0)
        }
        val owner = LocalLifecycleOwner.current
        LaunchedEffect(state, owner, visible) {
            if (visible)
                owner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                    while (true) {
                        delay(3000)
                        state.recoverUnconfirmed()
                        if (state.id.isNotBlank() && state.run.isBlank() && !state.sending)
                            state.loadHistory()
                    }
                }
        }
        val foreground = LocalAppActive.current
        LaunchedEffect(state, state.run, foreground) { if (foreground) state.watch(state.run) }
        LaunchedEffect(state.question.s("id"), visible) {
            if (visible && !state.question.s("id").isBlank() && sheet in listOf("", "question")) {
                focus.clearFocus()
                panel = ""
                sheet = "question"
            } else if (state.question == null && sheet == "question") sheet = ""
        }
        LaunchedEffect(state, state.provider) { state.loadCatalog(true) }
        LaunchedEffect(state, state.provider, state.permissionKey()) { state.loadPermission() }
        LaunchedEffect(state.finishedCount) {
            if (state.finishedCount > 0 && visible)
                view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        }
        LaunchedEffect(list) {
            snapshotFlow { list.isScrollInProgress to atBottom }
                .collect { (_, latest) -> scrollPolicy.layout(latest) }
        }
        LaunchedEffect(visibleTurns.size, state.snapshot, state.outgoing.size) {
            if (scrollPolicy.follow && !list.isScrollInProgress && !atBottom) list.scrollToItem(0)
        }
        LaunchedEffect(session?.turnId, state.history) {
            val id = session?.turnId.orEmpty()
            if (id.isNotBlank()) {
                val match =
                    visibleTurns.indexOfFirst {
                        it.entry.s("turn_id") == id || it.entry.s("id") == id
                    }
                if (match >= 0) {
                    scrollPolicy.pause()
                    list.scrollToItem(visibleTurns.size - match)
                }
            }
        }
        val closed = panel.isBlank() && sheet.isBlank() && gallery == null
        SessionReadReceipt(api, state, visible && closed && atBottom && !list.isScrollInProgress)
        fun show(value: String) {
            focus.clearFocus()
            panel = ""
            sheet = value
        }
        fun toggle(value: String) {
            focus.clearFocus()
            panel = if (panel == value) "" else value
        }
        val imagePicker =
            rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) {
                uris ->
                scope.launch { for (uri in uris.take(4)) addChatImage(state, uri) }
            }
        val photoPicker =
            rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(4)) {
                uris ->
                scope.launch { for (uri in uris.take(4)) addChatImage(state, uri) }
            }
        BackHandler(visible && (panel.isNotBlank() || sheet.isNotBlank() || gallery != null)) {
            if (gallery != null) gallery = null
            else if (sheet.isNotBlank()) sheet = "" else panel = ""
        }
        Column(
            Modifier.fillMaxSize().background(palette.background).topSafeDrawingPadding(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                Modifier.fillMaxWidth()
                    .heightIn(min = 56.dp)
                    .padding(horizontal = 10.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                ConversationToolbarButton("menu", tr("打开会话列表")) {
                    focus.clearFocus()
                    panel = ""
                    onOpenSidebar()
                }
                Column(Modifier.weight(1f).padding(horizontal = 7.dp)) {
                    ChatLabel(
                        if (state.fresh) "Naro"
                        else
                            state.title.ifBlank { if (state.id.isBlank()) "Naro" else tr("未命名会话") },
                        16,
                        true,
                        lines = 1,
                    )
                    if (!state.fresh)
                        ChatLabel(
                            listOf(chatEngine(state.baseProvider), chatFolder(state.cwd))
                                .filter { it.isNotBlank() }
                                .joinToString(" · "),
                            12,
                            color = palette.muted,
                            lines = 1,
                        )
                }
                if (state.cwd.isNotBlank())
                    ConversationToolbarButton("git", tr("Git 管理")) { onOpenTools("git") }
                if (state.id.isNotBlank())
                    SessionActionMenu(
                        api,
                        state.toTarget().copy(archived = session?.archived == true),
                        state.run.isNotBlank() || state.sending,
                        { next -> if (next == null) onOpenTools("new") else latestSession(next) },
                        { command -> state.restoreDraft(ChatDraft(command, emptyList())) },
                        { show("setup") },
                        { onOpenTools("workspace") },
                        contextUsage =
                            visibleTurns.asReversed().firstNotNullOfOrNull {
                                it.entry.optJSONObject("work")?.optJSONObject("context")
                            },
                    )
                ConversationToolbarButton("plus", tr("新建会话")) { onOpenTools("new") }
            }
            if (LocalSessionInventory.current?.offline == true) {
                ChatLabel(
                    tr("电脑未连接"),
                    13,
                    true,
                    palette.danger,
                    Modifier.clip(CircleShape)
                        .background(palette.dangerSurface)
                        .padding(horizontal = 14.dp, vertical = 7.dp),
                )
            }
            BoxWithConstraints(
                Modifier.weight(1f).widthIn(max = 760.dp).fillMaxWidth().sidebarTranscript(closed)
            ) {
                val height = maxHeight
                if (state.fresh && visibleTurns.isEmpty())
                    Column(
                        Modifier.fillMaxSize()
                            .verticalScroll(rememberScrollState())
                            .padding(horizontal = 16.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Spacer(
                            Modifier.height(
                                18.dp + if (height < 260.dp) 8.dp else minOf(76.dp, height * .12f)
                            )
                        )
                        ChatWelcome(state) { show("destination") }
                    }
                else {
                    LazyColumn(
                        state = list,
                        modifier = Modifier.fillMaxSize()
                            .padding(top = 6.dp)
                            .nestedScroll(scrollInput),
                        reverseLayout = true,
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(17.dp, Alignment.Top),
                    ) {
                        item(key = "run-status") {
                            Column(Modifier.fillMaxWidth().heightIn(min = 1.dp)) {
                                ChatRunStatus(state, sendMode, { show(it) })
                                if (state.previewModelChange) {
                                    ChatTurnModel(state.provider, state.selectedModel)
                                        .changeFrom(recordedModel, state.catalogs)?.let { ChatModelChangeNotice(it) }
                                }
                            }
                        }
                        items(
                            visibleTurns.size,
                            key = { reverse -> "turn:${visibleTurns.lastIndex-reverse}" },
                        ) { reverse ->
                            val at = visibleTurns.lastIndex - reverse
                            val turn = visibleTurns[at]
                            val sending = turn.outgoing?.takeIf { it.error == null }
                            val change = modelChanges[at] ?: sending?.let {
                                ChatTurnModel(it.engine, it.options.s("model")).changeFrom(recordedModel, state.catalogs)
                            }
                            Column(verticalArrangement = Arrangement.spacedBy(17.dp)) {
                                if (change != null) ChatModelChangeNotice(change)
                                ChatMessage(
                                    state,
                                    turn,
                                    session?.searchTerm.orEmpty(),
                                    { img ->
                                        val all = visibleTurns.flatMap { it.images }
                                        gallery = all to all.indexOf(img).coerceAtLeast(0)
                                    },
                                    { url -> onOpenTools("file:$url") },
                                    { failed -> sessions.send(state, sendMode, failed) },
                                    { failed ->
                                        state.outgoing.removeAll { it.id == failed.id }
                                        state.restoreDraft(failed.draft)
                                    },
                                )
                            }
                        }
                        if (state.readError.isNotBlank())
                            item { ChatLabel(tr(state.readError), 13, color = palette.danger) }
                        if (state.loading && visibleTurns.isEmpty())
                            item {
                                CircularProgressIndicator(
                                    Modifier.size(24.dp),
                                    color = palette.accent,
                                )
                            }
                    }
                    if (!scrollPolicy.follow && !atBottom)
                        ChatGlyph(
                            "down",
                            tr("回到最新消息"),
                            Modifier.align(Alignment.BottomEnd).padding(12.dp),
                            filled = true,
                        ) {
                            scrollPolicy.resume()
                            scope.launch { list.animateScrollToItem(0) }
                        }
                }
                if (panel.isNotBlank()) {
                    val panelShape = RoundedCornerShape(24.dp)
                    Box(
                        Modifier.fillMaxSize().pointerInput(panel) {
                            detectTapGestures { panel = "" }
                        }
                    )
                    Column(
                        Modifier.align(Alignment.BottomCenter)
                            .padding(horizontal = 12.dp, vertical = 3.dp)
                            .widthIn(max = 736.dp)
                            .fillMaxWidth()
                            .heightIn(max = height * .95f)
                            .clip(panelShape)
                            .background(palette.paper)
                            .border(1.dp, palette.line, panelShape)
                            .verticalScroll(rememberScrollState())
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        when (panel) {
                            "models" -> ChatModels(state)
                            "permissions" -> ChatPermissions(state)
                            "agents" -> ChatAgents(state, agents)
                        }
                    }
                }
            }
            if (agents.isNotEmpty())
                ChatChip(tr("智能体") + " · ${agents.size}", panel == "agents") { toggle("agents") }
            val composerShape = RoundedCornerShape(26.dp)
            Column(
                Modifier.widthIn(max = 760.dp)
                    .fillMaxWidth()
                    .padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 6.dp)
                    .clip(composerShape)
                    .background(palette.paper)
                    .border(
                        1.dp,
                        if (panel.isNotBlank()) palette.tintLine else palette.line,
                        composerShape,
                    )
                    .padding(horizontal = 10.dp, vertical = 6.dp)
            ) {
                if (state.withdrawn || state.parked.isNotEmpty())
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        if (state.withdrawn) ChatLabel(tr("正在修改已撤回的消息"), 12, color = palette.muted)
                        Spacer(Modifier.weight(1f))
                        if (state.parked.isNotEmpty())
                            ChatChip(tr("切换草稿")) { state.restoreDraft(state.parked.removeAt(0)) }
                    }
                if (state.images.isNotEmpty())
                    ChatImageStrip(
                        state,
                        state.images.toList(),
                        { image -> gallery = state.images.toList() to state.images.indexOf(image) },
                        { state.images.remove(it) },
                    )
                Box(
                    Modifier.fillMaxWidth()
                        .padding(start = 8.dp, end = 8.dp, top = 12.dp, bottom = 11.dp)
                ) {
                    val hint = tr("输入消息…", "Enter a message…", "メッセージを入力…")
                    val label = tr("消息", "Message", "メッセージ")
                    if (state.draft.isEmpty()) ChatLabel(hint, 16, color = palette.placeholder)
                    BasicTextField(
                        state.draft,
                        {
                            state.draft = it
                            panel = ""
                        },
                        Modifier.fillMaxWidth().semantics { contentDescription = label },
                        minLines = 2,
                        maxLines = 5,
                        textStyle =
                            TextStyle(color = palette.ink, fontSize = 16.sp, lineHeight = 21.sp),
                        cursorBrush = SolidColor(palette.accent),
                    )
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    var attach by remember { mutableStateOf(false) }
                    Box {
                        ChatGlyph(
                            "plus",
                            tr("附件与会话配置"),
                            Modifier.size(36.dp).background(palette.soft, CircleShape),
                        ) {
                            attach = true
                        }
                        DropdownMenu(attach, { attach = false }, containerColor = palette.paper) {
                            listOf("照片图库", "从文件选取", "粘贴", "会话配置").forEachIndexed { i, v
                                ->
                                DropdownMenuItem(
                                    text = { ChatLabel(tr(v)) },
                                    onClick = {
                                        attach = false
                                        panel = ""
                                        when (i) {
                                            0 ->
                                                photoPicker.launch(
                                                    androidx.activity.result.PickVisualMediaRequest(
                                                        ActivityResultContracts.PickVisualMedia
                                                            .ImageOnly
                                                    )
                                                )
                                            1 -> imagePicker.launch(arrayOf("image/*"))
                                            2 -> {
                                                val uri =
                                                    (context.getSystemService(
                                                            android.content.Context
                                                                .CLIPBOARD_SERVICE
                                                        ) as android.content.ClipboardManager)
                                                        .primaryClip
                                                        ?.takeIf { it.itemCount > 0 }
                                                        ?.getItemAt(0)
                                                        ?.uri
                                                if (uri != null)
                                                    scope.launch { addChatImage(state, uri) }
                                                else state.notice = "请选择 PNG、JPEG、GIF 或 WebP 图片。"
                                            }
                                            3 -> show("setup")
                                        }
                                    },
                                )
                            }
                        }
                    }
                    if (state.catalog.rows("permission_modes").isNotEmpty()) {
                        val mode =
                            state.permission.ifBlank { state.catalog.s("default_permission_mode") }
                        val icon =
                            when (mode) {
                                "",
                                "request-approval",
                                "manual",
                                "default" -> "lock"
                                "full-access",
                                "bypassPermissions" -> "unlock"
                                "approve-for-me",
                                "auto" -> "shield"
                                else -> "permissions"
                            }
                        ChatGlyph(
                            icon,
                            tr("权限"),
                            Modifier.size(38.dp),
                            color = if (icon == "unlock") palette.danger else palette.muted,
                        ) {
                            toggle("permissions")
                        }
                    }
                    Spacer(Modifier.weight(.15f))
                    if (state.supportsFast)
                        ChatGlyph(
                            "bolt",
                            tr("快速模式"),
                            Modifier.size(34.dp)
                                .background(
                                    if (state.effectiveFast) palette.tint else Color.Transparent,
                                    CircleShape,
                                ),
                            color = if (state.effectiveFast) palette.accent else palette.muted,
                        ) {
                            panel = ""
                            state.fast = !state.effectiveFast
                            state.saveModel()
                            view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                        }
                    val modelLabel =
                        state.choice.s("label").ifBlank {
                            state.selectedModel.ifBlank { tr("选择模型") }
                        }
                    val effortLabel =
                        state.choice
                            .rows("reasoning_efforts")
                            .firstOrNull { it.s("id") == state.effectiveEffort }
                            .s("label")
                    val modelsExpanded = panel == "models"
                    val chevronRotation by animateFloatAsState(
                        targetValue = if (modelsExpanded) 180f else 0f,
                        animationSpec = tween(150),
                        label = "Model chevron rotation",
                    )
                    Row(
                        Modifier.weight(1f)
                            .heightIn(min = 36.dp)
                            .clip(CircleShape)
                            .background(if (modelsExpanded) palette.tint else palette.soft)
                            .testTag("conversation.models")
                            .clickable(role = Role.Button) { toggle("models") }
                            .padding(horizontal = 6.dp),
                        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterHorizontally),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        ChatLabel(
                            listOf(
                                    modelLabel,
                                    effortLabel.takeIf { it.isNotBlank() }?.let { tr(it) },
                                )
                                .filterNotNull()
                                .joinToString(" · "),
                            13,
                            true,
                            palette.muted,
                            modifier = Modifier.weight(1f, fill = false),
                            lines = 1,
                        )
                        ChatIcon(
                            "down",
                            if (modelsExpanded) palette.accent else palette.muted,
                            14.dp,
                            modifier = Modifier.rotate(chevronRotation),
                        )
                    }
                    Spacer(Modifier.width(5.dp))
                    val stop =
                        state.run.isNotBlank() && state.draft.isBlank() && state.images.isEmpty()
                    val active = if (stop) !state.acting else state.canSend
                    val label =
                        tr(
                            if (stop) "停止回复"
                            else if (state.run.isBlank()) "发送"
                            else if (
                                sendMode == "steer" &&
                                    state.provider ==
                                        state.snapshot.s("provider").ifBlank {
                                            state.snapshot.s("active_provider")
                                        }
                            )
                                "引导会话"
                            else "加入队列"
                        )
                    Box(
                        Modifier.size(38.dp)
                            .clip(CircleShape)
                            .background(
                                if (stop) palette.dangerSurface
                                else if (active) palette.accent else palette.soft
                            )
                            .clickable(enabled = active) {
                                panel = ""
                                if (stop)
                                    scope.launch { state.stop() }
                                else {
                                    focus.clearFocus()
                                    scrollPolicy.resume()
                                    sessions.send(state, sendMode)
                                }
                            }
                            .semantics { contentDescription = label },
                        contentAlignment = Alignment.Center,
                    ) {
                        ChatIcon(
                            if (stop) "stop" else "up",
                            if (stop) palette.danger
                            else if (active) palette.onAccent else palette.muted.copy(alpha = .5f),
                        )
                    }
                }
                if (state.notice.isNotBlank())
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        ChatLabel(
                            tr(state.notice),
                            13,
                            color = palette.danger,
                            modifier = Modifier.weight(1f),
                        )
                        ChatGlyph("close", tr("关闭")) { state.notice = "" }
                    }
            }
        }
        when (sheet) {
            "destination" -> ChatDestination(state) { sheet = "" }
            "setup" -> ChatSetup(state) { sheet = "" }
            "question" -> ChatQuestion(state) { sheet = "" }
            "approval" -> ChatApprovalDetails(state) { sheet = "" }
            "helpers",
            "helperActivity" ->
                ChatHelpers(
                    api,
                    state.provider,
                    state.id,
                    state.run,
                    state.cwd,
                    sheet,
                    { sheet = "" },
                    displayedHelpers,
                    {
                        state.helpers = it
                        sheet = ""
                    },
                )
        }
        gallery?.let { ChatGallery(state, it.first, it.second) { gallery = null } }
    }
}

@Composable
private fun ChatWelcome(state: ChatState, onDestination: () -> Unit) {
    val p = NaroTheme.colors
    Column(
        Modifier.widthIn(max = 408.dp).fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Image(
                painterResource(R.drawable.naro_brand),
                null,
                Modifier.size(40.dp).clip(RoundedCornerShape(11.dp)),
            )
            ChatLabel(tr("新建会话"), 28, true)
        }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ChatLabel(tr("工作目录"), 13, true, p.muted, Modifier.padding(start = 4.dp))
            Row(
                Modifier.fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .clip(RoundedCornerShape(16.dp))
                    .background(p.soft)
                    .clickable(role = Role.Button, onClick = onDestination)
                    .padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                ChatIcon("folder", p.accent)
                ChatLabel(
                    chatFolder(state.cwd).ifBlank { tr("选择项目或文件夹") },
                    15,
                    color = if (state.cwd.isBlank()) p.muted else p.ink,
                    modifier = Modifier.weight(1f),
                    lines = 1,
                )
                ChatIcon("chevrons", p.muted)
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ChatLabel(tr("引擎"), 13, true, p.muted, Modifier.padding(start = 4.dp))
            ChatEnginePicker(state.provider, welcome = true, onSelect = state::chooseProvider)
        }
    }
}

@Composable
internal fun ChatEnginePicker(
    provider: String,
    welcome: Boolean = false,
    onSelect: (String) -> Unit,
) {
    val p = NaroTheme.colors
    val shape = if (welcome) CircleShape else RoundedCornerShape(10.dp)
    Row(
        Modifier.fillMaxWidth()
            .clip(shape)
            .background(p.soft)
            .padding(2.dp)
    ) {
        chatEngines.forEach { key ->
            val chosen = key == provider
            Box(
                Modifier.weight(1f)
                    .height(if (welcome) 44.dp else 34.dp)
                    .clip(shape)
                    .background(if (chosen) p.tint else Color.Transparent)
                    .clickable { onSelect(key) },
                contentAlignment = Alignment.Center,
            ) {
                ChatLabel(chatEngine(key), 13, chosen, if (chosen) p.ink else p.muted, lines = 1)
            }
        }
    }
}
