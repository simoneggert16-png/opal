import DeviceHubClient
import DeviceHubCore
import DeviceHubMedia
import NetworkExtension
import SwiftUI
import UIKit

struct PhoneSetup: View {
    @Bindable var model: ProbeModel
    @Environment(\.dismiss) private var dismiss
    @AppStorage("glide.connectedOnce") private var returning = false
    @State private var stage: Stage = .welcome
    @State private var work: Task<Void, Never>?
    @State private var issue = ""
    @State private var openSettings = false
    @State private var retryPair = false
    @State private var tools = false

    private var hasEmbeddedTunnel: Bool { ProbeModel.hasEmbeddedTunnel }

    enum Stage {
        case welcome, starting, pair, pairing, choose, finding, ready, failed
        var progress: Int {
            switch self {
            case .welcome, .starting: 1
            case .pair, .pairing: 2
            default: 3
            }
        }
    }

    private var busy: Bool { [.starting, .pairing, .finding].contains(stage) }
    private var title: String {
        switch stage {
        case .welcome: returning ? "Reconnect your iPhone" : "Give Opal control"
        case .starting: "Setting up Opal"
        case .pair: "Pair this iPhone"
        case .pairing: model.pairingCode != nil ? "Your pairing code" : "Preparing your code"
        case .choose: "Which iPhone is this?"
        case .finding: "Checking your iPhone"
        case .ready: "You’re all set"
        case .failed: "Let’s try again"
        }
    }

    private var detail: String {
        switch stage {
        case .welcome:
            return returning
                ? "Opal will use your saved pairing. Keep your iPhone unlocked and Wi-Fi on."
                : "Opal needs a local loopback connection to see your screen and tap for you. Screen sharing with Gemini only runs during an active session."
        case .starting:
            return hasEmbeddedTunnel
                ? "Allow the requests from iOS. You may need to enter your iPhone passcode."
                : "Checking local network and Clash Mi loopback route…"
        case .pair:
            return "You’ll make a quick visit to Settings. Read the steps first so you know where to go."
        case .pairing:
            return model.pairingCode == nil
                ? "Stay here until your six-digit code appears."
                : "Remember these digits before switching to Settings. Only enter them on this iPhone."
        case .choose: return "Choose only the iPhone you’re holding."
        case .finding: return "Keep Wi-Fi on and hold your phone upright. Opal is checking screen and touch controls."
        case .ready: return "Your iPhone is connected. Gemini 4 Live only sees your screen when you start a session."
        case .failed: return issue
        }
    }

    private var symbol: String {
        switch stage {
        case .welcome, .starting: "lock.shield.fill"
        case .pair, .pairing: "gearshape.fill"
        case .ready: "checkmark"
        case .failed: "arrow.clockwise"
        default: "iphone"
        }
    }

