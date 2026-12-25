import Foundation

/// Task links: the app's own `loft://task/<id>`, and the web app's `…/tasks/<id>` (the forms the backend
/// recognises in a message, #116).
public enum TaskLink {
    public static func url(_ id: String) -> URL { URL(string: "loft://task/\(id)")! }

    /// The task a link points to, or nil.
    public static func id(from url: URL) -> String? {
        if url.scheme == "loft", url.host == "task" {
            let id = url.pathComponents.dropFirst().first ?? ""
            return id.isEmpty ? nil : id.lowercased()
        }
        let parts = url.pathComponents
        if let i = parts.lastIndex(of: "tasks"), i + 1 < parts.count, !parts[i + 1].isEmpty { return parts[i + 1].lowercased() }
        return nil
    }
}

/// Loft issue links (#798): `/issues/<id>`, the issue's page in Loft, relative or as a full Loft URL ending in it.
/// A GitHub issue link (`/<owner>/<repo>/issues/<n>`), or one on another host, is not one. Mirrors the web's
/// `issueLinks.ts`.
public enum IssueLink {
    /// Hosts that mean this Loft whichever device reads the link: the web chat points them at its own host.
    static let loopback: Set<String> = ["localhost", "127.0.0.1", "0.0.0.0", "::1", "[::1]"]

    /// The Loft issue a link points to, or nil: a relative link, or a full one on `loftHost` (the connected Loft) or a
    /// loopback host. Loft issue ids are UUIDs the backend stores lowercase, so the id is lowercased, as on the web
    /// and in `TaskLink`: a capitalised one still finds its issue.
    public static func id(from url: URL, loftHost: String?) -> String? {
        if url.scheme != nil || url.host != nil {
            guard url.scheme == "http" || url.scheme == "https", let host = url.host()?.lowercased(),
                  loopback.contains(host) || host == loftHost?.lowercased() else { return nil }
        }
        let parts = url.pathComponents.filter { $0 != "/" }
        guard parts.count == 2, parts[0] == "issues", !parts[1].isEmpty else { return nil }
        return parts[1].lowercased()
    }

    /// Fenced code blocks and inline code: their links render as plain code, so they get no card.
    private static let code = #"(?:^|\n) {0,3}(`{3,}|~{3,})[^\n]*[\s\S]*?(?:\n {0,3}\1[`~]*[ \t]*(?=\n|$)|$)|(`+)[^`]*?\2"#

    /// The Loft issues a message's text links to, in order and once each: markdown link targets (with or without a
    /// title) and bare URLs, outside code. A link target has no brackets and at most 2048 characters, so a flood of `](` with no `)`
    /// stays linear instead of hanging (each scan stops at the next `](`).
    public static func ids(in text: String, loftHost: String?) -> [String] {
        let pattern = #"\]\(([^()\[\]\s]{1,2048})(?:\s+"[^"]*")?\)|(https?://[^\s)\]>]+)"#
        guard let re = try? NSRegularExpression(pattern: pattern), let codeRe = try? NSRegularExpression(pattern: code) else { return [] }
        let text = codeRe.stringByReplacingMatches(in: text, range: NSRange(text.startIndex..., in: text), withTemplate: " ")
        var ids: [String] = []
        for m in re.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            let r = m.range(at: 1).location != NSNotFound ? m.range(at: 1) : m.range(at: 2)
            guard let range = Range(r, in: text) else { continue }
            var link = String(text[range])
            // A bare URL ends before trailing punctuation, as GFM autolinks do: "see http://…/issues/t1." links t1.
            if m.range(at: 1).location == NSNotFound { while let c = link.last, ".,;:!?'\"".contains(c) { link.removeLast() } }
            guard let url = URL(string: link),
                  let id = id(from: url, loftHost: loftHost), !ids.contains(id) else { continue }
            ids.append(id)
        }
        return ids
    }
}
