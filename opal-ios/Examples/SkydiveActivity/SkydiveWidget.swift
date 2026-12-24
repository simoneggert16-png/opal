import ActivityKit
import SwiftUI
import WidgetKit

@main struct SkydiveWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: SkydiveAttributes.self) { context in
            HStack(spacing: 14) {
                SkydiveEmblem(
                    size: 44,
                    compact: false,
                    turns: context.state.turns,
                    muted: context.state.phase == .muted
                )
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text("Opal")
                            .font(.system(.headline, design: .rounded, weight: .semibold))
                        if let note = context.state.feedbackNote, note.needsAlert {
                            Text(context.state.title)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(.secondary)
                        }
                    }
                    if let issue = context.state.issue {
                        Text(issue.title)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    } else if let note = context.state.feedbackNote, note.needsAlert {
                        Text(verbatim: note.text)
                            .font(.subheadline)
                            .lineLimit(3)
                            .privacySensitive()
                    } else if context.state.phase == .muted {
                        Text("Mic muted · tasks keep running")
                            .font(.subheadline)
                            .foregroundStyle(.orange)
                    } else {
                        Text(context.state.sharingActive ? "Live · Listening" : context.state.title)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer()
                if context.state.sharingActive && context.state.phase != .muted {
                    VoiceBars(levels: context.state.levels)
                } else {
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
            }
            .padding(18)
            .activityBackgroundTint(Color(red: 0.06, green: 0.07, blue: 0.10).opacity(0.92))
            .activitySystemActionForegroundColor(.white)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    SkydiveEmblem(
                        size: 36,
                        compact: false,
                        turns: context.state.turns,
                        muted: context.state.phase == .muted
                    )
                }
                DynamicIslandExpandedRegion(.center) {
                    VStack(spacing: 2) {
                        Text("Opal")
                            .font(.system(.headline, design: .rounded, weight: .semibold))
                        Text(context.state.title)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(context.state.phase == .muted ? .orange : .secondary)
                    }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    if context.state.phase == .muted {
                        Image(systemName: "mic.slash.fill")
                            .font(.subheadline)
                            .foregroundStyle(.orange)
                            .padding(.trailing, 4)
                    } else if context.state.sharingActive {
                        VoiceBars(levels: context.state.levels)
                            .padding(.trailing, 2)
                    }
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 4) {
                        if let issue = context.state.issue {
                            Text(issue.hint)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        if case .feedback(let note) = context.state.phase {
                            Text(verbatim: note.text)
                                .font(.subheadline)
                                .lineLimit(5)
                                .privacySensitive()
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        } else if context.state.phase == .muted {
                            Text("Mic muted — Opal keeps controlling your iPhone.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.bottom, 6)
                }
            } compactLeading: {
                SkydiveEmblem(
                    size: 22,
                    compact: true,
                    turns: context.state.turns,
                    muted: context.state.phase == .muted
                )
            } compactTrailing: {
                if context.state.phase == .muted {
                    Image(systemName: "mic.slash.fill")
                        .foregroundStyle(.orange)
                        .accessibilityLabel("Microphone muted")
                } else if context.state.issue != nil {
                    Image(systemName: "exclamationmark.circle")
                        .foregroundStyle(.orange)
                        .accessibilityLabel(context.state.title)
                } else if let note = context.state.feedbackNote, note.needsAlert {
                    HStack(spacing: 3) {
                        if note.kind == .done {
                            Image(systemName: "checkmark.circle.fill")
                                .font(.caption2)
                                .foregroundStyle(.green)
                        } else if note.kind == .help {
                            Image(systemName: "exclamationmark.circle.fill")
                                .font(.caption2)
                                .foregroundStyle(.orange)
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
                        .foregroundStyle(.secondary)
                } else {
                    Image(systemName: "pause.fill")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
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
                        : (note.kind == .help ? .orange : .white)
                    Image(systemName: symbol)
                        .font(.caption2)
                        .foregroundStyle(tint)
                        .accessibilityLabel(note.text)
                } else {
                    SkydiveEmblem(
                        size: 22,
                        compact: true,
                        turns: context.state.turns,
                        muted: false
                    )
                }
            }
        }
    }
}

private struct VoiceBars: View {
    let levels: [Int]
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        HStack(spacing: 2.2) {
            ForEach(levels.indices, id: \.self) { i in
                let taper = 1 - CGFloat(abs(i - 2)) * 0.16
                Capsule()
                    .fill(
                        LinearGradient(
                            colors: [
                                Color.white,
                                Color(red: 0.72, green: 0.88, blue: 0.98),
                            ],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .frame(width: 2.8, height: 3 + CGFloat(levels[i]) * 2.0 * taper)
            }
        }
        .frame(width: 26, height: 20)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.10), value: levels)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Microphone level")
        .accessibilityValue("\(levels.max() ?? 0) of 8")
    }
}
