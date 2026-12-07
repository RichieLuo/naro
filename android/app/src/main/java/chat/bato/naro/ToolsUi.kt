package chat.bato.naro

import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import org.json.JSONArray
import org.json.JSONObject

internal fun JSONObject?.toolString(key: String): String =
    if (this == null || isNull(key)) "" else optString(key)

internal fun JSONObject?.toolObjects(key: String): List<JSONObject> =
    this?.optJSONArray(key)
        ?.let { array -> (0 until array.length()).mapNotNull { array.optJSONObject(it) } }
        .orEmpty()

internal val Exception.toolAccessDenied: Boolean
    get() = this is NaroHttpError && status in listOf(401, 403)

internal fun JSONObject?.toolStrings(key: String): List<String> =
    this?.optJSONArray(key)
        ?.let { array ->
            (0 until array.length()).mapNotNull { i ->
                (array.opt(i) as? String)?.takeIf { it.isNotBlank() }
            }
        }
        .orEmpty()

internal fun toolJson(vararg pairs: Pair<String, Any?>) =
    JSONObject().apply {
        for ((key, value) in pairs) put(
            key,
            when (value) {
                is List<*> -> JSONArray(value)
                null -> JSONObject.NULL
                else -> value
            },
        )
    }

internal fun toolUrl(base: String, vararg params: Pair<String, String?>): String {
    val builder = Uri.parse(base).buildUpon()
    for ((key, value) in params) if (!value.isNullOrEmpty())
        builder.appendQueryParameter(key, value)
    return builder.build().toString()
}

internal val sidebarProviders = listOf("codex", "claude", "antigravity")

internal fun sidebarEngineName(id: String, short: Boolean = false): String =
    when (id) {
        "codex" -> "Codex"
        "claude" -> if (short) "Claude" else "Claude Code"
        "antigravity" -> "Antigravity"
        else -> id
    }

internal fun engineLogoResource(provider: String): Int? =
    when (provider) {
        "codex" -> R.drawable.provider_openai
        "claude" -> R.drawable.provider_claude
        "antigravity" -> R.drawable.provider_antigravity
        else -> null
    }

@Composable
internal fun EngineLogo(
    provider: String,
    modifier: Modifier = Modifier,
    contentDescription: String? = null,
    size: Dp = 14.dp,
) {
    val resource = engineLogoResource(provider) ?: return
    Icon(
        painterResource(resource),
        contentDescription,
        modifier.size(size),
        tint = if (provider == "codex") NaroTheme.colors.ink else Color.Unspecified,
    )
}

