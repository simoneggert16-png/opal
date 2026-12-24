import AVFoundation
import CellUse
import CellUseRuntime
import DeviceHubClient
import DeviceHubCore
import DeviceHubMedia
import Foundation
import UIKit
import UserNotifications

/// Native Google Gemini 4 Live WebSocket + Gemini 4 Helium visual iPhone agent.
/// Runs with zero WebRTC dependency and zero OpenAI subscription:
/// - Real-time duplex 16 kHz mic capture + 24 kHz spoken voice replies (`OpalAudioEngine`)
/// - Non-disruptive `muted` mode so active phone tasks continue while you talk freely
/// - Sub-second portrait UI control via `OpalHeliumExecutor` + `CellUseRuntime` + `PhoneInputDelivery`
/// - Dynamic Island Live Activity (`Working`, `Needs help`, `Muted`, `Paused`, `Reply`) + 30-reply inbox
@MainActor @Observable final class GlideLive {
    private static let liveWebSocketURL = URL(
        string: "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
    )!

    @ObservationIgnored private var audioEngine: OpalAudioEngine?
    @ObservationIgnored private let activity = SessionActivity()
    @ObservationIgnored let diagnostics = GlideDiagnostics()
    @ObservationIgnored private let frameGate = SignalGate()
    @ObservationIgnored private let launcher = PairedLauncher()
    @ObservationIgnored private var audioObserver: NSObjectProtocol?

    private(set) var active = false
    private(set) var connected = false
    private(set) var paused = false
    private(set) var muted = false
    private(set) var audioReady = false
    private(set) var quietInput = false
    private(set) var needsUnmute = false
    private(set) var message = ""
    private(set) var note: SessionNote?
    private(set) var inputs = 0
    private(set) var failedInputs = 0
    private(set) var issue: ControlIssue? {
        didSet { activity.setIssue(issue) }
    }

    var streaming: Bool { connected && armed }

    private var armed = false
    private var leftApp = false
    private var generation = UUID()
    private var transition = UUID()
    private var failure: GlideReport.End = .connectionFailed
    private var origin = 0.0
    private var frameTime = Date.distantPast
    private var lastAction = Date.distantPast
    private var shareAfter = Date.distantFuture
    private var originalSize = CGSize.zero
    private var scrollInFlight = false
    private var feedback = NavigationFeedback()
    private var failedLaunches = Set<QuickLaunch>()
    private var lastHelp: (text: String, time: Double)?
    private var lastServerReplyAt = -Double.infinity
    private var noteExpiry: Task<Void, Never>?
    private var acceptingNotesSince = Double.infinity

    private weak var frameModel: ProbeModel?
    private weak var activeAccount: GlideAccount?
    private var device: DeviceSession?
    private var wsTask: URLSessionWebSocketTask?
    private var resumptionHandle: String?
    private var latestJPEG: Data?
    private var latestJPEGAt = Date.distantPast
    private var lastSentJPEGAt = Date.distantPast
    private var outputTranscript = ""
    private var activePhoneTask: Task<Void, Never>?

    private var runTask: Task<Void, Never>?
    private var framePumpTask: Task<Void, Never>?
    private var heartbeatTask: Task<Void, Never>?
    private var micPumpTask: Task<Void, Never>?
    private var micContinuation: AsyncStream<[Int16]>.Continuation?

    // MARK: - Dynamic Island & Notifications

