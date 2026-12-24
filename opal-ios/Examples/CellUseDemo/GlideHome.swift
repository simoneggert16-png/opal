import SwiftUI
import UniformTypeIdentifiers

// MARK: - Opal Minimalist Rounded Liquid Glass Primitives

private struct OpalGlassPillModifier: ViewModifier {
    var tint: Color = .clear
    var borderOpacity: Double = 0.24

    func body(content: Content) -> some View {
        content
            .background {
                Capsule(style: .continuous)
                    .fill(.ultraThinMaterial)
                    .overlay(Capsule(style: .continuous).fill(tint))
                    .overlay(
                        Capsule(style: .continuous)
                            .strokeBorder(
                                LinearGradient(
                                    colors: [
                                        Color.white.opacity(borderOpacity),
                                        Color.white.opacity(borderOpacity * 0.18),
                                        Color.white.opacity(borderOpacity * 0.48),
                                    ],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                ),
                                lineWidth: 1
                            )
                    )
            }
    }
}

private struct OpalGlassCardModifier: ViewModifier {
    var cornerRadius: CGFloat = 26

    func body(content: Content) -> some View {
        content
            .background {
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .fill(.ultraThinMaterial)
                    .overlay(
                        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                            .fill(Color.white.opacity(0.035))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                            .strokeBorder(
                                LinearGradient(
                                    colors: [
                                        Color.white.opacity(0.24),
                                        Color.white.opacity(0.04),
                                        Color.white.opacity(0.12),
                                    ],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                ),
                                lineWidth: 1
                            )
                    )
            }
    }
}

private extension View {
    func opalGlassPill(tint: Color = .clear, borderOpacity: Double = 0.24) -> some View {
        modifier(OpalGlassPillModifier(tint: tint, borderOpacity: borderOpacity))
    }

    func opalGlassCard(cornerRadius: CGFloat = 26) -> some View {
        modifier(OpalGlassCardModifier(cornerRadius: cornerRadius))
    }
}

// MARK: - Home Screen

struct GlideHome: View {
    @State private var model = ProbeModel()
    @State private var account = GlideAccount()
    @State private var live = GlideLive()
    @AppStorage("glide.connectedOnce") private var returning = false
    @State private var reconnect: Task<Void, Never>?
    private var canStart: Bool { returning || model.phoneReady }
    @State private var settings = false
    @State private var setup = false
    @State private var apiKeySheet = false
    @AppStorage("opal.shareConsent.v1") private var shareConsent = false
    @State private var share = false
    @State private var problem = ""
    @State private var showReply = false
    @State private var showTextBar = false
    @State private var commandDraft = ""
    @FocusState private var commandFocused: Bool
    @State private var inbox = ReplyInbox.shared
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var textSize
    @ScaledMetric private var orbSize = 172.0

    private let obsidianTop = Color(red: 0.025, green: 0.03, blue: 0.045)
    private let obsidianBottom = Color(red: 0.055, green: 0.065, blue: 0.095)
    private let amberMute = Color(red: 1.0, green: 0.62, blue: 0.08)
    private let iceTint = Color(red: 0.78, green: 0.90, blue: 1.0)

    private var isConnecting: Bool {
        reconnect != nil || (live.active && !live.connected)
    }

    private var statusDotColor: Color {
        if live.muted { return amberMute }
        if live.isWorking { return iceTint }
        if live.streaming { return Color(red: 0.30, green: 0.88, blue: 0.56) }
        if isConnecting { return Color.white.opacity(0.7) }
        return Color.white.opacity(0.28)
    }

    private var title: String {
        if reconnect != nil { return "Connecting" }
        if live.connected {
            if let issue = live.issue { return issue.title }
            if live.paused { return "Paused" }
            if live.muted && !live.isWorking && live.note == nil { return "Mic muted" }
            if live.isWorking { return "Working" }
            if live.isSpeaking { return "Speaking" }
            if live.quietInput { return "No sound" }
            if let note = live.note {
                switch note.kind {
                case .reply: return "Reply"
                case .done: return "Done"
                case .help: return "Needs help"
                case .progress: return "Working"
                }
            }
            return live.audioReady ? "Listening" : "Connecting"
        }
        if live.active { return "Connecting" }
        if !account.signedIn { return "Opal" }
        return canStart ? "Ready" : "Pair iPhone"
    }

