package chat.bato.naro

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Paint
import android.graphics.Rect
import android.provider.Settings
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sqrt

// Naro single-echo water-wave run indicator (matches desktop/src/desktop/ui/run_indicator.rs).
@Composable
internal fun NaroRunIndicator(
    modifier: Modifier = Modifier,
    size: Dp = 16.dp,
) {
    val context = LocalContext.current.applicationContext
    val dark = NaroTheme.colors.dark
    val motionAllowed = remember(context) {
        try {
            Settings.Global.getFloat(
                context.contentResolver,
                Settings.Global.ANIMATOR_DURATION_SCALE,
                1f,
            ) > 0f
        } catch (_: Throwable) {
            true
        }
    }

    val engine = remember(context) { NaroRunIndicatorEngine.get(context) }
    var phase by remember(motionAllowed) { mutableStateOf<Float?>(if (motionAllowed) 0f else null) }

    LaunchedEffect(motionAllowed) {
        if (!motionAllowed) {
            phase = null
            return@LaunchedEffect
        }
        var lastDrawNanos = 0L
        while (true) {
            withFrameNanos { frameNanos ->
                if (frameNanos - lastDrawNanos >= 33_000_000L) {
                    lastDrawNanos = frameNanos
                    val seconds = frameNanos / 1_000_000_000.0
                    val cycle = NaroRunIndicatorEngine.CYCLE_SECONDS
                    val mod = seconds % cycle
                    val wrapped = if (mod < 0.0) mod + cycle else mod
                    phase = (wrapped / cycle).toFloat()
                }
            }
        }
    }

    Canvas(modifier = modifier.size(size)) {
        val baseSize = min(this.size.width, this.size.height)
        if (baseSize <= 0f) return@Canvas
        val pal = NaroRunIndicatorEngine.palette(dark)
        val tex = engine.textures(dark)
        val state = NaroRunIndicatorEngine.evaluateSingleEcho(phase)
        val markBitmap = engine.shadedMark(phase, dark, state, pal)

        val markWidth = baseSize * 0.78f
        val markHeight = markWidth * NaroRunIndicatorEngine.MARK_ASPECT
        val cx = this.size.width * 0.5f
        val cy = this.size.height * 0.5f
        val markLeft = cx - markWidth * 0.5f
        val markTop = cy - markHeight * 0.5f

        fun drawRectImage(img: ImageBitmap, left: Float, top: Float, w: Float, h: Float, alpha: Float) {
            val iw = w.roundToInt().coerceAtLeast(1)
            val ih = h.roundToInt().coerceAtLeast(1)
            drawImage(
                image = img,
                dstOffset = IntOffset(left.roundToInt(), top.roundToInt()),
                dstSize = IntSize(iw, ih),
                alpha = alpha.coerceIn(0f, 1f),
                filterQuality = FilterQuality.Low,
            )
        }

        // 1) Concentric liquid water-ripple rings expanding from center crossing.
        for (ring in state.rings) {
            val alpha = (ring.alpha * pal.ringBoost).coerceIn(0f, 0.92f)
            if (alpha < 0.01f) continue
            val radius = markWidth * ring.radius * 0.96f
            val half = radius / NaroRunIndicatorEngine.RING_RIDGE_NORM * (0.94f + 0.08f * ring.thickness)
            drawRectImage(tex.ringBand, cx - half, cy - half, half * 2f, half * 2f, alpha)
            drawRectImage(tex.ringRidge, cx - half, cy - half, half * 2f, half * 2f, alpha * 0.85f)
        }

        // 2) Soft ambient glow around the undeformed Naro mark.
        val haloW = markWidth * (NaroRunIndicatorEngine.HALO_WIDTH.toFloat() / NaroRunIndicatorEngine.FIELD_WIDTH)
        val haloH = markHeight * (NaroRunIndicatorEngine.HALO_HEIGHT.toFloat() / NaroRunIndicatorEngine.FIELD_HEIGHT)
        drawRectImage(tex.ambientHalo, cx - haloW * 0.5f, cy - haloH * 0.5f, haloW, haloH, pal.baseHaloAlpha)

        // 3) Localized gliding optical bloom following each wave crest along the strokes.
        for (sample in engine.field.haloSamples) {
            val wv = state.waveAt(sample.stroke, sample.u)
            if (wv <= 0.14f) continue
            val strength = ((wv - 0.14f) / 0.95f).coerceIn(0f, 1f)
            val px = markLeft + sample.nx * markWidth
            val py = markTop + sample.ny * markHeight
            val rad = markWidth * (0.17f + 0.10f * strength)
            drawRectImage(
                tex.glowHalo,
                px - rad,
                py - rad,
                rad * 2f,
                rad * 2f,
                pal.crestHaloAlpha * strength * 0.34f,
            )
        }

        // 4) Center crossing luminous resonance glow.
        if (state.collisionGlow > 0.01f) {
            val g = state.collisionGlow
            val outerRad = markWidth * (0.24f + 0.18f * g)
            drawRectImage(tex.glowRingOuter, cx - outerRad, cy - outerRad, outerRad * 2f, outerRad * 2f, 0.42f * g)
            val innerRad = markWidth * (0.13f + 0.09f * g)
            drawRectImage(tex.glowWhite, cx - innerRad, cy - innerRad, innerRad * 2f, innerRad * 2f, 0.68f * g)
        }

        // 5) Crisp, 100% undeformed shaded Naro light bars on top.
        drawRectImage(markBitmap, markLeft, markTop, markWidth, markHeight, 1f)
    }
}

