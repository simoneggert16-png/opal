import Foundation

// Reduce WebRTC's transient counters before crossing back to the main actor.
// Never store audio, device names, track IDs, addresses or the raw stats report.
struct MediaCounters: Sendable {
    var audioPackets = 0
    var videoPackets = 0
    var reportsVideo = false
    var sampledSeconds: Double?
    var energy: Double?
    var rawSignal: Bool?
    var deliveredFrames: UInt?

    mutating func include(type: String, values: [String:NSObject]) {
        let kind = (values["kind"] ?? values["mediaType"]) as? String
        if type == "outbound-rtp" {
            let packets = (values["packetsSent"] as? NSNumber)?.intValue ?? 0
            if kind == "audio" { audioPackets += packets }
            if kind == "video" { reportsVideo = true; videoPackets += packets }
        } else if type == "media-source" && kind == "audio" {
            sampledSeconds = (values["totalSamplesDuration"] as? NSNumber)?.doubleValue
            energy = (values["totalAudioEnergy"] as? NSNumber)?.doubleValue
        }
    }
}

struct AudioHealth {
    enum Action { case pending, flowing, quiet, restart, stalled, noVideo }
    private var videoStart: Double
    private var previous: MediaCounters?
    private var since: Double
    private var lastSamples: Double
    private var lastPackets: Double
    private var recovered = false
    private var started = false
    private var signalSeen = false

    init(now: Double) {
        videoStart = now
        since = now
        lastSamples = now
        lastPackets = now
    }

    mutating func update(_ current: MediaCounters, now: Double) -> Action {
        defer { previous = current }
        if current.reportsVideo && current.videoPackets == 0 && now-videoStart >= 6 { return .noVideo }
        guard let previous else { return .pending }
        if let energy = current.energy, let prior = previous.energy, energy > prior { signalSeen = true }
        if current.audioPackets > previous.audioPackets { lastPackets = now }
        if let frames = current.deliveredFrames {
            if frames > (previous.deliveredFrames ?? frames) { lastSamples = now }
        } else if let value = current.sampledSeconds, value > (previous.sampledSeconds ?? value) {
            lastSamples = now
        }
        // A quiet room can produce zero energy, and Opus can suppress silence.
        // Treat a stopped sample clock differently from quiet, advancing input.
        let samplesKnown = current.deliveredFrames != nil || current.sampledSeconds != nil
        if lastPackets > since && (!samplesKnown || lastSamples > since) { started = true }
        // Packet and sample counters advance even when iOS supplies digital
        // silence. Give the route one restart, then wait for real input.
        let silent = started && (current.rawSignal.map { !$0 } ?? (current.energy != nil && !signalSeen))
        let lost = (samplesKnown && now-lastSamples >= 3) || (!started && now-since >= 4)
            || now-lastPackets >= 6
        if lost || (silent && !recovered && now-since >= 2) {
            if recovered { return .stalled }
            recovered = true
            started = false
            signalSeen = false
            since = now
            lastPackets = now
            lastSamples = now
            return .restart
        }
        if silent { return recovered && now-since >= 2 ? .quiet : .pending }
        return started ? .flowing : .pending
    }
}

struct VoiceMeter {
    private var previous: UInt64 = 0

    mutating func sample(_ snapshot:UInt64) -> [Int] {
        defer { previous = snapshot }
        guard snapshot != previous else { return [0,0,0,0,0] }
        // Newest in the center, older samples spreading toward the edges.
        return [3,1,0,2,4].map { Int((snapshot >> ($0 * 4)) & 15) }
    }
}

// Fast attack and crisp release for compact Dynamic Island bars without
// flooding ActivityKit. Tracks the newest 40 ms window (levels[2] and levels[1])
// so speech onset is immediate and silence clears promptly without waiting for
// older 60-100 ms history to age out.
struct IslandEnvelope {
    private var shown = [0,0,0,0,0]
    private var level = 0
    private var quiet = 0
    private var ticks = 2
    private var peak = 0

    private static func shape(_ levels: [Int], center: Int) -> [Int] {
        guard center > 0 else { return [0,0,0,0,0] }
        func sample(_ index: Int) -> Int {
            guard levels.indices.contains(index) else { return 0 }
            return min(8,max(0,levels[index]))
        }
        let midLeft = min(8,max(sample(1),(center*3)/5,1))
        let midRight = min(8,max(sample(3),(center*3)/5,1))
        let outerLeft = min(7,max((sample(0)*3)/4,center/3,1))
        let outerRight = min(7,max((sample(4)*3)/4,center/3,1))
        return [outerLeft,midLeft,center,midRight,outerRight]
    }

    mutating func update(_ levels:[Int]) -> [Int]? {
        let newest = levels.indices.contains(2) ? levels[2] : (levels.max() ?? 0)
        let prior = levels.indices.contains(1) ? levels[1] : newest
        let fresh = min(8,max(0,max(newest,prior)))
        quiet = fresh < 2 ? min(2,quiet + 1) : 0
        peak = max(peak,fresh)
        ticks = min(4,ticks + 1)

        if level == 0 {
            guard fresh >= 2, ticks >= 2 else { return nil }
            level = fresh
            let next = Self.shape(levels,center:level)
            ticks = 0
            peak = 0
            shown = next
            return next
        }

        if quiet == 2 {
            guard ticks >= 2 else { return nil }
            level = 0
            ticks = 0
            peak = 0
            shown = [0,0,0,0,0]
            return shown
        }

        if quiet == 1 { return nil }

        let fastAttack = fresh >= level + 2 && ticks >= 2
        let cadence = ticks >= 3
        guard fastAttack || cadence else { return nil }

        let target = fastAttack ? fresh : (peak >= level ? peak : max(fresh,(level + fresh)/2))
        let next = Self.shape(levels,center:target)
        let delta = zip(next,shown).reduce(0) { $0 + abs($1.0 - $1.1) }
        if target == level && delta < 3 {
            peak = fresh
            return nil
        }
        guard next != shown else {
            peak = fresh
            return nil
        }
        level = target
        ticks = 0
        peak = 0
        shown = next
        return next
    }
}
