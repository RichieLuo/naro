import SwiftUI
import UIKit

struct ChatMarkdown: View, Equatable {
    @ScaledMetric(relativeTo: .body) private var proseSpacing = 7.0
    @Environment(\.conversationSwipeTapGuard) private var swipeTapGuard

    let text: String
    var links: [String: String] = [:]
    var highlight: String? = nil
    var isStreaming = false
    var onFile: ((String) -> Void)? = nil

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.text == rhs.text && lhs.links == rhs.links && lhs.highlight == rhs.highlight && lhs.isStreaming == rhs.isStreaming
    }

    var body: some View {
        let blocks = ChatMarkdownCache.renderedBlocks(text: text, links: links, highlight: highlight, isStreaming: isStreaming)
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                switch block {
                case .paragraph(let attributed):
                    Text(attributed)
                        .lineSpacing(proseSpacing)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                case .heading(let level, let attributed):
                    Text(attributed)
                        .font(level == 1 ? .title2.bold() : level == 2 ? .title3.bold() : .headline)
                        .textSelection(.enabled)
                        .accessibilityAddTraits(.isHeader)
                case .quote(let attributed):
                    HStack(alignment: .top, spacing: 10) {
                        RoundedRectangle(cornerRadius: 2)
                            .fill(Color.secondary.opacity(0.35))
                            .frame(width: 3)
                        Text(attributed)
                            .foregroundStyle(.secondary)
                            .lineSpacing(proseSpacing)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                case .list(let bullets):
                    VStack(alignment: .leading, spacing: 5) {
                        ForEach(Array(bullets.enumerated()), id: \.offset) { _, bullet in
                            HStack(alignment: .firstTextBaseline, spacing: 7) {
                                if let symbol = bullet.symbol {
                                    Image(systemName: symbol)
                                        .font(.subheadline)
                                        .foregroundStyle(Color.accentColor)
                                } else {
                                    Text(bullet.marker)
                                        .foregroundStyle(.secondary)
                                }
                                Text(bullet.text)
                                    .lineSpacing(proseSpacing)
                                    .textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.leading, CGFloat(min(bullet.indent, 6)) * 9)
                        }
                    }
                case .code(let language, let code):
                    ChatCodeBlock(code: code, syntax: language, highlight: highlight, isStreaming: isStreaming)
                        .equatable()
                case .table(let header, let rows):
                    table(header, rows: rows)
                case .rule:
                    Divider()
                }
            }
        }
        .environment(\.openURL, OpenURLAction { url in
            guard swipeTapGuard?.canActivate != false else { return .discarded }
            if url.scheme == "naro-preview", url.host == "file" || url.host == "image" {
                onFile?(url.path)
                return .handled
            }
            if ["https", "http"].contains(url.scheme?.lowercased() ?? ""), url.host != nil,
               url.user == nil, url.password == nil {
                return .systemAction
            }
            return .discarded
        })
    }

    private func table(_ header: [AttributedString], rows: [[AttributedString]]) -> some View {
        ScrollView(.horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 0) {
                GridRow {
                    ForEach(Array(header.enumerated()), id: \.offset) { _, cell in
                        tableCell(cell, header: true)
                    }
                }
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    GridRow {
                        ForEach(header.indices, id: \.self) { cell in
                            tableCell(row.indices.contains(cell) ? row[cell] : AttributedString(), alternating: index.isMultiple(of: 2))
                        }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.quaternary))
        }
    }

    private func tableCell(_ value: AttributedString, header: Bool = false, alternating: Bool = false) -> some View {
        Text(value)
            .font(header ? .subheadline.weight(.semibold) : .subheadline)
            .textSelection(.enabled)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(minWidth: 64, maxWidth: 280, maxHeight: .infinity, alignment: .leading)
            .background(header ? Color.secondary.opacity(0.15) : Color.secondary.opacity(alternating ? 0.07 : 0.03))
    }
}

private enum ChatMarkdownCache {
    struct RenderedBullet {
        let marker: String
        let text: AttributedString
        let indent: Int
        let symbol: String?
    }

    enum RenderedBlock {
        case paragraph(AttributedString)
        case heading(Int, AttributedString)
        case quote(AttributedString)
        case list([RenderedBullet])
        case code(String, String)
        case table([AttributedString], [[AttributedString]])
        case rule
    }

    private final class Key: NSObject {
        let text: String
        let links: [String: String]
        let highlight: String?
        private let cachedHash: Int

