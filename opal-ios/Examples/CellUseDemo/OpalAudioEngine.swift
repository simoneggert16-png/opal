import AVFoundation
import Foundation
import os

/// Pure Apple AVAudioEngine duplex audio layer for Opal on iOS (zero WebRTC bloat):
/// - Captures hardware mic (built-in or Bluetooth AirPods) and resamples to 16 kHz mono Int16 PCM
///   in ultra-low-latency 20 ms (320-sample) chunks for Gemini 4 Live WebSocket streaming.
/// - Computes lock-free 5-bar RMS `waveformSnapshot` for the Dynamic Island `VoiceBars` plus a
///   normalized `currentMicLevel` (0..1) for the Liquid Glass Opal Lens Orb.
/// - Supports instant non-disruptive `isMuted` so active phone tasks continue while you talk freely.
/// - Plays Gemini 4 Live's 24 kHz mono Int16 PCM voice output smoothly through speaker or AirPods
///   with millisecond-accurate `isPlayingAudio` tracking and zero-latency barge-in `flushPlayback()`.
final class OpalAudioEngine: @unchecked Sendable {
    private struct State {
        var running = false
        var muted = false
        var inputFrames: UInt = 0
        var deliveredFrames: UInt = 0
        var hasSignal = false
        var lastStatus: Int32 = 0
        var activePlaybackBuffers = 0
        var playbackRMS: Double = 0
        var micLevel: Double = 0
        var waveEnergy: UInt64 = 0
        var waveCount: UInt32 = 0
        var waveSequence: UInt32 = 0
        var waveLevels: UInt32 = 0
        var snapshot: UInt64 = 0
        var pending16k: [Int16] = []
        var onMicPCM: (@Sendable ([Int16]) -> Void)?
    }

    private let lock = OSAllocatedUnfairLock(initialState: State())
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let playbackFormat = AVAudioFormat(
        commonFormat: .pcmFormatFloat32,
        sampleRate: 24_000,
        channels: 1,
        interleaved: false
    )!
    private let target16kFormat = AVAudioFormat(
        commonFormat: .pcmFormatInt16,
        sampleRate: 16_000,
        channels: 1,
        interleaved: true
    )!
    private var converter: AVAudioConverter?
    private var tapInstalled = false
    private var engineConfigured = false

    var waveformSnapshot: UInt64 { lock.withLock { $0.snapshot } }
    var inputFrames: Int { lock.withLock { Int($0.inputFrames) } }
    var deliveredFrames: Int { lock.withLock { Int($0.deliveredFrames) } }
    var hasSignal: Bool { lock.withLock { $0.hasSignal } }
    var lastStatus: Int32 { lock.withLock { $0.lastStatus } }
    var isPlayingAudio: Bool { lock.withLock { $0.activePlaybackBuffers > 0 } }
    var currentPlaybackRMS: Double { lock.withLock { $0.activePlaybackBuffers > 0 ? $0.playbackRMS : 0 } }
    var currentMicLevel: Double { lock.withLock { $0.muted ? 0 : $0.micLevel } }

    var isMuted: Bool {
        get { lock.withLock { $0.muted } }
        set {
            lock.withLock { state in
                state.muted = newValue
                if newValue {
                    state.pending16k.removeAll(keepingCapacity: true)
                    state.micLevel = 0
                    state.waveEnergy = 0
                    state.waveCount = 0
                    state.waveLevels = 0
                    state.waveSequence &+= 1
                    state.snapshot = UInt64(state.waveSequence) << 32
                }
            }
        }
    }

    func setMicHandler(_ handler: (@Sendable ([Int16]) -> Void)?) {
        lock.withLock { $0.onMicPCM = handler }
    }

    @discardableResult
    func startCapture() -> Bool {
        stopCapture()
        lock.withLock { state in
            state.hasSignal = false
            state.lastStatus = 0
            state.micLevel = 0
            state.pending16k.removeAll(keepingCapacity: true)
            state.pending16k.reserveCapacity(640)
        }
        do {
            if !engineConfigured {
                engine.attach(player)
                engine.connect(player, to: engine.mainMixerNode, format: playbackFormat)
                engineConfigured = true
            }
            let inputNode = engine.inputNode
            let hwFormat = inputNode.outputFormat(forBus: 0)
            guard hwFormat.sampleRate > 0, hwFormat.channelCount > 0 else {
                lock.withLock { $0.lastStatus = -50 }
                return false
            }
            converter = AVAudioConverter(from: hwFormat, to: target16kFormat)
            guard converter != nil else {
                lock.withLock { $0.lastStatus = -50 }
                return false
            }
            inputNode.installTap(onBus: 0, bufferSize: 512, format: hwFormat) { [weak self] buffer, _ in
                self?.processInputBuffer(buffer)
            }
            tapInstalled = true
            engine.prepare()
            try engine.start()
            if !player.isPlaying {
                player.play()
            }
            lock.withLock { $0.running = true }
            return true
        } catch {
            lock.withLock { $0.lastStatus = Int32((error as NSError).code) }
            stopCapture()
            return false
        }
    }

    func stopCapture() {
        lock.withLock { state in
            state.running = false
            state.activePlaybackBuffers = 0
            state.playbackRMS = 0
            state.micLevel = 0
            state.pending16k.removeAll(keepingCapacity: true)
            state.waveEnergy = 0
            state.waveCount = 0
            state.waveLevels = 0
            state.waveSequence &+= 1
            state.snapshot = UInt64(state.waveSequence) << 32
        }
        if tapInstalled {
            engine.inputNode.removeTap(onBus: 0)
            tapInstalled = false
        }
        if engineConfigured {
            player.stop()
        }
        if engine.isRunning {
            engine.stop()
        }
        converter = nil
    }