    private var subtitle: String {
        if reconnect != nil { return "Hold upright while connecting." }
        if let issue = live.issue { return issue.hint }
        if live.active {
            if !live.liveCaption.isEmpty && !live.paused { return live.liveCaption }
            return live.quietInput || live.paused ? live.message : (live.note?.text ?? live.message)
        }
        if !account.signedIn { return "Voice and visual control with your own Gemini API key." }
        return canStart
            ? "Tap below to start Gemini 4 Live in the Dynamic Island."
            : (ProbeModel.hasEmbeddedTunnel
                ? "Connect screen and touch controls once."
                : "Enable Clash Mi loopback and pair this iPhone once.")
    }

    private var actionTitle: String {
        if reconnect != nil { return "Cancel" }
        if live.active { return "Stop" }
        if !account.signedIn { return "Connect Gemini Key" }
        return canStart ? "Start session" : "Set up iPhone"
    }

    private func handleShortcut() {
        guard phase == .active, SkydiveLaunch.shared.consume() else { return }
        guard !live.active, reconnect == nil, !setup, !apiKeySheet,
              !share, !inbox.presented else { return }
        if settings {
            settings = false
            problem = "Settings closed. Tap Start session when ready."
            return
        }
        account.restoreIfNeeded()
        beginSharing()
    }

    private func beginSharing() {
        if !account.signedIn { apiKeySheet = true }
        else if !canStart { setup = true }
        else if shareConsent { startSession() }
        else { share = true }
    }

    private func submitTextCommand() {
        let draft = commandDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !draft.isEmpty else { return }
        live.sendTextCommand(draft)
        commandDraft = ""
        commandFocused = false
        withAnimation(.spring(duration: 0.28, bounce: 0.15)) {
            showTextBar = false
        }
    }

    private func startSession() {
        guard reconnect == nil, !live.active, account.signedIn else { return }
        problem = ""
        let tap = ProcessInfo.processInfo.systemUptime
        reconnect = Task { @MainActor in
            defer { reconnect = nil }
            do {
                guard !Task.isCancelled else { return }
                let meter = Task { await account.usage() }
                do { try await model.restorePhone() }
                catch { meter.cancel(); throw error }
                guard !Task.isCancelled, phase == .active, !model.backgrounded, account.signedIn else {
                    meter.cancel()
                    if !model.closing { await model.stop() }
                    return
                }
                live.start(model, account, meter: meter, tappedAt: tap)
            } catch {
                guard !Task.isCancelled else { return }
                switch error as? GlideReconnectError {
                case .pairing, .choose: setup = true
                case .tunnel: problem = "Opal couldn’t start its local VPN. Pause other VPNs and retry."
                case .network:
                    problem = ProbeModel.hasEmbeddedTunnel
                        ? "Check Wi-Fi and Opal’s Local Network permission."
                        : "Turn on Clash Mi (loopback.yaml), keep Wi-Fi active, and retry."
                case .portrait: problem = "Hold your iPhone upright and tap Start again."
                case .busy: problem = "Phone control is busy. Try again in a moment."
                default:
                    switch model.lastFailure {
                    case .needsPairing, .corruptPairingRecord, .peerAuthenticationFailed:
                        problem = "Couldn’t verify pairing. Open Settings → Phone control to pair again."
                    case .developerModeDisabled: problem = "Turn on Developer Mode in iPhone Settings."
                    case .deviceLocked: problem = "Unlock this iPhone and try again."
                    default:
                        problem = ProbeModel.hasEmbeddedTunnel
                            ? "Couldn’t reach this iPhone. Check Wi-Fi and retry."
                            : "Couldn’t reach this iPhone. Ensure Clash Mi is Connected and Wi-Fi is on."
                    }
                }
            }
        }
    }

