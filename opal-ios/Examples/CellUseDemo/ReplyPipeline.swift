import Foundation

struct InkCommand: Equatable, Sendable {
    let id: String
    let isClear: Bool
    let note: SessionNote?
}

enum FastFeedback: Equatable, Sendable {
    case label(SessionNote)
    case ignore
    case inkBatch([InkCommand])
}

struct PendingIslandReply: Equatable, Sendable {
    let note: SessionNote
    let hidden: Bool
}

// Deterministic priority and anti-clobber state machine for Dynamic Island updates.
// Replies preempt in-flight low-priority waveform/progress updates immediately and
// hold waveform updates quiet so iOS does not collapse or throttle expanded alerts.
struct IslandDispatchState: Sendable {
    static let alertHoldDuration: Double = 4.0

    private(set) var isBackgrounded = false
    private(set) var pendingReply: PendingIslandReply?
    private(set) var inFlight = false
    private(set) var pendingIsAlert = false
    private(set) var generation: UInt64 = 0
    private(set) var alertHoldUntil: Double = -Double.infinity

    mutating func setBackgrounded(_ value: Bool) {
        isBackgrounded = value
    }

    func isReplyProtected(now: Double, feedback: SessionNote?) -> Bool {
        pendingReply != nil || feedback?.needsAlert == true || now < alertHoldUntil
    }

    func canPublishWaveform(now: Double, feedback: SessionNote?, sharingActive: Bool) -> Bool {
        sharingActive && isBackgrounded && !inFlight && !isReplyProtected(now: now, feedback: feedback)
    }

    func canPublishActionTurn(now: Double, feedback: SessionNote?) -> Bool {
        !isReplyProtected(now: now, feedback: feedback)
    }

    mutating func enqueueReply(
        _ note: SessionNote,
        hidden: Bool,
        now: Double
    ) -> (preemptNonAlert: Bool, startLoop: Bool, generation: UInt64) {
        alertHoldUntil = max(alertHoldUntil, now + Self.alertHoldDuration)
        pendingReply = PendingIslandReply(note: note, hidden: hidden)
        if inFlight && pendingIsAlert {
            return (false, false, generation)
        }
        let preempt = inFlight && !pendingIsAlert
        generation &+= 1
        inFlight = true
        pendingIsAlert = true
        return (preempt, true, generation)
    }

    mutating func scheduleNonAlert() -> (startLoop: Bool, generation: UInt64) {
        guard !inFlight else { return (false, generation) }
        generation &+= 1
        inFlight = true
        pendingIsAlert = false
        return (true, generation)
    }

    mutating func takeNextReply() -> PendingIslandReply? {
        guard let next = pendingReply else {
            pendingIsAlert = false
            return nil
        }
        pendingReply = nil
        pendingIsAlert = true
        return next
    }

    mutating func didFinishAlert(now: Double) {
        alertHoldUntil = max(alertHoldUntil, now + Self.alertHoldDuration)
    }

    mutating func finishLoop(generation: UInt64) {
        guard self.generation == generation else { return }
        inFlight = false
        pendingIsAlert = false
    }

    mutating func clearAlertState() {
        pendingReply = nil
        alertHoldUntil = -Double.infinity
    }

    mutating func resetSession() {
        pendingReply = nil
        alertHoldUntil = -Double.infinity
        inFlight = false
        pendingIsAlert = false
        generation &+= 1
    }
}

enum ReplyPipeline {
    static func receive(_ entry: SavedReply, into items: inout [SavedReply], persist: ([SavedReply]) -> Void) {
        // The command layer already filters replayed IDs. A new question can
        // legitimately have the same answer, even within a few seconds.
        guard !items.contains(where: { $0.id == entry.id }) else { return }
        _ = SavedReply.insert(entry,into:&items)
        persist(items)
    }

    // Classify pure feedback messages off the main actor so Dynamic Island replies
    // and progress labels never wait behind screen-settle or app-launch commands.
    // Returns nil for any message that must stay on the ordered command stream.
    static func extractFastFeedback(from data: Data) -> FastFeedback? {
        guard let event = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = event["type"] as? String else { return nil }
        if type == "computer.label.updated" {
            if let note = SessionNote.label(event) { return .label(note) }
            return .ignore
        }
        guard type == "computer.commands",
              let rawUpdates = event["updates"] as? [[String: Any]] else { return nil }
        let ready = rawUpdates.filter { $0["op"] as? String == "ready" }
        guard !ready.isEmpty else { return nil }
        var commands = [InkCommand]()
        commands.reserveCapacity(ready.count)
        for item in ready {
            guard let id = item["command_id"] as? String, !id.isEmpty,
                  let body = item["command"] as? [String: Any],
                  let kind = body["type"] as? String else { return nil }
            if kind == "computer.ink" {
                commands.append(InkCommand(id: id, isClear: false, note: SessionNote.ink(body)))
            } else if kind == "computer.annotations.clear" {
                commands.append(InkCommand(id: id, isClear: true, note: nil))
            } else {
                return nil
            }
        }
        return .inkBatch(commands)
    }

