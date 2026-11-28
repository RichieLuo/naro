import SwiftUI
import UIKit

struct ChatMarkdown: View {
    @ScaledMetric(relativeTo: .body) private var proseSpacing = 7.0

    let text: String
    var links: [String: String] = [:]
    var highlight: String? = nil
    var onFile: ((String) -> Void)? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                switch block {
                case .paragraph(let text):
                    Text(inline(text))
                        .lineSpacing(proseSpacing)
                        .frame(maxWidth: .infinity, alignment: .leading)
                case .heading(let level, let text):
                    Text(inline(text))
                        .font(level == 1 ? .title2.bold() : level == 2 ? .title3.bold() : .headline)
                        .accessibilityAddTraits(.isHeader)
                case .quote(let text):
                    HStack(alignment: .top, spacing: 10) {
                        RoundedRectangle(cornerRadius: 2)
                            .fill(Color.secondary.opacity(0.35))
                            .frame(width: 3)
                        Text(inline(text))
                            .foregroundStyle(.secondary)
                            .lineSpacing(proseSpacing)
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
                                Text(inline(bullet.text))
                                    .lineSpacing(proseSpacing)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.leading, CGFloat(min(bullet.indent, 6)) * 9)
                        }
                    }
                case .code(let language, let code):
                    ChatCodeBlock(code: code, syntax: language, highlight: highlight)
                case .table(let header, let rows):
                    table(header, rows: rows)
                case .rule:
                    Divider()
                }
            }
        }
        .textSelection(.enabled)
        .environment(\.openURL, OpenURLAction { url in
            if url.scheme == "naro-preview", let resource = url.host {
                onFile?("/api/file-previews/\(resource)")
                return .handled
            }
            if ["https", "http"].contains(url.scheme?.lowercased() ?? ""), url.host != nil,
               url.user == nil, url.password == nil {
                return .systemAction
            }
            return .discarded
        })
    }

    private func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        var value = (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
        let runs = Array(value.runs.map { ($0.range, $0.link) })
        for (range, link) in runs {
            guard let link else { continue }
            let label = link.relativeString.removingPercentEncoding ?? link.relativeString
            let key = links[label] ?? links[link.relativeString]
            if let key, key.count == 64, key.allSatisfy(\.isHexDigit) {
                value[range].link = URL(string: "naro-preview://\(key)")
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

    private func table(_ header: [String], rows: [[String]]) -> some View {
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
                            tableCell(row.indices.contains(cell) ? row[cell] : "", alternating: index.isMultiple(of: 2))
                        }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.quaternary))
        }
    }

    private func tableCell(_ value: String, header: Bool = false, alternating: Bool = false) -> some View {
        Text(inline(value))
            .font(header ? .subheadline.weight(.semibold) : .subheadline)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(minWidth: 64, maxWidth: 280, maxHeight: .infinity, alignment: .leading)
            .background(header ? Color.secondary.opacity(0.15) : Color.secondary.opacity(alternating ? 0.07 : 0.03))
    }

    private struct Bullet {
        let marker: String
        let text: String
        let indent: Int
        let symbol: String?
    }

    private enum Block {
        case paragraph(String), heading(Int, String), quote(String), list([Bullet])
        case code(String, String), table([String], [[String]]), rule
    }

    private var blocks: [Block] {
        let lines = text.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        var result: [Block] = []
        var paragraph: [String] = []
        var index = 0

        func flush() {
            if !paragraph.isEmpty { result.append(.paragraph(paragraph.joined(separator: "\n"))) }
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
                let header = cells(trimmed)
                index += 2
                var rows: [[String]] = []
                while index < lines.count, lines[index].contains("|") {
                    rows.append(cells(lines[index]))
                    index += 1
                }
                result.append(.table(header, rows))
                continue
            }
            if let heading = atxHeading(trimmed) {
                flush()
                result.append(heading)
            } else if index + 1 < lines.count, paragraph.isEmpty,
                      let level = setextLevel(lines[index + 1]) {
                result.append(.heading(level, trimmed))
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
                result.append(.quote(quote.joined(separator: "\n")))
                continue
            } else if bullet(line) != nil {
                flush()
                var items: [Bullet] = []
                while index < lines.count, let next = bullet(lines[index]) {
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

    private func fence(_ line: String) -> String? {
        guard let marker = line.first, marker == "`" || marker == "~" else { return nil }
        let mark = line.prefix(while: { $0 == marker })
        return mark.count >= 3 ? String(mark) : nil
    }

    private func atxHeading(_ line: String) -> Block? {
        let count = line.prefix(while: { $0 == "#" }).count
        guard (1...6).contains(count), line.dropFirst(count).first?.isWhitespace == true else { return nil }
        return .heading(count, line.dropFirst(count).trimmingCharacters(in: .whitespaces))
    }

    private func setextLevel(_ line: String) -> Int? {
        let value = line.trimmingCharacters(in: .whitespaces)
        guard !value.isEmpty else { return nil }
        if value.allSatisfy({ $0 == "=" }) { return 1 }
        if value.allSatisfy({ $0 == "-" }) { return 2 }
        return nil
    }

    private func separator(_ value: String) -> Bool {
        let marks = value.filter { !$0.isWhitespace }
        guard marks.count >= 3, let first = marks.first, ["-", "*", "_"].contains(first) else { return false }
        return marks.allSatisfy { $0 == first }
    }

    private func cells(_ value: String) -> [String] {
        var line = value.trimmingCharacters(in: .whitespaces)
        if line.hasPrefix("|") { line.removeFirst() }
        if line.hasSuffix("|"), !line.hasSuffix("\\|") { line.removeLast() }
        return line.replacingOccurrences(of: "\\|", with: "\u{E000}")
            .components(separatedBy: "|")
            .map { $0.replacingOccurrences(of: "\u{E000}", with: "|").trimmingCharacters(in: .whitespaces) }
    }

    private func delimiter(_ value: String) -> Bool {
        let columns = cells(value)
        return !columns.isEmpty && columns.allSatisfy { cell in
            let dashes = cell.trimmingCharacters(in: CharacterSet(charactersIn: ": "))
            return !dashes.isEmpty && dashes.allSatisfy { $0 == "-" }
        }
    }

    private func bullet(_ line: String) -> Bullet? {
        let indent = line.prefix(while: \.isWhitespace).count
        let trimmed = line.dropFirst(indent)
        guard let range = trimmed.range(of: "^(?:[-+*]|[0-9]+[.)]) +", options: .regularExpression) else { return nil }
        let marker = trimmed[range].trimmingCharacters(in: .whitespaces)
        var label = String(trimmed[range.upperBound...])
        var symbol: String?
        if label.hasPrefix("[ ] ") || label.lowercased().hasPrefix("[x] ") {
            symbol = label.hasPrefix("[ ] ") ? "square" : "checkmark.square"
            label.removeFirst(4)
        }
        return Bullet(marker: marker.count == 1 ? "•" : marker, text: label, indent: indent, symbol: symbol)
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

struct ChatCodeBlock: View {
    @Environment(\.naroLanguage) private var language
    let code: String
    var syntax = ""
    var highlight: String? = nil
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(syntax.isEmpty ? language("代码", "Code", "コード") : syntax)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                Spacer()
                Button {
                    UIPasteboard.general.string = code
                    copied = true
                } label: {
                    Image(systemName: copied ? "checkmark" : "document.on.document")
                        .font(.system(size: 14))
                        .frame(width: 36, height: 38)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language(copied ? "已复制" : "复制"))
            }
            .padding(.leading, 12)
            .background(.quaternary.opacity(0.55))
            ScrollView(.horizontal) {
                Text(styled)
                    .font(.footnote.monospaced())
                    .textSelection(.enabled)
                    .fixedSize(horizontal: true, vertical: false)
                    .padding(12)
            }
        }
        .background(.quaternary.opacity(0.3), in: RoundedRectangle(cornerRadius: 12))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .onChange(of: code) { _, _ in copied = false }
    }

    private var styled: AttributedString {
        var value = AttributedString(code)
        if !syntax.isEmpty, code.utf8.count < 60_000 {
            let pattern = #"(?m)(//[^\n]*|#[^\n]+|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|\b(\d+(?:\.\d+)?)\b|\b(as|async|await|bool|break|case|catch|class|const|continue|def|defer|do|else|enum|false|fn|for|func|function|guard|if|impl|import|in|interface|let|match|mut|nil|null|package|pub|return|static|struct|switch|throw|true|try|type|use|var|void|while)\b"#
            if let regex = try? NSRegularExpression(pattern: pattern) {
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
        }
        if let highlight { highlightOccurrences(highlight, in: &value) }
        return value
    }
}