    private func display(_ next: SessionNote?, arrival: Double? = nil) {
        guard streaming else { return }
        let now = ProcessInfo.processInfo.systemUptime
        if ReplyPipeline.shouldIgnoreDisplay(
            incoming: next,
            current: note,
            isLocal: arrival == nil,
            sinceLastServerReply: now - lastServerReplyAt
        ) { return }
        if let next, next.kind == .help, arrival == nil {
            if let lastHelp, lastHelp.text == next.text, now - lastHelp.time < 15 { return }
            lastHelp = (next.text, now)
        }
        guard note != next || arrival != nil else { return }
        let start = ProcessInfo.processInfo.systemUptime
        noteExpiry?.cancel()
        note = next
        if let next, next.needsAlert, arrival != nil {
            lastServerReplyAt = start
        }
        var islandRequested: Bool?
        if let next {
            let hidePreview = UserDefaults.standard.bool(forKey: "replies.private")
            let preview = next.islandPreview(hidden: hidePreview)
            if next.needsAlert {
                let requested = activity.requestReply(preview, hidden: hidePreview)
                islandRequested = requested
                if !requested && leftApp {
                    deliverFallbackNotification(preview, hidden: hidePreview)
                }
            } else {
                activity.update(.feedback(preview))
            }
        } else {
            activity.update(muted ? .muted : (audioReady ? .sharing : .ready))
        }
        diagnostics.record(
            .feedback,
            .processed,
            since: start,
            arrival: arrival,
            notice: next.flatMap { GlideReport.Notice(rawValue: $0.kind.rawValue) } ?? .cleared,
            islandRequested: islandRequested
        )
        guard let next else { return }
        let lifetime: Int = switch next.kind {
        case .reply: 24
        case .done, .help: 18
        case .progress: 6
        }
        noteExpiry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(lifetime)) } catch { return }
            self?.display(nil)
        }
    }

    private func deliverFallbackNotification(_ preview: SessionNote, hidden: Bool) {
        let title = SessionActivity.alertTitle(for: preview.kind, hidden: hidden)
        let body = hidden ? "Open Opal to read the reply." : preview.text
        Task {
            let center = UNUserNotificationCenter.current()
            let settings = await center.notificationSettings()
            guard settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional else { return }
            let content = UNMutableNotificationContent()
            content.title = title
            content.body = body
            content.sound = .default
            content.interruptionLevel = .active
            let request = UNNotificationRequest(
                identifier: "opal-reply-\(UUID().uuidString)",
                content: content,
                trigger: nil
            )
            try? await center.add(request)
        }
    }

    private func clearNotes() {
        lastHelp = nil
        lastServerReplyAt = -Double.infinity
        acceptingNotesSince = .infinity
        noteExpiry?.cancel()
        noteExpiry = nil
        note = nil
    }

    // MARK: - Public Controls (Start / Mute / Pause / Resume / Stop)

    /// Toggle non-disruptive microphone mute: Opal keeps running active phone tasks
    /// and speaking replies while ignoring your room/side conversation completely.
    func toggleMute() {
        setMuted(!muted)
    }

    func setMuted(_ next: Bool) {
        guard active, muted != next else { return }
        muted = next
        audioEngine?.isMuted = next
        if next {
            if note == nil {
                activity.update(.muted)
            }
            message = "Mic muted — Opal keeps working while you talk."
        } else {
            if note == nil {
                activity.update(paused ? .paused : (audioReady ? .sharing : .ready))
            }
            message = paused ? "Your screen and microphone are off." : "Listening — ask Opal anything."
        }
    }

    func resumeFromButton(_ model: ProbeModel) {
        guard paused else { return }
        if needsUnmute {
            do { try AVAudioApplication.shared.setInputMuted(false) }
            catch { message = "Couldn’t unmute Opal."; return }
        }
        resume(model)
    }

    func resume(_ model: ProbeModel) {
        guard connected, !leftApp, !armed, !model.backgrounded,
              let device, model.session?.id == device.id else { return }
        transition = UUID()
        needsUnmute = false
        paused = false
        armed = true
        shareAfter = Date()
        frameTime = .distantPast
        do {
            try Self.activateAudio()
        } catch {
            stop("Could not activate iPhone audio session.", .connectionFailed)
            return
        }
        audioEngine?.isMuted = muted
        guard audioEngine?.startCapture() == true else {
            stop("The microphone failed to start. Check Microphone permission in Settings.", .connectionFailed)
            return
        }
        audioReady = true
        quietInput = false
        diagnostics.sharing(true)
        diagnostics.firstSound()
        acceptingNotesSince = ProcessInfo.processInfo.systemUptime
        issue = nil
        activity.ensureActive()
        activity.update(muted ? .muted : .sharing)
        if let audioEngine { activity.follow(audioEngine) }
        message = muted ? "Mic muted — Opal keeps working while you talk." : "What would you like to do?"
    }

    func pause() {
        guard streaming else { return }
        activePhoneTask?.cancel()
        activePhoneTask = nil
        launcher.cancelLaunch()
        transition = UUID()
        armed = false
        paused = true
        frameGate.signal()
        shareAfter = .distantFuture
        frameTime = .distantPast
        audioReady = false
        audioEngine?.flushPlayback()
        audioEngine?.stopCapture()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        diagnostics.sharing(false)
        clearNotes()
        issue = nil
        activity.update(.paused)
        message = "Your screen and microphone are off."
    }

    func background(_ value: Bool) {
        guard active, leftApp != value else { return }
        leftApp = value
        activity.setBackgrounded(value)
        guard connected else {
            if value { stop("Stay in Opal while Gemini 4 Live connects.", .setupInterrupted) }
            return
        }
        transition = UUID()
        frameGate.signal()
        frameTime = .distantPast
        if armed { shareAfter = Date().addingTimeInterval(0.20) }
    }

    func stop(_ reason: String = "Session ended.", _ end: GlideReport.End = .stopped) {
        guard active else { return }
        activePhoneTask?.cancel()
        activePhoneTask = nil
        launcher.cancelLaunch()
        if let audioObserver { NotificationCenter.default.removeObserver(audioObserver) }
        audioObserver = nil
        audioEngine?.stopCapture()
        audioEngine?.setMicHandler(nil)
        audioEngine = nil
        micContinuation?.finish()
        micContinuation = nil
        micPumpTask?.cancel()
        micPumpTask = nil
        clearNotes()
        let failureIssue: ControlIssue? = switch end {
        case .phoneDisconnected: .disconnected
        case .channelClosed, .serviceEnded, .serviceError: .service
        case .confirmation: .confirmation
        default: nil
        }
        activity.end(issue: failureIssue)
        issue = nil
        diagnostics.finish(end)
        needsUnmute = false
        active = false
        connected = false
        armed = false
        paused = false
        muted = false
        audioReady = false
        quietInput = false
        generation = UUID()
        transition = UUID()
        frameGate.signal()
        frameModel?.liveFrameSignal?.finish()
        frameModel?.liveFrameSignal = nil
        if let model = frameModel, let id = device?.id {
            Task { @MainActor in
                guard !self.active, model.session?.id == id, !model.closing else { return }
                await model.stop()
            }
        }
        frameModel = nil
        activeAccount = nil
        heartbeatTask?.cancel(); heartbeatTask = nil
        framePumpTask?.cancel(); framePumpTask = nil
        runTask?.cancel(); runTask = nil
        wsTask?.cancel(with: .normalClosure, reason: nil)
        wsTask = nil
        device = nil
        latestJPEG = nil
        resumptionHandle = nil
        outputTranscript = ""
        try? AVAudioSession.sharedInstance().setPreferredInput(nil)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        message = end == .stopped || end == .hangup ? "" : reason
    }

    func start(_ model: ProbeModel, _ account: GlideAccount, meter: Task<AccountUsage?, Never>, tappedAt: Double) {
        guard !active, model.canArmControlDemo, let session = model.session,
              let frame = model.latestFrame, frame.image.height > frame.image.width else {
            message = "Connect your iPhone in portrait first."
            return
        }
        guard let apiKey = account.apiKey, !apiKey.isEmpty else {
            message = "Add your Gemini API key first."
            return
        }
        active = true
        muted = false
        message = "Connecting to Gemini 4 Live…"
        device = session
        frameModel = model
        activeAccount = account
        origin = ProcessInfo.processInfo.systemUptime
        failedInputs = 0
        frameTime = .distantPast
        lastAction = .distantPast
        failedLaunches.removeAll()
        leftApp = false
        inputs = 0
        outputTranscript = ""
        originalSize = CGSize(width: frame.image.width, height: frame.image.height)
        let id = generation
        feedback = NavigationFeedback()
        diagnostics.start(at: origin, tappedAt: tappedAt)
        diagnostics.measureStart(meter)
        failure = .connectionFailed

        audioObserver = NotificationCenter.default.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: AVAudioSession.sharedInstance(),
            queue: .main
        ) { [weak self] note in
            guard let type = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                  type == AVAudioSession.InterruptionType.began.rawValue else { return }
            Task { @MainActor in
                guard let self, self.generation == id else { return }
                self.diagnostics.interruption()
                if self.streaming {
                    self.pause()
                    self.issue = .interrupted
                    self.message = ControlIssue.interrupted.hint
                }
            }
        }

        runTask = Task {
            do {
                guard await AVAudioApplication.requestRecordPermission() else {
                    throw GlideError("Allow microphone access in iPhone Settings.")
                }
                try Task.checkCancellation()
                try await connectAndRun(model: model, account: account, apiKey: apiKey)
            } catch {
                if generation == id {
                    stop(error.localizedDescription, failure)
                }
            }
        }
    }

    // MARK: - Audio Session Setup

    private static func activateAudio() throws {
        let audio = AVAudioSession.sharedInstance()
        try audio.setCategory(
            .playAndRecord,
            mode: .voiceChat,
            options: [.defaultToSpeaker, .allowBluetoothHFP, .mixWithOthers]
        )
        try? audio.setPreferredSampleRate(48_000)
        try? audio.setPreferredIOBufferDuration(0.01)
        try? audio.setAllowHapticsAndSystemSoundsDuringRecording(true)
        try audio.setActive(true)
    }

    // MARK: - Gemini 4 Live WebSocket Session & Pipelines

    private func openWebSocket(apiKey: String, account: GlideAccount, handle: String?) async throws -> URLSessionWebSocketTask {
        var request = URLRequest(url: Self.liveWebSocketURL, timeoutInterval: 20)
        request.setValue(apiKey, forHTTPHeaderField: "x-goog-api-key")
        let task = URLSession.shared.webSocketTask(with: request)
        task.maximumMessageSize = 16 * 1024 * 1024
        task.resume()

        var genConfig: [String: Any] = [
            "responseModalities": account.spokenReplies ? ["AUDIO"] : ["TEXT"],
        ]
        if account.spokenReplies {
            genConfig["speechConfig"] = [
                "voiceConfig": [
                    "prebuiltVoiceConfig": [
                        "voiceName": account.voiceName,
                    ],
                ],
            ]
        }

        let rawModel = account.liveModel.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedModel = rawModel.isEmpty
            ? GlideAccount.defaultLiveModel
            : (rawModel.hasPrefix("models/") ? rawModel : "models/\(rawModel)")

        var setup: [String: Any] = [
            "model": normalizedModel,
            "generationConfig": genConfig,
            "inputAudioTranscription": [String: Any](),
            "outputAudioTranscription": [String: Any](),
            "realtimeInputConfig": [
                "activityHandling": "START_OF_ACTIVITY_INTERRUPTS",
            ],
            "contextWindowCompression": [
                "slidingWindow": [String: Any](),
            ],
            "systemInstruction": [
                "parts": [["text": Self.liveSystemPrompt]],
            ],
            "tools": [
                ["functionDeclarations": Self.liveToolDeclarations()],
            ],
        ]
        if let handle, !handle.isEmpty {
            setup["sessionResumption"] = ["handle": handle]
        } else {
            setup["sessionResumption"] = [String: Any]()
        }

        try await sendJSON(["setup": setup], on: task)
        let ack = try await receiveJSON(from: task)
        guard ack["setupComplete"] != nil else {
            if let errObj = ack["error"] as? [String: Any],
               let errMsg = errObj["message"] as? String, !errMsg.isEmpty {
                throw GlideError("Gemini 4 Live rejected setup: \(errMsg)")
            }
            throw GlideError("Gemini 4 Live did not confirm session setup. Check your API key and model name.")
        }
        return task
    }

    private func connectAndRun(model: ProbeModel, account: GlideAccount, apiKey: String) async throws {
        try Self.activateAudio()
        let audio = OpalAudioEngine()
        audioEngine = audio

        let (micStream, micSink) = AsyncStream<[Int16]>.makeStream(bufferingPolicy: .bufferingNewest(64))
        micContinuation = micSink
        audio.setMicHandler { pcm in
            micSink.yield(pcm)
        }

        let socket = try await openWebSocket(apiKey: apiKey, account: account, handle: nil)
        wsTask = socket
        activity.setBackgrounded(leftApp)
        activity.start()
        diagnostics.connected()
        connected = true
        resume(model)
        try Task.checkCancellation()

        startFramePipeline(model: model)
        startMicPipeline(micStream: micStream, audio: audio)

        // Main WebSocket receive loop with transparent sessionResumption reconnect on 120s idle close
        while !Task.isCancelled && active {
            guard let currentSocket = wsTask else { break }
            do {
                let message = try await receiveJSON(from: currentSocket)
                try await handleLiveMessage(message, model: model, account: account, apiKey: apiKey)
            } catch {
                guard !Task.isCancelled && active else { return }
                // Transparently reconnect if Gemini closed an idle socket and we have a resumption handle
                if let handle = resumptionHandle {
                    resumptionHandle = nil
                    currentSocket.cancel(with: .normalClosure, reason: nil)
                    do {
                        wsTask = try await openWebSocket(apiKey: apiKey, account: account, handle: handle)
                        continue
                    } catch {
                        // Fall through to clean fresh reconnect once
                        wsTask = try await openWebSocket(apiKey: apiKey, account: account, handle: nil)
                        continue
                    }
                }
                failure = .channelClosed
                throw GlideError("Gemini 4 Live connection closed: \(error.localizedDescription)")
            }
        }
    }

    private func startFramePipeline(model: ProbeModel) {
        let renderWidth = 720
        let renderHeight = max(2, 2 * Int((360 * originalSize.height / max(1, originalSize.width)).rounded()))
        let renderer = SkydiveRenderer(width: renderWidth, height: renderHeight)
        let (signals, signal) = AsyncStream<Void>.makeStream(bufferingPolicy: .bufferingNewest(1))
        model.liveFrameSignal = signal

        heartbeatTask = Task { [weak self] in
            var ticks = 0
            while !Task.isCancelled {
                signal.yield(())
                ticks += 1
                // Keep idle Gemini 4 Live WebSocket alive across Clash Mi / Wi-Fi NAT every ~18s
                if ticks % 112 == 0, let ws = self?.wsTask {
                    ws.sendPing { _ in }
                }
                let fast = self.map { $0.feedback.pending != nil || Date() <= $0.shareAfter } ?? false
                do { try await Task.sleep(for: fast ? .milliseconds(50) : .milliseconds(160), clock: .continuous) } catch { return }
            }
        }

        framePumpTask = Task { [weak self] in
            var processed = Date.distantPast
            var pacing = ScreenPacing()
            var wait = ControlWait()
            for await _ in signals {
                guard !Task.isCancelled, let self, self.active else { return }
                let frame = model.latestFrame
                let state = GlideControlState.evaluate(
                    sameDevice: self.device != nil && model.session?.id == self.device?.id,
                    channelOpen: self.wsTask != nil,
                    background: self.streaming && self.leftApp == model.backgrounded && Date() > self.shareAfter,
                    inputReady: model.inputReady,
                    freshFrame: frame.map { self.valid($0) && $0.metadata.receivedAt > self.shareAfter } ?? false
                )
                if self.streaming && self.leftApp == model.backgrounded && Date() > self.shareAfter {
                    let reason: ControlIssue?
                    if let frame, frame.metadata.orientation != .portrait { reason = .orientation }
                    else if !model.inputReady { reason = .touch }
                    else if state == .paused { reason = .screen }
                    else { reason = nil }
                    let currentIssue = wait.update(reason, now: ProcessInfo.processInfo.systemUptime)
                    if currentIssue != self.issue { self.issue = currentIssue }
                } else {
                    wait = ControlWait()
                }
                switch state {
                case .disconnected:
                    self.stop("Phone control disconnected.", .phoneDisconnected)
                    return
                case .paused:
                    self.frameTime = .distantPast
                case .ready:
                    guard let f = frame, f.metadata.receivedAt > processed else { continue }
                    let stamp = f.metadata.receivedAt
                    let prior = model.previousFrameTime
                    guard !self.scrollInFlight, self.feedback.canSample(previous: prior, frame: stamp) else { continue }
                    let urgent = self.feedback.pending != nil || self.frameTime <= max(self.lastAction, self.shareAfter)
                    guard pacing.shouldRender(stamp, urgent: urgent) else { continue }
                    let started = ProcessInfo.processInfo.systemUptime
                    let before = self.transition
                    let compare = self.feedback.pending == nil && self.frameTime > max(self.lastAction, self.shareAfter)
                        && stamp.timeIntervalSince(self.frameTime) < 1.2
                    let pending = self.feedback.pending
                    let scroll = self.feedback.vertical ? pending : nil
                    let result = await renderer.prepare(
                        f.image,
                        time: stamp,
                        compareWith: compare ? self.frameTime : nil,
                        scrollEnded: scroll,
                        tapTarget: self.feedback.target,
                        reference: self.frameTime
                    )
                    guard !Task.isCancelled, before == self.transition, self.streaming,
                          self.leftApp == model.backgrounded, stamp > self.shareAfter,
                          model.inputReady, model.session?.id == self.device?.id,
                          self.valid(f), model.latestFrame.map(self.valid) == true else { continue }
                    guard !self.scrollInFlight, pending == self.feedback.pending, let result,
                          self.feedback.ready(previous: prior, frame: stamp, switchChanged: result.switchChanged) else { continue }
                    pacing.rendered(duplicate: result.duplicate)
                    if result.moving {
                        processed = stamp
                        self.diagnostics.render(since: started, skipped: true, moving: true)
                        continue
                    }
                    if result.duplicate && self.frameTime > self.lastAction {
                        processed = stamp
                        self.diagnostics.render(since: started, skipped: true)
                        continue
                    }
                    processed = stamp
                    self.diagnostics.render(since: started, skipped: false, settleLimit: result.settleLimitReached)
                    if let jpeg = await OpalHeliumExecutor.encodePortraitJPEG(f.image, maxWidth: 720, quality: 0.72) {
                        self.latestJPEG = jpeg
                        self.latestJPEGAt = stamp
                    }
                    if let lift = self.feedback.pending {
                        if self.feedback.tap { self.diagnostics.tapFrame(delay: Date().timeIntervalSince(lift)) }
                        else { self.diagnostics.navigationFrame(delay: Date().timeIntervalSince(lift)) }
                        self.feedback.published(at: ProcessInfo.processInfo.systemUptime)
                    }
                    self.frameTime = stamp
                    self.frameGate.signal()
                    self.diagnostics.frame(age: -self.frameTime.timeIntervalSinceNow)
                }
            }
        }
    }

    private func startMicPipeline(micStream: AsyncStream<[Int16]>, audio: OpalAudioEngine) {
        micPumpTask = Task { [weak self] in
            var noiseFloor = 85.0
            var voicedChunks = 0
            var quietChunks = 0
            var inSpeech = false
            var bargeChunks = 0
            var preRoll: [[Int16]] = []
            preRoll.reserveCapacity(6)

            for await pcm in micStream {
                guard !Task.isCancelled, let self, self.active else { return }
                guard self.streaming, !self.muted, !self.paused, let socket = self.wsTask else {
                    voicedChunks = 0
                    quietChunks = 0
                    inSpeech = false
                    bargeChunks = 0
                    preRoll.removeAll(keepingCapacity: true)
                    continue
                }
                let rms = Self.computeRMS(pcm)

                // Echo-safe voice barge-in while Gemini is actively speaking
                if audio.isPlayingAudio {
                    let threshold = max(920.0, audio.currentPlaybackRMS * 0.48, noiseFloor * 4.2)
                    if rms >= threshold {
                        bargeChunks += 1
                        preRoll.append(pcm)
                        if preRoll.count > 5 { preRoll.removeFirst() }
                        if bargeChunks >= 4 {
                            // Deliberate user speech (~160 ms) -> instant barge-in!
                            audio.flushPlayback()
                            self.outputTranscript = ""
                            bargeChunks = 0
                            inSpeech = true
                            voicedChunks = preRoll.count
                            quietChunks = 0
                            for chunk in preRoll {
                                try? await self.sendPCM(chunk, on: socket)
                            }
                            preRoll.removeAll(keepingCapacity: true)
                        }
                    } else {
                        bargeChunks = 0
                        preRoll.removeAll(keepingCapacity: true)
                    }
                    continue
                }

                // While a phone_task is actively tapping/scrolling, require clear deliberate speech
                // (~240 ms >= 750 RMS) to interrupt; normal room noise stays ignored.
                if self.activePhoneTask != nil {
                    let busyThreshold = max(750.0, noiseFloor * 4.0)
                    if rms >= busyThreshold {
                        bargeChunks += 1
                        preRoll.append(pcm)
                        if preRoll.count > 6 { preRoll.removeFirst() }
                        if bargeChunks >= 6 {
                            self.activePhoneTask?.cancel()
                            self.activePhoneTask = nil
                            self.display(nil)
                            bargeChunks = 0
                            inSpeech = true
                            voicedChunks = preRoll.count
                            quietChunks = 0
                            for chunk in preRoll {
                                try? await self.sendPCM(chunk, on: socket)
                            }
                            preRoll.removeAll(keepingCapacity: true)
                        }
                    } else {
                        bargeChunks = 0
                        preRoll.removeAll(keepingCapacity: true)
                    }
                    continue
                }

                let speechThreshold = max(145.0, noiseFloor * 2.6)
                if !inSpeech {
                    preRoll.append(pcm)
                    if preRoll.count > 4 { preRoll.removeFirst() }
                    if rms >= speechThreshold {
                        voicedChunks += 1
                        if voicedChunks >= 3 {
                            inSpeech = true
                            quietChunks = 0
                            for chunk in preRoll {
                                try? await self.sendPCM(chunk, on: socket)
                            }
                            preRoll.removeAll(keepingCapacity: true)
                        }
                    } else {
                        noiseFloor = min(380.0, max(55.0, 0.94 * noiseFloor + 0.06 * rms))
                        voicedChunks = 0
                    }
                } else {
                    try? await self.sendPCM(pcm, on: socket)
                    if rms >= speechThreshold * 0.85 {
                        voicedChunks += 1
                        quietChunks = 0
                    } else {
                        quietChunks += 1
                        // 6 * 40 ms = 240 ms silence -> push freshest iPhone screenshot & end utterance
                        if quietChunks >= 6 {
                            inSpeech = false
                            voicedChunks = 0
                            quietChunks = 0
                            await self.sendLatestScreenIfAvailable(on: socket, force: true)
                            try? await self.sendJSON(["realtimeInput": ["audioStreamEnd": true]], on: socket)
                        }
                    }
                }
            }
        }
    }

    private func sendLatestScreenIfAvailable(on socket: URLSessionWebSocketTask, force: Bool) async {
        // If no fresh JPEG cached yet, encode the latest ProbeModel frame immediately
        if latestJPEG == nil, let frame = frameModel?.latestFrame {
            latestJPEG = await OpalHeliumExecutor.encodePortraitJPEG(frame.image, maxWidth: 720, quality: 0.72)
            latestJPEGAt = frame.metadata.receivedAt
        }
        guard let jpeg = latestJPEG else { return }
        if !force && latestJPEGAt <= lastSentJPEGAt { return }
        lastSentJPEGAt = latestJPEGAt
        let payload: [String: Any] = [
            "realtimeInput": [
                "video": [
                    "mimeType": "image/jpeg",
                    "data": jpeg.base64EncodedString(),
                ],
            ],
        ]
        try? await sendJSON(payload, on: socket)
    }

    private func handleLiveMessage(
        _ msg: [String: Any],
        model: ProbeModel,
        account: GlideAccount,
        apiKey: String
    ) async throws {
        if let update = msg["sessionResumptionUpdate"] as? [String: Any],
           update["resumable"] as? Bool == true,
           let handle = update["newHandle"] as? String, !handle.isEmpty {
            resumptionHandle = handle
        }

        if let serverContent = msg["serverContent"] as? [String: Any] {
            if serverContent["interrupted"] as? Bool == true {
                audioEngine?.flushPlayback()
                outputTranscript = ""
            }
            if let modelTurn = serverContent["modelTurn"] as? [String: Any],
               let parts = modelTurn["parts"] as? [[String: Any]] {
                for part in parts {
                    if let inline = part["inlineData"] as? [String: Any],
                       let mime = inline["mimeType"] as? String,
                       mime.lowercased().hasPrefix("audio/pcm"),
                       let b64 = inline["data"] as? String,
                       let pcmData = Data(base64Encoded: b64) {
                        audioEngine?.enqueuePlayback(pcm24k: pcmData)
                    } else if !account.spokenReplies, let text = part["text"] as? String, !text.isEmpty {
                        outputTranscript += text
                    }
                }
            }
            if let outTx = serverContent["outputTranscription"] as? [String: Any],
               let text = outTx["text"] as? String, !text.isEmpty {
                outputTranscript += text
            }
            let finished = (serverContent["generationComplete"] as? Bool == true)
                || (serverContent["turnComplete"] as? Bool == true)
            if finished {
                let finalReply = outputTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
                outputTranscript = ""
                if !finalReply.isEmpty, let replyNote = SessionNote(.reply, finalReply) {
                    let now = ProcessInfo.processInfo.systemUptime
                    display(replyNote, arrival: now)
                    ReplyInbox.shared.receive(SavedReply(id: UUID(), date: Date(), note: replyNote))
                }
            }
        }

        if let toolCall = msg["toolCall"] as? [String: Any],
           let calls = toolCall["functionCalls"] as? [[String: Any]] {
            for call in calls {
                guard let callId = call["id"] as? String,
                      let name = call["name"] as? String else { continue }
                let args = call["args"] as? [String: Any] ?? [:]
                await handleToolCall(id: callId, name: name, args: args, model: model, account: account, apiKey: apiKey)
            }
        }
    }

    private func handleToolCall(
        id: String,
        name: String,
        args: [String: Any],
        model: ProbeModel,
        account: GlideAccount,
        apiKey: String
    ) async {
        guard let socket = wsTask else { return }
        switch name {
        case "stay_silent":
            try? await sendToolResponse(id: id, name: name, result: ["status": "stayed_silent"], on: socket)

        case "ask_user":
            let q = (args["question"] as? String ?? "How would you like to proceed?").trimmingCharacters(in: .whitespacesAndNewlines)
            if let helpNote = SessionNote(.help, q) {
                let now = ProcessInfo.processInfo.systemUptime
                display(helpNote, arrival: now)
                ReplyInbox.shared.receive(SavedReply(id: UUID(), date: Date(), note: helpNote))
            }
            try? await sendToolResponse(id: id, name: name, result: ["status": "displayed_in_dynamic_island", "question": q], on: socket)

        case "web_search":
            let query = (args["query"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            display(SessionNote(.progress, "Searching the web…"))
            do {
                let answer = try await OpalHeliumExecutor.webSearch(query: query, apiKey: apiKey, model: account.executorModel)
                display(nil)
                try? await sendToolResponse(id: id, name: name, result: ["status": "ok", "answer": answer], on: socket)
            } catch {
                display(nil)
                try? await sendToolResponse(id: id, name: name, result: ["status": "error", "error": error.localizedDescription], on: socket)
            }

        case "phone_task":
            let goal = (args["goal"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let directApp = (args["app"] as? String)?.lowercased()
            activePhoneTask?.cancel()
            activePhoneTask = Task { @MainActor [weak self] in
                guard let self else { return }
                defer { self.activePhoneTask = nil }
                let (report, steps, askedHelp) = await self.runPhoneTask(
                    goal: goal,
                    directApp: directApp,
                    model: model,
                    account: account,
                    apiKey: apiKey
                )
                guard !Task.isCancelled, let liveSocket = self.wsTask else { return }
                await self.sendLatestScreenIfAvailable(on: liveSocket, force: true)
                var responsePayload: [String: Any] = [
                    "status": askedHelp ? "needs_help" : "completed",
                    "steps": steps,
                    "report": report,
                ]
                if askedHelp { responsePayload["asked_in_dynamic_island"] = true }
                try? await self.sendToolResponse(id: id, name: name, result: responsePayload, on: liveSocket)
            }

        default:
            try? await sendToolResponse(id: id, name: name, result: ["status": "unsupported_tool"], on: socket)
        }
    }

    // MARK: - Multi-Step Gemini 4 Helium iPhone Control Loop

    private func runPhoneTask(
        goal: String,
        directApp: String?,
        model: ProbeModel,
        account: GlideAccount,
        apiKey: String
    ) async -> (report: String, steps: Int, askedHelp: Bool) {
        display(SessionNote(.progress, "Checking the screen…"))
        var steps = 0

        // Optional 0-LLM instant direct app launch for Clock / Spotify / Maps
        if let directApp, let quick = QuickLaunch.fromAppName(directApp) {
            if await executePhoneAction(.launchApp(app: quick), model: model) {
                steps += 1
            }
        }

        var messages: [[String: Any]] = [
            ["role": "system", "content": OpalHeliumExecutor.systemPrompt],
        ]

        let maxSteps = 20
        for step in 1...maxSteps {
            guard !Task.isCancelled && streaming else {
                return ("Task stopped.", steps, false)
            }
            guard let frame = model.latestFrame,
                  let jpeg = await OpalHeliumExecutor.encodePortraitJPEG(frame.image, maxWidth: 720, quality: 0.72) else {
                return ("Screen frame unavailable. Keep your iPhone unlocked in portrait.", steps, false)
            }

            // Prune prior images so requests stay sub-second and lightweight
            Self.pruneImages(in: &messages)
            let userContent: [[String: Any]] = [
                [
                    "type": "text",
                    "text": step == 1
                        ? "Goal: \(goal)\nApp foreground outside Opal: \(leftApp). Execute the next needed action(s) on this iPhone screen."
                        : "Fresh screen after previous action (step \(step)/\(maxSteps)). Continue until the goal is complete, or reply concisely with zero tool calls when done.",
                ],
                [
                    "type": "image_url",
                    "image_url": ["url": "data:image/jpeg;base64,\(jpeg.base64EncodedString())"],
                ],
            ]
            messages.append(["role": "user", "content": userContent])

            let turn: OpalHeliumTurn
            do {
                let bodyData = try OpalHeliumExecutor.makeRequestBody(
                    messages: messages,
                    model: account.executorModel
                )
                turn = try await OpalHeliumExecutor.nextStep(
                    requestBody: bodyData,
                    apiKey: apiKey
                )
            } catch {
                return ("Vision step failed: \(error.localizedDescription)", steps, false)
            }

            if let assistantObj = try? JSONSerialization.jsonObject(with: turn.assistantMessageJSON) as? [String: Any] {
                messages.append(assistantObj)
            }

            if turn.actions.isEmpty {
                display(nil)
                return (turn.finalText ?? "Done.", steps, false)
            }

            var finishedEarly = false
            for (toolId, _, action) in turn.actions {
                guard !Task.isCancelled && streaming else {
                    return ("Task interrupted.", steps, false)
                }
                if case .askHelp(let question) = action {
                    if let helpNote = SessionNote(.help, question) {
                        display(helpNote, arrival: ProcessInfo.processInfo.systemUptime)
                        ReplyInbox.shared.receive(SavedReply(id: UUID(), date: Date(), note: helpNote))
                    }
                    return (question, steps, true)
                }
                let ok = await executePhoneAction(action, model: model)
                steps += 1
                messages.append([
                    "role": "tool",
                    "tool_call_id": toolId,
                    "content": ok ? "{\"status\":\"ok\"}" : "{\"status\":\"failed\"}",
                ])
                if case .tap(_, _, let finish) = action, finish && ok {
                    finishedEarly = true
                }
            }
            if finishedEarly {
                display(nil)
                return (turn.finalText ?? "Completed.", steps, false)
            }
        }
        display(nil)
        return ("Completed \(steps) steps.", steps, false)
    }

    private func executePhoneAction(_ action: OpalPhoneAction, model: ProbeModel) async -> Bool {
        guard streaming, let device, model.session?.id == device.id else { return false }
        let began = ProcessInfo.processInfo.systemUptime
        let current = transition
        do {
            switch action {
            case .wait(let ms):
                try await Task.sleep(for: .milliseconds(ms))
                return true

            case .launchApp(let app):
                guard app.permitted(
                    disabled: UserDefaults.standard.bool(forKey: "launch.disabled"),
                    routineEnabled: UserDefaults.standard.bool(forKey: "launch.alarmRoutine"),
                    outside: leftApp,
                    attempted: failedLaunches
                ) else { return false }
                display(SessionNote(.progress, "Opening app…"))
                let sessionID = generation
                let (opened, path) = try await launcher.openApp(app) {
                    streaming && generation == sessionID && model.session?.id == device.id
                }
                if path.blocksRepeat || app == .routine { failedLaunches.insert(app) }
                guard opened || path.needsVerification else { return false }
                inputs += 1
                lastAction = Date()
                shareAfter = lastAction.addingTimeInterval(0.35)
                frameTime = .distantPast
                activity.performedAction()
                await waitForSettledFrame(vertical: false, tapped: false, target: nil)
                diagnostics.record(.launch, .accepted, since: began)
                return true

            case .pressHome:
                guard model.inputReady else { return false }
                display(SessionNote(.progress, "Going Home…"))
                try await device.command(.buttonTap(.home))
                inputs += 1
                lastAction = Date()
                shareAfter = lastAction.addingTimeInterval(0.35)
                frameTime = .distantPast
                activity.performedAction()
                await waitForSettledFrame(vertical: false, tapped: false, target: nil)
                diagnostics.record(.home, .accepted, since: began)
                return true

            case .openSpotlight:
                guard model.inputReady else { return false }
                display(SessionNote(.progress, "Opening Search…"))
                let swipe = PhoneAction.swipe(fromX: 0.5, fromY: 0.30, toX: 0.5, toY: 0.77, duration: 0.30)
                try await deliver(swipe, settleVertical: false, current: current, device: device, model: model)
                await waitForSettledFrame(vertical: false, tapped: false, target: nil)
                diagnostics.record(.hotkey, .accepted, since: began)
                return true

            case .tap(let x, let y, _):
                guard leftApp, model.backgrounded, model.inputReady else { return false }
                display(SessionNote(.progress, "Checking the screen…"))
                try await deliver(.tap(x: x, y: y), settleVertical: false, current: current, device: device, model: model)
                await waitForSettledFrame(vertical: false, tapped: true, target: CGPoint(x: x, y: y))
                diagnostics.record(.click, .accepted, since: began)
                return true

            case .swipe(let fx, let fy, let tx, let ty, let duration):
                guard leftApp, model.backgrounded, model.inputReady else { return false }
                let vertical = abs(ty - fy) > abs(tx - fx)
                display(SessionNote(.progress, vertical ? "Scrolling…" : "Swiping…"))
                let swipe = PhoneAction.swipe(fromX: fx, fromY: fy, toX: tx, toY: ty, duration: duration)
                try await deliver(swipe, settleVertical: vertical, current: current, device: device, model: model)
                await waitForSettledFrame(vertical: vertical, tapped: false, target: nil)
                diagnostics.record(.drag, .accepted, since: began)
                return true

            case .scroll(let direction, let amount):
                guard leftApp, model.backgrounded, model.inputReady else { return false }
                let distance: Double = switch amount {
                case "small": 0.08
                case "large": 0.64
                default: 0.25
                }
                let swipe: PhoneAction
                let vertical: Bool
                switch direction {
                case "left":
                    swipe = .swipe(fromX: 0.80, fromY: 0.5, toX: 0.20, toY: 0.5, duration: 0.32)
                    vertical = false
                case "right":
                    swipe = .swipe(fromX: 0.20, fromY: 0.5, toX: 0.80, toY: 0.5, duration: 0.32)
                    vertical = false
                case "up":
                    let start = 0.5 - distance / 2
                    swipe = .swipe(fromX: 0.5, fromY: start, toX: 0.5, toY: 1 - start, duration: distance < 0.4 ? 0.23 : 0.30)
                    vertical = true
                default: // "down" (scroll down list -> swipe finger upward)
                    let start = 0.5 + distance / 2
                    swipe = .swipe(fromX: 0.5, fromY: start, toX: 0.5, toY: 1 - start, duration: distance < 0.4 ? 0.23 : 0.30)
                    vertical = true
                }
                display(SessionNote(.progress, "Scrolling…"))
                scrollInFlight = true
                defer { scrollInFlight = false }
                try await deliver(swipe, settleVertical: vertical, current: current, device: device, model: model)
                await waitForSettledFrame(vertical: vertical, tapped: false, target: nil)
                diagnostics.record(.scroll, .accepted, since: began)
                return true

            case .typeText(let text, let submit):
                guard leftApp, model.backgrounded, model.inputReady else { return false }
                display(SessionNote(.progress, "Typing…"))
                let full = submit ? text + "\n" : text
                try await deliver(.typeText(full), settleVertical: false, current: current, device: device, model: model)
                await waitForSettledFrame(vertical: false, tapped: false, target: nil)
                diagnostics.record(.text, .accepted, since: began)
                return true

            case .askHelp:
                return true
            }
        } catch {
            failedInputs += 1
            diagnostics.record(.unknown, .deliveryFailed, since: began)
            return false
        }
    }

    private func deliver(
        _ action: PhoneAction,
        settleVertical: Bool,
        current: UUID,
        device: DeviceSession,
        model: ProbeModel
    ) async throws {
        let size = originalSize
        try await PhoneInputDelivery.deliver(
            action,
            settleVertical: settleVertical,
            contextIsValid: {
                self.transition == current && self.streaming && model.inputReady && model.session?.id == device.id
            },
            send: { event in
                try await device.command(CellUseRuntime.nativeCommand(event, width: Int(size.width), height: Int(size.height)))
            },
            sleep: { delay in
                try await Task.sleep(for: .seconds(delay * 0.80))
            }
        )
        inputs += 1
        lastAction = Date()
        activity.performedAction()
    }

    private func waitForSettledFrame(vertical: Bool, tapped: Bool, target: CGPoint?) async {
        feedback.began(at: lastAction, vertical: vertical, tap: tapped, target: target)
        let deadline = ContinuousClock.now.advanced(by: .milliseconds(2200))
        try? await frameGate.wait(until: deadline) {
            self.feedback.pending != nil && self.streaming
        }
        if feedback.pending != nil {
            feedback.published(at: ProcessInfo.processInfo.systemUptime)
        }
    }

    // MARK: - Low-Level WebSocket & Helpers

    private func valid(_ f: RemoteDisplayFrame) -> Bool {
        f.metadata.orientation == .portrait
            && f.image.width == Int(originalSize.width)
            && f.image.height == Int(originalSize.height)
            && (0...2.0).contains(-f.metadata.receivedAt.timeIntervalSinceNow)
    }

    private func sendPCM(_ samples: [Int16], on socket: URLSessionWebSocketTask) async throws {
        var data = Data(capacity: samples.count * 2)
        for s in samples {
            var le = s.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }
        let payload: [String: Any] = [
            "realtimeInput": [
                "audio": [
                    "mimeType": "audio/pcm;rate=16000",
                    "data": data.base64EncodedString(),
                ],
            ],
        ]
        try await sendJSON(payload, on: socket)
    }

    private func sendToolResponse(id: String, name: String, result: [String: Any], on socket: URLSessionWebSocketTask) async throws {
        let payload: [String: Any] = [
            "toolResponse": [
                "functionResponses": [
                    [
                        "id": id,
                        "name": name,
                        "response": ["result": result],
                    ],
                ],
            ],
        ]
        try await sendJSON(payload, on: socket)
    }

    private func sendJSON(_ object: [String: Any], on socket: URLSessionWebSocketTask) async throws {
        let data = try JSONSerialization.data(withJSONObject: object)
        guard let text = String(data: data, encoding: .utf8) else {
            throw GlideError("Failed to encode Gemini Live message.")
        }
        try await socket.send(.string(text))
    }

    private func receiveJSON(from socket: URLSessionWebSocketTask) async throws -> [String: Any] {
        let message = try await socket.receive()
        let data: Data
        switch message {
        case .string(let s): data = Data(s.utf8)
        case .data(let d): data = d
        @unknown default: throw GlideError("Unexpected WebSocket frame.")
        }
        guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw GlideError("Malformed Gemini Live response.")
        }
        return json
    }

    private static func computeRMS(_ samples: [Int16]) -> Double {
        guard !samples.isEmpty else { return 0 }
        var sum = 0.0
        for s in samples {
            let d = Double(s)
            sum += d * d
        }
        return sqrt(sum / Double(samples.count))
    }

    private static func pruneImages(in messages: inout [[String: Any]]) {
        for i in messages.indices {
            guard messages[i]["role"] as? String == "user",
                  var parts = messages[i]["content"] as? [[String: Any]] else { continue }
            parts.removeAll { ($0["type"] as? String) == "image_url" }
            messages[i]["content"] = parts.isEmpty ? "[prior screenshot omitted]" : parts
        }
    }

    // MARK: - Gemini 4 Live Prompt & Tool Schema

    private static let liveSystemPrompt = """
    You are Opal for iOS — an ultra-fast, real-time voice and iPhone control assistant powered by Gemini 4 Live + Gemini 4 Helium.
    Always speak naturally, warmly, and VERY CONCISELY in the user's language (fluent German when spoken to in German, English in English). Keep replies to 1-2 short sentences (max ~25 words). Never read raw Markdown characters.
    RULES:
    (1) PHONE CONTROL (`phone_task`): Whenever the user asks you to tap, open an app, set/toggle alarms, select voicemails, calculate, message, scroll, or do ANY action on their iPhone, IMMEDIATELY call `phone_task(goal="...", app?)` with ZERO pre-tool speech! Never claim you tapped or opened something without calling `phone_task`.
    (2) CLARIFICATION ON DYNAMIC ISLAND (`ask_user`): Before deleting voicemails/messages, sending messages, or when the user's request is ambiguous (e.g. "clean up my voicemails"), call `ask_user(question="...")` with a crisp <=50 char question (e.g. "What should I do with those voicemails?") so the iPhone Dynamic Island expands to `Needs help`!
    (3) LIVE WEB Q&A (`web_search`): For quick factual/price/news questions that don't require touching iPhone UI, call `web_search(query="...")` (~1s) and speak the concise answer.
    (4) SIDE CONVERSATION (`stay_silent`): If speech is clearly NOT addressed to you (talking to someone else, TV/video audio), call `stay_silent(reason="...")`.
    (5) HONESTY: Report only what is visibly confirmed on the latest iPhone screenshot.
    """

    private static func liveToolDeclarations() -> [[String: Any]] {
        [
            [
                "name": "phone_task",
                "description": "Execute visual taps, swipes, scrolls, typing, Home, Spotlight, or app launches on the user's iPhone.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "goal": ["type": "string", "description": "Clear multi-step description of what to do on the iPhone"],
                        "app": ["type": "string", "enum": ["clock", "spotify", "maps"], "description": "Optional direct-launch app if switching to Clock, Spotify, or Maps"],
                    ],
                    "required": ["goal"],
                ],
            ],
            [
                "name": "ask_user",
                "description": "Expand the iPhone Dynamic Island to 'Needs help' with a short clarifying question before ambiguous or destructive actions.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "question": ["type": "string", "description": "Short standalone question (<= 55 characters) for the Dynamic Island"],
                    ],
                    "required": ["question"],
                ],
            ],
            [
                "name": "web_search",
                "description": "Run a fast ~1s Google Search for live facts, weather, prices, or news without leaving the current iPhone app.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "query": ["type": "string", "description": "Search query"],
                    ],
                    "required": ["query"],
                ],
            ],
            [
                "name": "stay_silent",
                "description": "Silently ignore background/side conversation that is not directed at Opal.",
                "parameters": [
                    "type": "object",
                    "properties": [
                        "reason": ["type": "string"],
                    ],
                    "required": ["reason"],
                ],
            ],
        ]
    }
}

private extension QuickLaunch {
    static func fromAppName(_ name: String) -> QuickLaunch? {
        switch name.lowercased() {
        case "clock": .clock
        case "spotify": .spotify
        case "maps": .maps
        default: nil
        }
    }
}