    var body: some View {
        GeometryReader { geo in
            let compact = geo.size.height < 690 || textSize >= .xxLarge
            let content = VStack(spacing: 0) {
                // Floating minimalist Liquid Glass Top Bar
                HStack {
                    if account.signedIn {
                        Button { inbox.open() } label: {
                            ZStack(alignment: .topTrailing) {
                                Image(systemName: "bubble.left.and.text.bubble.right")
                                    .font(.system(size: 16, weight: .medium))
                                    .foregroundStyle(.white.opacity(0.9))
                                if !inbox.items.isEmpty {
                                    Circle()
                                        .fill(iceTint)
                                        .frame(width: 6, height: 6)
                                        .offset(x: 4, y: -3)
                                }
                            }
                            .frame(width: 44, height: 44)
                            .opalGlassPill(tint: Color.white.opacity(0.04))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Replies")
                        .disabled(reconnect != nil)
                    } else {
                        Color.clear.frame(width: 44, height: 44)
                    }

                    Spacer()

                    // Centered Opal Liquid Glass Brand Pill
                    HStack(spacing: 8) {
                        SkydiveEmblem(
                            size: 20,
                            compact: true,
                            turns: live.inputs,
                            muted: live.muted
                        )
                        Text("Opal")
                            .font(.system(size: 16, weight: .semibold, design: .rounded))
                            .foregroundStyle(.white)
                        Circle()
                            .fill(statusDotColor)
                            .frame(width: 6, height: 6)
                    }
                    .padding(.horizontal, 14)
                    .frame(height: 36)
                    .opalGlassPill(tint: Color.white.opacity(0.05))

                    Spacer()

                    Button { settings = true } label: {
                        Image(systemName: "gearshape")
                            .font(.system(size: 16, weight: .medium))
                            .foregroundStyle(.white.opacity(0.9))
                            .frame(width: 44, height: 44)
                            .opalGlassPill(tint: Color.white.opacity(0.04))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Settings")
                    .disabled(live.active || reconnect != nil)
                }
                .padding(.top, compact ? 12 : 16)

                Spacer(minLength: compact ? 16 : 36)

                // Hero Liquid Glass Opal Lens Orb
                let d = min(orbSize, geo.size.width * 0.48, geo.size.height * (compact ? 0.17 : 0.25))
                SkydiveBloom(
                    size: d,
                    listening: live.streaming && !live.muted,
                    visible: !setup && !settings && !share && !apiKeySheet,
                    speaking: live.isSpeaking,
                    working: live.isWorking,
                    muted: live.muted,
                    connecting: isConnecting,
                    audioLevel: live.audioLevel
                )
                .scaleEffect(reduceMotion ? 1 : (live.streaming && !live.muted ? 1.04 : (isConnecting ? 0.96 : 1)))
                .animation(reduceMotion ? nil : .spring(duration: 0.45, bounce: 0.18), value: live.streaming && !live.muted)
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.24), value: isConnecting)

                // Minimalist Status Title
                Text(title)
                    .font(.system(size: 32, weight: .semibold, design: .rounded))
                    .tracking(-0.7)
                    .foregroundStyle(.white)
                    .padding(.top, compact ? 16 : 28)
                    .contentTransition(.opacity)
                    .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: title)

                // Crisp Subtitle or Live Caption Pill
                if live.connected && !live.liveCaption.isEmpty && !live.paused {
                    Text(verbatim: live.liveCaption)
                        .font(.subheadline)
                        .lineSpacing(3)
                        .lineLimit(3)
                        .foregroundStyle(.white.opacity(0.88))
                        .privacySensitive()
                        .padding(.horizontal, 18)
                        .padding(.vertical, 12)
                        .frame(maxWidth: 332)
                        .opalGlassCard(cornerRadius: 22)
                        .padding(.top, 14)
                        .transition(.opacity.combined(with: .scale(scale: 0.97)))
                } else {
                    Text(verbatim: subtitle)
                        .lineLimit(live.note == nil ? 2 : 3)
                        .privacySensitive(live.note != nil)
                        .contentTransition(.opacity)
                        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: subtitle)
                        .font(.subheadline)
                        .lineSpacing(3)
                        .foregroundStyle(.white.opacity(0.62))
                        .frame(maxWidth: 300)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 8)
                }

                if live.note != nil && !live.quietInput {
                    Button("Read full reply") {
                        if let saved = inbox.items.first, saved.note == live.note { inbox.open(saved.id) }
                        else { showReply = true }
                    }
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(iceTint)
                    .padding(.top, 8)
                }

