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
    case wait(ms: Int)
    case askHelp(question: String)
}

struct OpalHeliumTurn: Sendable {
    let actions: [(id: String, name: String, action: OpalPhoneAction)]
    let finalText: String?
    let assistantMessageJSON: Data
}

/// Fast sub-second visual executor powered by `gemini-4-helium` (`reasoning_effort = "none"`),
/// plus 1-second grounded Google Web Search for spoken Q&A without leaving the active iPhone app.
enum OpalHeliumExecutor {
    private static let endpoint = URL(string: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions")!

    static let systemPrompt = """
    You are Opal, an ultra-fast iPhone portrait UI agent (powered by Gemini 4 Helium).
    Each step shows the live portrait iPhone screenshot (`0..1000` normalized `box_2d: [ymin, xmin, ymax, xmax]`, or `0..1` normalized `x, y` from top-left).
    RULES:
    1. APP SWITCHING & LEAVING OPAL: If `App foreground outside Opal` is `false` (Opal itself is currently on screen), you MUST call `launch_app(app=...)` or `press_home()` FIRST before any `tap`, `swipe`, `scroll`, or `type_text`! For Spotify, Clock/Alarms, or Apple Maps, call `launch_app(app="spotify"|"clock"|"maps")` first. For any other app not currently visible, call `press_home()` then `open_spotlight()` (check Spotlight Suggestions before typing!).
    2. TARGETING: Prefer `tap(box_2d=[ymin,xmin,ymax,xmax])` tightly bounding the exact button/switch/row/text field. Keep taps inside safe screen area (`y` between `60` and `945` in 0..1000).
    3. LISTS & SCROLLING: Use `scroll(direction="down"|"up", amount="small"|"medium"|"large")` (`small`=8%, `medium`=25%, `large`=64%). After scrolling, wait for the fresh screenshot before tapping.
    4. TYPING & SEARCH: Batch `[tap(search_field), type_text(text="...", submit=true)]` cleanly when entering a query or message.
    5. SAFETY & CLARIFICATION: NEVER delete voicemails/messages, send money/messages, or change ambiguous settings without confirmation — call `ask_help(question="...")` to expand the Dynamic Island with a crisp short question (<= 55 chars, e.g. "Delete these 4 spam voicemails?")!
    6. COMPLETION: When the requested task is visually complete on screen, reply concisely in 1 short sentence (matching the user's language) with ZERO tool calls! Set `finish_on_success: true` on the last single-step action when no follow-up verification is needed.
    """

    static func toolDefinitions() -> [[String: Any]] {
        [
            fn("tap", "Tap a visible iOS UI control. Provide box_2d [ymin,xmin,ymax,xmax] in 0..1000 OR normalized x,y in 0..1.", [
                "box_2d": ["type": "array", "items": ["type": "number"], "description": "[ymin, xmin, ymax, xmax] in 0..1000"],
                "x": ["type": "number", "description": "Normalized x in 0..1 (fallback if box_2d omitted)"],
                "y": ["type": "number", "description": "Normalized y in 0..1 (fallback if box_2d omitted)"],
                "finish_on_success": ["type": "boolean", "description": "Set true if this single tap completes the entire goal"],
            ], required: []),
            fn("swipe", "Swipe or drag across the iPhone screen in normalized 0..1 coordinates.", [
                "from_x": ["type": "number"],
                "from_y": ["type": "number"],
                "to_x": ["type": "number"],
                "to_y": ["type": "number"],
                "duration_ms": ["type": "integer", "description": "Swipe duration in ms (220..600, default 320)"],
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
            fn("launch_app", "Directly launch a supported iOS app without Spotlight.", [
                "app": ["type": "string", "enum": ["clock", "spotify", "maps"]],
            ], required: ["app"]),
            fn("wait", "Wait briefly for an animation or page load (200..2000 ms).", [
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

    /// Encode a portrait iPhone `CGImage` to a crisp ~720px-wide JPEG off the main thread.
    static func encodePortraitJPEG(_ cgImage: CGImage, maxWidth: Int = 720, quality: CGFloat = 0.72) async -> Data? {
        let rawWidth = cgImage.width
        let rawHeight = cgImage.height
        guard rawWidth > 0, rawHeight > 0 else { return nil }
        return await Task.detached(priority: .userInitiated) {
            let scale = min(1.0, Double(maxWidth) / Double(rawWidth))
            let dstW = max(1, Int((Double(rawWidth) * scale).rounded()) & ~1)
            let dstH = max(1, Int((Double(rawHeight) * scale).rounded()) & ~1)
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
            "max_tokens": 512,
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
        var request = URLRequest(url: endpoint, timeoutInterval: 25)
        request.httpMethod = "POST"
        request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = requestBody

        let (data, response) = try await URLSession.shared.data(for: request)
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
            let dur = min(0.8, max(0.18, (num("duration_ms") ?? 320.0) / 1000.0))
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
        case "wait":
            let ms = Int(min(2000, max(150, num("ms") ?? 500)))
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
        var request = URLRequest(url: url, timeoutInterval: 15)
        request.httpMethod = "POST"
        request.setValue(apiKey, forHTTPHeaderField: "x-goog-api-key")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await URLSession.shared.data(for: request)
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
