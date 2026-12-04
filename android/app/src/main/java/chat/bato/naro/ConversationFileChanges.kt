package chat.bato.naro

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

@Composable
internal fun ChatFileChanges(entries: List<JSONObject>) {
    val p = NaroTheme.colors
    val shape = RoundedCornerShape(12.dp)
    var expanded by rememberSaveable { mutableStateOf(true) }
    var showMore by rememberSaveable { mutableStateOf(false) }
    val firstFiles = entries.take(3)
    val moreFiles = entries.drop(3)

    Column(Modifier.fillMaxWidth().clip(shape).background(p.canvas).border(1.dp, p.line, shape)) {
        FileChangesDisclosure(expanded, { expanded = !expanded }, Modifier.background(p.soft)) {
            ChatLabel(
                tr("已更改 {count} 个文件").replace("{count}", entries.size.toString()),
                13,
                true,
                modifier = Modifier.weight(1f),
            )
            LineCounts(
                entries.sumOf { it.optLong("added") },
                entries.sumOf { it.optLong("removed") },
            )
        }
        if (expanded) {
            firstFiles.forEach { file -> key(file.s("path")) { ChangedFileRow(file) } }
            if (moreFiles.isNotEmpty()) {
                HorizontalDivider(color = p.line)
                FileChangesDisclosure(showMore, { showMore = !showMore }) {
                    val label = if (showMore) tr("收起另外 {count} 个文件") else tr("查看另外 {count} 个文件")
                    ChatLabel(
                        label.replace("{count}", moreFiles.size.toString()),
                        13,
                        color = p.muted,
                    )
                }
                if (showMore) {
                    moreFiles.forEach { file -> key(file.s("path")) { ChangedFileRow(file) } }
                }
            }
        }
    }
}

@Composable
private fun ChangedFileRow(file: JSONObject) {
    val p = NaroTheme.colors
    val path = file.s("path")
    val diff = file.s("diff")
    val added = file.optLong("added")
    val removed = file.optLong("removed")
    var expanded by rememberSaveable { mutableStateOf(false) }
    HorizontalDivider(color = p.line)
    if (diff.isEmpty()) {
        Row(
            Modifier.fillMaxWidth()
                .heightIn(min = 44.dp)
                .padding(start = 26.dp, end = 11.dp, top = 5.dp, bottom = 5.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ChangedFileLabel(path, added, removed)
        }
    } else {
        FileChangesDisclosure(expanded, { expanded = !expanded }) {
            ChangedFileLabel(path, added, removed)
        }
        if (expanded) {
            HorizontalDivider(color = p.line)
            ChangedFileDiff(diff, added, removed, file.optBoolean("truncated"))
        }
    }
}

@Composable
private fun FileChangesDisclosure(
    expanded: Boolean,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
    label: @Composable RowScope.() -> Unit,
) {
    val p = NaroTheme.colors
    val state = if (expanded) tr("已展开", "Expanded", "展開中") else tr("已折叠", "Collapsed", "折りたたみ")
    Row(
        modifier
            .fillMaxWidth()
            .semantics { stateDescription = state }
            .clickable(role = Role.Button, onClick = onToggle)
            .heightIn(min = 44.dp)
            .padding(horizontal = 11.dp, vertical = 5.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(12.dp).rotate(if (expanded) 90f else 0f)) {
            ChatIcon("right", if (expanded) p.accent else p.muted, 12.dp)
        }
        Row(
            Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
            content = label,
        )
    }
}

@Composable
private fun RowScope.ChangedFileLabel(path: String, added: Long, removed: Long) {
    SelectionContainer(Modifier.weight(1f)) { ChatLabel(path, 13) }
    LineCounts(added, removed)
}

@Composable
private fun LineCounts(added: Long, removed: Long) {
    val p = NaroTheme.colors
    val style = TextStyle(fontSize = 13.sp, fontFeatureSettings = "'tnum'")
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("+$added", color = p.online, style = style, maxLines = 1, softWrap = false)
        Text("−$removed", color = p.danger, style = style, maxLines = 1, softWrap = false)
    }
}

@Composable
private fun ChangedFileDiff(diff: String, added: Long, removed: Long, truncated: Boolean) {
    val p = NaroTheme.colors
    val truncation = if (truncated) tr("仅显示部分变更") else ""
    val styled =
        remember(diff, added, removed, truncation, p) {
            val lines = diff.split('\n')
            val hasHunks = lines.any { it.startsWith("@@") }
            val addedColor = if (p.dark) Color(0xff30d158) else Color(0xff34c759)
            val removedColor = if (p.dark) Color(0xffff453a) else Color(0xffff3b30)
            val metadata = (if (p.dark) Color(0xffebebf5) else Color(0xff3c3c43)).copy(alpha = .6f)
            buildAnnotatedString {
                lines.forEachIndexed { index, line ->
                    if (index > 0) append('\n')
                    val color =
                        when {
                            line.startsWith("@@") ||
                                line.startsWith("+++ ") ||
                                line.startsWith("--- ") ||
                                line.startsWith("diff --git ") -> metadata
                            line.startsWith("+") || !hasHunks && added > 0 && removed == 0L ->
                                addedColor
                            line.startsWith("-") || !hasHunks && removed > 0 && added == 0L ->
                                removedColor
                            else -> p.ink
                        }
                    withStyle(SpanStyle(color = color)) { append(line) }
                }
                if (truncation.isNotEmpty()) append("\n… $truncation")
            }
        }
    Box(Modifier.fillMaxWidth().background(p.paper).horizontalScroll(rememberScrollState())) {
        SelectionContainer {
            Text(
                styled,
                Modifier.padding(9.dp),
                color = p.ink,
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                lineHeight = 16.sp,
                softWrap = false,
            )
        }
    }
}