internal class NaroRunIndicatorEngine private constructor(context: Context) {
    internal class StrokePoly(val xs: FloatArray, val ys: FloatArray, val u: FloatArray)
    internal class ActivePixel(val index: Int, val stroke: Int, val u: Float, val radial: Float, val alpha: Int)
    internal class HaloSample(val stroke: Int, val u: Float, val nx: Float, val ny: Float)
    internal class MarkField(
        val active: List<ActivePixel>,
        val haloSamples: List<HaloSample>,
        val ambientHaloAlpha: IntArray,
    )

    internal class RippleRing(val radius: Float, val alpha: Float, val thickness: Float)
    internal class WavePacket(val center: Float, val width: Float, val dir: Float, val amp: Float)
    internal class MotionState(
        val packets: List<WavePacket>,
        val collisionGlow: Float,
        val rings: List<RippleRing>,
    ) {
        fun waveAt(stroke: Int, u: Float): Float {
            val s = if (stroke == 0) u else 2f - u
            var sum = 0f
            for (pkt in packets) {
                sum += pkt.amp * waterWavePacket(s, pkt.center, pkt.width, pkt.dir)
            }
            return sum
        }
    }

    internal class WavePalette(
        val rimBase: FloatArray,
        val rimDeep: FloatArray,
        val rimBright: FloatArray,
        val coreBase: FloatArray,
        val coreDeep: FloatArray,
        val coreCrest: FloatArray,
        val halo: IntArray,
        val ringOuter: IntArray,
        val ringInner: IntArray,
        val baseHaloAlpha: Float,
        val crestHaloAlpha: Float,
        val ringBoost: Float,
    )

    internal class ThemeTextures(
        val ambientHalo: ImageBitmap,
        val glowHalo: ImageBitmap,
        val glowRingOuter: ImageBitmap,
        val glowWhite: ImageBitmap,
        val ringBand: ImageBitmap,
        val ringRidge: ImageBitmap,
    )

    val field: MarkField
    private val lightTextures: ThemeTextures
    private val darkTextures: ThemeTextures

    private val lock = Any()
    private val wave0 = FloatArray(WAVE_BINS + 1)
    private val wave1 = FloatArray(WAVE_BINS + 1)
    private val markPixels = IntArray(FIELD_WIDTH * FIELD_HEIGHT)
    private var cachedDark: Boolean? = null
    private var cachedQuantized: Int = Int.MIN_VALUE
    private var cachedMark: ImageBitmap? = null

    init {
        val strokes = arrayOf(buildStrokePoly(false), buildStrokePoly(true))
        field = buildMarkField(context, strokes)
        val glowAlpha = buildSoftGlowAlpha()
        val (ringOuterAlpha, ringInnerAlpha) = buildRingAlphas()
        lightTextures = buildThemeTextures(palette(false), field.ambientHaloAlpha, glowAlpha, ringOuterAlpha, ringInnerAlpha)
        darkTextures = buildThemeTextures(palette(true), field.ambientHaloAlpha, glowAlpha, ringOuterAlpha, ringInnerAlpha)
    }