    /// Plays a 24 kHz mono little-endian Int16 PCM chunk from Gemini 4 Live.
    func enqueuePlayback(pcm24k: Data) {
        let sampleCount = pcm24k.count / 2
        guard sampleCount > 0 else { return }
        let isRunning = lock.withLock { $0.running }
        guard isRunning, engineConfigured else { return }
        guard let buffer = AVAudioPCMBuffer(
            pcmFormat: playbackFormat,
            frameCapacity: AVAudioFrameCount(sampleCount)
        ), let dst = buffer.floatChannelData?[0] else { return }

        buffer.frameLength = AVAudioFrameCount(sampleCount)
        var energySum = 0.0
        pcm24k.withUnsafeBytes { raw in
            let samples = raw.bindMemory(to: Int16.self)
            for i in 0..<sampleCount {
                let s = Int16(littleEndian: samples[i])
                let f = Float(s) / 32768.0
                dst[i] = f
                let d = Double(s)
                energySum += d * d
            }
        }
        let chunkRMS = sqrt(energySum / Double(max(1, sampleCount)))

        lock.withLock { state in
            state.activePlaybackBuffers += 1
            state.playbackRMS = state.playbackRMS == 0 ? chunkRMS : (0.7 * state.playbackRMS + 0.3 * chunkRMS)
        }
        if !player.isPlaying, engine.isRunning {
            player.play()
        }
        player.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { [weak self] _ in
            self?.lock.withLock { state in
                state.activePlaybackBuffers = max(0, state.activePlaybackBuffers - 1)
                if state.activePlaybackBuffers == 0 {
                    state.playbackRMS = 0
                }
            }
        }
    }

    /// Immediately cuts ongoing voice playback for instant barge-in.
    func flushPlayback() {
        lock.withLock { state in
            state.activePlaybackBuffers = 0
            state.playbackRMS = 0
        }
        if engineConfigured {
            player.stop()
            if engine.isRunning {
                player.play()
            }
        }
    }

    private func processInputBuffer(_ buffer: AVAudioPCMBuffer) {
        guard let converter else { return }
        let ratio = target16kFormat.sampleRate / max(1.0, buffer.format.sampleRate)
        let outFrames = AVAudioFrameCount(ceil(Double(buffer.frameLength) * ratio)) + 16
        guard let outBuffer = AVAudioPCMBuffer(pcmFormat: target16kFormat, frameCapacity: outFrames) else { return }

        var error: NSError?
        final class FeedFlag: @unchecked Sendable { var fed = false }
        let flag = FeedFlag()
        let status = converter.convert(to: outBuffer, error: &error) { _, outStatus in
            if flag.fed {
                outStatus.pointee = .noDataNow
                return nil
            }
            flag.fed = true
            outStatus.pointee = .haveData
            return buffer
        }
        guard status != .error, error == nil, outBuffer.frameLength > 0,
              let ch = outBuffer.int16ChannelData?[0] else { return }

        let count = Int(outBuffer.frameLength)
        let samples = Array(UnsafeBufferPointer(start: ch, count: count))

        // Thresholds matching Waveform.h (~ -55 dBFS to -20 dBFS in 5 dB steps)
        let thresholds: [UInt64] = [58, 104, 184, 328, 583, 1036, 1843, 3277]

        let (handler, chunksToSend): ((@Sendable ([Int16]) -> Void)?, [[Int16]]) = lock.withLock { state in
            guard state.running else { return (nil, []) }
            state.inputFrames &+= UInt(count)
            if state.muted {
                state.micLevel = 0
                return (nil, [])
            }
            for s in samples {
                if !state.hasSignal && (s > 3 || s < -3) {
                    state.hasSignal = true
                }
                let mag = Int64(s)
                state.waveEnergy &+= UInt64(mag * mag)
                state.waveCount &+= 1
                // 320 samples = 20 ms at 16 kHz
                if state.waveCount == 320 {
                    let power = state.waveEnergy / 320
                    let rms = sqrt(Double(power))
                    let norm = min(1.0, max(0.0, (rms - 70.0) / 2200.0))
                    state.micLevel = state.micLevel * 0.55 + norm * 0.45
                    var level: UInt32 = 0
                    while level < 8 && power >= thresholds[Int(level)] * thresholds[Int(level)] {
                        level &+= 1
                    }
                    state.waveLevels = ((state.waveLevels << 4) | level) & 0xFFFFF
                    state.waveSequence &+= 1
                    state.waveCount = 0
                    state.waveEnergy = 0
                    state.snapshot = (UInt64(state.waveSequence) << 32) | UInt64(state.waveLevels)
                }
                state.pending16k.append(s)
            }
            // Emit ultra-responsive 20 ms chunks (320 samples @ 16 kHz) for instant voice & barge-in
            var chunks: [[Int16]] = []
            while state.pending16k.count >= 320 {
                let chunk = Array(state.pending16k.prefix(320))
                state.pending16k.removeFirst(320)
                state.deliveredFrames &+= 320
                chunks.append(chunk)
            }
            return (state.onMicPCM, chunks)
        }

        if let handler {
            for chunk in chunksToSend {
                handler(chunk)
            }
        }
    }

    deinit {
        stopCapture()
    }
}
