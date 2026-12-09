import CoreGraphics
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

// Naro single-echo water-wave run indicator (matches desktop/src/desktop/ui/run_indicator.rs).
struct NaroRunIndicator: View {
    var size: CGFloat = 16

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let overflowScale: CGFloat = 1.85

    var body: some View {
        let dark = colorScheme == .dark
        Color.clear
            .frame(width: size, height: size)
            .overlay {
                if reduceMotion {
                    indicatorCanvas(phase: nil, dark: dark)
                } else {
                    TimelineView(.animation(minimumInterval: 1.0 / 30.0)) { timeline in
                        let seconds = timeline.date.timeIntervalSinceReferenceDate
                        let cycle = NaroRunIndicatorEngine.cycleSeconds
                        let mod = seconds.truncatingRemainder(dividingBy: cycle)
                        let wrapped = mod < 0 ? mod + cycle : mod
                        let phase = Float(wrapped / cycle)
                        indicatorCanvas(phase: phase, dark: dark)
                    }
                }
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    private func indicatorCanvas(phase: Float?, dark: Bool) -> some View {
        let canvasSide = size * Self.overflowScale
        return Canvas(rendersAsynchronously: false) { context, canvasSize in
            NaroRunIndicatorEngine.shared.draw(
                into: &context,
                canvasSize: canvasSize,
                baseSize: size,
                phase: phase,
                dark: dark
            )
        }
        .frame(width: canvasSide, height: canvasSide)
    }
}

final class NaroRunIndicatorEngine: @unchecked Sendable {
    static let shared = NaroRunIndicatorEngine()

    static let cycleSeconds: Double = 3.4
    private static let markWidth: Int = 304
    private static let markHeight: Int = 268
    private static let markAspect: CGFloat = CGFloat(markHeight) / CGFloat(markWidth)
    private static let fieldWidth: Int = 76
    private static let fieldHeight: Int = 67
    private static let halfStrokePx: Float = 22.8
    private static let haloPad: Int = 16
    private static let haloWidth: Int = fieldWidth + haloPad * 2
    private static let haloHeight: Int = fieldHeight + haloPad * 2
    private static let waveBins: Int = 128
    private static let ringTexSize: Int = 128
    private static let ringRidgeNorm: Float = 0.84
    private static let glowTexSize: Int = 64

    // Crop box on Brand.imageset/naro.png (512x512) matching desktop's (104, 122, 304, 268).
    private static let iconCropRect = CGRect(x: 75, y: 96, width: 362, height: 320)

    private static let centerline: [(Float, Float)] = [
        (31, 215), (31, 200), (31, 186), (31, 171), (31, 156),
        (31, 141), (31, 127), (31, 112), (31, 97), (32, 83),
        (34, 68), (41, 55), (51, 44), (63, 36), (77, 32),
        (91, 31), (106, 35), (119, 42), (130, 52), (140, 62),
        (150, 72), (161, 83), (171, 93), (182, 104), (192, 114),
    ]

    struct StrokePoly {
        let pts: [(Float, Float)]
        let u: [Float]
    }

    struct ActivePixel {
        let index: Int
        let stroke: UInt8
        let u: Float
        let radial: Float
        let alpha: UInt8
    }

    struct HaloSample {
        let stroke: UInt8
        let u: Float
        let nx: CGFloat
        let ny: CGFloat
    }

    struct MarkField {
        let active: [ActivePixel]
        let haloSamples: [HaloSample]
        let ambientHaloAlpha: [UInt8]
    }

    struct RippleRing {
        let radius: Float
        let alpha: Float
        let thickness: Float
    }

    struct WavePacket {
        let center: Float
        let width: Float
        let dir: Float
        let amp: Float
    }

    struct MotionState {
        let packets: [WavePacket]
        let collisionGlow: Float
        let rings: [RippleRing]

        func waveAt(stroke: UInt8, u: Float) -> Float {
            let s: Float = stroke == 0 ? u : 2.0 - u
            var sum: Float = 0
            for pkt in packets {
                sum += pkt.amp * NaroRunIndicatorEngine.waterWavePacket(
                    sPos: s, center: pkt.center, width: pkt.width, dir: pkt.dir
                )
            }
            return sum
        }
    }

    struct WavePalette {
        let rimBase: (Float, Float, Float)
        let rimDeep: (Float, Float, Float)
        let rimBright: (Float, Float, Float)
        let coreBase: (Float, Float, Float)
        let coreDeep: (Float, Float, Float)
        let coreCrest: (Float, Float, Float)
        let halo: (UInt8, UInt8, UInt8)
        let ringOuter: (UInt8, UInt8, UInt8)
        let ringInner: (UInt8, UInt8, UInt8)
        let baseHaloAlpha: Double
        let crestHaloAlpha: Double
        let ringBoost: Float
    }

    private struct ThemeTextures {
        let ambientHalo: CGImage
        let glowHalo: CGImage
        let glowRingOuter: CGImage
        let glowWhite: CGImage
        let ringBand: CGImage
        let ringRidge: CGImage
    }

    private let lock = NSLock()
    private let strokes: [StrokePoly]
    private let field: MarkField
    private let lightTextures: ThemeTextures
    private let darkTextures: ThemeTextures
    private var cachedKey: (Bool, Int)?
    private var cachedMark: CGImage?

    private init() {
        let s0 = Self.buildStrokePoly(rotate180: false)
        let s1 = Self.buildStrokePoly(rotate180: true)
        self.strokes = [s0, s1]
        self.field = Self.buildMarkField(strokes: [s0, s1])

        let glowAlpha = Self.buildSoftGlowAlpha()
        let (ringOuterAlpha, ringInnerAlpha) = Self.buildRingAlphas()
        self.lightTextures = Self.buildThemeTextures(
            palette: Self.palette(dark: false),
            ambientHaloAlpha: field.ambientHaloAlpha,
            glowAlpha: glowAlpha,
            ringOuterAlpha: ringOuterAlpha,
            ringInnerAlpha: ringInnerAlpha
        )
        self.darkTextures = Self.buildThemeTextures(
            palette: Self.palette(dark: true),
            ambientHaloAlpha: field.ambientHaloAlpha,
            glowAlpha: glowAlpha,
            ringOuterAlpha: ringOuterAlpha,
            ringInnerAlpha: ringInnerAlpha
        )
    }

    func draw(
        into context: inout GraphicsContext,
        canvasSize: CGSize,
        baseSize: CGFloat,
        phase: Float?,
        dark: Bool
    ) {
        let pal = Self.palette(dark: dark)
        let tex = dark ? darkTextures : lightTextures
        let state = Self.evaluateSingleEcho(phase: phase)
        let markImage = shadedMarkImage(phase: phase, dark: dark, state: state, pal: pal)

        let markWidth = baseSize * 0.78
        let markHeight = markWidth * Self.markAspect
        let center = CGPoint(x: canvasSize.width * 0.5, y: canvasSize.height * 0.5)
        let markRect = CGRect(
            x: center.x - markWidth * 0.5,
            y: center.y - markHeight * 0.5,
            width: markWidth,
            height: markHeight
        )

        // 1) Concentric liquid water-ripple rings expanding from center crossing.
        for ring in state.rings {
            let alpha = min(max(ring.alpha * pal.ringBoost, 0), 0.92)
            if alpha < 0.01 { continue }
            let radius = markWidth * CGFloat(ring.radius) * 0.96
            let half = radius / CGFloat(Self.ringRidgeNorm) * CGFloat(0.94 + 0.08 * ring.thickness)
            let ringRect = CGRect(x: center.x - half, y: center.y - half, width: half * 2, height: half * 2)
            context.opacity = Double(alpha)
            context.draw(Image(decorative: tex.ringBand, scale: 1), in: ringRect)
            context.opacity = Double(alpha) * 0.85
            context.draw(Image(decorative: tex.ringRidge, scale: 1), in: ringRect)
        }

        // 2) Soft ambient glow around the undeformed Naro mark.
        let haloW = markWidth * (CGFloat(Self.haloWidth) / CGFloat(Self.fieldWidth))
        let haloH = markHeight * (CGFloat(Self.haloHeight) / CGFloat(Self.fieldHeight))
        let haloRect = CGRect(x: center.x - haloW * 0.5, y: center.y - haloH * 0.5, width: haloW, height: haloH)
        context.opacity = pal.baseHaloAlpha
        context.draw(Image(decorative: tex.ambientHalo, scale: 1), in: haloRect)

        // 3) Localized gliding optical bloom following each wave crest along the strokes.
        for sample in field.haloSamples {
            let wv = state.waveAt(stroke: sample.stroke, u: sample.u)
            if wv <= 0.14 { continue }
            let strength = min(max((wv - 0.14) / 0.95, 0), 1)
            let px = markRect.minX + sample.nx * markWidth
            let py = markRect.minY + sample.ny * markHeight
            let rad = markWidth * CGFloat(0.17 + 0.10 * strength)
            let glowRect = CGRect(x: px - rad, y: py - rad, width: rad * 2, height: rad * 2)
            context.opacity = pal.crestHaloAlpha * Double(strength) * 0.34
            context.draw(Image(decorative: tex.glowHalo, scale: 1), in: glowRect)
        }

        // 4) Center crossing luminous resonance glow.
        if state.collisionGlow > 0.01 {
            let g = state.collisionGlow
            let outerRad = markWidth * CGFloat(0.24 + 0.18 * g)
            let outerRect = CGRect(
                x: center.x - outerRad, y: center.y - outerRad,
                width: outerRad * 2, height: outerRad * 2
            )
            context.opacity = 0.42 * Double(g)
            context.draw(Image(decorative: tex.glowRingOuter, scale: 1), in: outerRect)

            let innerRad = markWidth * CGFloat(0.13 + 0.09 * g)
            let innerRect = CGRect(
                x: center.x - innerRad, y: center.y - innerRad,
                width: innerRad * 2, height: innerRad * 2
            )
            context.opacity = 0.68 * Double(g)
            context.draw(Image(decorative: tex.glowWhite, scale: 1), in: innerRect)
        }

        // 5) Crisp, 100% undeformed shaded Naro light bars on top.
        if let markImage {
            context.opacity = 1
            context.draw(Image(decorative: markImage, scale: 1), in: markRect)
        }
    }

    private func shadedMarkImage(
        phase: Float?,
        dark: Bool,
        state: MotionState,
        pal: WavePalette
    ) -> CGImage? {
        let quantized = phase.map { Int((min(max($0, 0), 1) * 1000).rounded()) } ?? -1
        let key = (dark, quantized)

        lock.lock()
        if let cachedKey, cachedKey == key, let cachedMark {
            lock.unlock()
            return cachedMark
        }
        lock.unlock()

        let img = Self.renderShadedMark(field: field, state: state, pal: pal)
        lock.lock()
        cachedKey = key
        cachedMark = img
        lock.unlock()
        return img
    }

    static func evaluateSingleEcho(phase: Float?) -> MotionState {
        guard let phase else {
            return MotionState(packets: [], collisionGlow: 0, rings: [])
        }

        var packets: [WavePacket] = []
        packets.reserveCapacity(3)
        if phase <= 0.54 {
            let t = clamp(phase / 0.48, 0, 1)
            let center = lerp(-0.14, 2.12, easeInOutSine(t))
            let env = smoothstep(0.0, 0.06, phase) * (1 - smoothstep(0.45, 0.53, phase))
            packets.append(WavePacket(center: center, width: 0.24, dir: 1, amp: 1.05 * env))
        }
        if phase >= 0.44 && phase <= 0.96 {
            let t = clamp((phase - 0.46) / 0.44, 0, 1)
            let center = lerp(2.10, -0.14, easeInOutSine(t))
            let env = smoothstep(0.44, 0.51, phase) * (1 - smoothstep(0.84, 0.95, phase))
            packets.append(WavePacket(center: center, width: 0.28, dir: -1, amp: 0.74 * env))
        }
        if phase >= 0.55 && phase <= 0.99 {
            let t = clamp((phase - 0.56) / 0.40, 0, 1)
            let center = lerp(2.05, -0.10, easeInOutSine(t))
            let env = smoothstep(0.55, 0.62, phase) * (1 - smoothstep(0.88, 0.98, phase))
            packets.append(WavePacket(center: center, width: 0.30, dir: -1, amp: 0.34 * env))
        }

        let c1 = (phase - 0.24) / 0.06
        let c2 = (phase - 0.68) / 0.075
        let collisionGlow = clamp(
            0.62 * exp(-0.5 * c1 * c1) + 0.36 * exp(-0.5 * c2 * c2),
            0,
            1
        )

        let ringSpecs: [(Float, Float, Float, Float, Float)] = [
            (0.22, 0.44, 0.72, 0.94, 0.85),
            (0.66, 0.34, 0.42, 0.76, 0.68),
        ]
        var rings: [RippleRing] = []
        rings.reserveCapacity(2)
        for (start, dur, strength, maxR, thickness) in ringSpecs {
            let k = (phase - start) / dur
            if k > 0 && k < 1 {
                let oneMinusK = 1 - k
                let expand = 1 - oneMinusK * oneMinusK
                let alpha = strength * smoothstep(0, 0.12, k) * pow(oneMinusK, 1.5)
                rings.append(RippleRing(radius: lerp(0.10, maxR, expand), alpha: alpha, thickness: thickness))
            }
        }
        return MotionState(packets: packets, collisionGlow: collisionGlow, rings: rings)
    }

    private static func waterWavePacket(sPos: Float, center: Float, width: Float, dir: Float) -> Float {
        let s = ((sPos - center) / width) * dir
        if s < -4.2 || s > 3.2 { return 0 }
        if s >= 0 {
            return exp(-(s * s) / 1.3)
        }
        return exp(-(s * s) / 3.8) * cos(s * 2.15)
    }

    private static func palette(dark: Bool) -> WavePalette {
        if dark {
            return WavePalette(
                rimBase: (106, 164, 236),
                rimDeep: (68, 122, 202),
                rimBright: (182, 222, 255),
                coreBase: (148, 198, 250),
                coreDeep: (92, 146, 218),
                coreCrest: (255, 255, 255),
                halo: (118, 182, 252),
                ringOuter: (130, 183, 245),
                ringInner: (242, 250, 255),
                baseHaloAlpha: 0.34,
                crestHaloAlpha: 0.62,
                ringBoost: 0.92
            )
        }
        return WavePalette(
            rimBase: (68, 128, 198),
            rimDeep: (46, 100, 170),
            rimBright: (132, 194, 252),
            coreBase: (122, 174, 230),
            coreDeep: (72, 128, 196),
            coreCrest: (255, 255, 255),
            halo: (53, 112, 181),
            ringOuter: (58, 126, 204),
            ringInner: (225, 242, 255),
            baseHaloAlpha: 0.30,
            crestHaloAlpha: 0.56,
            ringBoost: 0.82
        )
    }

    private static func clamp(_ v: Float, _ lo: Float, _ hi: Float) -> Float {
        min(hi, max(lo, v))
    }

    private static func lerp(_ a: Float, _ b: Float, _ t: Float) -> Float {
        a + (b - a) * t
    }

    private static func smoothstep(_ e0: Float, _ e1: Float, _ x: Float) -> Float {
        let t = clamp((x - e0) / (e1 - e0), 0, 1)
        return t * t * (3 - 2 * t)
    }

    private static func easeInOutSine(_ t: Float) -> Float {
        0.5 - 0.5 * cos(Float.pi * clamp(t, 0, 1))
    }

    private static func buildStrokePoly(rotate180: Bool) -> StrokePoly {
        var pts: [(Float, Float)] = []
        pts.reserveCapacity(centerline.count)
        var cum: [Float] = [0]
        cum.reserveCapacity(centerline.count)
        var total: Float = 0

        for (i, (cx, cy)) in centerline.enumerated() {
            let x = rotate180 ? Float(markWidth) - cx : cx
            let y = rotate180 ? Float(markHeight) - cy : cy
            pts.append((x, y))
            if i > 0 {
                total += hypot(x - pts[i - 1].0, y - pts[i - 1].1)
                cum.append(total)
            }
        }
        let u = cum.map { $0 / total }
        return StrokePoly(pts: pts, u: u)
    }

    private static func sampleStrokePoint(_ poly: StrokePoly, u: Float) -> (CGFloat, CGFloat) {
        let clamped = clamp(u, 0, 1)
        var hi = 1
        while hi < poly.u.count - 1 && poly.u[hi] < clamped {
            hi += 1
        }
        let lo = hi - 1
        let span = max(poly.u[hi] - poly.u[lo], Float.leastNonzeroMagnitude)
        let f = (clamped - poly.u[lo]) / span
        let (x0, y0) = poly.pts[lo]
        let (x1, y1) = poly.pts[hi]
        return (
            CGFloat((x0 + f * (x1 - x0)) / Float(markWidth)),
            CGFloat((y0 + f * (y1 - y0)) / Float(markHeight))
        )
    }

    private static func closestOnStroke(_ poly: StrokePoly, px: Float, py: Float) -> (Float, Float) {
        var bestDistSq = Float.infinity
        var bestU: Float = 0
        for i in 0..<(poly.pts.count - 1) {
            let (x0, y0) = poly.pts[i]
            let (x1, y1) = poly.pts[i + 1]
            let dx = x1 - x0
            let dy = y1 - y0
            let lenSq = dx * dx + dy * dy
            let t: Float = lenSq > 0 ? clamp(((px - x0) * dx + (py - y0) * dy) / lenSq, 0, 1) : 0
            let cx = x0 + t * dx
            let cy = y0 + t * dy
            let dSq = (px - cx) * (px - cx) + (py - cy) * (py - cy)
            if dSq < bestDistSq {
                bestDistSq = dSq
                bestU = poly.u[i] + t * (poly.u[i + 1] - poly.u[i])
            }
        }
        return (bestDistSq.squareRoot(), bestU)
    }

    private static func gaussianBlurAlpha(_ src: [Float], width: Int, height: Int, sigma: Float) -> [Float] {
        let radius = Int(ceil(sigma * 3))
        var kernel = [Float](repeating: 0, count: radius * 2 + 1)
        var sum: Float = 0
        for k in -radius...radius {
            let w = exp(-Float(k * k) / (2 * sigma * sigma))
            kernel[k + radius] = w
            sum += w
        }
        for i in kernel.indices { kernel[i] /= sum }

        var horiz = [Float](repeating: 0, count: width * height)
        for y in 0..<height {
            let row = y * width
            for x in 0..<width {
                var acc: Float = 0
                for ki in kernel.indices {
                    let sx = min(max(x + ki - radius, 0), width - 1)
                    acc += src[row + sx] * kernel[ki]
                }
                horiz[row + x] = acc
            }
        }

        var out = [Float](repeating: 0, count: width * height)
        for y in 0..<height {
            for x in 0..<width {
                var acc: Float = 0
                for ki in kernel.indices {
                    let sy = min(max(y + ki - radius, 0), height - 1)
                    acc += horiz[sy * width + x] * kernel[ki]
                }
                out[y * width + x] = acc
            }
        }
        return out
    }

    private static func extractFieldAlphaFromBrandAsset() -> [Float]? {
        #if canImport(UIKit)
        let lightTrait = UITraitCollection(userInterfaceStyle: .light)
        guard let image = UIImage(named: "Brand", in: .main, compatibleWith: lightTrait),
              let cg = image.cgImage,
              let cropped = cg.cropping(to: iconCropRect) else {
            return nil
        }

        let w = markWidth
        let h = markHeight
        var rgba = [UInt8](repeating: 0, count: w * h * 4)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        guard let ctx = CGContext(
            data: &rgba,
            width: w,
            height: h,
            bitsPerComponent: 8,
            bytesPerRow: w * 4,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            return nil
        }
        ctx.interpolationQuality = .high
        ctx.draw(cropped, in: CGRect(x: 0, y: 0, width: w, height: h))

        var fullAlpha = [Float](repeating: 0, count: w * h)
        for i in 0..<(w * h) {
            let r = Float(rgba[i * 4])
            let b = Float(rgba[i * 4 + 2])
            let neutral = (255 - r) / (255 - 48)
            let peach = (max(0, r - b) - neutral * (48 - 37)) / (255 - 105)
            fullAlpha[i] = clamp(max(neutral, peach), 0, 1)
        }

        let scaleX = w / fieldWidth
        let scaleY = h / fieldHeight
        let sampleCount = Float(scaleX * scaleY)
        var fieldAlpha = [Float](repeating: 0, count: fieldWidth * fieldHeight)
        for y in 0..<fieldHeight {
            for x in 0..<fieldWidth {
                var sum: Float = 0
                for sy in 0..<scaleY {
                    let fy = y * scaleY + sy
                    for sx in 0..<scaleX {
                        sum += fullAlpha[fy * w + (x * scaleX + sx)]
                    }
                }
                fieldAlpha[y * fieldWidth + x] = clamp(sum / sampleCount, 0, 1)
            }
        }
        return fieldAlpha
        #else
        return nil
        #endif
    }

    private static func buildMarkField(strokes: [StrokePoly]) -> MarkField {
        let fieldAlpha: [Float]
        if let extracted = extractFieldAlphaFromBrandAsset() {
            fieldAlpha = extracted
        } else {
            var fallback = [Float](repeating: 0, count: fieldWidth * fieldHeight)
            for y in 0..<fieldHeight {
                for x in 0..<fieldWidth {
                    let fullX = (Float(x) + 0.5) * (Float(markWidth) / Float(fieldWidth))
                    let fullY = (Float(y) + 0.5) * (Float(markHeight) / Float(fieldHeight))
                    let (d0, _) = closestOnStroke(strokes[0], px: fullX, py: fullY)
                    let (d1, _) = closestOnStroke(strokes[1], px: fullX, py: fullY)
                    fallback[y * fieldWidth + x] = 1 - smoothstep(halfStrokePx - 2.4, halfStrokePx + 1.2, min(d0, d1))
                }
            }
            fieldAlpha = fallback
        }

        var active: [ActivePixel] = []
        active.reserveCapacity(2048)
        for y in 0..<fieldHeight {
            for x in 0..<fieldWidth {
                let index = y * fieldWidth + x
                let alpha = UInt8((clamp(fieldAlpha[index], 0, 1) * 255).rounded())
                if alpha < 3 { continue }
                let fullX = (Float(x) + 0.5) * (Float(markWidth) / Float(fieldWidth))
                let fullY = (Float(y) + 0.5) * (Float(markHeight) / Float(fieldHeight))
                let (d0, u0) = closestOnStroke(strokes[0], px: fullX, py: fullY)
                let (d1, u1) = closestOnStroke(strokes[1], px: fullX, py: fullY)
                let use1 = d1 < d0
                active.append(ActivePixel(
                    index: index,
                    stroke: use1 ? 1 : 0,
                    u: use1 ? u1 : u0,
                    radial: clamp((use1 ? d1 : d0) / halfStrokePx, 0, 1),
                    alpha: alpha
                ))
            }
        }

        var padded = [Float](repeating: 0, count: haloWidth * haloHeight)
        for y in 0..<fieldHeight {
            for x in 0..<fieldWidth {
                padded[(y + haloPad) * haloWidth + (x + haloPad)] = fieldAlpha[y * fieldWidth + x]
            }
        }
        let wide = gaussianBlurAlpha(padded, width: haloWidth, height: haloHeight, sigma: 6.2)
        let tight = gaussianBlurAlpha(padded, width: haloWidth, height: haloHeight, sigma: 2.3)
        let ambientHaloAlpha = zip(wide, tight).map { w, t in
            UInt8((clamp(w + t * 0.7, 0, 1) * 255).rounded())
        }

        var haloSamples: [HaloSample] = []
        haloSamples.reserveCapacity(36)
        for stroke in 0..<2 {
            for i in 0..<18 {
                let u = Float(i) / 17.0
                let (nx, ny) = sampleStrokePoint(strokes[stroke], u: u)
                haloSamples.append(HaloSample(stroke: UInt8(stroke), u: u, nx: nx, ny: ny))
            }
        }
        return MarkField(active: active, haloSamples: haloSamples, ambientHaloAlpha: ambientHaloAlpha)
    }

    private static func buildSoftGlowAlpha() -> [UInt8] {
        var out = [UInt8](repeating: 0, count: glowTexSize * glowTexSize)
        let half = Float(glowTexSize) * 0.5
        for y in 0..<glowTexSize {
            let dy = (Float(y) + 0.5 - half) / half
            for x in 0..<glowTexSize {
                let dx = (Float(x) + 0.5 - half) / half
                let r = hypot(dx, dy)
                if r >= 1 { continue }
                let edgeFade = 1 - smoothstep(0.65, 1.0, r)
                let a = exp(-(r * r) * 3.6) * edgeFade
                out[y * glowTexSize + x] = UInt8((clamp(a, 0, 1) * 255).rounded())
            }
        }
        return out
    }

    private static func buildRingAlphas() -> ([UInt8], [UInt8]) {
        var outer = [UInt8](repeating: 0, count: ringTexSize * ringTexSize)
        var inner = [UInt8](repeating: 0, count: ringTexSize * ringTexSize)
        let half = Float(ringTexSize) * 0.5
        let band = 1 - ringRidgeNorm
        for y in 0..<ringTexSize {
            let dy = (Float(y) + 0.5 - half) / half
            for x in 0..<ringTexSize {
                let dx = (Float(x) + 0.5 - half) / half
                let r = hypot(dx, dy)
                let t = clamp((r - (ringRidgeNorm - band)) / (2 * band), 0, 1)
                if t <= 0 || t >= 1 { continue }
                let outerA: Float
                if t < 0.28 {
                    outerA = lerp(0, 0.20, t / 0.28)
                } else if t < 0.46 {
                    outerA = lerp(0.20, 0.78, (t - 0.28) / 0.18)
                } else if t < 0.72 {
                    outerA = lerp(0.78, 0.24, (t - 0.46) / 0.26)
                } else {
                    outerA = lerp(0.24, 0, (t - 0.72) / 0.28)
                }
                let innerD = (t - 0.54) / 0.11
                let innerA = 0.68 * exp(-0.5 * innerD * innerD)
                let idx = y * ringTexSize + x
                outer[idx] = UInt8((clamp(outerA, 0, 1) * 255).rounded())
                inner[idx] = UInt8((clamp(innerA, 0, 1) * 255).rounded())
            }
        }
        return (outer, inner)
    }

    private static func makePremultipliedCGImage(width: Int, height: Int, rgba: [UInt8]) -> CGImage? {
        let data = Data(rgba) as CFData
        guard let provider = CGDataProvider(data: data) else { return nil }
        let bitmapInfo = CGBitmapInfo(
            rawValue: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        )
        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }

    private static func buildTintedImage(
        width: Int,
        height: Int,
        alpha: [UInt8],
        rgb: (UInt8, UInt8, UInt8)
    ) -> CGImage {
        var rgba = [UInt8](repeating: 0, count: width * height * 4)
        for i in 0..<(width * height) {
            let a = Int(alpha[i])
            if a == 0 { continue }
            let o = i * 4
            rgba[o] = UInt8((Int(rgb.0) * a + 127) / 255)
            rgba[o + 1] = UInt8((Int(rgb.1) * a + 127) / 255)
            rgba[o + 2] = UInt8((Int(rgb.2) * a + 127) / 255)
            rgba[o + 3] = UInt8(a)
        }
        return makePremultipliedCGImage(width: width, height: height, rgba: rgba)!
    }

    private static func buildThemeTextures(
        palette: WavePalette,
        ambientHaloAlpha: [UInt8],
        glowAlpha: [UInt8],
        ringOuterAlpha: [UInt8],
        ringInnerAlpha: [UInt8]
    ) -> ThemeTextures {
        ThemeTextures(
            ambientHalo: buildTintedImage(width: haloWidth, height: haloHeight, alpha: ambientHaloAlpha, rgb: palette.halo),
            glowHalo: buildTintedImage(width: glowTexSize, height: glowTexSize, alpha: glowAlpha, rgb: palette.halo),
            glowRingOuter: buildTintedImage(width: glowTexSize, height: glowTexSize, alpha: glowAlpha, rgb: palette.ringOuter),
            glowWhite: buildTintedImage(width: glowTexSize, height: glowTexSize, alpha: glowAlpha, rgb: (255, 255, 255)),
            ringBand: buildTintedImage(width: ringTexSize, height: ringTexSize, alpha: ringOuterAlpha, rgb: palette.ringOuter),
            ringRidge: buildTintedImage(width: ringTexSize, height: ringTexSize, alpha: ringInnerAlpha, rgb: palette.ringInner)
        )
    }

    private static func renderShadedMark(
        field: MarkField,
        state: MotionState,
        pal: WavePalette
    ) -> CGImage? {
        var wave0 = [Float](repeating: 0, count: waveBins + 1)
        var wave1 = [Float](repeating: 0, count: waveBins + 1)
        for i in 0...waveBins {
            let u = Float(i) / Float(waveBins)
            wave0[i] = state.waveAt(stroke: 0, u: u)
            wave1[i] = state.waveAt(stroke: 1, u: u)
        }

        var rgba = [UInt8](repeating: 0, count: fieldWidth * fieldHeight * 4)
        for p in field.active {
            let uBin = p.u * Float(waveBins)
            let bi = min(waveBins, Int(uBin))
            let bf = uBin - Float(bi)
            let w: Float
            if p.stroke == 0 {
                let next = wave0[min(waveBins, bi + 1)]
                w = wave0[bi] + (next - wave0[bi]) * bf
            } else {
                let next = wave1[min(waveBins, bi + 1)]
                w = wave1[bi] + (next - wave1[bi]) * bf
            }

            let rad = p.radial
            let softCore = pow(1 - rad, 0.85)
            let crest = clamp(w, 0, 1.3)
            let trough = clamp(-w, 0, 0.55) / 0.55

            let rr, rg, rb: Float
            if w >= 0 {
                let t = clamp(crest * 0.92, 0, 1)
                rr = lerp(pal.rimBase.0, pal.rimBright.0, t)
                rg = lerp(pal.rimBase.1, pal.rimBright.1, t)
                rb = lerp(pal.rimBase.2, pal.rimBright.2, t)
            } else {
                let t = trough * 0.80
                rr = lerp(pal.rimBase.0, pal.rimDeep.0, t)
                rg = lerp(pal.rimBase.1, pal.rimDeep.1, t)
                rb = lerp(pal.rimBase.2, pal.rimDeep.2, t)
            }

            let cr, cg, cb: Float
            if w >= 0 {
                let t = clamp(pow(crest, 0.72), 0, 1)
                cr = lerp(pal.coreBase.0, pal.coreCrest.0, t)
                cg = lerp(pal.coreBase.1, pal.coreCrest.1, t)
                cb = lerp(pal.coreBase.2, pal.coreCrest.2, t)
            } else {
                let t = trough * 0.88
                cr = lerp(pal.coreBase.0, pal.coreDeep.0, t)
                cg = lerp(pal.coreBase.1, pal.coreDeep.1, t)
                cb = lerp(pal.coreBase.2, pal.coreDeep.2, t)
            }

            let mixCore = clamp(0.32 + softCore * (0.48 + 0.42 * crest - 0.16 * trough), 0, 1)
            var fr = lerp(rr, cr, mixCore)
            var fg = lerp(rg, cg, mixCore)
            var fb = lerp(rb, cb, mixCore)

            if crest > 0.18 {
                let glowLift = (0.35 + 0.65 * pow(1 - rad, 1.6)) * smoothstep(0.18, 1.0, crest) * 0.72
                fr = lerp(fr, 255, glowLift)
                fg = lerp(fg, 255, glowLift)
                fb = lerp(fb, 255, glowLift)
            }

            let a = Int(p.alpha)
            let r = Int(clamp(fr, 0, 255).rounded())
            let g = Int(clamp(fg, 0, 255).rounded())
            let b = Int(clamp(fb, 0, 255).rounded())
            let o = p.index * 4
            rgba[o] = UInt8((r * a + 127) / 255)
            rgba[o + 1] = UInt8((g * a + 127) / 255)
            rgba[o + 2] = UInt8((b * a + 127) / 255)
            rgba[o + 3] = p.alpha
        }
        return makePremultipliedCGImage(width: fieldWidth, height: fieldHeight, rgba: rgba)
    }
}