                // Active Session Floating Liquid Glass Control Dock
                if live.connected {
                    VStack(spacing: 12) {
                        if showTextBar {
                            HStack(spacing: 8) {
                                TextField("Command Opal silently…", text: $commandDraft)
                                    .textInputAutocapitalization(.sentences)
                                    .submitLabel(.send)
                                    .focused($commandFocused)
                                    .onSubmit { submitTextCommand() }
                                    .foregroundStyle(.white)
                                    .font(.subheadline)
                                    .padding(.leading, 16)
                                Button { submitTextCommand() } label: {
                                    Image(systemName: "arrow.up")
                                        .font(.system(size: 14, weight: .bold))
                                        .foregroundStyle(Color(red: 0.04, green: 0.05, blue: 0.08))
                                        .frame(width: 34, height: 34)
                                        .background(.white, in: Circle())
                                }
                                .buttonStyle(.plain)
                                .disabled(commandDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                                .padding(5)
                            }
                            .frame(maxWidth: 340, minHeight: 44)
                            .opalGlassPill(tint: Color.white.opacity(0.06), borderOpacity: 0.30)
                            .transition(.opacity.combined(with: .move(edge: .bottom)))
                        }

                        HStack(spacing: 8) {
                            Button {
                                live.toggleMute()
                            } label: {
                                Label(
                                    live.muted ? "Muted" : "Mute",
                                    systemImage: live.muted ? "mic.slash.fill" : "mic.fill"
                                )
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(live.muted ? Color.black : Color.white)
                                .padding(.horizontal, 18)
                                .frame(height: 44)
                                .background(
                                    live.muted ? amberMute : Color.white.opacity(0.10),
                                    in: Capsule(style: .continuous)
                                )
                            }
                            .buttonStyle(.plain)

                            Button {
                                if live.paused { live.resumeFromButton(model) } else { live.pause() }
                            } label: {
                                Label(
                                    live.needsUnmute ? "Unmute" : (live.paused ? "Resume" : "Pause"),
                                    systemImage: live.paused ? "play.fill" : "pause.fill"
                                )
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(.white)
                                .padding(.horizontal, 18)
                                .frame(height: 44)
                                .background(Color.white.opacity(0.08), in: Capsule(style: .continuous))
                            }
                            .buttonStyle(.plain)

                            Button {
                                withAnimation(.spring(duration: 0.28, bounce: 0.16)) {
                                    showTextBar.toggle()
                                }
                                if showTextBar { commandFocused = true }
                            } label: {
                                Image(systemName: showTextBar ? "xmark" : "keyboard")
                                    .font(.system(size: 15, weight: .semibold))
                                    .foregroundStyle(showTextBar ? Color.black : Color.white)
                                    .frame(width: 44, height: 44)
                                    .background(
                                        showTextBar ? Color.white : Color.white.opacity(0.08),
                                        in: Circle()
                                    )
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Type silent command")
                        }
                        .padding(6)
                        .opalGlassPill(tint: Color.white.opacity(0.04), borderOpacity: 0.22)
                    }
                    .padding(.top, 22)
                }

                // Error Message Pill
                if !live.active && reconnect == nil {
                    if !problem.isEmpty {
                        Text(problem)
                            .font(.footnote.weight(.medium))
                            .foregroundStyle(Color(red: 1.0, green: 0.48, blue: 0.46))
                            .padding(.horizontal, 16)
                            .padding(.vertical, 10)
                            .opalGlassCard(cornerRadius: 18)
                            .padding(.top, 16)
                    } else if !live.message.isEmpty && account.signedIn {
                        Text(live.message)
                            .font(.footnote)
                            .foregroundStyle(.white.opacity(0.62))
                            .padding(.top, 14)
                    }
                }

                Spacer(minLength: compact ? 16 : 36)

                // Quiet Voice + Speed Mode Pill (1-tap voice switch when idle & ready)
                if !live.active && account.signedIn && canStart && reconnect == nil {
                    Button {
                        account.cycleVoice()
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "waveform.circle")
                                .font(.footnote.weight(.semibold))
                                .foregroundStyle(iceTint)
                            Text(account.voiceName)
                                .font(.footnote.weight(.semibold))
                                .foregroundStyle(.white.opacity(0.88))
                            Text("·")
                                .foregroundStyle(.white.opacity(0.32))
                            Text(account.turboVision ? "Turbo" : "HD")
                                .font(.footnote.weight(.medium))
                                .foregroundStyle(.white.opacity(0.58))
                            if let ms = live.lastTurnMs {
                                Text("· \(ms) ms")
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(.white.opacity(0.42))
                            }
                        }
                        .padding(.horizontal, 16)
                        .frame(height: 34)
                        .opalGlassPill(tint: Color.white.opacity(0.04), borderOpacity: 0.18)
                    }
                    .buttonStyle(.plain)
                    .sensoryFeedback(.selection, trigger: account.voiceName)
                    .padding(.bottom, 14)
                }

