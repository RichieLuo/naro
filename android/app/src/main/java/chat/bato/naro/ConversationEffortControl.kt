package chat.bato.naro

import android.view.HapticFeedbackConstants
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.key.*
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import org.json.JSONObject

// Use the primary color of each effort tier across clients.
private val effortColors =
    listOf(
        Color(0xff21a78d),
        Color(0xff3484e5),
        Color(0xff6450d6),
        Color(0xff8e2be4),
        Color(0xffaf2deb),
    )

@Composable
internal fun ChatEffortControl(
    efforts: List<JSONObject>,
    selection: String,
    onChoose: (String) -> Unit,
) {
    val p = NaroTheme.colors
    val view = LocalView.current
    val title = tr("思考强度")
    val labels = efforts.map { tr(it.s("label").ifEmpty { it.s("id") }) }
    val selectedIndex = efforts.indexOfFirst { it.s("id") == selection }
    var previewIndex by remember(efforts) { mutableIntStateOf(-1) }
    val visibleIndex = if (previewIndex >= 0) previewIndex else selectedIndex
    val lastIndex = efforts.lastIndex
    val paletteIndex =
        when (efforts.getOrNull(visibleIndex).s("id")) {
            "none",
            "minimal",
            "low" -> 0
            "medium" -> 1
            "high" -> 2
            "xhigh" -> 3
            "max" -> 4
            else -> (visibleIndex.coerceAtLeast(0) * 4f / lastIndex.coerceAtLeast(1)).roundToInt()
        }
    val tierColor = effortColors[paletteIndex]
    val valueColor = lerp(tierColor, if (p.dark) Color(0xffe6edf5) else p.ink, .3f)
    val progress =
        when {
            visibleIndex < 0 -> 0f
            lastIndex == 0 -> 1f
            else -> visibleIndex.toFloat() / lastIndex
        }

    fun feedback(next: Int) {
        val current = if (previewIndex >= 0) previewIndex else selectedIndex
        if (next != current) view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
    }

    val preview by
        rememberUpdatedState<(Int) -> Unit> { index ->
            feedback(index)
            previewIndex = index
        }
    val choose by
        rememberUpdatedState<(Int) -> Unit> { index ->
            feedback(index)
            previewIndex = -1
            onChoose(efforts[index].s("id"))
        }

    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ChatLabel(title, 13, true, p.muted, Modifier.weight(1f).semantics { heading() })
            ChatLabel(
                labels.getOrNull(visibleIndex) ?: "—",
                13,
                true,
                valueColor,
                Modifier.testTag("conversation.effortSelection"),
            )
        }
        EffortRail(
            tierColor,
            progress,
            visibleIndex >= 0,
            Modifier.testTag("conversation.effort")
                .semantics {
                    contentDescription = title
                    stateDescription = labels.getOrNull(selectedIndex) ?: "—"
                    progressBarRangeInfo =
                        ProgressBarRangeInfo(
                            if (lastIndex == 0 && selectedIndex == 0) 1f
                            else selectedIndex.coerceAtLeast(0).toFloat(),
                            0f..lastIndex.coerceAtLeast(1).toFloat(),
                            (lastIndex - 1).coerceAtLeast(0),
                        )
                    setProgress { value ->
                        val next = value.roundToInt().coerceIn(0, lastIndex)
                        if (next == selectedIndex) false
                        else {
                            choose(next)
                            true
                        }
                    }
                }
                .onKeyEvent { event ->
                    if (event.type != KeyEventType.KeyDown) return@onKeyEvent false
                    val next =
                        when (event.key) {
                            Key.DirectionLeft,
                            Key.DirectionDown -> selectedIndex - 1
                            Key.DirectionRight,
                            Key.DirectionUp -> selectedIndex + 1
                            Key.MoveHome -> 0
                            Key.MoveEnd -> lastIndex
                            else -> return@onKeyEvent false
                        }.coerceIn(0, lastIndex)
                    if (next != selectedIndex) choose(next)
                    true
                }
                .focusable()
                .pointerInput(efforts) {
                    detectTapGestures { choose(effortIndexAt(it.x, size.width, lastIndex)) }
                }
                .pointerInput(efforts) {
                    detectHorizontalDragGestures(
                        onDragStart = { preview(effortIndexAt(it.x, size.width, lastIndex)) },
                        onDragEnd = { if (previewIndex >= 0) choose(previewIndex) },
                        onDragCancel = { previewIndex = -1 },
                    ) { change, _ ->
                        preview(effortIndexAt(change.position.x, size.width, lastIndex))
                    }
                },
        )
        Row(Modifier.fillMaxWidth().selectableGroup()) {
            labels.forEachIndexed { index, label ->
                Box(
                    Modifier.weight(1f)
                        .heightIn(min = 36.dp)
                        .selectable(
                            selected = index == selectedIndex,
                            role = Role.RadioButton,
                            onClick = { choose(index) },
                        )
                        .padding(horizontal = 2.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    BasicText(
                        label,
                        style =
                            TextStyle(
                                color = if (index == visibleIndex) valueColor else p.muted,
                                fontSize = 12.sp,
                                fontWeight =
                                    if (index == visibleIndex) FontWeight.SemiBold
                                    else FontWeight.Normal,
                            ),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        autoSize = TextAutoSize.StepBased(9.sp, 12.sp, 1.sp),
                    )
                }
            }
        }
    }
}

private fun effortIndexAt(x: Float, width: Int, lastIndex: Int): Int =
    ((x / width.coerceAtLeast(1)).coerceIn(0f, 1f) * lastIndex).roundToInt()

@Composable
private fun EffortRail(
    tierColor: Color,
    progress: Float,
    hasSelection: Boolean,
    modifier: Modifier,
) {
    val p = NaroTheme.colors
    val activeColor by animateColorAsState(tierColor, tween(300), label = "effort color")
    val fraction by
        animateFloatAsState(
            progress,
            tween(280, easing = CubicBezierEasing(.22f, 1f, .36f, 1f)),
            label = "effort progress",
        )
    val trackHeight = 8.dp
    val thumbSize = 18.dp

    BoxWithConstraints(
        Modifier.fillMaxWidth().padding(horizontal = 3.dp).height(32.dp).then(modifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        val fill = maxWidth * fraction
        Box(Modifier.fillMaxWidth().height(trackHeight).background(p.line, CircleShape))
        if (hasSelection) {
            Box(Modifier.width(fill).height(trackHeight).background(activeColor, CircleShape))
            val inset = minOf(thumbSize / 2, maxWidth / 2)
            val thumbCenter = fill.coerceIn(inset, maxWidth - inset)
            Box(
                Modifier.offset(x = thumbCenter - thumbSize / 2)
                    .size(thumbSize)
                    .background(activeColor, CircleShape)
            )
        }
    }
}
