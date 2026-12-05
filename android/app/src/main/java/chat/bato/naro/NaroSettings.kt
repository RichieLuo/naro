package chat.bato.naro

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
internal fun SettingsScreen(directory: DeviceDirectory, onBack: () -> Unit) {
    val c = NaroTheme.colors
    val prefs = LocalPrefs.current
    val back = tr("返回", "Back", "戻る")
    Column(
        Modifier.fillMaxSize().background(c.background).topSafeDrawingPadding(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 12.dp)) {
            Text(
                tr("设置"),
                Modifier.align(Alignment.Center).semantics { heading() },
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Box(
                Modifier.align(Alignment.CenterStart)
                    .size(44.dp)
                    .clip(CircleShape)
                    .background(c.soft)
                    .clickable(onClick = onBack)
                    .semantics { contentDescription = back },
                contentAlignment = Alignment.Center,
            ) {
                Text("‹", fontSize = 30.sp, lineHeight = 30.sp)
            }
        }
        Column(
            Modifier.widthIn(max = 512.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            SettingsSection(tr("通用")) {
                SettingsChoice(tr("界面语言"), "language", prefs.language, languageNames)
                Spacer(Modifier.height(8.dp))
                SettingsChoice(
                    tr("外观"),
                    "appearance",
                    prefs.appearance,
                    listOf("system" to tr("跟随系统"), "light" to tr("浅色"), "dark" to tr("深色")),
                    tr("跟随当前设备的系统外观，切换后立即生效。"),
                )
            }
            SettingsSection(tr("会话")) {
                SettingsChoice(
                    tr("回复期间的发送方式"),
                    "sendMode",
                    prefs.sendMode,
                    listOf("queue" to tr("加入队列"), "steer" to tr("引导会话")),
                    tr("加入队列会在当前回复结束后发送。引导会话会把消息送入正在回复的当前轮。"),
                )
            }
            SettingsSection(tr("登录与隐私")) { AccountSettings(directory) }
        }
    }
}

@Composable
private fun SettingsSection(title: String, content: @Composable ColumnScope.() -> Unit) {
    val c = NaroTheme.colors
    Column(
        Modifier.fillMaxWidth()
            .background(c.ink.copy(alpha = if (c.dark) .06f else .04f), RoundedCornerShape(18.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            title,
            Modifier.semantics { heading() }.padding(bottom = 3.dp),
            color = c.muted,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
        )
        content()
    }
}

@Composable
private fun SettingsChoice(
    title: String,
    key: String,
    selected: String,
    options: List<Pair<String, String>>,
    hint: String = "",
) {
    val prefs = LocalPrefs.current
    val c = NaroTheme.colors
    val density = LocalDensity.current
    var open by remember { mutableStateOf(false) }
    var width by remember { mutableIntStateOf(0) }
    Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    Box {
        Row(
            Modifier.fillMaxWidth()
                .onSizeChanged { width = it.width }
                .heightIn(min = 44.dp)
                .clip(RoundedCornerShape(13.dp))
                .background(if (open) c.tint else c.ink.copy(alpha = if (c.dark) .09f else .05f))
                .clickable { open = true }
                .padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                options.first { it.first == selected }.second,
                Modifier.weight(1f),
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Text(if (open) "⌃" else "⌄", color = c.muted)
        }
        DropdownMenu(
            expanded = open,
            onDismissRequest = { open = false },
            modifier = Modifier.width(with(density) { width.toDp() }),
            shape = RoundedCornerShape(18.dp),
            containerColor = c.paper,
        ) {
            options.forEach { (id, label) ->
                DropdownMenuItem(
                    text = { Text(label, fontSize = 14.sp) },
                    modifier =
                        Modifier.padding(horizontal = 5.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(if (id == selected) c.tint else c.paper),
                    trailingIcon = { if (id == selected) Text("✓", color = c.accent) },
                    onClick = {
                        prefs.change(key, id)
                        open = false
                    },
                )
            }
        }
    }
    if (hint.isNotBlank()) Text(hint, color = c.muted, fontSize = 13.sp, lineHeight = 19.sp)
}
