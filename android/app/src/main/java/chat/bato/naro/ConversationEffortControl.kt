package chat.bato.naro

import android.animation.ValueAnimator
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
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
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import kotlin.math.roundToInt
import org.json.JSONObject

// Keep the colors and tier mapping in sync with ConversationEffortControl on iOS.
private val effortGradients =
    listOf(
        listOf(Color(0xff0d645d), Color(0xff21a78d), Color(0xff83e6c3)),
        listOf(Color(0xff164b91), Color(0xff3484e5), Color(0xff91cafa)),
        listOf(Color(0xff322173), Color(0xff6450d6), Color(0xffab9cf4)),
        listOf(Color(0xff4c1687), Color(0xff8e2be4), Color(0xffc290f9)),
        listOf(Color(0xff681580), Color(0xffaf2deb), Color(0xffe0a0fb)),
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
    val colors = effortGradients[paletteIndex]
    val valueColor = lerp(colors[1], if (p.dark) Color(0xffe6edf5) else p.ink, .3f)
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
            colors,
            paletteIndex,
            progress,
            visibleIndex >= 0,
            previewIndex >= 0,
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
    colors: List<Color>,
    tier: Int,
    progress: Float,
    hasSelection: Boolean,
    dragging: Boolean,
    modifier: Modifier,
) {
    val p = NaroTheme.colors
    val colorAnimation = tween<Color>(300, easing = CubicBezierEasing(.2f, .8f, .2f, 1f))
    val start by animateColorAsState(colors[0], colorAnimation, label = "effort start")
    val primary by animateColorAsState(colors[1], colorAnimation, label = "effort center")
    val end by animateColorAsState(colors[2], colorAnimation, label = "effort end")
    val fraction by
        animateFloatAsState(
            progress,
            tween(280, easing = CubicBezierEasing(.22f, 1f, .36f, 1f)),
            label = "effort progress",
        )
    val thumbScale by
        animateFloatAsState(if (dragging) 1.08f else 1f, tween(200), label = "effort thumb")
    val lifecycle by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val animateParticles =
        lifecycle.isAtLeast(Lifecycle.State.RESUMED) && ValueAnimator.areAnimatorsEnabled()
    val track = lerp(primary, if (p.dark) Color(0xff283141) else Color(0xfff3f4f8), .92f)

    BoxWithConstraints(
        Modifier.fillMaxWidth().padding(horizontal = 3.dp).height(32.dp).then(modifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        val fill = maxWidth * fraction
        Box(Modifier.fillMaxWidth().height(22.dp).background(track, CircleShape))
        if (hasSelection) {
            if (fill > 0.dp) {
                Box(
                    Modifier.width(fill).height(22.dp).clip(CircleShape).drawBehind {
                        // A 100° gradient, with the end stops spanning the filled area.
                        val direction = Offset(.9848f, .17365f)
                        val half = (size.width * direction.x + size.height * direction.y) / 2
                        val vector = direction * half
                        drawRect(
                            Brush.linearGradient(
                                0f to start,
                                .58f to primary,
                                1f to end,
                                start = center - vector,
                                end = center + vector,
                            )
                        )
                    }
                ) {
                    if (animateParticles) EffortParticles(tier, Modifier.matchParentSize())
                }
            }
            val inset = minOf(14.dp, maxWidth / 2)
            val thumbCenter = fill.coerceIn(inset, maxWidth - inset)
            val base = if (p.dark) Color(0xff545968) else Color.White
            val thumb = lerp(base, primary, if (dragging) .3f else .22f)
            val thumbOpacity = if (p.dark) .83f else .94f
            Box(
                Modifier.offset(x = thumbCenter - 13.dp)
                    .size(26.dp)
                    .graphicsLayer {
                        scaleX = thumbScale
                        scaleY = thumbScale
                    }
                    .shadow(3.dp, CircleShape)
                    .background(
                        Brush.verticalGradient(
                            listOf(
                                lerp(thumb, base, .28f).copy(alpha = thumbOpacity),
                                thumb.copy(alpha = thumbOpacity),
                            )
                        ),
                        CircleShape,
                    )
                    .border(
                        .7.dp,
                        lerp(primary, base, .62f).copy(alpha = thumbOpacity),
                        CircleShape,
                    )
            )
        }
    }
}

@Composable
private fun EffortParticles(tier: Int, modifier: Modifier) {
    val drift by
        rememberInfiniteTransition(label = "effort particles")
            .animateFloat(
                0f,
                1f,
                infiniteRepeatable(tween(5600 - tier * 600, easing = LinearEasing)),
                label = "effort drift",
            )
    Canvas(modifier) {
        repeat(22) { index ->
            val phase = (drift + index / 22f) % 1f
            val opacity = minOf(phase / .12f, .85f, (1f - phase) / .2f)
            val radius = (if (index % 5 == 0) 1.4.dp else .75.dp).toPx() * (1f - phase * .4f)
            val point =
                Offset(size.width * (1f - phase), size.height * (18 + index * 37 % 65) / 100)
            val glow = radius + 3.dp.toPx()
            drawCircle(
                Brush.radialGradient(
                    listOf(Color.White.copy(alpha = opacity * .58f), Color.Transparent),
                    point,
                    glow,
                ),
                radius = glow,
                center = point,
            )
            drawCircle(Color.White.copy(alpha = opacity), radius, point)
        }
    }
}
