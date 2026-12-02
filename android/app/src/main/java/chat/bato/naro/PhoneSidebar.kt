package chat.bato.naro

import android.view.HapticFeedbackConstants
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlin.math.abs

// Only a drag in the transcript may open the sidebar. Sliders, images, the composer and
// selection gestures retain ownership of their own touch streams.
private class SwipeArea {
    var transcript = Rect.Zero
    var container = Offset.Zero
    var enabled = false
}

private val LocalSwipeArea = staticCompositionLocalOf<SwipeArea?> { null }

@Composable
internal fun Modifier.sidebarTranscript(enabled: Boolean): Modifier {
    val area = LocalSwipeArea.current ?: return this
    SideEffect { area.enabled = enabled }
    return onGloballyPositioned { area.transcript = it.boundsInRoot() }
}

@Composable
internal fun PhoneSidebar(
    open: Boolean,
    enabled: Boolean,
    onChange: (Boolean) -> Unit,
    panel: @Composable () -> Unit,
    content: @Composable () -> Unit,
) {
    val colors = NaroTheme.colors
    val view = LocalView.current
    val area = remember { SwipeArea() }
    val change by rememberUpdatedState(onChange)
    var progress by remember { mutableFloatStateOf(if (open) 1f else 0f) }
    var dragging by remember { mutableStateOf(false) }
    var wasOpen by remember { mutableStateOf(open) }
    LaunchedEffect(open, dragging) {
        if (!dragging) {
            if (wasOpen != open) view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
            wasOpen = open
            animate(
                progress,
                if (open) 1f else 0f,
                animationSpec = tween(260, easing = FastOutSlowInEasing),
            ) { value, _ ->
                progress = value
            }
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize().clipToBounds()) {
        val width = minOf(maxWidth * .88f, 336.dp)
        val px = with(LocalDensity.current) { width.toPx() }
        val gesture =
            if (!enabled) Modifier
            else
                Modifier.pointerInput(open, px) {
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        if (
                            !open &&
                                (!area.enabled ||
                                    !area.transcript.contains(area.container + down.position))
                        )
                            return@awaitEachGesture
                        val tracker = VelocityTracker()
                        tracker.addPosition(down.uptimeMillis, down.position)
                        val sign = if (open) -1 else 1
                        val start = progress
                        var claimed = false
                        var commit = false
                        try {
                            while (true) {
                                val event = awaitPointerEvent()
                                val touch = event.changes.firstOrNull { it.id == down.id } ?: break
                                if (event.changes.size > 1 || touch.isConsumed && !claimed) break
                                tracker.addPosition(touch.uptimeMillis, touch.position)
                                val dx = (touch.position.x - down.position.x) * sign
                                val dy = abs(touch.position.y - down.position.y)
                                if (!touch.pressed) {
                                    if (claimed) {
                                        val velocity = tracker.calculateVelocity().x * sign
                                        val momentum = (velocity * .18f).coerceIn(-px / 2, px / 2)
                                        val threshold =
                                            if (open) px / 2 else minOf(80.dp.toPx(), px * .28f)
                                        commit = dx >= 24.dp.toPx() && dx + momentum >= threshold
                                        touch.consume()
                                    }
                                    break
                                }
                                if (!claimed) {
                                    if (dx < -12.dp.toPx() || (dy > 18.dp.toPx() && dy > dx)) break
                                    val min = if (open) 12.dp else 10.dp
                                    if (dx < min.toPx() || dx < dy * (if (open) 1.5f else 1.25f))
                                        continue
                                    claimed = true
                                    dragging = true
                                }
                                progress = (start + sign * dx / px).coerceIn(0f, 1f)
                                touch.consume()
                            }
                        } finally {
                            if (claimed) {
                                if (commit) change(!open)
                                dragging = false
                            }
                        }
                    }
                }
        Box(
            Modifier.fillMaxSize()
                .onGloballyPositioned { area.container = it.positionInRoot() }
                .then(gesture)
        ) {
            CompositionLocalProvider(LocalSwipeArea provides area) {
                Box(if (open) Modifier.clearAndSetSemantics {} else Modifier) { content() }
            }
            if (open || progress > 0f) {
                val closeLabel = tr("收起会话列表")
                Box(
                    Modifier.fillMaxSize()
                        .graphicsLayer { alpha = progress }
                        .background(colors.backdrop)
                        .semantics { contentDescription = closeLabel }
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                        ) {
                            change(false)
                        }
                )
            }
            Box(
                Modifier.width(width)
                    .fillMaxHeight()
                    .layout { measurable, constraints ->
                        val child = measurable.measure(constraints)
                        layout(child.width, child.height) {
                            if (open || progress > 0f) child.place(0, 0)
                        }
                    }
                    .graphicsLayer { translationX = (progress - 1) * px }
                    .background(colors.paper)
            ) {
                panel()
            }
        }
    }
    BackHandler(enabled = open && enabled) { change(false) }
}
