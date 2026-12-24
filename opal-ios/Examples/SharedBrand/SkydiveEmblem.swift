import SwiftUI

/// Minimalist rounded Opal optical lens emblem (shared across App + Dynamic Island Widget).
/// Keeps the `SkydiveEmblem` type name for zero-break compatibility across targets.
struct SkydiveEmblem: View {
    let size: CGFloat
    var compact = false
    var turns = 0
    var muted = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let rimWidth = max(1.4, size * 0.085)
        ZStack {
            // Deep obsidian glass housing
            Circle()
                .fill(
                    RadialGradient(
                        colors: [
                            Color(red: 0.13, green: 0.16, blue: 0.22),
                            Color(red: 0.04, green: 0.05, blue: 0.08),
                        ],
                        center: .init(x: 0.36, y: 0.28),
                        startRadius: size * 0.04,
                        endRadius: size * 0.56
                    )
                )

            // Brushed titanium / amber specular rim
            Circle()
                .strokeBorder(
                    AngularGradient(
                        colors: muted
                            ? [
                                Color(red: 1.0, green: 0.74, blue: 0.26),
                                Color(red: 0.85, green: 0.48, blue: 0.08),
                                Color(red: 1.0, green: 0.85, blue: 0.52),
                                Color(red: 0.72, green: 0.38, blue: 0.05),
                                Color(red: 1.0, green: 0.74, blue: 0.26),
                            ]
                            : [
                                Color.white.opacity(0.92),
                                Color(red: 0.62, green: 0.70, blue: 0.82).opacity(0.55),
                                Color(red: 0.84, green: 0.94, blue: 1.0).opacity(0.95),
                                Color(red: 0.34, green: 0.40, blue: 0.50).opacity(0.45),
                                Color.white.opacity(0.92),
                            ],
                        center: .center
                    ),
                    lineWidth: rimWidth
                )
                .rotationEffect(.degrees(reduceMotion ? 0 : Double(turns) * 32))
                .animation(reduceMotion ? nil : .smooth(duration: 0.45), value: turns)

            // Inner optical aperture ring
            Circle()
                .strokeBorder(
                    LinearGradient(
                        colors: [
                            Color.white.opacity(0.42),
                            Color.white.opacity(0.08),
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    ),
                    lineWidth: max(0.8, size * 0.04)
                )
                .frame(width: size * 0.60, height: size * 0.60)

            // Core optical pupil
            Circle()
                .fill(
                    RadialGradient(
                        colors: [
                            muted ? Color(red: 1.0, green: 0.78, blue: 0.36) : Color.white,
                            muted ? Color(red: 0.96, green: 0.56, blue: 0.08) : Color(red: 0.76, green: 0.88, blue: 0.98),
                        ],
                        center: .init(x: 0.35, y: 0.32),
                        startRadius: 0,
                        endRadius: size * 0.20
                    )
                )
                .frame(width: size * 0.26, height: size * 0.26)

            // Crisp top specular lens glint
            if !compact {
                Circle()
                    .fill(Color.white.opacity(0.85))
                    .frame(width: size * 0.09, height: size * 0.09)
                    .offset(x: -size * 0.14, y: -size * 0.14)
            }
        }
        .frame(width: size, height: size)
        .accessibilityLabel("Opal")
    }
}
