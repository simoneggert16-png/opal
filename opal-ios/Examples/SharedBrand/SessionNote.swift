import Foundation

// Plain text only. Only the bounded preview goes into a Live Activity.
// Never pass these strings to input delivery or the diagnostic recorder.
struct SessionNote: Codable, Hashable, Sendable {
    enum Kind: String, Codable { case progress, reply, help, done }
    let kind: Kind
    let text: String

    init?(_ kind: Kind, _ raw: String?) {
        guard let raw else { return nil }
        let clean = String(raw.unicodeScalars.filter {
            !CharacterSet.controlCharacters.contains($0) || CharacterSet.whitespacesAndNewlines.contains($0)
        }).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return nil }
        self.kind = kind
        text = kind == .progress ? Self.clip(clean, bytes: 240) : clean
    }

    private static func clip(_ value: String, bytes: Int) -> String {
        guard value.utf8.count > bytes else { return value }
        var result = ""
        for character in value {
            if result.utf8.count + character.utf8.count > bytes - 3 { break }
            result.append(character)
        }
        return result + "…"
    }

    var needsAlert: Bool {
        kind == .reply || kind == .help
    }

    func islandPreview(hidden: Bool) -> SessionNote {
        if hidden && needsAlert { return SessionNote(kind, "Message") ?? preview }
        return preview
    }

    var islandText: String {
        if kind == .progress { return "…" }
        let line = preview.text
        return line.count > 10 ? String(line.prefix(9)) + "…" : line
    }

    var preview: SessionNote {
        let compact = text.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
        return SessionNote(kind, Self.clip(compact, bytes: 240)) ?? self
    }

    func appending(_ fragment: SessionNote) -> SessionNote {
        guard fragment.text != text else { return self }
        return SessionNote(kind, text + "\n" + fragment.text) ?? self
    }

    static func ink(_ body: [String: Any]) -> SessionNote? {
        guard body["type"] as? String == "computer.ink" else { return nil }
        let ink = body["ink"] as? [String: Any] ?? body
        guard let tool = (ink["tool"] ?? body["tool"]) as? String,
              tool.caseInsensitiveCompare("text1") == .orderedSame
                  || tool.caseInsensitiveCompare("text") == .orderedSame else { return nil }
        guard let reply = SessionNote(.reply, (ink["text"] ?? body["text"]) as? String) else { return nil }
        for (prefix, kind) in [("[done]", Kind.done), ("[help]", .help)] where reply.text.lowercased().hasPrefix(prefix) {
            return SessionNote(kind, String(reply.text.dropFirst(prefix.count)))
        }
        return reply
    }

    static func label(_ event: [String: Any]) -> SessionNote? {
        guard event["type"] as? String == "computer.label.updated" else { return nil }
        return SessionNote(.progress, event["title"] as? String)
    }
}

struct SavedReply: Identifiable, Codable, Hashable, Sendable {
    let id: UUID
    let date: Date
    let note: SessionNote

    static func insert(_ entry: SavedReply, into items: inout [SavedReply]) -> [UUID] {
        items.removeAll { $0.id == entry.id }
        items.insert(entry, at: 0)
        let expired = items.dropFirst(30).map(\.id)
        items.removeLast(expired.count)
        return expired
    }
}

// Keep transient connection status separate from answers and saved history.
enum ControlIssue: String, Codable, Sendable {
    case screen, touch, orientation, safety, silent, muted, interrupted, disconnected, service, confirmation

    var title: String {
        switch self {
        case .screen: "Waiting for the screen"
        case .touch: "Waiting for touch control"
        case .orientation: "Rotate your iPhone"
        case .safety: "Checking this action"
        case .silent: "No sound detected"
        case .muted: "Mic muted"
        case .interrupted: "Paused · Audio interrupted"
        case .disconnected: "Phone disconnected"
        case .service: "Connection lost"
        case .confirmation: "Confirmation needed"
        }
    }

    var hint: String {
        switch self {
        case .screen: "Unlock your iPhone and keep the screen on."
        case .touch: "If control doesn’t return, reconnect in Opal."
        case .orientation: "Hold your iPhone upright to continue."
        case .safety: "Wait for the check to finish."
        case .silent: "Check your microphone and audio input."
        case .muted: "You can talk freely — active tasks keep running."
        case .interrupted: "Resume in Opal when your audio is available."
        case .disconnected: "Open Opal to reconnect this iPhone."
        case .service: "Check your network and Gemini API key."
        case .confirmation: "Review the action on your iPhone before continuing."
        }
    }
}

struct ControlWait {
    private var candidate: ControlIssue?
    private var since = 0.0
    mutating func update(_ reason: ControlIssue?, now: Double) -> ControlIssue? {
        if reason != candidate {
            candidate = reason
            since = now
        }
        return now - since >= 1.5 ? reason : nil
    }
}
