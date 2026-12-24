import SwiftUI

/// Minimalist rounded Liquid Glass Opal Optical Lens Orb.
/// Replaces the legacy cloud mesh with our brushed titanium + refracting glass aperture
/// that reacts smoothly at 60/120 Hz to live voice amplitude, Gemini speech, working tasks, and mute state.
struct SkydiveBloom: View {
    let size: CGFloat
    let listening: Bool
    let visible: Bool
    var speaking = false
    var working = false
    var muted = false
    var connecting = false
    var audioLevel: Double = 0

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var phase

    private var activeAnimation: Bool {
        visible && phase == .active && !reduceMotion
    }

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 60.0, paused: !activeAnimation)) { timeline in
            let t = activeAnimation ? timeline.date.timeIntervalSinceReferenceDate : 0
            orbCanvas(time: t)
        }
        .frame(width: size * 1.18, height: size * 1.18)
        .accessibilityHidden(true)
        .allowsHitTesting(false)
    }

    @ViewBuilder
    private func orbCanvas(time t: TimeInterval) -> some View {
        let clampedAudio = min(1.0, max(0.0, audioLevel))
        let idleBreath = 0.5 + 0.5 * sin(t * 1.35)
        let speakPulse = speaking ? (0.45 + 0.55 * sin(t * 5.8)) : 0
        let energy = muted ? 0.0 : max(clampedAudio, speakPulse * 0.65, working ? 0.35 : 0.0)
        let ringScale = 1.0 + (listening ? energy * 0.085 : idleBreath * 0.018)
        let sweepDegrees = (t * (working ? 88.0 : (connecting ? 52.0 : (listening ? 24.0 : 10.0))))
            .truncatingRemainder(dividingBy: 360.0)

        let amber = Color(red: 1.0, green: 0.64, blue: 0.08)
        let iceSilver = Color(red: 0.78, green: 0.90, blue: 1.0)
        let titaniumLight = Color(red: 0.86, green: 0.89, blue: 0.94)

        ZStack {
            // 1. Subtle restrained studio luminance halo (zero neon/purple slop)
            Circle()
                .fill(
                    RadialGradient(
                        colors: [
                            (muted ? amber : iceSilver).opacity(muted ? 0.14 : (0.07 + energy * 0.13)),
                            Color.clear,
                        ],
                        center: .center,
                        startRadius: size * 0.24,
                        endRadius: size * 0.62
                    )
                )
                .frame(width: size * 1.22, height: size * 1.22)
                .scaleEffect(ringScale)

            // 2. Reactive concentric Liquid Glass ripple ring when listening / speaking / working
            if listening || speaking || working || connecting {
                Circle()
                    .strokeBorder(
                        LinearGradient(
                            colors: [
                                (muted ? amber : Color.white).opacity(0.28 + energy * 0.32),
                                (muted ? amber : iceSilver).opacity(0.04),
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1.0
                    )
                    .frame(width: size * (1.03 + energy * 0.09), height: size * (1.03 + energy * 0.09))
            }

            // 3. Outer sculpted Liquid Glass sphere shell
            Circle()
                .fill(.ultraThinMaterial)
                .overlay(
                    Circle()
                        .fill(
                            RadialGradient(
                                colors: [
                                    Color(red: 0.14, green: 0.17, blue: 0.23).opacity(0.76),
                                    Color(red: 0.05, green: 0.06, blue: 0.09).opacity(0.92),
                                ],
                                center: .init(x: 0.34, y: 0.26),
                                startRadius: size * 0.06,
                                endRadius: size * 0.56
                            )
                        )
                )
                .overlay(
                    // Curved upper glass specular meniscus
                    Ellipse()
                        .fill(
                            LinearGradient(
                                colors: [
                                    Color.white.opacity(0.24),
                                    Color.white.opacity(0.03),
                                    Color.clear,
                                ],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                        )
                        .frame(width: size * 0.72, height: size * 0.34)
                        .offset(y: -size * 0.26)
                )
                .overlay(
                    // Rotating optical rim specular reflection
                    Circle()
                        .strokeBorder(
                            AngularGradient(
                                colors: muted
                                    ? [
                                        amber.opacity(0.92),
                                        amber.opacity(0.18),
                                        Color(red: 1.0, green: 0.86, blue: 0.58).opacity(0.72),
                                        amber.opacity(0.15),
                                        amber.opacity(0.92),
                                    ]
                                    : [
                                        Color.white.opacity(0.78),
                                        titaniumLight.opacity(0.14),
                                        iceSilver.opacity(0.58 + energy * 0.34),
                                        Color.white.opacity(0.08),
                                        Color.white.opacity(0.78),
                                    ],
                                center: .center
                            ),
                            lineWidth: working ? 2.2 : 1.5
                        )
                        .rotationEffect(.degrees(sweepDegrees))
                )
                .frame(width: size, height: size)
                .shadow(color: Color.black.opacity(0.55), radius: 26, y: 14)

            // 4. Inner brushed-titanium Dynamic-Island-inspired optical lens ring
            Capsule(style: .continuous)
                .fill(
                    LinearGradient(
                        colors: [
                            Color(red: 0.11, green: 0.13, blue: 0.17),
                            Color(red: 0.03, green: 0.04, blue: 0.06),
                        ],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                )
                .overlay(
                    Capsule(style: .continuous)
                        .strokeBorder(
                            LinearGradient(
                                colors: [
                                    Color.white.opacity(0.42),
                                    Color.white.opacity(0.07),
                                    Color.white.opacity(0.22),
                                ],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            ),
                            lineWidth: 1.25
                        )
                )
                .frame(
                    width: size * (0.64 + energy * 0.03),
                    height: size * (0.39 + energy * 0.025)
                )

            // 5. Concentric optical aperture inside the titanium pill
            Circle()
                .strokeBorder(
                    LinearGradient(
                        colors: [
                            (muted ? amber : Color.white).opacity(0.55),
                            Color.white.opacity(0.10),
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    ),
                    lineWidth: 1.4
                )
                .frame(width: size * 0.29, height: size * 0.29)
                .scaleEffect(1.0 + energy * 0.14)

            // 6. Center luminous optical core (or clean muted icon)
            if muted {
                Image(systemName: "mic.slash.fill")
                    .font(.system(size: size * 0.14, weight: .semibold))
                    .foregroundStyle(amber)
            } else {
                ZStack {
                    Circle()
                        .fill(
                            RadialGradient(
                                colors: [
                                    Color.white,
                                    iceSilver.opacity(0.82),
                                    Color(red: 0.42, green: 0.62, blue: 0.82).opacity(0.15),
                                ],
                                center: .init(x: 0.38, y: 0.34),
                                startRadius: 0,
                                endRadius: size * 0.13
                            )
                        )
                        .frame(
                            width: size * (0.145 + energy * 0.055),
                            height: size * (0.145 + energy * 0.055)
                        )

                    // Tiny top-left specular pinhole highlight
                    Circle()
                        .fill(Color.white.opacity(0.95))
                        .frame(width: size * 0.035, height: size * 0.035)
                        .offset(x: -size * 0.036, y: -size * 0.036)
                }
            }
        }
    }
}