@Composable
internal fun EngineSegments(
    selected: String,
    quota: Boolean = false,
    onSelect: (String) -> Unit,
) {
    val palette = NaroTheme.colors
    val shape = RoundedCornerShape(10.dp)
    val containerColor = if (quota) palette.field else palette.soft
    val selectionColor = if (quota) palette.paper else palette.tint
    val inactiveColor = if (quota) palette.ink else palette.muted
    val role = if (quota) Role.Tab else Role.RadioButton
    val logoSize = 12.dp
    val logoGap = 3.dp
    val horizontalPadding = 3.dp
    val labelStyle = TextStyle(
        fontSize = 13.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = 0.sp,
    )
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val widestName = remember(measurer, labelStyle) {
        sidebarProviders.maxOf { engine ->
            measurer.measure(sidebarEngineName(engine), style = labelStyle, maxLines = 1, softWrap = false)
                .size.width
        }
    }
    BoxWithConstraints(Modifier.fillMaxWidth().clip(shape).background(containerColor).padding(2.dp)) {
        val fontSize = with(density) {
            val labelWidth = constraints.maxWidth / sidebarProviders.size -
                logoSize.roundToPx() - logoGap.roundToPx() - 2 * horizontalPadding.roundToPx()
            val scale = if (widestName <= labelWidth) 1f
            else (labelWidth - 1).coerceAtLeast(1).toFloat() / widestName
            (labelStyle.fontSize.toPx() * scale).toSp()
        }
        Row(Modifier.fillMaxWidth().selectableGroup()) {
            for (engine in sidebarProviders) {
                val active = engine == selected
                Row(
                    Modifier.weight(1f).heightIn(min = 36.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(if (active) selectionColor else Color.Transparent)
                        .selectable(active, role = role, onClick = { onSelect(engine) })
                        .padding(horizontal = horizontalPadding, vertical = 5.dp),
                    horizontalArrangement = Arrangement.spacedBy(logoGap, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    EngineLogo(engine, Modifier.testTag("engine.picker.$engine"), size = logoSize)
                    Text(
                        sidebarEngineName(engine),
                        color = if (active) palette.ink else inactiveColor,
                        style = labelStyle,
                        fontSize = fontSize,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                        softWrap = false,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

internal fun toolFolder(path: String) =
    path.trimEnd('/', '\\').substringAfterLast('/').substringAfterLast('\\').ifBlank { path }

@Composable
internal fun ToolIcon(type: String, color: Color, size: Dp = 19.dp) {
    Canvas(Modifier.size(size)) {
        val unit = this.size.width / 24f
        withTransform({ scale(unit, unit, Offset.Zero) }) {
            fun line(x: Int, y: Int, endX: Int, endY: Int) =
                drawLine(
                    color,
                    Offset(x.toFloat(), y.toFloat()),
                    Offset(endX.toFloat(), endY.toFloat()),
                    1.9f,
                    StrokeCap.Round,
                )
            fun poly(vararg pts: Int) {
                for (i in 0 until pts.size - 2 step 2) line(
                    pts[i],
                    pts[i + 1],
                    pts[i + 2],
                    pts[i + 3],
                )
            }
            when (type) {
                "close" -> {
                    line(6, 6, 18, 18)
                    line(18, 6, 6, 18)
                }
                "plus" -> {
                    line(12, 4, 12, 20)
                    line(4, 12, 20, 12)
                }
                "search" -> {
                    drawCircle(color, 6.6f, Offset(10f, 10f), style = Stroke(1.9f))
                    line(15, 15, 21, 21)
                }
                "folder" -> poly(2, 6, 9, 6, 11, 8, 21, 8, 21, 19, 2, 19, 2, 6)
                "down" -> poly(5, 9, 12, 16, 19, 9)
                "right" -> poly(9, 5, 16, 12, 9, 19)
                "arrow-left" -> { poly(11, 4, 3, 12, 11, 20); poly(3, 12, 21, 12) }
                "back" -> poly(15, 3, 6, 12, 15, 21)
                "settings" -> {
                    line(3, 7, 21, 7)
                    line(3, 17, 21, 17)
                    line(8, 4, 8, 10)
                    line(16, 14, 16, 20)
                }
                "usage" -> {
                    line(5, 20, 5, 13)
                    line(12, 20, 12, 4)
                    line(19, 20, 19, 9)
                }
                "gauge" -> {
                    drawArc(
                        color,
                        180f,
                        180f,
                        false,
                        Offset(3f, 6f),
                        Size(18f, 18f),
                        style = Stroke(1.9f),
                    )
                    line(3, 15, 21, 15)
                    line(12, 15, 16, 10)
                }
                "pencil" -> {
                    poly(4, 20, 5, 15, 16, 4, 20, 8, 9, 19, 4, 20)
                    line(13, 7, 17, 11)
                }
                "archive" -> {
                    poly(3, 4, 21, 4, 21, 9, 3, 9, 3, 4)
                    poly(5, 9, 5, 20, 19, 20, 19, 9)
                    line(10, 13, 14, 13)
                }
                "unarchive" -> {
                    poly(3, 14, 3, 20, 21, 20, 21, 14)
                    line(12, 16, 12, 4)
                    poly(7, 9, 12, 4, 17, 9)
                }
                "trash" -> {
                    line(3, 6, 21, 6)
                    poly(9, 6, 9, 3, 15, 3, 15, 6)
                    poly(5, 6, 6, 20, 18, 20, 19, 6)
                    line(10, 10, 10, 16)
                    line(14, 10, 14, 16)
                }
                "refresh" -> {
                    drawArc(
                        color,
                        -53f,
                        299f,
                        false,
                        Offset(4f, 4f),
                        Size(16f, 16f),
                        style = Stroke(1.9f),
                    )
                    poly(20, 3, 20, 9, 14, 9)
                }
                "more" -> listOf(4f, 12f, 20f).forEach { drawCircle(color, 1.65f, Offset(it, 12f)) }
                "lock" -> {
                    drawArc(
                        color,
                        180f,
                        180f,
                        false,
                        Offset(7f, 3f),
                        Size(10f, 14f),
                        style = Stroke(1.9f),
                    )
                    poly(4, 10, 20, 10, 20, 20, 4, 20, 4, 10)
                }
                "error" -> {
                    drawCircle(color, 9f, Offset(12f, 12f), style = Stroke(1.9f))
                    line(12, 6, 12, 12)
                    drawCircle(color, 1.1f, Offset(12f, 16f))
                }
                "copy" -> {
                    poly(3, 4, 14, 4, 14, 7)
                    poly(3, 4, 3, 16, 7, 16)
                    poly(8, 8, 20, 8, 20, 21, 8, 21, 8, 8)
                }
                "check" -> poly(3, 12, 9, 18, 21, 5)
                "doc" -> poly(5, 2, 14, 2, 20, 8, 20, 22, 5, 22, 5, 2)
            }
        }
    }
}

@Composable
internal fun ToolButton(
    type: String,
    label: String,
    onClick: () -> Unit,
    filled: Boolean = false,
    tinted: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val palette = NaroTheme.colors
    Box(
        modifier
            .size(44.dp)
            .clip(CircleShape)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.size(36.dp)
                .background(
                    if (tinted) palette.softGreen
                    else if (filled) palette.field else Color.Transparent,
                    CircleShape,
                ),
            contentAlignment = Alignment.Center,
        ) {
            ToolIcon(type, if (tinted) palette.green else palette.ink)
        }
    }
}

@Composable
internal fun ToolHeader(
    title: String,
    onBack: () -> Unit,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val p = NaroTheme.colors
    Box(Modifier.fillMaxWidth().background(p.paper).topSafeDrawingPadding().height(54.dp)) {
        ToolButton(
            "back",
            tr("返回", "Back", "戻る"),
            onBack,
            modifier = Modifier.align(Alignment.CenterStart),
        )
        Text(
            title,
            Modifier.align(Alignment.Center).padding(horizontal = 72.dp),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            fontSize = 17.sp,
            fontWeight = FontWeight.SemiBold,
            color = p.ink,
        )
        Row(
            Modifier.align(Alignment.CenterEnd),
            verticalAlignment = Alignment.CenterVertically,
            content = actions,
        )
    }
}

@Composable
internal fun ToolSegments(values: List<String>, selected: Int, onSelect: (Int) -> Unit) {
    val p = NaroTheme.colors
    Row(
        Modifier.fillMaxWidth().background(p.field, RoundedCornerShape(10.dp)).padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        values.forEachIndexed { index, value ->
            Box(
                Modifier.weight(1f)
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (index == selected) p.paper else Color.Transparent)
                    .clickable(role = Role.Tab) { onSelect(index) }
                    .semantics { this.selected = index == selected }
                    .heightIn(min = 33.dp)
                    .padding(horizontal = 2.dp, vertical = 5.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    value,
                    fontSize = 13.sp,
                    color = p.ink,
                    fontWeight = if (index == selected) FontWeight.SemiBold else FontWeight.Normal,
                    maxLines = 2,
                )
            }
        }
    }
}

@Composable
internal fun ToolCard(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(15.dp))
            .background(NaroTheme.colors.paper)
            .padding(15.dp),
        verticalArrangement = Arrangement.spacedBy(9.dp),
        content = content,
    )
}

@Composable
internal fun ToolLabel(value: String) {
    Text(value, fontSize = 14.sp, color = NaroTheme.colors.muted)
}

@Composable
internal fun ToolAction(
    value: String,
    enabled: Boolean = true,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val color = if (danger) NaroTheme.colors.danger else NaroTheme.colors.green
    Box(
        Modifier.clip(RoundedCornerShape(9.dp))
            .clickable(enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 40.dp)
            .padding(horizontal = 6.dp),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(
            value,
            color = color.copy(alpha = if (enabled) 1f else .4f),
            fontSize = 15.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

@Composable
internal fun ToolInput(
    value: String,
    onChange: (String) -> Unit,
    hint: String,
    multiline: Boolean = false,
) {
    val p = NaroTheme.colors
    BasicTextField(
        value,
        onChange,
        singleLine = !multiline,
        textStyle = TextStyle(fontSize = 16.sp, color = p.ink),
        cursorBrush = SolidColor(p.green),
        modifier =
            Modifier.fillMaxWidth()
                .background(p.field, RoundedCornerShape(12.dp))
                .semantics { contentDescription = hint }
                .padding(12.dp),
        decorationBox = { field ->
            Box {
                if (value.isEmpty()) Text(hint, fontSize = 16.sp, color = p.placeholder)
                field()
            }
        },
    )
}
