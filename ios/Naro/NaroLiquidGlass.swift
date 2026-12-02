import SwiftUI

/// Wraps content in `GlassEffectContainer` on iOS 26+ so adjacent glass controls
/// blend and morph seamlessly, while passing content through unchanged on older OS versions.
struct NaroGlassContainer<Content: View>: View {
    let spacing: CGFloat?
    @ViewBuilder let content: () -> Content

    init(spacing: CGFloat? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.spacing = spacing
        self.content = content
    }

    var body: some View {
        if #available(iOS 26, *) {
            GlassEffectContainer(spacing: spacing, content: content)
        } else {
            content()
        }
    }
}

/// A black canvas in Dark appearance, with an ambient light wash in Light appearance.
struct NaroAmbientBackdrop: View {
    @Environment(\.colorScheme) private var colorScheme
    var lightBaseColor: Color? = nil
    var intensity: Double = 1.0

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        ZStack {
            if colorScheme == .dark {
                palette.canvas
            } else {
                lightBaseColor ?? palette.canvas
                RadialGradient(
                    colors: [
                        palette.accent.opacity(0.11 * intensity),
                        palette.accent.opacity(0.02 * intensity),
                        .clear,
                    ],
                    center: .init(x: 0.18, y: 0.02),
                    startRadius: 12,
                    endRadius: 380
                )
                RadialGradient(
                    colors: [
                        Color(red: 0.42, green: 0.62, blue: 0.96).opacity(0.07 * intensity),
                        .clear,
                    ],
                    center: .init(x: 0.88, y: 0.92),
                    startRadius: 8,
                    endRadius: 320
                )
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

extension View {
    @ViewBuilder
    func naroGlass<S: InsettableShape>(
        in shape: S,
        interactive: Bool = false,
        tint: Color? = nil,
        clear: Bool = false,
        fallbackFill: Color? = nil,
        fallbackStroke: Color? = nil
    ) -> some View {
        if #available(iOS 26, *) {
            let base: Glass = clear ? .clear : .regular
            let tinted = tint.map { base.tint($0) } ?? base
            let resolved = interactive ? tinted.interactive() : tinted
            self.glassEffect(resolved, in: shape)
        } else {
            self
                .background {
                    if let fallbackFill {
                        shape.fill(fallbackFill)
                    } else {
                        shape.fill(.regularMaterial)
                    }
                }
                .overlay {
                    if let fallbackStroke {
                        shape.strokeBorder(fallbackStroke)
                            .allowsHitTesting(false)
                    }
                }
        }
    }

    @ViewBuilder
    func naroGlassUnion<ID: Hashable & Sendable>(id: ID, namespace: Namespace.ID) -> some View {
        if #available(iOS 26, *) {
            self.glassEffectUnion(id: id, namespace: namespace)
        } else {
            self
        }
    }

    @ViewBuilder
    func naroGlassID<ID: Hashable & Sendable>(_ id: ID, in namespace: Namespace.ID) -> some View {
        if #available(iOS 26, *) {
            self.glassEffectID(id, in: namespace)
        } else {
            self
        }
    }

    @ViewBuilder
    func naroGlassButton(prominent: Bool = false) -> some View {
        if #available(iOS 26, *) {
            if prominent {
                self.buttonStyle(.glassProminent)
            } else {
                self.buttonStyle(.glass)
            }
        } else {
            if prominent {
                self.buttonStyle(.borderedProminent)
            } else {
                self.buttonStyle(.bordered)
            }
        }
    }

    @ViewBuilder
    func naroSoftScrollEdges(_ edges: Edge.Set = .all) -> some View {
        if #available(iOS 26, *) {
            self.scrollEdgeEffectStyle(.soft, for: edges)
        } else {
            self
        }
    }

    @ViewBuilder
    func naroSafeAreaBar<Content: View>(
        edge: VerticalEdge,
        spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) -> some View {
        if #available(iOS 26, *) {
            self.safeAreaBar(edge: edge, spacing: spacing, content: content)
        } else {
            self.safeAreaInset(edge: edge, spacing: spacing ?? 0, content: content)
        }
    }

    @ViewBuilder
    func naroGlassSheetBackground(fallback: Color) -> some View {
        if #available(iOS 26, *) {
            self
        } else {
            self.presentationBackground(fallback)
        }
    }
}
