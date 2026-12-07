package chat.bato.naro

import android.view.HapticFeedbackConstants
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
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

private class EffortGradient(dark: Long, primary: Long, light: Long) {
    val dark = Color(dark)
    val primary = Color(primary)
    val light = Color(light)
}

// Match the effort stops used by the iOS, desktop, and web tracks.
private val effortColors =
    listOf(
        EffortGradient(0xff0d645d, 0xff21a78d, 0xff83e6c3),
        EffortGradient(0xff164b91, 0xff3484e5, 0xff91cafa),
        EffortGradient(0xff322173, 0xff6450d6, 0xffab9cf4),
        EffortGradient(0xff4c1687, 0xff8e2be4, 0xffc290f9),
        EffortGradient(0xff681580, 0xffaf2deb, 0xffe0a0fb),
        EffortGradient(0xff863300, 0xffe87518, 0xffffc480),
        EffortGradient(0xff890d3c, 0xffdf3859, 0xffff9a9f),
    )

internal fun JSONObject?.availableChatEfforts(): List<JSONObject> =
    rows("reasoning_efforts").filter { it.s("id").isNotEmpty() }.distinctBy { it.s("id") }

internal fun effortTierColor(efforts: List<JSONObject>, index: Int): Color =
    effortColors[effortPaletteIndex(efforts, index)].primary

private fun effortPaletteIndex(efforts: List<JSONObject>, index: Int): Int =
    when (efforts.getOrNull(index).s("id")) {
        "none", "minimal", "low" -> 0
        "medium" -> 1
        "high" -> 2
        "xhigh" -> 3
        "max" -> 4
        "ultra" -> 5
        "ultracode" -> 6
        else -> {
            val lastPosition = efforts.lastIndex.coerceAtLeast(0)
            val fraction = index.coerceIn(0, lastPosition).toFloat() / lastPosition.coerceAtLeast(1)
            (fraction * effortColors.lastIndex).roundToInt()
        }
    }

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
    val paletteIndex = effortPaletteIndex(efforts, visibleIndex)
    val tierColor = effortColors[paletteIndex].primary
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
            paletteIndex,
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
    paletteIndex: Int,
    progress: Float,
    hasSelection: Boolean,
    modifier: Modifier,
) {
    val p = NaroTheme.colors
    val colors = effortColors[paletteIndex]
    val dark by animateColorAsState(colors.dark, tween(300), label = "effort gradient start")
    val primary by animateColorAsState(colors.primary, tween(300), label = "effort gradient middle")
    val light by animateColorAsState(colors.light, tween(300), label = "effort gradient end")
    val fraction by
        animateFloatAsState(
            progress,
            tween(280, easing = CubicBezierEasing(.22f, 1f, .36f, 1f)),
            label = "effort progress",
        )
    val trackHeight = 22.dp
    val thumbSize = 26.dp
    val railBase = if (p.dark) Color(0xff283141) else Color(0xfff3f4f8)
    val thumbFill = if (p.dark) Color(0xffdce5f0) else Color.White
    val thumbBorder = if (p.dark) Color(0xff53677f) else Color(0xffe4e0ef)

    BoxWithConstraints(
        Modifier.fillMaxWidth().padding(horizontal = 3.dp).height(32.dp).then(modifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        val fill = maxWidth * fraction
        Box(
            Modifier.fillMaxWidth().height(trackHeight)
                .background(lerp(primary, railBase, .92f), CircleShape),
        )
        if (hasSelection) {
            if (fill > 0.dp) {
                Box(
                    Modifier.width(fill).height(trackHeight).clip(CircleShape)
                        .drawWithCache {
                            // Project the CSS 100° gradient onto the current filled bounds.
                            val direction = Offset(.9848f, .17365f)
                            val halfLength = (size.width * direction.x + size.height * direction.y) / 2
                            val middle = Offset(size.width / 2, size.height / 2)
                            val brush = Brush.linearGradient(
                                0f to dark, .58f to primary, 1f to light,
                                start = middle - direction * halfLength,
                                end = middle + direction * halfLength,
                            )
                            onDrawBehind { drawRect(brush) }
                        },
                ) {
                    if (LocalAppActive.current && progress > 0f) {
                        EffortParticles()
                    }
                }
            }
            val inset = minOf(14.dp, maxWidth / 2)
            val thumbCenter = fill.coerceIn(inset, maxWidth - inset)
            Box(
                Modifier.offset(x = thumbCenter - thumbSize / 2)
                    .size(thumbSize)
                    .background(thumbFill, CircleShape)
                    .border(1.dp, thumbBorder, CircleShape)
            )
        }
    }
}

private const val particleSpacing = 14f
private const val particlePatternCount = 22
private const val particleClockSeconds = 10

private class EffortParticleMotion {
    private var previousTick = 0f
    private var distance = 0f

    fun advance(tick: Float, speed: Float): Float {
        val elapsed = (tick - previousTick + particleClockSeconds) % particleClockSeconds
        previousTick = tick
        distance = (distance + elapsed * speed) % (particleSpacing * particlePatternCount)
        return distance
    }
}

@Composable
private fun BoxScope.EffortParticles() {
    val motion = remember { EffortParticleMotion() }
    val tick by rememberInfiniteTransition(label = "effort particles").animateFloat(
        initialValue = 0f,
        targetValue = particleClockSeconds.toFloat(),
        animationSpec = infiniteRepeatable(tween(particleClockSeconds * 1000, easing = LinearEasing)),
        label = "particle clock",
    )
    Canvas(Modifier.matchParentSize()) {
        val speed = 24f + 48f * (size.width.toDp().value / 300f).coerceAtMost(1f)
        val distance = motion.advance(tick, speed)
        val spacing = particleSpacing.dp.toPx()
        var x = spacing - (distance % particleSpacing).dp.toPx()
        var slot = (distance / particleSpacing).toInt() + 1
        while (x < size.width) {
            val index = slot % particlePatternCount
            val opacity = .85f * minOf(x / spacing, (size.width - x) / 10.dp.toPx(), 1f)
            val radius = if (index % 5 == 0) 1.4.dp.toPx() else .75.dp.toPx()
            val center = Offset(x, size.height * (18 + index * 37 % 65) / 100f)
            drawCircle(Color.White.copy(alpha = opacity * .18f), radius + 1.dp.toPx(), center)
            drawCircle(Color.White.copy(alpha = opacity), radius, center)
            x += spacing
            slot++
        }
    }
}