        init(text: String, links: [String: String], highlight: String?) {
            self.text = text
            self.links = links
            self.highlight = highlight
            var hasher = Hasher()
            hasher.combine(text)
            hasher.combine(links)
            hasher.combine(highlight)
            self.cachedHash = hasher.finalize()
        }

        override var hash: Int { cachedHash }
        override func isEqual(_ object: Any?) -> Bool {
            guard let other = object as? Key else { return false }
            return text == other.text && highlight == other.highlight && links == other.links
        }
    }

    private final class Entry: NSObject {
        let blocks: [RenderedBlock]
        init(_ blocks: [RenderedBlock]) { self.blocks = blocks }
    }

    private final class CodeKey: NSObject {
        let code: String
        let syntax: String
        let highlight: String?
        private let cachedHash: Int

        init(code: String, syntax: String, highlight: String?) {
            self.code = code
            self.syntax = syntax
            self.highlight = highlight
            var hasher = Hasher()
            hasher.combine(code)
            hasher.combine(syntax)
            hasher.combine(highlight)
            self.cachedHash = hasher.finalize()
        }

        override var hash: Int { cachedHash }
        override func isEqual(_ object: Any?) -> Bool {
            guard let other = object as? CodeKey else { return false }
            return code == other.code && syntax == other.syntax && highlight == other.highlight
        }
    }

    private final class CodeEntry: NSObject {
        let styled: AttributedString
        init(_ styled: AttributedString) { self.styled = styled }
    }

    private static let blockCache: NSCache<Key, Entry> = {
        let cache = NSCache<Key, Entry>()
        cache.countLimit = 256
        cache.totalCostLimit = 12 * 1024 * 1024
        return cache
    }()

    private static let codeCache: NSCache<CodeKey, CodeEntry> = {
        let cache = NSCache<CodeKey, CodeEntry>()
        cache.countLimit = 256
        cache.totalCostLimit = 8 * 1024 * 1024
        return cache
    }()

    private static let syntaxRegex: NSRegularExpression? = try? NSRegularExpression(
        pattern: #"(?m)(//[^\n]*|#[^\n]+|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|\b(\d+(?:\.\d+)?)\b|\b(as|async|await|bool|break|case|catch|class|const|continue|def|defer|do|else|enum|false|fn|for|func|function|guard|if|impl|import|in|interface|let|match|mut|nil|null|package|pub|return|static|struct|switch|throw|true|try|type|use|var|void|while)\b"#
    )

    static func renderedBlocks(text: String, links: [String: String], highlight: String?, isStreaming: Bool) -> [RenderedBlock] {
        if !isStreaming {
            let key = Key(text: text, links: links, highlight: highlight)
            if let cached = blockCache.object(forKey: key) {
                return cached.blocks
            }
            let parsed = parse(text: text, links: links, highlight: highlight)
            blockCache.setObject(Entry(parsed), forKey: key, cost: max(1, text.utf8.count))
            return parsed
        }
        return parse(text: text, links: links, highlight: highlight)
    }

    static func styledCode(code: String, syntax: String, highlight: String?, isStreaming: Bool) -> AttributedString {
        if !isStreaming {
            let key = CodeKey(code: code, syntax: syntax, highlight: highlight)
            if let cached = codeCache.object(forKey: key) {
                return cached.styled
            }
            let built = highlightCode(code: code, syntax: syntax, highlight: highlight, isStreaming: false)
            codeCache.setObject(CodeEntry(built), forKey: key, cost: max(1, code.utf8.count))
            return built
        }
        return highlightCode(code: code, syntax: syntax, highlight: highlight, isStreaming: true)
    }

    private static func highlightCode(code: String, syntax: String, highlight: String?, isStreaming: Bool) -> AttributedString {
        var value = AttributedString(code)
        // Re-highlighting the entire growing fence on every token stalls the main
        // actor. Keep streaming code plain; highlight once the reply is complete.
        if !isStreaming, !syntax.isEmpty, code.utf8.count < 60_000, let regex = syntaxRegex {
            for match in regex.matches(in: code, range: NSRange(code.startIndex..., in: code)) {
                guard let sourceRange = Range(match.range, in: code),
                      let range = Range<AttributedString.Index>(sourceRange, in: value) else { continue }
                if match.range(at: 3).location != NSNotFound { value[range].foregroundColor = .purple }
                else if match.range(at: 2).location != NSNotFound { value[range].foregroundColor = .orange }
                else if code[sourceRange].hasPrefix("//") || code[sourceRange].hasPrefix("#") {
                    value[range].foregroundColor = .secondary
                } else { value[range].foregroundColor = .teal }
            }
        }
        if let highlight { highlightOccurrences(highlight, in: &value) }
        return value
    }