    // Returns true when the next unprocessed ready command in the same batch is
    // a computer.ink reply fragment that should coalesce into the current reply.
    static func nextInkCoalesces(
        in updates: [[String: Any]],
        after index: Int,
        receipts: [String: [String: Any]],
        allowed: Bool
    ) -> Bool {
        guard allowed else { return false }
        var nextIndex = index + 1
        while nextIndex < updates.count {
            let next = updates[nextIndex]
            guard let id = next["command_id"] as? String, !id.isEmpty,
                  let body = next["command"] as? [String: Any] else { return false }
            if receipts[id] != nil { nextIndex += 1; continue }
            guard body["type"] as? String == "computer.ink",
                  let reply = SessionNote.ink(body) else { return false }
            return reply.kind == .reply
        }
        return false
    }

    static func nextInkCommandCoalesces(
        in commands: [InkCommand],
        after index: Int,
        receipts: [String: [String: Any]],
        allowed: Bool
    ) -> Bool {
        guard allowed else { return false }
        var nextIndex = index + 1
        while nextIndex < commands.count {
            let next = commands[nextIndex]
            if receipts[next.id] != nil { nextIndex += 1; continue }
            guard !next.isClear, let reply = next.note else { return false }
            return reply.kind == .reply
        }
        return false
    }

    // Only clear transient progress notes on computer.annotations.clear.
    // Never let an annotation clear command erase an active reply, done, or help notice.
    static func shouldClearNote(_ current: SessionNote?) -> Bool {
        guard let current else { return false }
        return !current.needsAlert
    }

    // Keep real replies (.reply, .help) from being overwritten by transient
    // progress labels or stale local screen-settle timeouts, and suppress routine
    // action confirmations (.done) from popping up on the Dynamic Island.
    static func shouldIgnoreDisplay(
        incoming: SessionNote?,
        current: SessionNote?,
        isLocal: Bool,
        sinceLastServerReply: Double
    ) -> Bool {
        if incoming?.kind == .done {
            return true
        }
        if incoming?.kind == .progress && current?.needsAlert == true {
            return true
        }
        if isLocal, incoming?.kind == .help,
           current?.needsAlert == true, current?.kind != .help,
           sinceLastServerReply < 6 {
            return true
        }
        return false
    }
}

// Serialized off-main-actor persistence for saved replies. Coalesces back-to-back
// snapshots so only the latest history hits flash storage while preserving full
// replies, backup exclusion, and complete file protection.
final class ReplyStorage: @unchecked Sendable {
    private let queue = DispatchQueue(label: "skydive.replies.store", qos: .userInitiated)
    private let lock = NSLock()
    private var generation: UInt64 = 0
    private var directoryPrepared = false

    func load(from file: URL) throws -> [SavedReply] {
        try queue.sync {
            let data = try Data(contentsOf: file)
            return try JSONDecoder().decode([SavedReply].self, from: data)
        }
    }

    func saveAsync(
        _ items: [SavedReply],
        to file: URL,
        onResult: (@Sendable (Bool) -> Void)? = nil
    ) {
        let ticket: UInt64 = lock.withLock {
            generation &+= 1
            return generation
        }
        queue.async {
            let latest = self.lock.withLock { self.generation }
            guard ticket == latest else { return }
            do {
                try self.writeOnQueue(items, to: file)
                onResult?(true)
            } catch {
                self.directoryPrepared = false
                onResult?(false)
            }
        }
    }

    func clearSync(file: URL) throws {
        lock.withLock { generation &+= 1 }
        try queue.sync {
            directoryPrepared = false
            do {
                try FileManager.default.removeItem(at: file)
            } catch CocoaError.fileNoSuchFile { }
        }
    }

    func drain() {
        queue.sync {}
    }

    private func writeOnQueue(_ items: [SavedReply], to file: URL) throws {
        if !directoryPrepared {
            var directory = file.deletingLastPathComponent()
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try directory.setResourceValues(values)
            directoryPrepared = true
        }
        let data = try JSONEncoder().encode(items)
        #if os(iOS)
        try data.write(to: file, options: [.atomic, .completeFileProtection])
        #else
        try data.write(to: file, options: .atomic)
        #endif
    }
}

// Event-driven wakeup for post-action frame waits without fixed polling sleeps.
@MainActor final class SignalGate {
    private var waiters: [UUID: CheckedContinuation<Void, Never>] = [:]

    func signal() {
        guard !waiters.isEmpty else { return }
        let pending = waiters
        waiters.removeAll(keepingCapacity: true)
        for continuation in pending.values {
            continuation.resume()
        }
    }

    func wait(until deadline: ContinuousClock.Instant, while shouldWait: () -> Bool) async throws {
        while shouldWait() {
            try Task.checkCancellation()
            let now = ContinuousClock.now
            guard now < deadline else { return }
            let id = UUID()
            let remaining = now.duration(to: deadline)
            let timer = Task { [weak self] in
                try? await Task.sleep(for: remaining, clock: .continuous)
                self?.resume(id)
            }
            await withTaskCancellationHandler {
                await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                    if Task.isCancelled || !shouldWait() {
                        continuation.resume()
                    } else {
                        waiters[id] = continuation
                    }
                }
            } onCancel: {
                Task { @MainActor [weak self] in self?.resume(id) }
            }
            timer.cancel()
        }
    }

    private func resume(_ id: UUID) {
        waiters.removeValue(forKey: id)?.resume()
    }
}
