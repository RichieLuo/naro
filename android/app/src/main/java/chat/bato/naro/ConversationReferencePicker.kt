package chat.bato.naro

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.io.IOException
import kotlinx.coroutines.launch
import org.json.JSONObject

private data class ReferenceOption(
    val reference: ChatReference,
    val providers: List<String>,
    val projectId: String,
    val project: String,
) {
    companion object {
        fun from(item: JSONObject): ReferenceOption? {
            val reference = ChatReference.from(item) ?: return null
            val project = item.s("project")
            val providers = (item.strings("linked_providers") + item.s("provider"))
                .filter { it.isNotBlank() }.distinct()
            return ReferenceOption(reference, providers, item.s("project_id").ifEmpty { project }, project)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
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
    val currentProject = s.project.takeIf { sameDevice && it.isNotEmpty() }
    var search by remember { mutableStateOf("") }
    val term = search.trim()
    var candidates by remember(address) { mutableStateOf<List<ReferenceOption>?>(null) }
    var warning by remember(address) { mutableStateOf("") }
    var picking by remember(address) { mutableStateOf<String?>(null) }
    val expanded = remember(address) { mutableStateMapOf<String, Boolean>() }
    val searchExpanded = remember(address, term) { mutableStateMapOf<String, Boolean>() }
    val listState = rememberLazyListState()
    LaunchedEffect(s, address) {
        try {
            val path = "/api/conversation-references"
            val result = if (sameDevice) s.api.get(path) else requireNotNull(directory).requestReference(address, path).second
            candidates = result.rows("items").mapNotNull { ReferenceOption.from(it) }
        } catch (error: Exception) {
            warning = if (error is NaroHttpError && error.status == 404) {
                "电脑端版本暂不支持引用会话。"
            } else chatFailure(error)
        }
    }
    LaunchedEffect(address, term) { listState.scrollToItem(0) }

    val groups = candidates.orEmpty().filter { option ->
        val id = option.reference.id
        (!sameDevice || id != s.id) &&
            s.references.none { if (sameDevice) it.id == id else it.deviceId == sourceId && it.conversationId == id } &&
            (option.reference.title.contains(term, ignoreCase = true) || option.project.contains(term, ignoreCase = true))
    }.groupBy(ReferenceOption::projectId).entries.sortedBy { if (it.key == currentProject) 0 else 1 }

    fun attach(reference: ChatReference) {
        if (picking != null) return
        if (sameDevice) {
            choose(reference)
            return
        }
        picking = reference.id
        warning = ""
        scope.launch {
            try {
                val destination = s.api.get("/api/conversation-references/context").getString("device_id")
                val (_, auth) = requireNotNull(directory).requestReference(
                    address, "/api/conversation-references/${segmentChat(reference.id)}/grant",
                    chatJson("destination_device_id" to destination),
                )
                val result = s.api.post(
                    "/api/conversation-references/link",
                    chatJson("device_id" to sourceId, "grant" to auth.getString("grant")),
                )
                choose(ChatReference.from(result) ?: throw IOException(unavailableConversationReference))
            } catch (error: Exception) {
                warning = chatFailure(error)
            } finally {
                picking = null
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = dismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = palette.paper,
        contentColor = palette.ink,
        dragHandle = {
            Box(
                Modifier.fillMaxWidth().padding(top = 9.dp, bottom = 5.dp),
                contentAlignment = Alignment.Center,
            ) {
                Spacer(Modifier.size(width = 32.dp, height = 4.dp).background(palette.line, CircleShape))
            }
        },
    ) {
        val focus = LocalFocusManager.current
        Column(Modifier.fillMaxWidth().fillMaxHeight(.94f)) {
            Row(
                Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ChatLabel(
                    tr("引用会话"), 22, bold = true,
                    modifier = Modifier.weight(1f).semantics { heading() }.testTag("conversation.referencePickerTitle"),
                )
                ToolButton("close", tr("关闭"), dismiss, filled = true)
            }
            if (devices.size > 1) {
                ReferenceDeviceTabs(devices, address, picking == null) {
                    focus.clearFocus()
                    address = it
                }
            }
            ReferenceSearch(
                search,
                onQueryChange = { search = it },
                onSubmit = { focus.clearFocus() },
                enabled = picking == null,
                modifier = Modifier.padding(horizontal = 20.dp).padding(top = 4.dp, bottom = 14.dp),
            )
            if (warning.isNotEmpty() && candidates != null) {
                ChatLabel(
                    tr(warning), 13, color = palette.danger,
                    modifier = Modifier.padding(horizontal = 20.dp).padding(bottom = 10.dp),
                )
            }
            HorizontalDivider(color = palette.line)
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f).testTag("conversation.referenceList"),
                state = listState,
                contentPadding = PaddingValues(start = 20.dp, end = 20.dp, bottom = 14.dp),
            ) {
                when {
                    warning.isNotEmpty() && candidates == null -> item {
                        ReferenceListStatus(tr(warning), isError = true)
                    }
                    candidates == null -> item {
                        ReferenceListStatus(tr("正在加载会话…"), loading = true)
                    }
                    groups.isEmpty() && warning.isEmpty() -> item {
                        ReferenceListStatus(tr(if (term.isEmpty()) "没有可引用的会话" else "没有匹配的会话"))
                    }
                }
                groups.forEachIndexed { index, (id, options) ->
                    val expansion = if (term.isEmpty()) expanded else searchExpanded
                    val open = expansion[id] ?: (term.isNotEmpty() || index == 0)
                    stickyHeader(key = "project:$id") {
                        ReferenceProjectHeading(id, options.first().project, options.size, id == currentProject,
                            open, picking == null) { expansion[id] = !open }
                    }
                    if (open) {
                        items(options, key = { "reference:" + it.reference.id }) { option ->
                            ReferenceSessionRow(option, picking == null, picking == option.reference.id) {
                                focus.clearFocus()
                                attach(option.reference)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReferenceDeviceTabs(devices: List<DeviceRow>, selected: String, enabled: Boolean, select: (String) -> Unit) {
    val palette = NaroTheme.colors
    LazyRow(
        Modifier.fillMaxWidth().selectableGroup().padding(bottom = 6.dp),
        contentPadding = PaddingValues(horizontal = 20.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        items(devices, key = DeviceRow::address) { device ->
            val active = device.address == selected
            val color = if (active) palette.ink else palette.muted
            val name = device.name.ifBlank {
                tr("设备 {id}").replace("{id}", PairingLink.parse(device.address)?.deviceId.orEmpty().take(6))
            }
            Box(
                Modifier.heightIn(min = 44.dp).clip(CircleShape)
                    .selectable(active, enabled = enabled, role = Role.Tab) { if (!active) select(device.address) },
                contentAlignment = Alignment.Center,
            ) {
                Row(
                    Modifier.background(if (active) palette.softGreen else palette.soft, CircleShape)
                        .padding(horizontal = 12.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ToolIcon("computer", color, 15.dp)
                    ChatLabel(name, 14, bold = active, color = color, modifier = Modifier.widthIn(max = 184.dp), lines = 1)
                }
            }
        }
    }
}

@Composable
private fun ReferenceSearch(
    query: String,
    onQueryChange: (String) -> Unit,
    onSubmit: () -> Unit,
    enabled: Boolean,
    modifier: Modifier = Modifier,
) {
    val palette = NaroTheme.colors
    val shape = RoundedCornerShape(13.dp)
    val hint = tr("搜索会话或项目")
    var focused by remember { mutableStateOf(false) }
    BasicTextField(
        query, onQueryChange,
        modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused }
            .semantics { contentDescription = hint }
            .testTag("conversation.referenceSearch"),
        enabled = enabled,
        singleLine = true,
        textStyle = TextStyle(color = palette.ink, fontSize = 15.sp),
        cursorBrush = SolidColor(palette.accent),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { onSubmit() }),
        decorationBox = { field ->
            Row(
                Modifier.fillMaxWidth().heightIn(min = 46.dp).background(palette.soft, shape)
                    .border(1.dp, if (focused) palette.tintLine else Color.Transparent, shape)
                    .padding(start = 14.dp, end = if (query.isEmpty()) 14.dp else 0.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                ToolIcon("search", palette.muted, 17.dp)
                Box(Modifier.weight(1f)) {
                    if (query.isEmpty()) Text(hint, fontSize = 15.sp, color = palette.placeholder,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                    field()
                }
                if (query.isNotEmpty()) ToolButton("close", tr("清空搜索"), { onQueryChange("") })
            }
        },
    )
}

@Composable
private fun ReferenceProjectHeading(
    id: String,
    project: String,
    count: Int,
    current: Boolean,
    open: Boolean,
    enabled: Boolean,
    toggle: () -> Unit,
) {
    val palette = NaroTheme.colors
    val state = if (open) tr("已展开", "Expanded", "展開中") else tr("已折叠", "Collapsed", "折りたたみ")
    Column(Modifier.fillMaxWidth().background(palette.paper)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 49.dp)
                .clickable(enabled = enabled, role = Role.Button, onClick = toggle)
                .semantics { stateDescription = state }
                .testTag("conversation.referenceProject.$id")
                .padding(horizontal = 4.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ToolIcon("folder", if (current) palette.accent else palette.muted, 20.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ChatLabel(project.ifBlank { tr("会话") }, 15, bold = true, lines = 2)
                if (current) ChatLabel(tr("当前项目"), 11, color = palette.accent, lines = 1)
            }
            ChatLabel(count.toString(), 12, color = palette.muted)
            ToolIcon(if (open) "down" else "right", palette.muted, 14.dp)
        }
        HorizontalDivider(color = palette.line)
    }
}

@Composable
private fun ReferenceSessionRow(option: ReferenceOption, enabled: Boolean, waiting: Boolean, onClick: () -> Unit) {
    val palette = NaroTheme.colors
    val busy = tr("正在添加会话引用…")
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(9.dp))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { if (waiting) stateDescription = busy }
            .testTag("conversation.referenceOption.${option.reference.id}")
            .padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            ChatLabel(option.reference.title.ifBlank { tr("未命名会话") }, 15, lines = 2)
            if (option.providers.isNotEmpty()) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    for (provider in option.providers) {
                        val name = sidebarEngineName(provider)
                        if (engineLogoResource(provider) != null) {
                            EngineLogo(provider, Modifier.testTag("conversation.referenceEngine.$provider"), contentDescription = name)
                        } else {
                            ChatLabel(name, 11, color = palette.muted, lines = 1)
                        }
                    }
                }
            }
        }
        Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) {
            if (waiting) CircularProgressIndicator(Modifier.size(15.dp), color = palette.accent, strokeWidth = 1.5.dp)
            else ToolIcon("plus", palette.accent, 16.dp)
        }
    }
}

@Composable
private fun ReferenceListStatus(message: String, isError: Boolean = false, loading: Boolean = false) {
    val palette = NaroTheme.colors
    Column(
        Modifier.fillMaxWidth().padding(vertical = 30.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (loading) CircularProgressIndicator(Modifier.size(18.dp), color = palette.accent, strokeWidth = 2.dp)
        Text(message, fontSize = 14.sp, color = if (isError) palette.danger else palette.muted, textAlign = TextAlign.Center)
    }
}