    fun textures(dark: Boolean): ThemeTextures = if (dark) darkTextures else lightTextures

    fun shadedMark(phase: Float?, dark: Boolean, state: MotionState, pal: WavePalette): ImageBitmap {
        val quantized = phase?.let { (it.coerceIn(0f, 1f) * 1000f).roundToInt() } ?: -1
        synchronized(lock) {
            val existing = cachedMark
            if (existing != null && cachedDark == dark && cachedQuantized == quantized) {
                return existing
            }
            for (i in 0..WAVE_BINS) {
                val u = i.toFloat() / WAVE_BINS
                wave0[i] = state.waveAt(0, u)
                wave1[i] = state.waveAt(1, u)
            }
            markPixels.fill(0)
            for (p in field.active) {
                val uBin = p.u * WAVE_BINS
                val bi = min(WAVE_BINS, uBin.toInt())
                val bf = uBin - bi
                val tbl = if (p.stroke == 0) wave0 else wave1
                val next = tbl[min(WAVE_BINS, bi + 1)]
                val w = tbl[bi] + (next - tbl[bi]) * bf

                val rad = p.radial
                val softCore = (1f - rad).pow(0.85f)
                val crest = w.coerceIn(0f, 1.3f)
                val trough = (-w).coerceIn(0f, 0.55f) / 0.55f

                val rr: Float
                val rg: Float
                val rb: Float
                if (w >= 0f) {
                    val t = (crest * 0.92f).coerceIn(0f, 1f)
                    rr = lerp(pal.rimBase[0], pal.rimBright[0], t)
                    rg = lerp(pal.rimBase[1], pal.rimBright[1], t)
                    rb = lerp(pal.rimBase[2], pal.rimBright[2], t)
                } else {
                    val t = trough * 0.80f
                    rr = lerp(pal.rimBase[0], pal.rimDeep[0], t)
                    rg = lerp(pal.rimBase[1], pal.rimDeep[1], t)
                    rb = lerp(pal.rimBase[2], pal.rimDeep[2], t)
                }

                val cr: Float
                val cg: Float
                val cb: Float
                if (w >= 0f) {
                    val t = crest.pow(0.72f).coerceIn(0f, 1f)
                    cr = lerp(pal.coreBase[0], pal.coreCrest[0], t)
                    cg = lerp(pal.coreBase[1], pal.coreCrest[1], t)
                    cb = lerp(pal.coreBase[2], pal.coreCrest[2], t)
                } else {
                    val t = trough * 0.88f
                    cr = lerp(pal.coreBase[0], pal.coreDeep[0], t)
                    cg = lerp(pal.coreBase[1], pal.coreDeep[1], t)
                    cb = lerp(pal.coreBase[2], pal.coreDeep[2], t)
                }

                val mixCore = (0.32f + softCore * (0.48f + 0.42f * crest - 0.16f * trough)).coerceIn(0f, 1f)
                var fr = lerp(rr, cr, mixCore)
                var fg = lerp(rg, cg, mixCore)
                var fb = lerp(rb, cb, mixCore)

                if (crest > 0.18f) {
                    val glowLift = (0.35f + 0.65f * (1f - rad).pow(1.6f)) * smoothstep(0.18f, 1.0f, crest) * 0.72f
                    fr = lerp(fr, 255f, glowLift)
                    fg = lerp(fg, 255f, glowLift)
                    fb = lerp(fb, 255f, glowLift)
                }

                val r = fr.coerceIn(0f, 255f).roundToInt()
                val g = fg.coerceIn(0f, 255f).roundToInt()
                val b = fb.coerceIn(0f, 255f).roundToInt()
                markPixels[p.index] = (p.alpha shl 24) or (r shl 16) or (g shl 8) or b
            }

            val bmp = Bitmap.createBitmap(FIELD_WIDTH, FIELD_HEIGHT, Bitmap.Config.ARGB_8888)
            bmp.setPixels(markPixels, 0, FIELD_WIDTH, 0, 0, FIELD_WIDTH, FIELD_HEIGHT)
            val imageBitmap = bmp.asImageBitmap()
            cachedDark = dark
            cachedQuantized = quantized
            cachedMark = imageBitmap
            return imageBitmap
        }
    }

