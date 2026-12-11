package chat.bato.naro

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

@Composable
internal fun DropdownChevron(expanded: Boolean, color: Color) {
    val rotation by animateFloatAsState(
        targetValue = if (expanded) 180f else 0f,
        animationSpec = tween(150),
        label = "Dropdown chevron rotation",
    )
    ChatIcon("down", color, 14.dp, Modifier.rotate(rotation))
}

@Composable
internal fun ChatIcon(
    name: String,
    color: Color,
    dimension: Dp = 18.dp,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier.size(dimension)) {
        val u = size.width / 20
        val stroke = 1.7f * u
        fun line(x: Number, y: Number, a: Number, b: Number) {
            drawLine(
                color,
                Offset(x.toFloat() * u, y.toFloat() * u),
                Offset(a.toFloat() * u, b.toFloat() * u),
                stroke,
                StrokeCap.Round,
            )
        }
        fun circle(x: Float, y: Float, r: Float) {
            drawCircle(color, r * u, Offset(x * u, y * u), style = Stroke(stroke * .8f))
        }
        fun path(points: List<Pair<Int, Int>>, fill: Boolean = false) {
            val curve = Path()
            points.forEachIndexed { i, p ->
                if (i == 0) curve.moveTo(p.first * u, p.second * u)
                else curve.lineTo(p.first * u, p.second * u)
            }
            if (fill) {
                curve.close()
                drawPath(curve, color)
            } else drawPath(curve, color, style = Stroke(stroke, cap = StrokeCap.Round))
        }
        when (name) {
            "menu" -> {
                line(1, 6, 18, 6)
                line(1, 14, 12, 14)
            }
            "plus" -> {
                line(3, 10, 17, 10)
                line(10, 3, 10, 17)
            }
            "more" -> listOf(3f, 10f, 17f).forEach {
                drawCircle(color, 1.5f * u, Offset(it * u, 10 * u))
            }
            "close" -> {
                line(5, 5, 15, 15)
                line(15, 5, 5, 15)
            }
            "check" -> path(listOf(2 to 10, 7 to 15, 17 to 4))
            "back" -> {
                line(4, 10, 17, 10)
                path(listOf(10 to 4, 4 to 10, 10 to 16))
            }
            "right" -> path(listOf(7 to 4, 13 to 10, 7 to 16))
            "down" -> path(listOf(4 to 8, 10 to 14, 16 to 8))
            "up" -> {
                line(10, 17, 10, 3)
                path(listOf(4 to 9, 10 to 3, 16 to 9))
            }
            "stop" ->
                drawRoundRect(
                    color,
                    Offset(4 * u, 4 * u),
                    Size(12 * u, 12 * u),
                    androidx.compose.ui.geometry.CornerRadius(2 * u),
                )
            "chevrons" -> {
                path(listOf(6 to 7, 10 to 3, 14 to 7))
                path(listOf(6 to 13, 10 to 17, 14 to 13))
            }
            "git" -> {
                circle(5f, 3.5f, 2f)
                circle(5f, 16f, 2f)
                circle(15f, 6f, 2f)
                line(5, 5.5, 5, 14)
                path(listOf(15 to 8, 15 to 11, 12 to 14, 7 to 14))
            }
            "folder" -> path(listOf(1 to 4, 7 to 4, 9 to 6, 19 to 6, 19 to 16, 1 to 16), true)
            "lock",
            "unlock" -> {
                drawRoundRect(
                    color,
                    Offset(4.5f * u, 9f * u),
                    Size(11 * u, 8 * u),
                    androidx.compose.ui.geometry.CornerRadius(1.3f * u),
                    style = Stroke(stroke),
                )
                val x = if (name == "lock") 6f else 11.5f
                drawArc(
                    color,
                    180f,
                    180f,
                    false,
                    Offset(x * u, 2.3f * u),
                    Size(7.5f * u, 9 * u),
                    style = Stroke(stroke),
                )
                line(x, 6.6, x, 9)
                if (name == "lock") line(13.5, 6.6, 13.5, 9)
            }
            "shield" -> {
                path(
                    listOf(
                        10 to 2,
                        17 to 5,
                        16 to 12,
                        13 to 16,
                        10 to 18,
                        6 to 15,
                        3 to 11,
                        3 to 5,
                        10 to 2,
                    )
                )
                path(listOf(6 to 10, 9 to 13, 14 to 7))
            }
            "permissions" -> {
                line(2, 6, 18, 6)
                line(7, 3, 7, 9)
                line(2, 14, 18, 14)
                line(13, 11, 13, 17)
            }
            "edit" -> {
                path(listOf(3 to 17, 4 to 13, 13 to 4, 16 to 7, 7 to 16, 3 to 17))
            }
            "plan" -> {
                drawRoundRect(
                    color,
                    Offset(4.5f * u, 2.5f * u),
                    Size(11 * u, 15 * u),
                    androidx.compose.ui.geometry.CornerRadius(1.5f * u),
                    style = Stroke(stroke),
                )
                line(7.5, 7.5, 12.5, 7.5)
                line(7.5, 12.5, 12.5, 12.5)
            }
            "readonly" -> {
                val eye = Path().apply {
                    moveTo(2.5f * u, 10f * u)
                    quadraticTo(10f * u, 3.5f * u, 17.5f * u, 10f * u)
                    quadraticTo(10f * u, 16.5f * u, 2.5f * u, 10f * u)
                    close()
                }
                drawPath(eye, color, style = Stroke(stroke))
                circle(10f, 10f, 2.3f)
            }
            "blocked" -> {
                circle(10f, 10f, 6.8f)
                line(5.2, 14.8, 14.8, 5.2)
            }
            "team" -> {
                circle(4f, 6f, 2.1f)
                circle(16f, 6f, 2.1f)
                circle(10f, 15f, 2.1f)
                listOf(8 to 6, 12 to 6, 6 to 10, 14 to 10).forEach {
                    drawCircle(color, .85f * u, Offset(it.first * u, it.second * u))
                }
            }
            "bolt" -> path(listOf(12 to 1, 3 to 12, 9 to 12, 7 to 19, 17 to 8, 11 to 8, 12 to 1))
            "refresh" -> {
                drawArc(
                    color,
                    205f,
                    286f,
                    false,
                    Offset(3 * u, 3 * u),
                    Size(14 * u, 14 * u),
                    style = Stroke(stroke),
                )
                path(listOf(1 to 4, 2 to 9, 7 to 8))
            }
            "copy" -> {
                drawRoundRect(
                    color,
                    Offset(6 * u, 6 * u),
                    Size(11 * u, 12 * u),
                    androidx.compose.ui.geometry.CornerRadius(2 * u),
                    style = Stroke(stroke),
                )
                path(listOf(12 to 3, 3 to 3, 3 to 13))
            }
        }
    }
}