                // Sculptural Rounded Liquid Glass Primary CTA
                Button {
                    if let reconnect { reconnect.cancel() }
                    else if live.active {
                        showTextBar = false
                        commandFocused = false
                        live.stop()
                    } else {
                        beginSharing()
                    }
                } label: {
                    HStack(spacing: 10) {
                        if live.active {
                            Image(systemName: "stop.fill").font(.subheadline)
                        } else if reconnect == nil && account.signedIn && canStart {
                            Image(systemName: "waveform").font(.system(size: 18, weight: .semibold))
                        } else if !account.signedIn {
                            Image(systemName: "key.fill").font(.subheadline)
                        }
                        Text(actionTitle)
                            .font(.system(size: 17, weight: .semibold, design: .rounded))
                    }
                    .foregroundStyle(live.active ? Color.white : Color(red: 0.04, green: 0.05, blue: 0.08))
                    .padding(.horizontal, 24)
                    .frame(maxWidth: .infinity, minHeight: 60)
                    .background {
                        Capsule(style: .continuous)
                            .fill(
                                live.active
                                    ? LinearGradient(
                                        colors: [Color(red: 0.88, green: 0.20, blue: 0.23), Color(red: 0.68, green: 0.10, blue: 0.14)],
                                        startPoint: .top,
                                        endPoint: .bottom
                                    )
                                    : LinearGradient(
                                        colors: [Color.white, Color(red: 0.87, green: 0.91, blue: 0.96)],
                                        startPoint: .top,
                                        endPoint: .bottom
                                    )
                            )
                            .overlay(
                                Capsule(style: .continuous)
                                    .strokeBorder(
                                        LinearGradient(
                                            colors: [Color.white.opacity(0.65), Color.white.opacity(0.12)],
                                            startPoint: .top,
                                            endPoint: .bottom
                                        ),
                                        lineWidth: 1
                                    )
                            )
                            .shadow(
                                color: (live.active ? Color.red : Color.white).opacity(live.active ? 0.24 : 0.14),
                                radius: 18,
                                y: 8
                            )
                    }
                    .contentShape(Capsule(style: .continuous))
                }
                .buttonStyle(.plain)
                .frame(maxWidth: 360)
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.22), value: live.active)

                Color.clear.frame(height: compact ? 14 : 26).accessibilityHidden(true)
            }
            .padding(.horizontal, 24)

            if textSize.isAccessibilitySize {
                ScrollView { content.frame(minHeight: geo.size.height) }
                    .scrollBounceBehavior(.basedOnSize)
            } else {
                content.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .multilineTextAlignment(.center)
        .tint(iceTint)
        .background(
            ZStack {
                LinearGradient(colors: [obsidianTop, obsidianBottom], startPoint: .top, endPoint: .bottom)
                RadialGradient(
                    colors: [Color.white.opacity(0.045), Color.clear],
                    center: .init(x: 0.5, y: 0.30),
                    startRadius: 20,
                    endRadius: 340
                )
            }
            .ignoresSafeArea()
        )
        .preferredColorScheme(.dark)
        .sensoryFeedback(.impact(weight: .light, intensity: 0.75), trigger: live.connected) { was, now in !was && now }
        .sensoryFeedback(.impact(weight: .medium, intensity: 0.85), trigger: live.connected) { was, now in was && !now }
        .onChange(of: live.note) { _, note in if note == nil { showReply = false } }
        .onChange(of: account.signedIn) { _, signedIn in
            if !signedIn { inbox.presented = false; inbox.clear() }
        }
        .sheet(isPresented: $inbox.presented) { ReplyHistory(live: live, inbox: inbox) }
        .sheet(isPresented: $showReply) {
            NavigationStack {
                ScrollView {
                    Text(verbatim: live.note?.text ?? "")
                        .privacySensitive()
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding()
                }
                .navigationTitle("Opal")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { Button("Done") { showReply = false } }
                .safeAreaInset(edge: .bottom) {
                    Button("Stop session", role: .destructive) { live.stop() }.padding()
                }
            }
            .presentationDetents([.medium, .large])
            .preferredColorScheme(.dark)
        }
        .sheet(isPresented: $settings) {
            OpalSettings(model: model, account: account, live: live, diagnostics: live.diagnostics)
                .onDisappear { if !account.signedIn { problem = "" } }
        }
        .sheet(isPresented: $setup) {
            NavigationStack {
                PhoneSetup(model: model)
            }
            .preferredColorScheme(.dark)
        }
        .sheet(isPresented: $apiKeySheet) {
            GeminiKeySheet(account: account)
        }
        .alert("Share screen and microphone?", isPresented: $share) {
            Button("Start listening") { shareConsent = true; startSession() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Opal streams your iPhone screen and microphone directly to Google Gemini using your own API key until you mute, pause, or stop.")
        }
        .onChange(of: SkydiveLaunch.shared.pending, initial: true) { _, _ in handleShortcut() }
        .onChange(of: phase) { _, phase in
            if phase == .background { reconnect?.cancel(); live.background(true) }
            if phase == .active { account.restoreIfNeeded(); live.background(false) }
            model.sceneChanged(isBackground: phase == .background, streamingAudio: live.streaming)
            if phase == .active { handleShortcut() }
        }
    }
}

