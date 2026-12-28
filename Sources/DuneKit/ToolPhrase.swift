import CoreFoundation
import Foundation

/// What a bot is doing this moment, in a few words, to follow a bot's name or a face on a status
/// row: the verb of the tool in lower case and its subject made short. A path is its file name,
/// an address its site, a command its program and arguments without the `cd … &&` in front or the
/// folders, and any subject is cut at `subjectLimit` characters.
public enum ToolPhrase {
    /// The longest subject kept whole; longer ones end in "…" (the row cuts what still doesn't fit).
    public static let subjectLimit = 36

    /// Tools whose subject reads badly after the verb: their own words, nothing after.
    private static let plain: [String: String] = [
        "image_generate": "making an image", "video_generate": "making a video", "text_to_speech": "recording audio",
        "vision_analyze": "looking at an image", "video_analyze": "watching a video", "browser_click": "clicking in the browser",
        "browser_scroll": "scrolling the page", "browser_snapshot": "looking at the page", "browser_back": "going back a page",
        "browser_press": "pressing a key", "browser_vision": "looking at the page", "browser_console": "reading the console",
        "browser_get_images": "looking at the page's images", "cronjob_manage": "updating a scheduled job",
        "execute_code": "running code", "process_manage": "checking a background task", "read_terminal": "reading the terminal",
        "close_terminal": "closing the terminal", "memory": "updating memory", "todo_list": "updating tasks", "todo": "updating tasks",
        "skills_list": "looking through skills", "session_search": "searching past chats", "clarify": "asking you something",
        "x_search": "searching X",
        "notify_message": "showing a notification", "slack_notification": "showing a Slack alert",
        "notification_card": "showing a notification", "alert_card": "showing an alert",
        "notify_alert": "showing an alert", "show_notification": "showing a notification",
        "email_notification": "showing an email alert", "calendar_alert": "showing a calendar alert",
        "event_notification": "showing an event alert", "github_notification": "showing a GitHub alert",
        "incident_alert": "showing an incident alert",
    ]

    /// Tool names as the harness drivers spell them, folded onto the canonical names above.
    private static let aliases: [String: String] = [
        "bash": "terminal", "shell": "terminal", "command": "terminal", "run_shell": "terminal",
        "read": "read_file", "Read": "read_file", "read_file": "read_file", "view_file": "read_file",
        "write": "write_file", "Write": "write_file", "write_file": "write_file", "create_file": "write_file",
        "edit": "patch", "Edit": "patch", "patch": "patch", "apply_patch": "patch", "str_replace": "patch",
        "grep": "search_files", "Grep": "search_files", "glob": "search_files", "Glob": "search_files",
        "search_files": "search_files", "find_files": "search_files", "ripgrep": "search_files",
        "websearch": "web_search", "WebSearch": "web_search", "web_search": "web_search",
        "webfetch": "web_extract", "WebFetch": "web_extract", "web_extract": "web_extract", "fetch": "web_extract",
        "execute": "execute_code", "code_interpreter": "execute_code",
        "task": "delegate_task", "Task": "delegate_task", "delegate_task": "delegate_task",
    ]

    private static let verbs: [String: String] = [
        "web_search": "searching the web", "web_extract": "reading", "browser_navigate": "opening",
        "browser_type": "typing", "read_file": "reading", "write_file": "writing", "patch": "editing",
        "search_files": "searching files", "terminal": "running", "execute_code": "running code",
        "image_generate": "generating an image", "video_generate": "generating a video",
        "text_to_speech": "generating speech", "vision_analyze": "looking at the image",
        "session_search": "searching past sessions", "skill_view": "reading skill", "skills_list": "listing skills",
        "skill_manage": "updating skill", "delegate_task": "handing off", "cronjob_manage": "scheduling",
        "clarify": "asking", "memory": "updating memory", "todo_list": "updating tasks", "todo": "updating tasks",
        "message_agent": "messaging", "tool_describe": "checking tool instructions",
    ]