    private static func inline(_ text: String, links: [String: String], highlight: String?) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        var value = (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
        let runs = Array(value.runs.map { ($0.range, $0.link) })
        for (range, link) in runs {
            guard let link else { continue }
            let label = link.relativeString.removingPercentEncoding ?? link.relativeString
            let key = links[label] ?? links[link.relativeString]
            if let key,
               let preview = FileMarkup.previewURL(key.hasPrefix("/") ? key : "/api/file-previews/\(key)") {
                value[range].link = preview
            } else if !["https", "http"].contains(link.scheme?.lowercased() ?? "")
                        || link.host == nil || link.user != nil || link.password != nil {
                value[range].link = nil
            }
        }
        if let highlight, !highlight.isEmpty {
            highlightOccurrences(highlight, in: &value)
        }
        return value
    }

    private static func parse(text: String, links: [String: String], highlight: String?) -> [RenderedBlock] {
        let lines = text.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        var result: [RenderedBlock] = []
        var paragraph: [String] = []
        var index = 0

        func flush() {
            if !paragraph.isEmpty {
                result.append(.paragraph(inline(paragraph.joined(separator: "\n"), links: links, highlight: highlight)))
            }
            paragraph.removeAll(keepingCapacity: true)
        }

        while index < lines.count {
            let line = lines[index]
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.isEmpty {
                flush()
                index += 1
                continue
            }
            if let mark = fence(trimmed) {
                flush()
                let syntax = String(trimmed.dropFirst(mark.count)).trimmingCharacters(in: .whitespaces)
                index += 1
                var code: [String] = []
                while index < lines.count {
                    let candidate = lines[index].trimmingCharacters(in: .whitespaces)
                    if candidate.hasPrefix(mark), candidate.drop(while: { $0 == mark.first }).isEmpty {
                        index += 1
                        break
                    }
                    code.append(lines[index])
                    index += 1
                }
                result.append(.code(syntax, code.joined(separator: "\n")))
                continue
            }
            if index + 1 < lines.count, trimmed.contains("|"), delimiter(lines[index + 1]) {
                flush()
                let header = cells(trimmed).map { inline($0, links: links, highlight: highlight) }
                index += 2
                var rows: [[AttributedString]] = []
                while index < lines.count, lines[index].contains("|") {
                    rows.append(cells(lines[index]).map { inline($0, links: links, highlight: highlight) })
                    index += 1
                }
                result.append(.table(header, rows))
                continue
            }
            if let heading = atxHeading(trimmed, links: links, highlight: highlight) {
                flush()
                result.append(heading)
            } else if index + 1 < lines.count, paragraph.isEmpty,
                      let level = setextLevel(lines[index + 1]) {
                result.append(.heading(level, inline(trimmed, links: links, highlight: highlight)))
                index += 1
            } else if separator(trimmed) {
                flush()
                result.append(.rule)
            } else if trimmed.hasPrefix(">") {
                flush()
                var quote: [String] = []
                while index < lines.count {
                    let candidate = lines[index].trimmingCharacters(in: .whitespaces)
                    guard candidate.hasPrefix(">") else { break }
                    quote.append(candidate.dropFirst().trimmingCharacters(in: .whitespaces))
                    index += 1
                }
                result.append(.quote(inline(quote.joined(separator: "\n"), links: links, highlight: highlight)))
                continue
            } else if bullet(line, links: links, highlight: highlight) != nil {
                flush()
                var items: [RenderedBullet] = []
                while index < lines.count, let next = bullet(lines[index], links: links, highlight: highlight) {
                    items.append(next)
                    index += 1
                }
                result.append(.list(items))
                continue
            } else {
                paragraph.append(line)
            }
            index += 1
        }
        flush()
        return result
    }

    private static func fence(_ line: String) -> String? {
        guard let marker = line.first, marker == "`" || marker == "~" else { return nil }
        let mark = line.prefix(while: { $0 == marker })
        return mark.count >= 3 ? String(mark) : nil
    }

    private static func atxHeading(_ line: String, links: [String: String], highlight: String?) -> RenderedBlock? {
        let count = line.prefix(while: { $0 == "#" }).count
        guard (1...6).contains(count), line.dropFirst(count).first?.isWhitespace == true else { return nil }
        let content = line.dropFirst(count).trimmingCharacters(in: .whitespaces)
        return .heading(count, inline(content, links: links, highlight: highlight))
    }