// MARK: - Gemini API Key Sheet

private struct GeminiKeySheet: View {
    let account: GlideAccount
    @Environment(\.dismiss) private var dismiss
    @State private var keyInput = ""
    @State private var errorText = ""
    @State private var validating = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    SecureField("AIzaSy…", text: $keyInput)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    Button {
                        if let clip = UIPasteboard.general.string?.trimmingCharacters(in: .whitespacesAndNewlines), !clip.isEmpty {
                            keyInput = clip
                            errorText = ""
                        }
                    } label: {
                        Label("Paste from Clipboard", systemImage: "doc.on.clipboard")
                    }
                } header: {
                    Text("Google Gemini API Key")
                } footer: {
                    Text("Stored exclusively in your iPhone Keychain. Opal connects directly to Google Gemini 4 Live + Helium with zero middleman servers and zero subscription.")
                }

                if !errorText.isEmpty {
                    Section {
                        Text(errorText).foregroundStyle(.red).font(.subheadline)
                    }
                }

                Section {
                    Button {
                        validateAndSave()
                    } label: {
                        HStack {
                            Spacer()
                            if validating {
                                ProgressView()
                            } else {
                                Text("Verify & Save Key").font(.headline)
                            }
                            Spacer()
                        }
                    }
                    .disabled(validating || keyInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }

                Section {
                    Link(destination: URL(string: "https://aistudio.google.com/apikey")!) {
                        Label("Get a Gemini API key in Google AI Studio", systemImage: "arrow.up.right.square")
                    }
                }
            }
            .navigationTitle("Connect Gemini")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }.disabled(validating)
                }
            }
        }
        .preferredColorScheme(.dark)
    }

    private func validateAndSave() {
        validating = true
        errorText = ""
        let candidate = keyInput
        Task {
            defer { validating = false }
            do {
                try await account.saveAndValidate(apiKey: candidate)
                dismiss()
            } catch {
                errorText = error.localizedDescription
            }
        }
    }
}

// MARK: - Settings

private struct OpalSettings: View {
    let model: ProbeModel
    let account: GlideAccount
    let live: GlideLive
    let diagnostics: GlideDiagnostics
    @Environment(\.dismiss) private var dismiss
    @AppStorage("opal.shareConsent.v1") private var consent = false
    @AppStorage("launch.disabled") private var launchDisabled = false
    @AppStorage("launch.alarmRoutine") private var alarmRoutine = false
    @State private var checkingPhone = false
    @State private var screenCheck = ""
    @State private var confirmRemoveKey = false
    @State private var showKeySheet = false
    @State private var logoutError = false
    @State private var destination: Destination?

    private enum Destination: String, Identifiable {
        case phone, usage
        var id: String { rawValue }
    }

