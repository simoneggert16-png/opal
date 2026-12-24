import SwiftUI
import UniformTypeIdentifiers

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
    @State private var inbox = ReplyInbox.shared
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var textSize
    @ScaledMetric private var orbSize = 164.0

    private let accentCyan = Color(red: 0.44, green: 0.85, blue: 1.0)
    private let obsidianTop = Color(red: 0.04, green: 0.05, blue: 0.08)
    private let obsidianBottom = Color(red: 0.07, green: 0.09, blue: 0.14)
    private let amberMute = Color(red: 1.0, green: 0.62, blue: 0.04)

    private var title: String {
        if reconnect != nil { return "Getting ready…" }
        if live.connected {
            if let issue = live.issue { return issue.title }
            if live.paused { return "Paused" }
            if live.muted && live.note == nil { return "Mic muted" }
            if live.quietInput { return "No sound detected" }
            if let note = live.note {
                switch note.kind {
                case .reply: return "Reply"
                case .done: return "Done"
                case .help: return "Needs help"
                case .progress: return "Working"
                }
            }
            return live.audioReady ? "Listening" : "Connecting…"
        }
        if live.active { return "Connecting…" }
        if !account.signedIn { return "Opal for iPhone" }
        return canStart ? "Ready to control?" : "Connect this iPhone"
    }

    private var subtitle: String {
        if reconnect != nil { return "Keep your iPhone upright while Opal connects." }
        if let issue = live.issue { return issue.hint }
        if live.active { return live.quietInput || live.paused ? live.message : live.note?.text ?? live.message }
        if !account.signedIn { return "Control your iPhone by voice with your own Gemini API key — \$0 subscription." }
        return canStart
            ? "Starts Gemini 4 Live voice + Helium visual control in the Dynamic Island."
            : (ProbeModel.hasEmbeddedTunnel
                ? "Set up screen sharing and touch control once."
                : "Enable LocalDevVPN (free on App Store) and pair this iPhone once.")
    }

    private var actionTitle: String {
        if reconnect != nil { return "Cancel" }
        if live.active { return "Stop session" }
        if !account.signedIn { return "Add Gemini API Key" }
        return canStart ? "Start session" : "Set up phone control"
    }

    private func handleShortcut() {
        guard phase == .active, SkydiveLaunch.shared.consume() else { return }
        guard !live.active, reconnect == nil, !setup, !apiKeySheet,
              !share, !inbox.presented else { return }
        if settings {
            settings = false
            problem = "Settings closed. Tap Start session when you’re ready."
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
                case .tunnel: problem = "Opal couldn’t start its local VPN. Check for another active VPN and try again."
                case .network:
                    problem = ProbeModel.hasEmbeddedTunnel
                        ? "Check Wi-Fi and Opal’s Local Network permission, then try again."
                        : "Make sure LocalDevVPN is switched ON, Wi-Fi is active, and Local Network is allowed."
                case .portrait: problem = "Hold your iPhone upright and tap Start again."
                case .busy: problem = "Phone control is busy. Try again in a moment."
                default:
                    switch model.lastFailure {
                    case .needsPairing, .corruptPairingRecord, .peerAuthenticationFailed:
                        problem = "Opal couldn’t verify your pairing. Open Settings → Phone control to pair again."
                    case .developerModeDisabled: problem = "Turn on Developer Mode in iPhone Settings → Privacy & Security."
                    case .deviceLocked: problem = "Unlock this iPhone and try again."
                    default:
                        problem = ProbeModel.hasEmbeddedTunnel
                            ? "Opal couldn’t reach this iPhone. Check Wi-Fi and tap Start to retry."
                            : "Opal couldn’t reach this iPhone. Turn ON LocalDevVPN, check Wi-Fi, and tap Start."
                    }
                }
            }
        }
    }

    var body: some View {
        GeometryReader { geo in
            let compact = geo.size.height < 690 || textSize >= .xxLarge
            let content = VStack(spacing: 0) {
                HStack(spacing: 8) {
                    ZStack {
                        Circle()
                            .strokeBorder(
                                AngularGradient(
                                    colors: [.white, accentCyan, Color(red: 0.88, green: 0.76, blue: 1.0), .white],
                                    center: .center
                                ),
                                lineWidth: 1.8
                            )
                            .frame(width: 22, height: 22)
                        Circle().fill(.white).frame(width: 6, height: 6)
                    }
                    Text("Opal")
                }
                .font(.title2.bold())
                .foregroundStyle(.white)
                .padding(.top, compact ? 16 : 26)
                .frame(maxWidth: .infinity)
                .overlay(alignment: .topLeading) {
                    if account.signedIn {
                        Button { inbox.open() } label: {
                            Image(systemName: "bubble.left.and.text.bubble.right")
                                .font(.title3)
                                .foregroundStyle(.white.opacity(0.88))
                                .padding(12)
                        }
                        .accessibilityLabel("Replies")
                        .padding(.top, 14)
                        .disabled(reconnect != nil)
                    }
                }
                .overlay(alignment: .topTrailing) {
                    Button { settings = true } label: {
                        Image(systemName: "gearshape")
                            .font(.title3)
                            .foregroundStyle(.white.opacity(0.88))
                            .padding(12)
                    }
                    .accessibilityLabel("Settings")
                    .padding(.top, 14)
                    .disabled(live.active || reconnect != nil)
                }

                Spacer(minLength: compact ? 12 : 30)

                let d = min(orbSize, geo.size.width * 0.46, geo.size.height * (compact ? 0.15 : 0.25))
                SkydiveBloom(
                    size: d,
                    listening: live.streaming && !live.muted,
                    visible: !setup && !settings && !share && !apiKeySheet
                )
                .scaleEffect(reduceMotion ? 1 : (live.streaming && !live.muted ? 1.055 : (live.active || reconnect != nil ? 0.96 : 1)))
                .animation(reduceMotion ? nil : .spring(duration: 0.45, bounce: 0.19), value: live.streaming && !live.muted)
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.22), value: live.active || reconnect != nil)

                Text(title)
                    .font(.system(size: 30, weight: .bold))
                    .tracking(-0.8)
                    .foregroundStyle(.white)
                    .padding(.top, compact ? 16 : 36)
                    .contentTransition(.opacity)
                    .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: title)

                Text(verbatim: subtitle)
                    .lineLimit(live.note == nil ? nil : 3)
                    .privacySensitive(live.note != nil)
                    .contentTransition(.opacity)
                    .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: subtitle)
                    .font(.body)
                    .lineSpacing(3)
                    .foregroundStyle(.white.opacity(0.72))
                    .frame(maxWidth: 320)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 12)

                if live.note != nil && !live.quietInput {
                    Button("Read full message") {
                        if let saved = inbox.items.first, saved.note == live.note { inbox.open(saved.id) }
                        else { showReply = true }
                    }
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(accentCyan)
                    .padding(.top, 8)
                }

                if live.connected {
                    HStack(spacing: 12) {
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
                            .frame(minHeight: 44)
                            .background(
                                live.muted ? amberMute : Color.white.opacity(0.14),
                                in: Capsule()
                            )
                            .overlay(
                                Capsule().strokeBorder(.white.opacity(live.muted ? 0.55 : 0.24), lineWidth: 1)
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
                            .frame(minHeight: 44)
                            .background(Color.white.opacity(0.14), in: Capsule())
                            .overlay(Capsule().strokeBorder(.white.opacity(0.24), lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.top, 22)
                }

                if !live.active && reconnect == nil {
                    if !problem.isEmpty {
                        Text(problem)
                            .font(.subheadline)
                            .foregroundStyle(Color(red: 1.0, green: 0.42, blue: 0.42))
                            .padding(.top, 16)
                    } else if !live.message.isEmpty && account.signedIn {
                        Text(live.message)
                            .font(.subheadline)
                            .foregroundStyle(.white.opacity(0.65))
                            .padding(.top, 14)
                    }
                }

                Spacer(minLength: compact ? 16 : 36)

                Button {
                    if let reconnect { reconnect.cancel() }
                    else if live.active { live.stop() }
                    else { beginSharing() }
                } label: {
                    HStack(spacing: 10) {
                        if live.active {
                            Image(systemName: "stop.fill")
                        } else if reconnect == nil && account.signedIn && canStart {
                            Image(systemName: "waveform").font(.title3.weight(.semibold))
                        } else if !account.signedIn {
                            Image(systemName: "key.fill")
                        }
                        Text(actionTitle).font(.headline)
                    }
                    .foregroundStyle(live.active ? Color.white : Color(red: 0.04, green: 0.05, blue: 0.08))
                    .padding(.horizontal, 20)
                    .padding(.vertical, 15)
                    .frame(maxWidth: .infinity, minHeight: 58)
                    .background {
                        Capsule()
                            .fill(
                                live.active
                                    ? LinearGradient(
                                        colors: [Color(red: 0.92, green: 0.22, blue: 0.24), Color(red: 0.76, green: 0.11, blue: 0.16)],
                                        startPoint: .topLeading,
                                        endPoint: .bottomTrailing
                                    )
                                    : LinearGradient(
                                        colors: [.white, Color(red: 0.86, green: 0.94, blue: 1.0)],
                                        startPoint: .topLeading,
                                        endPoint: .bottomTrailing
                                    )
                            )
                            .overlay(Capsule().strokeBorder(.white.opacity(0.32), lineWidth: 1))
                            .shadow(color: (live.active ? Color.red : accentCyan).opacity(0.24), radius: 16, y: 8)
                    }
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .frame(maxWidth: 380)
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.24), value: live.active)

                if live.streaming {
                    Label(
                        live.muted ? "Mic muted · Opal keeps working" : "Gemini 4 Live + Helium active",
                        systemImage: live.muted ? "mic.slash.fill" : "dot.radiowaves.left.and.right"
                    )
                    .font(.footnote)
                    .foregroundStyle(live.muted ? amberMute : .white.opacity(0.68))
                    .padding(.top, 16)
                } else if !live.active && account.signedIn && canStart && reconnect == nil {
                    Text("Gemini 4 Live · Mute, pause, or stop anytime")
                        .font(.footnote)
                        .foregroundStyle(.white.opacity(0.56))
                        .padding(.top, 16)
                }

                Color.clear.frame(height: compact ? 12 : 28).accessibilityHidden(true)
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
        .tint(accentCyan)
        .background(
            LinearGradient(colors: [obsidianTop, obsidianBottom], startPoint: .top, endPoint: .bottom)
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
        }
        .sheet(isPresented: $settings) {
            OpalSettings(model: model, account: account, diagnostics: live.diagnostics)
                .onDisappear { if !account.signedIn { problem = "" } }
        }
        .sheet(isPresented: $setup) {
            NavigationStack {
                PhoneSetup(model: model)
            }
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
                    Text("Stored exclusively in your iPhone Keychain. Opal connects directly to Google Gemini 4 Live + Helium with zero middleman servers and zero \$100 subscription.")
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

private struct OpalSettings: View {
    let model: ProbeModel
    let account: GlideAccount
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
                : "Couldn’t connect. Ensure LocalDevVPN is ON and pairing is complete."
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
                    LabeledContent("Live model", value: account.liveModel.replacingOccurrences(of: "models/", with: ""))
                    LabeledContent("Visual executor", value: account.executorModel)
                }

                Section {
                    Button { destination = .phone } label: {
                        Label("Phone control", systemImage: "iphone")
                    }
                    LabeledContent("Tunnel mode", value: ProbeModel.hasEmbeddedTunnel ? "Embedded VPN" : "LocalDevVPN (Free Apple ID)")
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
                    Text("Clock, Spotify, and Apple Maps open instantly without Spotlight.")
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
                    let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "1.0.0"
                    let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "1"
                    LabeledContent("Opal for iOS", value: "\(version) (build \(build))")
                } footer: {
                    Text("Open-source (Apache-2.0). Built on skydive-ios (@JuanQuenga), cell-use (@Raynan00), idevice (@jkcoxson), DeviceHub (@JaviSoto), and DeskDive (@lymvista).")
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
                case .phone: NavigationStack { PhoneSetup(model: model) }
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