    private static func setextLevel(_ line: String) -> Int? {
        let value = line.trimmingCharacters(in: .whitespaces)
        guard !value.isEmpty else { return nil }
        if value.allSatisfy({ $0 == "=" }) { return 1 }
        if value.allSatisfy({ $0 == "-" }) { return 2 }
        return nil
    }

    private static func separator(_ value: String) -> Bool {
        let marks = value.filter { !$0.isWhitespace }
        guard marks.count >= 3, let first = marks.first, ["-", "*", "_"].contains(first) else { return false }
        return marks.allSatisfy { $0 == first }
    }

    private static func cells(_ value: String) -> [String] {
        var line = value.trimmingCharacters(in: .whitespaces)
        if line.hasPrefix("|") { line.removeFirst() }
        if line.hasSuffix("|"), !line.hasSuffix("\\|") { line.removeLast() }
        return line.replacingOccurrences(of: "\\|", with: "\u{E000}")
            .components(separatedBy: "|")
            .map { $0.replacingOccurrences(of: "\u{E000}", with: "|").trimmingCharacters(in: .whitespaces) }
    }

    private static func delimiter(_ value: String) -> Bool {
        let columns = cells(value)
        return !columns.isEmpty && columns.allSatisfy { cell in
            let dashes = cell.trimmingCharacters(in: CharacterSet(charactersIn: ": "))
            return !dashes.isEmpty && dashes.allSatisfy { $0 == "-" }
        }
    }

    private static func bullet(_ line: String, links: [String: String], highlight: String?) -> RenderedBullet? {
        let indent = line.prefix(while: \.isWhitespace).count
        let trimmed = line.dropFirst(indent)
        guard let first = trimmed.first else { return nil }
        let marker: String
        let afterMarker: Substring
        if first == "-" || first == "+" || first == "*" {
            let rest = trimmed.dropFirst()
            guard rest.first == " " else { return nil }
            marker = "•"
            afterMarker = rest.drop(while: { $0 == " " })
        } else if first.isASCII && first.isNumber {
            let digits = trimmed.prefix(while: { $0.isASCII && $0.isNumber })
            let rest = trimmed.dropFirst(digits.count)
            guard let punct = rest.first, punct == "." || punct == ")" else { return nil }
            let afterPunct = rest.dropFirst()
            guard afterPunct.first == " " else { return nil }
            marker = String(digits) + String(punct)
            afterMarker = afterPunct.drop(while: { $0 == " " })
        } else {
            return nil
        }
        var label = String(afterMarker)
        var symbol: String?
        if label.hasPrefix("[ ] ") || label.lowercased().hasPrefix("[x] ") {
            symbol = label.hasPrefix("[ ] ") ? "square" : "checkmark.square"
            label.removeFirst(4)
        }
        return RenderedBullet(marker: marker, text: inline(label, links: links, highlight: highlight), indent: indent, symbol: symbol)
    }
}

func highlightOccurrences(_ term: String, in value: inout AttributedString) {
    guard !term.isEmpty else { return }
    let base = String(value.characters)
    var start = base.startIndex
    while start < base.endIndex,
          let match = base.range(of: term, options: [.caseInsensitive, .diacriticInsensitive], range: start..<base.endIndex),
          let range = Range<AttributedString.Index>(match, in: value) {
        value[range].backgroundColor = .yellow.opacity(0.35)
        start = match.upperBound
    }
}

struct ChatCodeBlock: View, Equatable {
    @Environment(\.naroLanguage) private var language
    let code: String
    var syntax = ""
    var highlight: String? = nil
    var isStreaming = false

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.code == rhs.code && lhs.syntax == rhs.syntax && lhs.highlight == rhs.highlight && lhs.isStreaming == rhs.isStreaming
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(syntax.isEmpty ? language("代码", "Code", "コード") : syntax)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                Spacer()
                ConversationCopy(text: code) { image in
                    image.font(.system(size: 14))
                        .foregroundStyle(.secondary)
                        .frame(width: 44, height: 38)
                        .contentShape(Rectangle())
                }
                .accessibilityIdentifier("conversation.codeCopy")
            }
            .padding(.leading, 12)
            .background(.quaternary.opacity(0.55))
            ScrollView(.horizontal) {
                Text(ChatMarkdownCache.styledCode(code: code, syntax: syntax, highlight: highlight, isStreaming: isStreaming))
                    .font(.footnote.monospaced())
                    .textSelection(.enabled)
                    .fixedSize(horizontal: true, vertical: false)
                    .padding(12)
            }
        }
        .background(.quaternary.opacity(0.3), in: RoundedRectangle(cornerRadius: 12))
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }
}