    private func runPhoneCheck() async {
        defer { checkingPhone = false }
        screenCheck = "Checking screen capture…"
        do {
            try await model.restorePhone()
            try Task.checkCancellation()
            screenCheck = "Screen capture is working."
        } catch {
            screenCheck = ProbeModel.hasEmbeddedTunnel
                ? "Couldn’t connect. Check Phone control and try again."
                : "Couldn’t connect. Ensure Clash Mi (loopback.yaml) is Connected."
        }
        if !model.closing && (model.hasSession || model.connecting) { await model.stop() }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Gemini 4 Engine") {
                    Button { showKeySheet = true } label: {
                        LabeledContent("API Key", value: account.maskedKey)
                    }
                    Picker("Voice", selection: Binding(get: { account.voiceName }, set: { account.voiceName = $0 })) {
                        ForEach(GlideAccount.availableVoices, id: \.self) { v in
                            Text(v).tag(v)
                        }
                    }
                    Toggle("Spoken voice replies", isOn: Binding(get: { account.spokenReplies }, set: { account.spokenReplies = $0 }))
                    Toggle("Turbo Vision (540px · faster)", isOn: Binding(get: { account.turboVision }, set: { account.turboVision = $0 }))
                    LabeledContent("Live model", value: account.liveModel.replacingOccurrences(of: "models/", with: ""))
                    LabeledContent("Visual executor", value: account.executorModel)
                    if let ms = live.lastTurnMs {
                        LabeledContent("Last response latency", value: "\(ms) ms")
                    }
                }

                Section {
                    Button { destination = .phone } label: {
                        Label("Phone control", systemImage: "iphone")
                    }
                    LabeledContent("Loopback route", value: ProbeModel.hasEmbeddedTunnel ? "Embedded VPN" : "Clash Mi (loopback.yaml)")
                    if !ProbeModel.hasEmbeddedTunnel {
                        Button {
                            if let url = URL(string: "clashmi://"), UIApplication.shared.canOpenURL(url) {
                                UIApplication.shared.open(url)
                            } else if let store = URL(string: "https://apps.apple.com/app/clash-mi/id6744321968") {
                                UIApplication.shared.open(store)
                            }
                        } label: {
                            Label("Open Clash Mi", systemImage: "network")
                        }
                    }
                    NavigationLink {
                        Form {
                            Section("Set up the Action Button") {
                                Text("1. Open iPhone Settings and choose Action Button.")
                                Text("2. Swipe to Shortcut, then tap Choose a Shortcut.")
                                Text("3. Search for Start Opal and select it.")
                            }
                            Section {
                                Text("Press and hold the Action Button to launch Opal and start a Gemini 4 Live session immediately.")
                            }
                        }.navigationTitle("Action Button")
                    } label: {
                        Label("Action Button", systemImage: "button.vertical.left.press")
                    }
                    NavigationLink { MicrophoneCheck() } label: {
                        Label("Test microphone", systemImage: "mic")
                    }
                    Button { destination = .usage } label: {
                        Label("Usage & history", systemImage: "chart.bar")
                    }
                }

                Section {
                    Toggle("Open apps directly", isOn: Binding(get: { !launchDisabled }, set: { launchDisabled = !$0 }))
                    if !launchDisabled { Toggle("Use my alarm shortcut", isOn: $alarmRoutine) }
                } footer: {
                    Text("Clock, Spotify, Maps, YouTube, WhatsApp, and URLs open directly without Spotlight.")
                }

                ReplyPreferences()

                Section {
                    Button { checkingPhone = true } label: {
                        HStack {
                            Label("Test phone control", systemImage: "checkmark.circle")
                            Spacer()
                            if checkingPhone { ProgressView() }
                        }
                    }
                    if !screenCheck.isEmpty {
                        Label(screenCheck, systemImage: "iphone").font(.subheadline)
                    }
                } footer: {
                    Text("Tests local screen capture without starting a Gemini session.")
                }

                if account.signedIn {
                    if consent {
                        Section {
                            Button("Ask before sharing next time") { consent = false }
                        }
                    }
                    Section {
                        Button("Remove Gemini API Key", role: .destructive) { confirmRemoveKey = true }
                    }
                }

