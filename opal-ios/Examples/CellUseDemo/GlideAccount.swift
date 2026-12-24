import Foundation
import Security

struct GlideError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

struct GeminiKeyVault {
    private var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: (Bundle.main.bundleIdentifier ?? "ch.opalbridge.opal") + ".gemini",
            kSecAttrAccount as String: "api_key",
        ]
    }

    func read() -> String? {
        var q = query
        q[kSecReturnData as String] = true
        var item: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &item) == errSecSuccess,
              let data = item as? Data,
              let key = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !key.isEmpty else { return nil }
        return key
    }

    func write(_ apiKey: String) throws {
        let clean = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { throw GlideError("Enter a valid Gemini API key.") }
        let data = Data(clean.utf8)
        let attributes: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        ]
        var status = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query.merging(attributes) { _, v in v } as CFDictionary, nil)
        }
        guard status == errSecSuccess else {
            throw GlideError("Unlock your iPhone to save your Gemini API key in Keychain.")
        }
    }

    func clear() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw GlideError("Couldn’t remove the saved API key. Unlock your iPhone and try again.")
        }
    }
}

/// Manages Opal's Gemini API Key in the iOS Keychain plus voice, speed, and model preferences.
/// Keeps the `GlideAccount` symbol name for compatibility with diagnostics and settings.
@MainActor @Observable final class GlideAccount {
    static let availableVoices = ["Aoede", "Puck", "Kore", "Fenrir", "Charon"]
    static let defaultLiveModel = "models/gemini-4-live"
    static let defaultExecutorModel = "gemini-4-helium"

    private let http = URLSession(configuration: .ephemeral)
    private let vault = GeminiKeyVault()
    private var storedKey: String? = GeminiKeyVault().read()

    private(set) var busy = false
    var signedIn: Bool { !(storedKey ?? "").isEmpty }
    var apiKey: String? { storedKey }

    var maskedKey: String {
        guard let key = storedKey, key.count >= 8 else { return "Not configured" }
        return "\(key.prefix(4))••••••\(key.suffix(4))"
    }

    var liveModel: String {
        get { UserDefaults.standard.string(forKey: "opal.liveModel") ?? Self.defaultLiveModel }
        set { UserDefaults.standard.set(newValue.trimmingCharacters(in: .whitespacesAndNewlines), forKey: "opal.liveModel") }
    }

    var executorModel: String {
        get { UserDefaults.standard.string(forKey: "opal.executorModel") ?? Self.defaultExecutorModel }
        set { UserDefaults.standard.set(newValue.trimmingCharacters(in: .whitespacesAndNewlines), forKey: "opal.executorModel") }
    }

    var voiceName: String {
        get { UserDefaults.standard.string(forKey: "opal.voiceName") ?? "Aoede" }
        set { UserDefaults.standard.set(newValue, forKey: "opal.voiceName") }
    }

    var spokenReplies: Bool {
        get { UserDefaults.standard.object(forKey: "opal.spokenReplies") as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: "opal.spokenReplies") }
    }

    /// Turbo Vision (540px JPEG, q=0.66) is ~2x faster per visual step while staying razor-sharp on iPhone UI.
    /// Turn off for HD Vision (720px, q=0.74) when reading tiny dense text.
    var turboVision: Bool {
        get { UserDefaults.standard.object(forKey: "opal.turboVision") as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: "opal.turboVision") }
    }

    var visionMaxWidth: Int { turboVision ? 540 : 720 }
    var visionQuality: CGFloat { turboVision ? 0.66 : 0.74 }

    func cycleVoice() {
        let list = Self.availableVoices
        guard let idx = list.firstIndex(of: voiceName) else {
            voiceName = list[0]
            return
        }
        voiceName = list[(idx + 1) % list.count]
    }

    func restoreIfNeeded() {
        if storedKey == nil && !busy {
            storedKey = vault.read()
        }
    }

    func saveAndValidate(apiKey raw: String) async throws {
        let candidate = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard candidate.count >= 16 else {
            throw GlideError("That doesn’t look like a valid Gemini API key.")
        }
        guard !busy else { return }
        busy = true
        defer { busy = false }

        guard let url = URL(string: "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1") else {
            throw GlideError("Invalid Gemini endpoint.")
        }
        var request = URLRequest(url: url, timeoutInterval: 15)
        request.httpMethod = "GET"
        request.setValue(candidate, forHTTPHeaderField: "x-goog-api-key")
        let (_, response) = try await http.data(for: request)
        try Task.checkCancellation()
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200 else {
            if status == 400 || status == 401 || status == 403 {
                throw GlideError("Gemini rejected this API key (HTTP \(status)). Check your key in Google AI Studio.")
            }
            throw GlideError("Could not reach Google Gemini API (HTTP \(status)). Check your internet connection.")
        }
        try vault.write(candidate)
        storedKey = candidate
    }

    func logout() throws {
        try vault.clear()
        storedKey = nil
    }

    func usage() async -> AccountUsage? {
        nil
    }
}