    companion object {
        const val CYCLE_SECONDS = 3.4
        const val MARK_WIDTH = 304
        const val MARK_HEIGHT = 268
        const val MARK_ASPECT = MARK_HEIGHT.toFloat() / MARK_WIDTH.toFloat()
        const val FIELD_WIDTH = 76
        const val FIELD_HEIGHT = 67
        const val HALF_STROKE_PX = 22.8f
        const val HALO_PAD = 16
        const val HALO_WIDTH = FIELD_WIDTH + HALO_PAD * 2
        const val HALO_HEIGHT = FIELD_HEIGHT + HALO_PAD * 2
        const val WAVE_BINS = 128
        const val RING_TEX_SIZE = 128
        const val RING_RIDGE_NORM = 0.84f
        const val GLOW_TEX_SIZE = 64

        // Crop box on drawable-nodpi/naro_brand.png (512x512) matching desktop's (104, 122, 304, 268).
        private val ICON_CROP_RECT = Rect(75, 96, 75 + 362, 96 + 320)

        private val CENTERLINE = arrayOf(
            31f to 215f, 31f to 200f, 31f to 186f, 31f to 171f, 31f to 156f,
            31f to 141f, 31f to 127f, 31f to 112f, 31f to 97f, 32f to 83f,
            34f to 68f, 41f to 55f, 51f to 44f, 63f to 36f, 77f to 32f,
            91f to 31f, 106f to 35f, 119f to 42f, 130f to 52f, 140f to 62f,
            150f to 72f, 161f to 83f, 171f to 93f, 182f to 104f, 192f to 114f,
        )

        @Volatile
        private var instance: NaroRunIndicatorEngine? = null

        fun get(context: Context): NaroRunIndicatorEngine {
            return instance ?: synchronized(this) {
                instance ?: NaroRunIndicatorEngine(context.applicationContext).also { instance = it }
            }
        }

        private fun lerp(a: Float, b: Float, t: Float) = a + (b - a) * t

        private fun smoothstep(e0: Float, e1: Float, x: Float): Float {
            val t = ((x - e0) / (e1 - e0)).coerceIn(0f, 1f)
            return t * t * (3f - 2f * t)
        }

        private fun easeInOutSine(t: Float): Float =
            (0.5 - 0.5 * cos(PI * t.coerceIn(0f, 1f))).toFloat()

        private fun waterWavePacket(sPos: Float, center: Float, width: Float, dir: Float): Float {
            val s = ((sPos - center) / width) * dir
            if (s < -4.2f || s > 3.2f) return 0f
            return if (s >= 0f) {
                exp(-(s * s) / 1.3f)
            } else {
                exp(-(s * s) / 3.8f) * cos(s * 2.15f)
            }
        }

        fun evaluateSingleEcho(phase: Float?): MotionState {
            if (phase == null) return MotionState(emptyList(), 0f, emptyList())
            val packets = ArrayList<WavePacket>(3)
            if (phase <= 0.54f) {
                val t = (phase / 0.48f).coerceIn(0f, 1f)
                val center = lerp(-0.14f, 2.12f, easeInOutSine(t))
                val env = smoothstep(0f, 0.06f, phase) * (1f - smoothstep(0.45f, 0.53f, phase))
                packets.add(WavePacket(center, 0.24f, 1f, 1.05f * env))
            }
            if (phase in 0.44f..0.96f) {
                val t = ((phase - 0.46f) / 0.44f).coerceIn(0f, 1f)
                val center = lerp(2.10f, -0.14f, easeInOutSine(t))
                val env = smoothstep(0.44f, 0.51f, phase) * (1f - smoothstep(0.84f, 0.95f, phase))
                packets.add(WavePacket(center, 0.28f, -1f, 0.74f * env))
            }
            if (phase in 0.55f..0.99f) {
                val t = ((phase - 0.56f) / 0.40f).coerceIn(0f, 1f)
                val center = lerp(2.05f, -0.10f, easeInOutSine(t))
                val env = smoothstep(0.55f, 0.62f, phase) * (1f - smoothstep(0.88f, 0.98f, phase))
                packets.add(WavePacket(center, 0.30f, -1f, 0.34f * env))
            }

            val c1 = (phase - 0.24f) / 0.06f
            val c2 = (phase - 0.68f) / 0.075f
            val collisionGlow = (0.62f * exp(-0.5f * c1 * c1) + 0.36f * exp(-0.5f * c2 * c2)).coerceIn(0f, 1f)

            val rings = ArrayList<RippleRing>(2)
            val specs = arrayOf(
                floatArrayOf(0.22f, 0.44f, 0.72f, 0.94f, 0.85f),
                floatArrayOf(0.66f, 0.34f, 0.42f, 0.76f, 0.68f),
            )
            for (spec in specs) {
                val k = (phase - spec[0]) / spec[1]
                if (k > 0f && k < 1f) {
                    val oneMinusK = 1f - k
                    val expand = 1f - oneMinusK * oneMinusK
                    val alpha = spec[2] * smoothstep(0f, 0.12f, k) * oneMinusK.pow(1.5f)
                    rings.add(RippleRing(lerp(0.10f, spec[3], expand), alpha, spec[4]))
                }
            }
            return MotionState(packets, collisionGlow, rings)
        }

        fun palette(dark: Boolean): WavePalette {
            return if (dark) {
                WavePalette(
                    rimBase = floatArrayOf(106f, 164f, 236f),
                    rimDeep = floatArrayOf(68f, 122f, 202f),
                    rimBright = floatArrayOf(182f, 222f, 255f),
                    coreBase = floatArrayOf(148f, 198f, 250f),
                    coreDeep = floatArrayOf(92f, 146f, 218f),
                    coreCrest = floatArrayOf(255f, 255f, 255f),
                    halo = intArrayOf(118, 182, 252),
                    ringOuter = intArrayOf(130, 183, 245),
                    ringInner = intArrayOf(242, 250, 255),
                    baseHaloAlpha = 0.34f,
                    crestHaloAlpha = 0.62f,
                    ringBoost = 0.92f,
                )
            } else {
                WavePalette(
                    rimBase = floatArrayOf(68f, 128f, 198f),
                    rimDeep = floatArrayOf(46f, 100f, 170f),
                    rimBright = floatArrayOf(132f, 194f, 252f),
                    coreBase = floatArrayOf(122f, 174f, 230f),
                    coreDeep = floatArrayOf(72f, 128f, 196f),
                    coreCrest = floatArrayOf(255f, 255f, 255f),
                    halo = intArrayOf(53, 112, 181),
                    ringOuter = intArrayOf(58, 126, 204),
                    ringInner = intArrayOf(225, 242, 255),
                    baseHaloAlpha = 0.30f,
                    crestHaloAlpha = 0.56f,
                    ringBoost = 0.82f,
                )
            }
        }

        private fun buildStrokePoly(rotate180: Boolean): StrokePoly {
            val n = CENTERLINE.size
            val xs = FloatArray(n)
            val ys = FloatArray(n)
            val cum = FloatArray(n)
            var total = 0f
            for (i in 0 until n) {
                val (cx, cy) = CENTERLINE[i]
                xs[i] = if (rotate180) MARK_WIDTH - cx else cx
                ys[i] = if (rotate180) MARK_HEIGHT - cy else cy
                if (i > 0) {
                    total += hypot(xs[i] - xs[i - 1], ys[i] - ys[i - 1])
                    cum[i] = total
                }
            }
            val u = FloatArray(n) { cum[it] / total }
            return StrokePoly(xs, ys, u)
        }

        private fun sampleStrokePoint(poly: StrokePoly, u: Float): Pair<Float, Float> {
            val clamped = u.coerceIn(0f, 1f)
            var hi = 1
            while (hi < poly.u.size - 1 && poly.u[hi] < clamped) hi++
            val lo = hi - 1
            val span = max(poly.u[hi] - poly.u[lo], 1e-6f)
            val f = (clamped - poly.u[lo]) / span
            return (poly.xs[lo] + f * (poly.xs[hi] - poly.xs[lo])) / MARK_WIDTH to
                (poly.ys[lo] + f * (poly.ys[hi] - poly.ys[lo])) / MARK_HEIGHT
        }

        private fun closestOnStroke(poly: StrokePoly, px: Float, py: Float): Pair<Float, Float> {
            var bestDistSq = Float.POSITIVE_INFINITY
            var bestU = 0f
            for (i in 0 until poly.xs.size - 1) {
                val x0 = poly.xs[i]
                val y0 = poly.ys[i]
                val dx = poly.xs[i + 1] - x0
                val dy = poly.ys[i + 1] - y0
                val lenSq = dx * dx + dy * dy
                val t = if (lenSq > 0f) (((px - x0) * dx + (py - y0) * dy) / lenSq).coerceIn(0f, 1f) else 0f
                val cx = x0 + t * dx
                val cy = y0 + t * dy
                val dSq = (px - cx) * (px - cx) + (py - cy) * (py - cy)
                if (dSq < bestDistSq) {
                    bestDistSq = dSq
                    bestU = poly.u[i] + t * (poly.u[i + 1] - poly.u[i])
                }
            }
            return sqrt(bestDistSq) to bestU
        }

        private fun gaussianBlurAlpha(src: FloatArray, width: Int, height: Int, sigma: Float): FloatArray {
            val radius = ceil(sigma * 3f).toInt()
            val kernel = FloatArray(radius * 2 + 1)
            var sum = 0f
            for (k in -radius..radius) {
                val w = exp(-(k * k).toFloat() / (2f * sigma * sigma))
                kernel[k + radius] = w
                sum += w
            }
            for (i in kernel.indices) kernel[i] /= sum

            val horiz = FloatArray(width * height)
            for (y in 0 until height) {
                val row = y * width
                for (x in 0 until width) {
                    var acc = 0f
                    for (ki in kernel.indices) {
                        val sx = (x + ki - radius).coerceIn(0, width - 1)
                        acc += src[row + sx] * kernel[ki]
                    }
                    horiz[row + x] = acc
                }
            }

            val out = FloatArray(width * height)
            for (y in 0 until height) {
                for (x in 0 until width) {
                    var acc = 0f
                    for (ki in kernel.indices) {
                        val sy = (y + ki - radius).coerceIn(0, height - 1)
                        acc += horiz[sy * width + x] * kernel[ki]
                    }
                    out[y * width + x] = acc
                }
            }
            return out
        }

        private fun extractFieldAlphaFromResource(context: Context): FloatArray? {
            return try {
                val opts = BitmapFactory.Options().apply { inScaled = false }
                val raw = BitmapFactory.decodeResource(context.resources, R.drawable.naro_brand, opts) ?: return null
                val scaled = Bitmap.createBitmap(MARK_WIDTH, MARK_HEIGHT, Bitmap.Config.ARGB_8888)
                val canvas = AndroidCanvas(scaled)
                val paint = Paint(Paint.FILTER_BITMAP_FLAG)
                canvas.drawBitmap(raw, ICON_CROP_RECT, Rect(0, 0, MARK_WIDTH, MARK_HEIGHT), paint)
                raw.recycle()

                val pixels = IntArray(MARK_WIDTH * MARK_HEIGHT)
                scaled.getPixels(pixels, 0, MARK_WIDTH, 0, 0, MARK_WIDTH, MARK_HEIGHT)
                scaled.recycle()

                val fullAlpha = FloatArray(MARK_WIDTH * MARK_HEIGHT)
                for (i in pixels.indices) {
                    val c = pixels[i]
                    val r = (c ushr 16) and 0xff
                    val b = c and 0xff
                    val neutral = (255 - r).toFloat() / (255 - 48)
                    val peach = (max(0, r - b) - neutral * (48 - 37)) / (255 - 105)
                    fullAlpha[i] = max(neutral, peach).coerceIn(0f, 1f)
                }

                val scaleX = MARK_WIDTH / FIELD_WIDTH
                val scaleY = MARK_HEIGHT / FIELD_HEIGHT
                val sampleCount = (scaleX * scaleY).toFloat()
                val fieldAlpha = FloatArray(FIELD_WIDTH * FIELD_HEIGHT)
                for (y in 0 until FIELD_HEIGHT) {
                    for (x in 0 until FIELD_WIDTH) {
                        var sum = 0f
                        for (sy in 0 until scaleY) {
                            val fy = y * scaleY + sy
                            for (sx in 0 until scaleX) {
                                sum += fullAlpha[fy * MARK_WIDTH + (x * scaleX + sx)]
                            }
                        }
                        fieldAlpha[y * FIELD_WIDTH + x] = (sum / sampleCount).coerceIn(0f, 1f)
                    }
                }
                fieldAlpha
            } catch (_: Throwable) {
                null
            }
        }

        private fun buildMarkField(context: Context, strokes: Array<StrokePoly>): MarkField {
            val fieldAlpha = extractFieldAlphaFromResource(context) ?: FloatArray(FIELD_WIDTH * FIELD_HEIGHT).also { arr ->
                for (y in 0 until FIELD_HEIGHT) {
                    for (x in 0 until FIELD_WIDTH) {
                        val fullX = (x + 0.5f) * (MARK_WIDTH.toFloat() / FIELD_WIDTH)
                        val fullY = (y + 0.5f) * (MARK_HEIGHT.toFloat() / FIELD_HEIGHT)
                        val (d0, _) = closestOnStroke(strokes[0], fullX, fullY)
                        val (d1, _) = closestOnStroke(strokes[1], fullX, fullY)
                        arr[y * FIELD_WIDTH + x] = 1f - smoothstep(HALF_STROKE_PX - 2.4f, HALF_STROKE_PX + 1.2f, min(d0, d1))
                    }
                }
            }

            val active = ArrayList<ActivePixel>(2048)
            for (y in 0 until FIELD_HEIGHT) {
                for (x in 0 until FIELD_WIDTH) {
                    val index = y * FIELD_WIDTH + x
                    val alpha = (fieldAlpha[index].coerceIn(0f, 1f) * 255f).roundToInt()
                    if (alpha < 3) continue
                    val fullX = (x + 0.5f) * (MARK_WIDTH.toFloat() / FIELD_WIDTH)
                    val fullY = (y + 0.5f) * (MARK_HEIGHT.toFloat() / FIELD_HEIGHT)
                    val (d0, u0) = closestOnStroke(strokes[0], fullX, fullY)
                    val (d1, u1) = closestOnStroke(strokes[1], fullX, fullY)
                    val use1 = d1 < d0
                    active.add(
                        ActivePixel(
                            index = index,
                            stroke = if (use1) 1 else 0,
                            u = if (use1) u1 else u0,
                            radial = ((if (use1) d1 else d0) / HALF_STROKE_PX).coerceIn(0f, 1f),
                            alpha = alpha,
                        ),
                    )
                }
            }

            val padded = FloatArray(HALO_WIDTH * HALO_HEIGHT)
            for (y in 0 until FIELD_HEIGHT) {
                for (x in 0 until FIELD_WIDTH) {
                    padded[(y + HALO_PAD) * HALO_WIDTH + (x + HALO_PAD)] = fieldAlpha[y * FIELD_WIDTH + x]
                }
            }
            val wide = gaussianBlurAlpha(padded, HALO_WIDTH, HALO_HEIGHT, 6.2f)
            val tight = gaussianBlurAlpha(padded, HALO_WIDTH, HALO_HEIGHT, 2.3f)
            val ambientHaloAlpha = IntArray(HALO_WIDTH * HALO_HEIGHT) { i ->
                ((wide[i] + tight[i] * 0.7f).coerceIn(0f, 1f) * 255f).roundToInt()
            }

            val haloSamples = ArrayList<HaloSample>(36)
            for (stroke in 0 until 2) {
                for (i in 0 until 18) {
                    val u = i / 17f
                    val (nx, ny) = sampleStrokePoint(strokes[stroke], u)
                    haloSamples.add(HaloSample(stroke, u, nx, ny))
                }
            }
            return MarkField(active, haloSamples, ambientHaloAlpha)
        }

        private fun buildSoftGlowAlpha(): IntArray {
            val out = IntArray(GLOW_TEX_SIZE * GLOW_TEX_SIZE)
            val half = GLOW_TEX_SIZE * 0.5f
            for (y in 0 until GLOW_TEX_SIZE) {
                val dy = (y + 0.5f - half) / half
                for (x in 0 until GLOW_TEX_SIZE) {
                    val dx = (x + 0.5f - half) / half
                    val r = hypot(dx, dy)
                    if (r >= 1f) continue
                    val edgeFade = 1f - smoothstep(0.65f, 1.0f, r)
                    val a = exp(-(r * r) * 3.6f) * edgeFade
                    out[y * GLOW_TEX_SIZE + x] = (a.coerceIn(0f, 1f) * 255f).roundToInt()
                }
            }
            return out
        }

        private fun buildRingAlphas(): Pair<IntArray, IntArray> {
            val outer = IntArray(RING_TEX_SIZE * RING_TEX_SIZE)
            val inner = IntArray(RING_TEX_SIZE * RING_TEX_SIZE)
            val half = RING_TEX_SIZE * 0.5f
            val band = 1f - RING_RIDGE_NORM
            for (y in 0 until RING_TEX_SIZE) {
                val dy = (y + 0.5f - half) / half
                for (x in 0 until RING_TEX_SIZE) {
                    val dx = (x + 0.5f - half) / half
                    val r = hypot(dx, dy)
                    val t = ((r - (RING_RIDGE_NORM - band)) / (2f * band)).coerceIn(0f, 1f)
                    if (t <= 0f || t >= 1f) continue
                    val outerA = when {
                        t < 0.28f -> lerp(0f, 0.20f, t / 0.28f)
                        t < 0.46f -> lerp(0.20f, 0.78f, (t - 0.28f) / 0.18f)
                        t < 0.72f -> lerp(0.78f, 0.24f, (t - 0.46f) / 0.26f)
                        else -> lerp(0.24f, 0f, (t - 0.72f) / 0.28f)
                    }
                    val innerD = (t - 0.54f) / 0.11f
                    val innerA = 0.68f * exp(-0.5f * innerD * innerD)
                    val idx = y * RING_TEX_SIZE + x
                    outer[idx] = (outerA.coerceIn(0f, 1f) * 255f).roundToInt()
                    inner[idx] = (innerA.coerceIn(0f, 1f) * 255f).roundToInt()
                }
            }
            return outer to inner
        }

        private fun buildTintedImage(width: Int, height: Int, alpha: IntArray, rgb: IntArray): ImageBitmap {
            val rgbBits = (rgb[0] shl 16) or (rgb[1] shl 8) or rgb[2]
            val pixels = IntArray(width * height) { i ->
                val a = alpha[i]
                if (a == 0) 0 else (a shl 24) or rgbBits
            }
            val bmp = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            bmp.setPixels(pixels, 0, width, 0, 0, width, height)
            return bmp.asImageBitmap()
        }

        private fun buildThemeTextures(
            pal: WavePalette,
            ambientHaloAlpha: IntArray,
            glowAlpha: IntArray,
            ringOuterAlpha: IntArray,
            ringInnerAlpha: IntArray,
        ): ThemeTextures = ThemeTextures(
            ambientHalo = buildTintedImage(HALO_WIDTH, HALO_HEIGHT, ambientHaloAlpha, pal.halo),
            glowHalo = buildTintedImage(GLOW_TEX_SIZE, GLOW_TEX_SIZE, glowAlpha, pal.halo),
            glowRingOuter = buildTintedImage(GLOW_TEX_SIZE, GLOW_TEX_SIZE, glowAlpha, pal.ringOuter),
            glowWhite = buildTintedImage(GLOW_TEX_SIZE, GLOW_TEX_SIZE, glowAlpha, intArrayOf(255, 255, 255)),
            ringBand = buildTintedImage(RING_TEX_SIZE, RING_TEX_SIZE, ringOuterAlpha, pal.ringOuter),
            ringRidge = buildTintedImage(RING_TEX_SIZE, RING_TEX_SIZE, ringInnerAlpha, pal.ringInner),
        )
    }
}