                Section {
                    let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "2.0.0"
                    let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "200"
                    LabeledContent("Opal for iOS", value: "\(version) (build \(build))")
                } footer: {
                    Text("Open-source (Apache-2.0). Built with credits to skydive-ios (@JuanQuenga), cell-use (@Raynan00), idevice (@jkcoxson), DeviceHub (@JaviSoto), and DeskDive (@lymvista).")
                }
            }
            .disabled(checkingPhone)
            .interactiveDismissDisabled(checkingPhone)
            .task(id: checkingPhone) { if checkingPhone { await runPhoneCheck() } }
            .navigationTitle("Settings")
            .toolbar { Button("Done") { dismiss() }.disabled(checkingPhone) }
            .sheet(isPresented: $showKeySheet) { GeminiKeySheet(account: account) }
            .sheet(item: $destination) { item in
                switch item {
                case .phone: NavigationStack { PhoneSetup(model: model) }.preferredColorScheme(.dark)
                case .usage: RunDetails(diagnostics: diagnostics, account: account)
                }
            }
            .confirmationDialog("Remove saved Gemini API Key?", isPresented: $confirmRemoveKey, titleVisibility: .visible) {
                Button("Remove key", role: .destructive) {
                    do { try account.logout(); consent = false; dismiss() }
                    catch { logoutError = true }
                }
            }
            .alert("Couldn’t remove key", isPresented: $logoutError) {
                Button("OK", role: .cancel) {}
            } message: { Text("Unlock your iPhone and try again.") }
        }
        .preferredColorScheme(.dark)
        .multilineTextAlignment(.leading)
    }
}

// MARK: - Run Details

private struct RunDetails: View {
    let diagnostics: GlideDiagnostics
    let account: GlideAccount
    @State private var history: [GlideReport] = []
    @State private var selected = 0
    @State private var confirmDelete = false
    @Environment(\.dismiss) private var dismiss
    @State private var failed = false

    private func label(_ index: Int) -> String {
        let stamp = history[index].startedAt?.formatted(date: .abbreviated, time: .standard) ?? "Earlier run"
        return index == 0 ? "Latest · " + stamp : stamp
    }

    var body: some View {
        NavigationStack {
            List {
                Section("Backend") {
                    LabeledContent("Engine", value: "Gemini 4 Live + Helium")
                    LabeledContent("API Key", value: account.maskedKey)
                }
                if history.indices.contains(selected) {
                    let run = history[selected]
                    Section("Session history") {
                        Picker("Run", selection: $selected) {
                            ForEach(history.indices, id: \.self) { i in Text(label(i)).tag(i) }
                        }.pickerStyle(.navigationLink)
                        if let build = run.build { LabeledContent("Build", value: build) }
                        LabeledContent("Actions delivered", value: String(run.accepted))
                        LabeledContent("Commands declined", value: String(run.declined))
                        LabeledContent("Duration", value: "\(run.durationMs / 1000) s")
                        LabeledContent("Screen frames per second", value: String(format: "%.1f", run.fps))
                        LabeledContent("End reason", value: run.end?.rawValue ?? "Completed")
                    }
                    Section("Timeline · newest first") {
                        if run.omitted > 0 { Text("\(run.omitted) earlier events omitted") }
                        ForEach(run.actions.indices.reversed(), id: \.self) { i in
                            RunEventRow(action: run.actions[i])
                        }
                    }
                    Section {
                        Button("Delete history", role: .destructive) { confirmDelete = true }
                            .confirmationDialog("Delete all local session reports?", isPresented: $confirmDelete, titleVisibility: .visible) {
                                Button("Delete all reports", role: .destructive) {
                                    do { try diagnostics.delete(); dismiss() } catch { failed = true }
                                }
                            }
                        if failed { Text("Couldn’t delete the report.") }
                    } footer: {
                        Text("The last 20 runs stay locally on this iPhone. Reports contain timing only — never screenshots, audio, or replies.")
                    }
                } else {
                    Text("No report yet. Your next live session will save a report here.")
                }
            }
            .navigationTitle("Usage & history")
            .task { history = diagnostics.history() }
            .toolbar { Button("Done") { dismiss() } }
        }
        .preferredColorScheme(.dark)
    }
}

private struct RunEventRow: View {
    let action: GlideReport.Action
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(action.notice?.rawValue.capitalized ?? action.kind.rawValue.capitalized)
                    .font(.subheadline.weight(.medium))
                if let scroll = action.scroll { Text(scroll.rawValue).font(.caption) }
                Spacer()
                Text(String(format: "%.2f s", Double(action.atMs) / 1000)).monospacedDigit()
            }
            if action.notice == nil {
                Text("\(action.result.rawValue) · \(action.durationMs) ms")
            }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }
}
