package chat.bato.naro

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.lerp

private const val ArcSamples = 64

internal class TeamCurve(
    val start: Offset,
    val control1: Offset,
    val control2: Offset,
    val end: Offset,
) {
    private val arcLengths = FloatArray(ArcSamples + 1).also { lengths ->
        var previous = start
        for (index in 1..ArcSamples) {
            val point = pointAt(index.toFloat() / ArcSamples)
            lengths[index] = lengths[index - 1] + (point - previous).getDistance()
            previous = point
        }
    }

    fun pointAt(t: Float): Offset {
        val a = lerp(start, control1, t)
        val b = lerp(control1, control2, t)
        val c = lerp(control2, end, t)
        return lerp(lerp(a, b, t), lerp(b, c, t), t)
    }

    fun pointAtDistanceFraction(fraction: Float): Offset {
        if (fraction <= 0f) return start
        if (fraction >= 1f) return end
        val length = arcLengths.last()
        if (length == 0f) return start
        val target = length * fraction
        val index = arcLengths.binarySearch(target)
        if (index >= 0) return pointAt(index.toFloat() / ArcSamples)

        // Interpolate the parameter, then evaluate the cubic to keep the pulse on the drawn path.
        val next = -index - 1
        val previous = next - 1
        val withinSegment = (target - arcLengths[previous]) / (arcLengths[next] - arcLengths[previous])
        return pointAt((previous + withinSegment) / ArcSamples)
    }
}

internal fun teamRolePath(master: Rect, role: Rect, index: Int, roleCount: Int): TeamCurve {
    val spread = index.toFloat() / (roleCount - 1).coerceAtLeast(1)
    val start = Offset(master.left, master.bottom - master.height * (0.26f + 0.24f * spread))
    val end = role.centerLeft
    val bendX = minOf(start.x, end.x) * (0.45f - 0.25f * spread)
    return TeamCurve(start, Offset(bendX, start.y), Offset(bendX, end.y), end)
}

internal fun teamTaskPath(role: Rect, task: Offset): TeamCurve {
    val inset = task.x - role.left
    val start = Offset(role.left + inset * 0.42f, role.bottom)
    return TeamCurve(
        start,
        Offset(start.x, start.y + (task.y - start.y) * 0.68f),
        Offset(task.x - inset * 0.38f, task.y),
        task,
    )
}

internal fun teamPulsePoint(curve: TeamCurve, fraction: Float): Offset = curve.pointAtDistanceFraction(fraction)
