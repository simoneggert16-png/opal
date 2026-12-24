import ActivityKit
import SwiftUI
import WidgetKit

private struct OpalBadge: View {
    let size: CGFloat
    var turns = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        ZStack {
            Circle()
                .strokeBorder(
                    AngularGradient(
                        colors: [
                            Color(red: 0.62, green: 0.91, blue: 1.0),
                            Color(red: 0.89, green: 0.78, blue: 1.0),
                            Color.white,
                            Color(red: 0.35, green: 0.78, blue: 0.98),
                            Color(red: 0.62, green: 0.91, blue: 1.0),
                        ],
                        center: .center
                    ),
                    lineWidth: max(1.8, size * 0.11)
                )
                .background(Circle().fill(Color(red: 0.04, green: 0.05, blue: 0.09)))
                .rotationEffect(.degrees(reduceMotion ? 0 : Double(turns) * 36))
                .animation(reduceMotion ? nil : .smooth(duration: 0.46), value: turns)
            Circle()
                .fill(Color.white)
                .frame(width: size * 0.28, height: size * 0.28)
        }
        .frame(width: size, height: size)
    }
}

@main struct SkydiveWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: SkydiveAttributes.self) { context in
            HStack(spacing: 14) {
                OpalBadge(size: 44, turns: context.state.turns)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text("Opal").font(.headline)
                        if let note = context.state.feedbackNote, note.needsAlert {
                            Text(context.state.title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        }
                    }
                    if let issue = context.state.issue {
                        Text(issue.title).font(.subheadline).foregroundStyle(.secondary)
                    } else if let note = context.state.feedbackNote, note.needsAlert {
                        Text(verbatim: note.text).font(.subheadline).lineLimit(3).privacySensitive()
                    } else if context.state.phase == .muted {
                        Text("Mic muted · tasks keep running").font(.subheadline).foregroundStyle(.orange)
                    } else {
                        Text(context.state.sharingActive ? "Gemini 4 Live · Active" : context.state.title)
                            .font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                Spacer()
                Image(systemName: "chevron.right").foregroundStyle(.secondary)
            }.padding(18)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) { OpalBadge(size: 38, turns: context.state.turns) }
                DynamicIslandExpandedRegion(.center) {
                    VStack(spacing: 3) {
                        Text("Opal").font(.headline)
                        Text(context.state.title)
                            .font(.caption)
                            .foregroundStyle(context.state.phase == .muted ? .orange : .secondary)
                    }
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 4) {
                        if let issue = context.state.issue {
                            Text(issue.hint).font(.caption).foregroundStyle(.secondary)
                        }
                        if case .feedback(let note) = context.state.phase {
                            Text(verbatim: note.text)
                                .font(.subheadline).lineLimit(5).privacySensitive()
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        } else if context.state.phase == .muted {
                            Text("Microphone muted — Opal keeps working while you talk.")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal, 8).padding(.bottom, 6)
                }
            } compactLeading: {
                OpalBadge(size: 22, turns: context.state.turns)
            } compactTrailing: {
                if context.state.phase == .muted {
                    Image(systemName: "mic.slash.fill").foregroundStyle(.orange)
                        .accessibilityLabel("Microphone muted")
                } else if context.state.issue != nil {
                    Image(systemName: "exclamationmark.circle").foregroundStyle(.orange)
                        .accessibilityLabel(context.state.title)
                } else if let note = context.state.feedbackNote, note.needsAlert {
                    HStack(spacing: 3) {
                        if note.kind == .done {
                            Image(systemName: "checkmark.circle.fill")
                                .font(.caption2).foregroundStyle(Color.green)
                        } else if note.kind == .help {
                            Image(systemName: "exclamationmark.circle.fill")
                                .font(.caption2).foregroundStyle(Color.orange)
                        }
                        Text(verbatim: note.islandText)
                            .font(.caption2.weight(.semibold))
                            .lineLimit(1)
                            .privacySensitive()
                    }
                    .accessibilityLabel(note.text)
                } else if context.state.sharingActive {
                    VoiceBars(levels: context.state.levels)
                } else if context.state.phase == .ready {
                    Image(systemName: "ellipsis")
                } else {
                    Image(systemName: "pause.fill").font(.caption2).foregroundStyle(.secondary)
                }
            } minimal: {
                if context.state.phase == .muted {
                    Image(systemName: "mic.slash.fill")
                        .font(.caption2)
                        .foregroundStyle(.orange)
                        .accessibilityLabel("Microphone muted")
                } else if let note = context.state.feedbackNote, note.needsAlert {
                    let symbol = note.kind == .done ? "checkmark.circle.fill"
                        : (note.kind == .help ? "exclamationmark.circle.fill" : "bubble.left.fill")
                    let tint: Color = note.kind == .done ? .green
                        : (note.kind == .help ? .orange : .cyan)
                    Image(systemName: symbol)
                        .font(.caption2)
                        .foregroundStyle(tint)
                        .accessibilityLabel(note.text)
                } else {
                    OpalBadge(size: 22, turns: context.state.turns)
                }
            }
        }
    }
}

private struct VoiceBars: View {
    let levels: [Int]
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        HStack(spacing: 2) {
            ForEach(levels.indices, id: \.self) { i in
                let taper = 1 - CGFloat(abs(i - 2)) * 0.16
                Capsule()
                    .fill(LinearGradient(colors: [Color(red: 0.72, green: 0.98, blue: 1), .cyan, .white],
                                         startPoint: .top, endPoint: .bottom))
                    .frame(width: 3, height: 3 + CGFloat(levels[i]) * 2 * taper)
            }
        }
        .frame(width: 27, height: 20)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.12), value: levels)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Microphone level")
        .accessibilityValue("\(levels.max() ?? 0) of 8")
    }
}