    private static let noPreview: Set<String> = ["skills_list", "session_search", "memory", "todo_list", "tool_describe"]
    private static let forConnector: Set<String> = ["web_search", "search_files"]
    private static let primary: [String: String] = [
        "terminal": "command", "web_search": "query", "web_extract": "urls", "read_file": "path", "write_file": "path",
        "patch": "path", "search_files": "pattern", "browser_navigate": "url", "browser_type": "text",
        "image_generate": "prompt", "text_to_speech": "text", "vision_analyze": "question", "skill_view": "name",
        "skills_list": "category", "cronjob_manage": "action", "execute_code": "code", "browser_exec": "code",
        "delegate_task": "goal", "skill_manage": "name", "message_agent": "target",
    ]
    private static let fallbackKeys = ["query", "text", "command", "path", "file", "file_path", "filepath",
                                       "name", "prompt", "code", "goal", "url", "pattern"]
    private static let pathTools: Set<String> = ["read_file", "write_file", "patch"]
    private static let urlTools: Set<String> = ["browser_navigate", "web_extract"]

    /// Fold a provider/tool name onto the same canonical spelling the phrase table uses, so the
    /// activity word and the status phrase classify "Read", "functions.Read", "bash" and the rest
    /// identically instead of maintaining two unrelated lists.
    public static func canonicalName(_ name: String) -> String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let unwrapped = trimmed.hasPrefix("functions.") ? String(trimmed.dropFirst("functions.".count)) : trimmed
        return aliases[unwrapped] ?? aliases[unwrapped.lowercased()] ?? unwrapped
    }

    /// "running npm test", "reading package.json", "searching the web for swift actors" (no capital,
    /// no ellipsis). `input` is the tool call's arguments as JSON text (may be cut short or empty).
    public static func phrase(name: String, input: String = "") -> String {
        var args = arguments(input)
        if args.isEmpty {
            // Not JSON (a host's short preview, or a call still streaming in): keep the raw words
            // under a private key so a command or a subject can still be read from them.
            let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { args["__raw"] = trimmed }
        }
        return phrase(name: name, args: args)
    }

    /// The same phrase with its first letter capitalised, for a row that stands on its own.
    public static func capitalizedPhrase(name: String, input: String = "") -> String {
        let words = phrase(name: name, input: input)
        return words.prefix(1).uppercased() + words.dropFirst()
    }

    /// Capitalise the first letter of an already-built phrase.
    public static func capitalized(_ phrase: String) -> String {
        phrase.prefix(1).uppercased() + phrase.dropFirst()
    }

    private static func phrase(name: String, args: [String: Any]) -> String {
        var tool = name.hasPrefix("functions.") ? String(name.dropFirst("functions.".count)) : name
        if let inner = unwrap(tool, args: args) { return phrase(name: inner.name, args: inner.args) }
        if tool == "tool_call", let calls = args["calls"] as? [Any], calls.count > 1 {
            return "running \(calls.count) tools"
        }
        tool = aliases[tool] ?? tool
        if let words = plain[tool] { return words }
        switch tool {
        case "terminal":
            let command = (string(args["command"]) ?? string(args["__raw"])).map { Self.command(redact($0)) } ?? ""
            return command.isEmpty ? "running a command" : "running " + short(command)
        case "delegate_task":
            if let tasks = args["tasks"] as? [Any], tasks.count > 1 { return "handing off \(tasks.count) tasks" }
            if let tasks = args["tasks"] as? [Any], let first = tasks.first as? [String: Any],
               let goal = string(first["goal"]) { return "handing off " + short(oneLine(goal)) }
            if let goal = string(args["goal"]) { return "handing off " + short(oneLine(goal)) }
            return "handing off a task"
        case "message_agent":
            let target = (string(args["target"]) ?? "").trimmingCharacters(in: CharacterSet(charactersIn: "@ "))
            return target.isEmpty ? "messaging another bot" : "messaging " + short(target)
        case "browser_navigate", "web_extract":
            let preview = Self.preview(tool, args)
            let host = preview.split(separator: "/").first.map(String.init) ?? ""
            let verb = tool == "web_extract" ? "reading " : "opening "
            if host.isEmpty { return tool == "web_extract" ? "reading a page" : "opening a page" }
            return verb + short(host)
        default:
            break
        }
        if let words = mcp(tool, args: args) { return words }
        guard let verb = verbs[tool] else {
            return "using " + short(humanName(tool))
        }
        let subject = noPreview.contains(tool) ? "" : Self.preview(tool, args)
        guard !subject.isEmpty else { return verb }
        return verb + (forConnector.contains(tool) ? " for " : " ") + short(subject)
    }

    /// The arguments as a dictionary: JSON object text when it parses, otherwise a tolerant scan
    /// for the common keys (a cut-short call still names its file or command).
    static func arguments(_ input: String) -> [String: Any] {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return [:] }
        if let data = text.data(using: .utf8),
           let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            return object
        }
        // Tolerant scan: key: "value" or key = value pairs, unescaped.
        var out: [String: Any] = [:]
        for key in ["command", "path", "file_path", "filepath", "file", "query", "url", "pattern", "name", "goal"] {
            if let range = text.range(of: "\"\(key)\"") {
                let rest = text[range.upperBound...]
                if let colon = rest.firstIndex(of: ":"), let quote = rest[colon...].firstIndex(of: "\"") {
                    let after = rest[rest.index(after: quote)...]
                    let value: String
                    if let end = after.firstIndex(of: "\"") {
                        value = String(after[..<end])
                    } else {
                        // The call is still streaming in: the value runs to the cut.
                        value = String(after).trimmingCharacters(in: CharacterSet(charactersIn: "}\" \n\t"))
                    }
                    if !value.isEmpty { out[key] = value }
                }
            }
        }
        return out
    }

    /// A command as a few words: its first line, without leading `cd <dir> &&`, `VAR=value` and
    /// `env`, each word that is a path as its last part. `sudo` stays, once, in front.
    public static func command(_ raw: String) -> String {
        let first = raw.split(separator: "\n", omittingEmptySubsequences: true).first.map(String.init) ?? ""
        var line = first.trimmingCharacters(in: .whitespaces)
        let steps = line.components(separatedBy: "&&").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        if let real = steps.first(where: { !$0.hasPrefix("cd ") && $0 != "cd" }) { line = real }
        var words = line.split(separator: " ", omittingEmptySubsequences: true).map(String.init)
        var root: [String] = []
        while let head = words.first, head == "sudo" || head == "env" || (head.contains("=") && !head.hasPrefix("-")) {
            if words.removeFirst() == "sudo" { root = ["sudo"] }
        }
        words = root + words
        words = words.map { word in
            guard word.contains("/"), !word.contains("://") else { return word }
            let trimmed = word.hasSuffix("/") ? String(word.dropLast()) : word
            return trimmed.split(separator: "/").last.map(String.init) ?? word
        }
        return words.joined(separator: " ")
    }

    /// The gateway's `tool_call` wrapper: the call inside it, when it holds exactly one.
    static func unwrap(_ tool: String, args: [String: Any]) -> (name: String, args: [String: Any])? {
        guard tool == "tool_call" else { return nil }
        var entry: [String: Any]?
        if let calls = args["calls"] {
            switch calls {
            case let list as [Any]:
                entry = list.count == 1 ? list[0] as? [String: Any] : nil
            case let one as [String: Any]:
                entry = one
            case let text as String:
                let parsed = arguments(text)
                entry = parsed.isEmpty ? nil : parsed
            default:
                entry = nil
            }
        } else {
            entry = args
        }
        guard let entry, let name = (entry["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !name.isEmpty, name != "tool_call" else { return nil }
        var inner = entry["arguments"] as? [String: Any] ?? [:]
        if inner.isEmpty, let text = entry["arguments"] as? String { inner = arguments(text) }
        return (name, inner)
    }

    private static func mcp(_ tool: String, args: [String: Any]) -> String? {
        guard tool.hasPrefix("mcp_") else { return nil }
        let words = humanName(tool).split(separator: " ").map(String.init)
        guard let server = words.first?.lowercased() else { return nil }
        var rest = Array(words.dropFirst())
        if rest.first?.lowercased() == server { rest.removeFirst() }
        let plainWords = rest.map { $0 == $0.uppercased() ? $0.lowercased() : $0 }.joined(separator: " ")
        return "using " + short(plainWords.isEmpty ? server : server + " " + plainWords)
    }

    /// "mcp__linear__search_issues" → "linear search issues".
    static func humanName(_ tool: String) -> String {
        var name = tool
        if name.hasPrefix("mcp__") { name = String(name.dropFirst(5)) } else if name.hasPrefix("mcp_") { name = String(name.dropFirst(4)) }
        return name.replacingOccurrences(of: "__", with: " ").replacingOccurrences(of: "_", with: " ")
            .split(separator: " ").joined(separator: " ")
    }

    public static func short(_ text: String) -> String {
        let one = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard one.count > subjectLimit else { return one }
        return String(one.prefix(subjectLimit - 1)).trimmingCharacters(in: .whitespaces) + "…"
    }

    /// Mask anything token-ish so a status row never shows a password or a key.
    static func redact(_ text: String) -> String {
        var out = text
        let patterns = [
            #"(?i)(bearer\s+)[A-Za-z0-9._\-]{8,}"#,
            #"(?i)((?:token|secret|password|passwd|api[_-]?key|pass)\s*[=:]\s*)[^\s'"]+"#,
        ]
        for pattern in patterns {
            guard let regex = try? NSRegularExpression(pattern: pattern) else { continue }
            let range = NSRange(out.startIndex..., in: out)
            out = regex.stringByReplacingMatches(in: out, options: [], range: range, withTemplate: "$1***")
        }
        return out
    }

    private static func string(_ value: Any?) -> String? {
        switch value {
        case let text as String: return text
        case let number as NSNumber:
            if CFGetTypeID(number) == CFBooleanGetTypeID() { return number.boolValue ? "true" : "false" }
            return number.stringValue
        default: return nil
        }
    }

    private static func oneLine(_ value: String) -> String {
        value.split(whereSeparator: { $0.isWhitespace || $0.isNewline }).joined(separator: " ")
    }

    private static func basename(_ path: String) -> String {
        var p = path.replacingOccurrences(of: "\\", with: "/")
        while p.hasSuffix("/") { p.removeLast() }
        return p.split(separator: "/").last.map(String.init) ?? path
    }

    private static func bareURL(_ url: String) -> String {
        var u = url
        if let range = u.range(of: #"^https?://(?:www\.)?"#, options: [.regularExpression, .caseInsensitive]) {
            u.removeSubrange(range)
        }
        if u.hasSuffix("/") { u.removeLast() }
        return u
    }

    static func preview(_ tool: String, _ args: [String: Any]) -> String {
        if tool == "delegate_task", let tasks = args["tasks"] as? [Any], !tasks.isEmpty {
            if tasks.count == 1, let first = tasks[0] as? [String: Any], let goal = string(first["goal"]) {
                return oneLine(goal)
            }
            return "\(tasks.count) tasks"
        }
        let wanted = primary[tool].flatMap { args[$0] != nil ? $0 : nil }
            ?? fallbackKeys.first(where: { args[$0] != nil })
        guard let key = wanted else {
            return string(args["__raw"]).map { oneLine(redact($0)) } ?? ""
        }
        var value = args[key]
        if let items = value as? [Any] {
            guard let first = items.first else { return "" }
            value = first
        }
        guard let raw = string(value) else { return "" }
        let text = oneLine(raw)
        if pathTools.contains(tool) { return basename(text) }
        if urlTools.contains(tool) { return bareURL(text) }
        return text
    }
}
