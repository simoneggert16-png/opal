import CoreGraphics
import Foundation
import UIKit

/// Visual iPhone action produced by Gemini 4 Helium (`reasoning_effort = "none"`).
enum OpalPhoneAction: Sendable {
    case tap(x: Double, y: Double, finishOnSuccess: Bool)
    case swipe(fromX: Double, fromY: Double, toX: Double, toY: Double, duration: Double)
    case scroll(direction: String, amount: String)
    case typeText(text: String, submit: Bool)
    case pressHome
    case openSpotlight
    case launchApp(app: QuickLaunch)
    case openURL(url: String)
    case wait(ms: Int)
    case askHelp(question: String)
}

struct OpalHeliumTurn: Sendable {
    let actions: [(id: String, name: String, action: OpalPhoneAction)]
    let finalText: String?
    let assistantMessageJSON: Data
}

/// Ultra-fast sub-second visual executor powered by `gemini-4-helium` (`reasoning_effort = "none"`),
/// with persistent HTTP/2 keep-alive pooling, 0-ms TLS pre-warming, and 1-second grounded Google Search.
enum OpalHeliumExecutor {
    private static let endpoint = URL(string: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions")!

    /// Shared persistent HTTP/2 session so consecutive Helium steps pay 0 ms TLS handshake latency.
    private static let sharedSession: URLSession = {
        let cfg = URLSessionConfiguration.default
        cfg.httpMaximumConnectionsPerHost = 4
        cfg.timeoutIntervalForRequest = 20
        cfg.timeoutIntervalForResource = 35
        cfg.waitsForConnectivity = true
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        return URLSession(configuration: cfg)
    }()

    /// Pre-warms TCP + TLS + HTTP/2 connection to `generativelanguage.googleapis.com` in the background.
    static func warmup(apiKey: String) {
        guard !apiKey.isEmpty,
              let url = URL(string: "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1") else { return }
        Task.detached(priority: .utility) {
            var req = URLRequest(url: url, timeoutInterval: 8)
            req.httpMethod = "HEAD"
            req.setValue(apiKey, forHTTPHeaderField: "x-goog-api-key")
            _ = try? await sharedSession.data(for: req)
        }
    }

    static let systemPrompt = """
    You are Opal, an ultra-fast iPhone portrait UI agent (powered by Gemini 4 Helium).
    Each step shows the live portrait iPhone screenshot (`0..1000` normalized `box_2d: [ymin, xmin, ymax, xmax]`, or `0..1` normalized `x, y` from top-left).
    SPEED & ACCURACY RULES:
    1. APP SWITCHING & LEAVING OPAL:
       - If `App foreground outside Opal` is `false` (Opal itself is currently on screen), you MUST call `launch_app`, `open_url`, or `press_home()` FIRST before any `tap`, `swipe`, `scroll`, or `type_text`!
       - For Clock/Alarms, Spotify, or Apple Maps, ALWAYS call `launch_app(app="clock"|"spotify"|"maps")` (works from anywhere in 0.2s).
       - When `App foreground outside Opal` is `false` and the user wants YouTube, WhatsApp, Instagram, Notes, Calendar, Messages, or a website, call `open_url(url="youtube://"|"whatsapp://"|"instagram://"|"mobilenotes://"|"calshow://"|"sms://"|"https://...")` for an instant 0.15s jump!
       - Otherwise call `press_home()` then `open_spotlight()` (check Spotlight Suggestions before typing!).
    2. MULTI-ACTION BATCHING FOR SPEED:
       - When typing into a visible search bar or text field, emit `[tap(box_2d=...), type_text(text="...", submit=true)]` together in ONE turn so it runs in a single step!
       - Never batch a tap after an app switch or scroll — wait for the fresh screen first.
    3. TARGETING: Prefer `tap(box_2d=[ymin,xmin,ymax,xmax])` tightly bounding the exact button/switch/row/text field. Keep taps inside safe screen area (`y` between `60` and `945` in 0..1000).
    4. LISTS & SCROLLING: Use `scroll(direction="down"|"up", amount="small"|"medium"|"large")` (`small`=8%, `medium`=25%, `large`=64%).
    5. SAFETY & CLARIFICATION: NEVER delete voicemails/messages, send money/messages, or change ambiguous settings without confirmation — call `ask_help(question="...")` to expand the Dynamic Island with a crisp short question (<= 55 chars)!
    6. FAST COMPLETION: Set `finish_on_success: true` on the FINAL single action whenever no follow-up verification screenshot is needed (saves an entire roundtrip!). When visually done, reply in 1 crisp sentence matching the user's language with ZERO tool calls.
    """

    static func toolDefinitions() -> [[String: Any]] {
        [
            fn("tap", "Tap a visible iOS UI control. Provide box_2d [ymin,xmin,ymax,xmax] in 0..1000 OR normalized x,y in 0..1.", [
                "box_2d": ["type": "array", "items": ["type": "number"], "description": "[ymin, xmin, ymax, xmax] in 0..1000"],
                "x": ["type": "number", "description": "Normalized x in 0..1 (fallback if box_2d omitted)"],
                "y": ["type": "number", "description": "Normalized y in 0..1 (fallback if box_2d omitted)"],
                "finish_on_success": ["type": "boolean", "description": "Set true when this tap finishes the goal without needing another check"],
            ], required: []),
            fn("swipe", "Swipe or drag across the iPhone screen in normalized 0..1 coordinates.", [
                "from_x": ["type": "number"],
                "from_y": ["type": "number"],
                "to_x": ["type": "number"],
                "to_y": ["type": "number"],
                "duration_ms": ["type": "integer", "description": "Swipe duration in ms (180..550, default 260)"],
            ], required: ["from_x", "from_y", "to_x", "to_y"]),
            fn("scroll", "Scroll a vertical list or horizontal pager cleanly.", [
                "direction": ["type": "string", "enum": ["down", "up", "left", "right"]],
                "amount": ["type": "string", "enum": ["small", "medium", "large"]],
            ], required: ["direction"]),
            fn("type_text", "Type text into the currently focused iOS input field.", [
                "text": ["type": "string"],
                "submit": ["type": "boolean", "description": "Append newline/return after typing"],
            ], required: ["text"]),
            fn("press_home", "Press the iOS Home button / return to the Home Screen.", [:], required: []),
            fn("open_spotlight", "Swipe down on the iOS Home Screen to open Spotlight Search.", [:], required: []),
            fn("launch_app", "Directly launch Clock, Spotify, or Apple Maps in ~0.2s from anywhere.", [
                "app": ["type": "string", "enum": ["clock", "spotify", "maps"]],
            ], required: ["app"]),
            fn("open_url", "Instantly open a URL or app deep link (https://..., youtube://, whatsapp://, instagram://, mobilenotes://, calshow://, sms://) when Opal is foreground.", [
                "url": ["type": "string"],
            ], required: ["url"]),
            fn("wait", "Wait briefly for an animation or page load (150..1800 ms).", [
                "ms": ["type": "integer"],
            ], required: ["ms"]),
            fn("ask_help", "Stop acting and ask the user a crisp clarifying question on the Dynamic Island (<= 55 chars).", [
                "question": ["type": "string"],
            ], required: ["question"]),
        ]
    }

    private static func fn(_ name: String, _ description: String, _ properties: [String: Any], required: [String]) -> [String: Any] {
        [
            "type": "function",
            "function": [
                "name": name,
                "description": description,
                "parameters": [
                    "type": "object",
                    "properties": properties,
                    "required": required,
                ],
            ],
        ]
    }

    /// Encode a portrait iPhone `CGImage` to a crisp compact JPEG off the main thread.
    static func encodePortraitJPEG(_ cgImage: CGImage, maxWidth: Int = 540, quality: CGFloat = 0.66) async -> Data? {
        let rawWidth = cgImage.width
        let rawHeight = cgImage.height
        guard rawWidth > 0, rawHeight > 0 else { return nil }
        return await Task.detached(priority: .userInitiated) {
            let scale = min(1.0, Double(maxWidth) / Double(rawWidth))
            let dstW = max(2, Int((Double(rawWidth) * scale).rounded()) & ~1)
            let dstH = max(2, Int((Double(rawHeight) * scale).rounded()) & ~1)
            guard let ctx = CGContext(
                data: nil,
                width: dstW,
                height: dstH,
                bitsPerComponent: 8,
                bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
            ) else { return nil }
            ctx.interpolationQuality = .medium
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: dstW, height: dstH))
            guard let scaled = ctx.makeImage() else { return nil }
            return UIImage(cgImage: scaled).jpegData(compressionQuality: quality)
        }.value
    }

    /// Serializes a request payload on the caller's actor so only `Sendable` `Data` crosses isolation boundaries.
    static func makeRequestBody(messages: [[String: Any]], model: String) throws -> Data {
        let payload: [String: Any] = [
            "model": model,
            "reasoning_effort": "none",
            "temperature": 0.1,
            "max_tokens": 384,
            "tools": toolDefinitions(),
            "tool_choice": "auto",
            "messages": messages,
        ]
        return try JSONSerialization.data(withJSONObject: payload)
    }

    /// Sends one step of the conversation to `gemini-4-helium` (`reasoning_effort = "none"`).
    static func nextStep(
        requestBody: Data,
        apiKey: String
    ) async throws -> OpalHeliumTurn {
        var request = URLRequest(url: endpoint, timeoutInterval: 20)
        request.httpMethod = "POST"
        request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = requestBody

        let (data, response) = try await sharedSession.data(for: request)
        try Task.checkCancellation()
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200,
              let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let choices = root["choices"] as? [[String: Any]],
              let message = choices.first?["message"] as? [String: Any] else {
            let snippet = String(data: data.prefix(240), encoding: .utf8) ?? ""
            throw GlideError("Gemini Helium failed (HTTP \(status)): \(snippet)")
        }

        let assistantData = try JSONSerialization.data(withJSONObject: message)
        let text = (message["content"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        var parsedActions: [(String, String, OpalPhoneAction)] = []

        if let calls = message["tool_calls"] as? [[String: Any]] {
            for call in calls {
                let id = call["id"] as? String ?? UUID().uuidString
                let fnObj = call["function"] as? [String: Any] ?? [:]
                let name = fnObj["name"] as? String ?? ""
                let argString = fnObj["arguments"] as? String ?? "{}"
                let args = (try? JSONSerialization.jsonObject(with: Data(argString.utf8)) as? [String: Any]) ?? [:]
                if let action = parseAction(name: name, args: args) {
                    parsedActions.append((id, name, action))
                }
            }
        }
        return OpalHeliumTurn(
            actions: parsedActions,
            finalText: (text?.isEmpty == false) ? text : nil,
            assistantMessageJSON: assistantData
        )
    }

    private static func parseAction(name: String, args: [String: Any]) -> OpalPhoneAction? {
        func num(_ key: String) -> Double? {
            if let d = args[key] as? Double { return d }
            if let i = args[key] as? Int { return Double(i) }
            if let n = args[key] as? NSNumber { return n.doubleValue }
            return nil
        }
        switch name {
        case "tap":
            let finish = args["finish_on_success"] as? Bool ?? false
            if let box = args["box_2d"] as? [Any], box.count == 4 {
                let nums = box.compactMap { ($0 as? NSNumber)?.doubleValue }
                if nums.count == 4 {
                    let cy = ((nums[0] + nums[2]) * 0.5) / 1000.0
                    let cx = ((nums[1] + nums[3]) * 0.5) / 1000.0
                    return .tap(
                        x: min(0.98, max(0.02, cx)),
                        y: min(0.945, max(0.06, cy)),
                        finishOnSuccess: finish
                    )
                }
            }
            if let x = num("x"), let y = num("y") {
                let nx = x > 1.0 ? x / 1000.0 : x
                let ny = y > 1.0 ? y / 1000.0 : y
                return .tap(
                    x: min(0.98, max(0.02, nx)),
                    y: min(0.945, max(0.06, ny)),
                    finishOnSuccess: finish
                )
            }
            return nil
        case "swipe":
            guard let fx = num("from_x"), let fy = num("from_y"),
                  let tx = num("to_x"), let ty = num("to_y") else { return nil }
            let dur = min(0.75, max(0.16, (num("duration_ms") ?? 260.0) / 1000.0))
            return .swipe(
                fromX: fx > 1 ? fx / 1000 : fx,
                fromY: min(0.945, max(0.06, fy > 1 ? fy / 1000 : fy)),
                toX: tx > 1 ? tx / 1000 : tx,
                toY: min(0.945, max(0.06, ty > 1 ? ty / 1000 : ty)),
                duration: dur
            )
        case "scroll":
            let dir = (args["direction"] as? String ?? "down").lowercased()
            let amount = (args["amount"] as? String ?? "medium").lowercased()
            return .scroll(direction: dir, amount: amount)
        case "type_text":
            let text = args["text"] as? String ?? ""
            guard !text.isEmpty else { return nil }
            let submit = args["submit"] as? Bool ?? false
            return .typeText(text: text, submit: submit)
        case "press_home":
            return .pressHome
        case "open_spotlight":
            return .openSpotlight
        case "launch_app":
            switch (args["app"] as? String ?? "").lowercased() {
            case "clock": return .launchApp(app: .clock)
            case "spotify": return .launchApp(app: .spotify)
            case "maps": return .launchApp(app: .maps)
            default: return nil
            }
        case "open_url":
            let raw = (args["url"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            return raw.isEmpty ? nil : .openURL(url: raw)
        case "wait":
            let ms = Int(min(1800, max(120, num("ms") ?? 400)))
            return .wait(ms: ms)
        case "ask_help":
            let q = (args["question"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            return q.isEmpty ? nil : .askHelp(question: q)
        default:
            return nil
        }
    }

    /// Fast ~1s live Google Search grounding via Gemini 4 Helium for spoken Q&A.
    static func webSearch(query: String, apiKey: String, model: String = "gemini-4-helium") async throws -> String {
        guard let url = URL(string: "https://generativelanguage.googleapis.com/v1beta/models/\(model):generateContent") else {
            throw GlideError("Invalid Gemini search endpoint.")
        }
        let body: [String: Any] = [
            "contents": [
                [
                    "role": "user",
                    "parts": [["text": "Answer very concisely in 1-2 short natural sentences matching the query language: \(query)"]],
                ]
            ],
            "tools": [["google_search": [String: Any]()]],
        ]
        var request = URLRequest(url: url, timeoutInterval: 14)
        request.httpMethod = "POST"
        request.setValue(apiKey, forHTTPHeaderField: "x-goog-api-key")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await sharedSession.data(for: request)
        try Task.checkCancellation()
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200,
              let json = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let candidates = json["candidates"] as? [[String: Any]],
              let content = candidates.first?["content"] as? [String: Any],
              let parts = content["parts"] as? [[String: Any]] else {
            throw GlideError("Web search failed (HTTP \(status)).")
        }
        let joined = parts.compactMap { $0["text"] as? String }.joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines)
        return joined.isEmpty ? "No live results found." : joined
    }
}
