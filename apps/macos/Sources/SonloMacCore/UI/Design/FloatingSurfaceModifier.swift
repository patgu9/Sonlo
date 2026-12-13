import SwiftUI

struct FloatingSurfaceModifier<SurfaceShape: InsettableShape>: ViewModifier {
    let shape: SurfaceShape
    let isHighlighted: Bool

    func body(content: Content) -> some View {
        #if compiler(>=6.2)
        if #available(macOS 26.0, *) {
            content
                .glassEffect(.regular, in: shape)
                .overlay {
                    shape.strokeBorder(
                        isHighlighted ? Color.green.opacity(0.55) : Color.primary.opacity(0.10),
                        lineWidth: 1
                    )
                }
        } else {
            materialSurface(content)
        }
        #else
        materialSurface(content)
        #endif
    }

    private func materialSurface(_ content: Content) -> some View {
        content
            .background(.ultraThinMaterial, in: shape)
            .overlay {
                shape.strokeBorder(
                    isHighlighted ? Color.green.opacity(0.55) : Color.primary.opacity(0.14),
                    lineWidth: 1
                )
            }
    }
}

extension View {
    func floatingSurface<S: InsettableShape>(
        in shape: S,
        isHighlighted: Bool = false
    ) -> some View {
        modifier(FloatingSurfaceModifier(shape: shape, isHighlighted: isHighlighted))
    }
}
