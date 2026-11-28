import SwiftUI

struct NaroWorkspacePalette {
    private let dark: Bool

    init(_ colorScheme: ColorScheme) {
        dark = colorScheme == .dark
    }

    var ink: Color { color(0x11161d, 0xe6edf5) }
    var muted: Color { color(0x4a5565, 0xa6b3c5) }
    var paper: Color { color(0xffffff, 0x171b22) }
    var canvas: Color { color(0xf3f6fb, 0x141820) }
    var soft: Color { color(0xeef3f9, 0x222a35) }
    var line: Color { color(0xdce5f0, 0x333f50) }
    var accent: Color { color(0x3570b5, 0x82b7f5) }
    var tint: Color { color(0xe6f0fb, 0x223752) }
    var tintLine: Color { color(0xbdd6f0, 0x45658a) }
    var onAccent: Color { color(0xffffff, 0x111820) }
    var danger: Color { color(0xba3e4c, 0xff94a1) }
    var dangerSurface: Color { color(0xfbeff1, 0x3b242d) }
    var online: Color { color(0x3a8f7a, 0x7bd8bd) }
    var shadowFaint: Color { color(0x334155, 0x000000).opacity(dark ? 0.13 : 0.03) }
    var focusShadow: Color { accent.opacity(dark ? 0.15 : 0.10) }
    var backdrop: Color { color(0x334155, 0x000000).opacity(dark ? 0.55 : 0.22) }

    private func color(_ light: UInt32, _ dark: UInt32) -> Color {
        let rgb = self.dark ? dark : light
        return Color(
            red: Double((rgb >> 16) & 0xff) / 255,
            green: Double((rgb >> 8) & 0xff) / 255,
            blue: Double(rgb & 0xff) / 255
        )
    }
}