    var body: some View {
        ScrollView {
            VStack(spacing: 20) {
                if stage != .ready && stage != .failed && !returning {
                    HStack(spacing: 6) {
                        ForEach(1...3, id: \.self) { i in
                            Capsule(style: .continuous)
                                .fill(i <= stage.progress ? Color.white : Color.white.opacity(0.16))
                                .frame(height: 4)
                        }
                    }
                    .frame(width: 112)
                    .accessibilityLabel("Step \(stage.progress) of 3")
                }
                Image(systemName: symbol)
                    .font(.system(size: 32, weight: .medium))
                    .foregroundStyle(.white)
                    .frame(width: 84, height: 84)
                    .background(.ultraThinMaterial, in: Circle())
                    .overlay(Circle().fill(Color.white.opacity(0.05)))
                    .overlay(
                        Circle()
                            .strokeBorder(
                                LinearGradient(
                                    colors: [Color.white.opacity(0.32), Color.white.opacity(0.06), Color.white.opacity(0.16)],
                                    startPoint: .topLeading,
                                    endPoint: .bottomTrailing
                                ),
                                lineWidth: 1.2
                            )
                    )
                    .shadow(color: .black.opacity(0.45), radius: 18, y: 8)
                    .accessibilityHidden(true)
                VStack(spacing: 10) {
                    Text(title)
                        .font(.system(size: 28, weight: .semibold, design: .rounded))
                        .tracking(-0.6)
                        .accessibilityAddTraits(.isHeader)
                    Text(detail)
                        .font(.subheadline)
                        .foregroundStyle(.white.opacity(0.64))
                        .fixedSize(horizontal: false, vertical: true)
                }.multilineTextAlignment(.center)
                if busy && !(stage == .pairing && model.pairingCode != nil) { ProgressView().accessibilityLabel(title) }
                instructions
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 20)
            .frame(maxWidth: .infinity)
        }
        .background(
            LinearGradient(
                colors: [Color(red: 0.025, green: 0.03, blue: 0.045), Color(red: 0.055, green: 0.065, blue: 0.095)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea()
        )
        .preferredColorScheme(.dark)
        .safeAreaInset(edge: .bottom) {
            if !busy && stage != .choose {
                VStack(spacing: 12) { buttons }
                    .frame(maxWidth: .infinity)
                    .padding(.horizontal, 24)
                    .padding(.vertical, 12)
            }
        }
        .navigationTitle("Phone setup")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button(busy || stage == .choose ? "Cancel" : "Close") {
                    if busy || stage == .choose { disconnect() }
                    dismiss()
                }
            }
            if !busy && (model.hasSession || !model.devices.isEmpty || model.localConnection.status == .connected) {
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        if model.hasSession || model.agentRun != nil {
                            Button("Other controls", systemImage: "slider.horizontal.3") { tools = true }
                        }
                        if model.hasSession || model.localConnection.status == .connected {
                            Button("Disconnect", systemImage: "power", role: .destructive) { disconnect() }
                        }
                        if !model.devices.isEmpty {
                            Button("Pair again", systemImage: "arrow.clockwise") { begin(forcePair: true) }
                        }
                    } label: { Image(systemName: "ellipsis.circle") }
                        .accessibilityLabel("More options")
                }
            }
        }
        .interactiveDismissDisabled(busy)
        .onAppear {
            if model.phoneReady { stage = .ready }
            else if (!hasEmbeddedTunnel || model.localConnection.status == .connected) && model.initialized && !model.hasSession {
                if model.devices.isEmpty { stage = .pair }
                else if model.devices.count > 1 || (UserDefaults.standard.string(forKey: "glide.lastPhone").map { saved in
                    !model.devices.contains { $0.id.rawValue == saved }
                } ?? false) { stage = .choose }
            } else if model.agentRun != nil { tools = true }
        }
        .onChange(of: model.phoneReady) { _, ready in
            if stage == .ready && !ready && !tools { stage = .welcome }
        }
        .sheet(isPresented: $tools, onDismiss: { stage = model.phoneReady ? .ready : .welcome }) {
            NavigationStack {
                ScrollView { GlidePanel(model: model).padding() }
                    .navigationTitle("Other controls").navigationBarTitleDisplayMode(.inline)
                    .toolbar { Button("Done") { tools = false } }
            }
        }
    }

    @ViewBuilder private var instructions: some View {
        switch stage {
        case .welcome, .starting:
            VStack(spacing: 18) {
                item("network", "Local network", "Tap Allow so Opal can find and pair with this iPhone.")
                if hasEmbeddedTunnel {
                    item("shield", "Embedded local VPN", "Tap Allow to connect Opal’s local loopback tunnel. Regular internet traffic stays outside Opal.")
                } else {
                    item("shield", "Clash Mi Loopback (Free Apple ID)", "Keep Clash Mi OFF while pairing, then switch loopback.yaml ON right before returning to Opal.")
                    HStack(spacing: 10) {
                        Button {
                            if let url = URL(string: "clashmi://"), UIApplication.shared.canOpenURL(url) {
                                UIApplication.shared.open(url)
                            } else if let store = URL(string: "https://apps.apple.com/app/clash-mi/id6744321968") {
                                UIApplication.shared.open(store)
                            }
                        } label: {
                            Label("Open Clash Mi", systemImage: "network")
                                .font(.footnote.weight(.semibold))
                                .padding(.horizontal, 14)
                                .frame(height: 36)
                                .background(Color.white.opacity(0.10), in: Capsule(style: .continuous))
                        }
                        .buttonStyle(.plain)

                        Button {
                            if let url = URL(string: "clashmi://install-config?url=https%3A%2F%2Fraw.githubusercontent.com%2FStikDebug%2FStikDebug%2Frefs%2Fheads%2Fmain%2Floopback.yaml&name=loopback.yaml") {
                                UIApplication.shared.open(url)
                            }
                        } label: {
                            Label("Import profile", systemImage: "arrow.down.circle")
                                .font(.footnote.weight(.semibold))
                                .padding(.horizontal, 14)
                                .frame(height: 36)
                                .background(Color.white.opacity(0.10), in: Capsule(style: .continuous))
                        }
                        .buttonStyle(.plain)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }.card()
        case .pair, .pairing:
            if let code = model.pairingCode, stage == .pairing {
                Text(code)
                    .font(.system(size: 40, weight: .bold, design: .monospaced))
                    .tracking(4)
                    .minimumScaleFactor(0.65)
                    .lineLimit(1)
                    .foregroundStyle(.cyan)
                    .privacySensitive()
                    .card()
            }
            VStack(spacing: 18) {
                item("1.circle.fill", "Open Settings", "Go to Privacy & Security → Developer Mode.")
                item("2.circle.fill", "Tap Pair with Opal", "If asked, enter your iPhone passcode first.")
                item("3.circle.fill", "Enter Opal’s six digits", "Return to Opal right after pairing.")
            }.card()
            if stage == .pairing && model.pairingCode != nil {
                Button("Restart pairing") {
                    work?.cancel()
                    stage = .starting
                    work = Task {
                        await model.stop()
                        guard !Task.isCancelled else { return }
                        pair()
                    }
                }.buttonStyle(.bordered)
            }
        case .choose:
            ForEach(model.devices) { device in
                Button(device.name) { work = Task { await find(device) } }.buttonStyle(.bordered)
            }
        case .ready:
            VStack(spacing: 16) {
                item("checkmark.circle.fill", "Screen connected", "Opal can see this iPhone locally.")
                item("hand.tap.fill", "Touch controls ready", "Return to Opal anytime to mute, pause, or stop.")
            }.card()
        default: EmptyView()
        }
    }

    private func item(_ icon: String, _ name: String, _ body: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: icon).font(.title3).foregroundStyle(Color(red: 0.78, green: 0.90, blue: 1.0)).frame(width: 26)
            VStack(alignment: .leading, spacing: 4) {
                Text(name).font(.headline).foregroundStyle(.white)
                Text(body).font(.subheadline).foregroundStyle(.white.opacity(0.66)).fixedSize(horizontal: false, vertical: true)
            }
        }.frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private var buttons: some View {
        switch stage {
        case .welcome: primary(returning ? "Reconnect" : "Continue") { begin() }
        case .pair: primary("Start pairing") { pair() }
        case .ready: primary("Done") { dismiss() }
        case .failed:
            if openSettings { Button("Open Opal settings") { UIApplication.shared.open(URL(string: UIApplication.openSettingsURLString)!) } }
            primary(retryPair ? "Pair again" : "Try again") { begin(forcePair: retryPair) }
        default: EmptyView()
        }
    }

    private func primary(_ text: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(text)
                .font(.headline)
                .frame(maxWidth: .infinity, minHeight: 54)
                .foregroundStyle(Color(red: 0.04, green: 0.05, blue: 0.08))
                .background(.white, in: Capsule())
        }.disabled(model.closing)
    }

    private func disconnect() {
        work?.cancel()
        if hasEmbeddedTunnel { model.localConnection.disconnect() }
        stage = .welcome
        work = Task { await model.stop() }
    }

    private func begin(forcePair: Bool = false) {
        stage = .starting
        openSettings = false
        retryPair = false
        work = Task {
            if model.hasSession || model.agentRun != nil || model.initialized { await model.stop() }
            guard !Task.isCancelled else { return }
            if hasEmbeddedTunnel {
                do { try await model.localConnection.connect(displayName: "Opal") }
                catch {
                    if !Task.isCancelled { fail("Allow Opal to add a VPN configuration. If another VPN is active, pause it first.") }
                    return
                }
                guard !Task.isCancelled else { return }
            }
            await model.prepare()
            guard !Task.isCancelled else { return }
            guard model.initialized else {
                fail(hasEmbeddedTunnel
                    ? "Turn on Wi-Fi and allow Local Network in Opal’s settings."
                    : "Turn on Clash Mi (loopback.yaml), enable Wi-Fi, and allow Local Network in Opal’s settings.",
                     settings: true)
                return
            }
            model.startDiscovery()
            if forcePair || model.devices.isEmpty { stage = .pair }
            else if model.devices.count == 1 { await find(model.devices[0]) }
            else { stage = .choose }
        }
    }

    private func pair() {
        stage = .pairing
        guard model.canStart else { fail("Please wait a moment and try again.", pair: true); return }
        model.startPairing()
        work = Task {
            let start = Date()
            while model.pairing {
                let limit: TimeInterval = model.pairingCode == nil ? 20 : 120
                if Date().timeIntervalSince(start) > limit && !model.pairedNow {
                    await model.stop()
                    guard !Task.isCancelled else { return }
                    fail("Pairing timed out. Turn on Wi-Fi and start again for a fresh code.", pair: true)
                    return
                }
                do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
            }
            guard !Task.isCancelled else { return }
            guard model.pairedNow, let selected = model.justPairedDevice else {
                explain("Pairing didn’t finish. Start again, select Opal in Developer Mode, and enter the new code promptly.", pair: true)
                return
            }
            await find(selected)
        }
    }

    private func find(_ selected: DeviceSummary) async {
        stage = .finding
        while model.backgrounded {
            do { try await Task.sleep(for: .milliseconds(200)) } catch { return }
        }
        do {
            try await model.waitForPhone(selected)
            returning = true
            stage = .ready
            return
        } catch {
            guard !Task.isCancelled else { return }
        }
        if model.hasSession || model.connecting { await model.stop() }
        guard !Task.isCancelled else { return }
        explain(hasEmbeddedTunnel
            ? "Opal couldn’t reach this iPhone. Keep Wi-Fi on, unlock your phone, and check Local Network."
            : "Opal couldn’t reach this iPhone. Make sure Clash Mi is ON, Wi-Fi is active, and Local Network is allowed.",
                settings: true)
    }

    private func fail(_ text: String, settings: Bool = false, pair: Bool = false) {
        issue = text; openSettings = settings; retryPair = pair; stage = .failed
    }

    private func explain(_ fallback: String, settings: Bool = false, pair: Bool = false) {
        switch model.lastFailure {
        case .localNetworkDenied: fail("Turn on Local Network for Opal, then come back and try again.", settings: true)
        case .developerModeDisabled: fail("Open Settings → Privacy & Security → Developer Mode. Turn it on and restart your iPhone.")
        case .deviceLocked: fail("Unlock this iPhone and try again.")
        case .deviceBusy: fail("End any other phone control session, then try again.")
        case .developerImageUnavailable, .developerImageIncompatible:
            fail("Prepare developer services once via pymobiledevice3 (Windows) or Xcode (Mac), then try again.")
        case .needsPairing, .pairingTimedOut, .pairingRejected, .incorrectPairingCode, .corruptPairingRecord, .peerAuthenticationFailed:
            fail("Start pairing again. Select Opal in Developer Mode and enter the latest code.", pair: true)
        case .decoderFailed, .mediaStalled: fail("Hold this iPhone upright, unlock it, and try again.")
        default: fail(fallback, settings: settings, pair: pair)
        }
    }
}

private extension View {
    func card() -> some View {
        padding(20)
            .frame(maxWidth: .infinity)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 28, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 28, style: .continuous).fill(Color.white.opacity(0.035)))
            .overlay(
                RoundedRectangle(cornerRadius: 28, style: .continuous)
                    .strokeBorder(
                        LinearGradient(
                            colors: [Color.white.opacity(0.24), Color.white.opacity(0.04), Color.white.opacity(0.12)],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1
                    )
            )
    }
}
