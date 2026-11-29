import SwiftUI

struct NaroActivityMark: View {
    @Environment(\.colorScheme) private var colorScheme
    let size: CGFloat
    let inDynamicIsland: Bool

    private var companionColor: Color {
        if inDynamicIsland || colorScheme == .dark {
            return Color(red: 1, green: 241.0 / 255, blue: 226.0 / 255)
        }
        return Color(red: 48.0 / 255, green: 41.0 / 255, blue: 37.0 / 255)
    }

    var body: some View {
        let stroke = StrokeStyle(lineWidth: size * 0.106, lineCap: .round, lineJoin: .round)
        ZStack {
            LogoStroke(rotated: false)
                .stroke(Color(red: 1, green: 156.0 / 255, blue: 105.0 / 255), style: stroke)
            LogoStroke(rotated: true)
                .stroke(companionColor, style: stroke)
        }
        .frame(width: size, height: size)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Naro")
    }

    // Original Naro mark coordinates, normalized from its 100-point artwork.
    private struct LogoStroke: Shape {
        let rotated: Bool

        func path(in rect: CGRect) -> Path {
            func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                CGPoint(
                    x: rect.minX + (rotated ? 1 - x : x) * rect.width,
                    y: rect.minY + (rotated ? 1 - y : y) * rect.height
                )
            }
            return Path { path in
                path.move(to: point(0.22, 0.69))
                path.addLine(to: point(0.22, 0.40))
                path.addCurve(to: point(0.44, 0.30), control1: point(0.22, 0.27), control2: point(0.35, 0.22))
                path.addLine(to: point(0.60, 0.46))
            }
        }
    }
}
