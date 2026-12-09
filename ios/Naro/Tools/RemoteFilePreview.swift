import SwiftUI
import UIKit

struct RemoteFilePreview: View {
    let client: NaroClient
    let path: String

    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @State private var file: JSON?
    @State private var document: RenderedFileMarkup?
    @State private var highlighted: AttributedString?
    @State private var image: UIImage?
    @State private var error: String?
    @State private var loading = true
    @State private var source = false
    @State private var link: PreviewLink?

    private struct PreviewLink: Identifiable {
        let id: String
    }

    var body: some View {
        Group {
            if let image {
                ZoomableRemoteImage(image: image)
                    .accessibilityLabel(imageTitle)
            } else if let file {
                fileContent(file)
            } else if let error {
                ContentUnavailableView(language("文件预览"), systemImage: "exclamationmark.circle",
                                       description: Text(language(error)))
            } else {
                ProgressView(language("正在读取文件…"))
            }
        }
        .navigationTitle(file?["name"].optionalString ?? (image == nil ? language("文件预览") : imageTitle))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button { dismiss() } label: {
                    Image(systemName: "xmark")
                        .accessibilityLabel(language("关闭"))
                        .accessibilityIdentifier("preview.close")
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                if let contents = file?["text"].optionalString {
                    Button {
                        UIPasteboard.general.string = contents
                    } label: {
                        Image(systemName: "doc.on.doc")
                            .accessibilityLabel(language("复制文件内容"))
                    }
                } else if let image {
                    Button {
                        UIPasteboard.general.image = image
                    } label: {
                        Image(systemName: "doc.on.doc")
                            .accessibilityLabel(language("复制图片", "Copy image", "画像をコピー"))
                    }
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button { Task { await load() } } label: {
                    Image(systemName: "arrow.clockwise").accessibilityLabel(language("刷新"))
                }
                .disabled(loading)
            }
        }
        .task(id: path) { await load() }
        .sheet(item: $link) { link in
            NavigationStack {
                RemoteFilePreview(client: client, path: link.id)
            }
        }
    }

    private var imageTitle: String {
        language("图片预览", "Image preview", "画像プレビュー")
    }

    private func fileContent(_ file: JSON) -> some View {
        VStack(spacing: 0) {
            if file["html"].optionalString != nil {
                Picker(language("文件预览"), selection: $source) {
                    Text(language("预览")).tag(false).accessibilityIdentifier("preview.rendered")
                    Text(language("原始内容")).tag(true).accessibilityIdentifier("preview.source")
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("preview.mode")
                .padding(.horizontal)
                .padding(.vertical, 8)
                Divider()
            }

            if !source, let document {
                ScrollView {
                    FileMarkupBlock(rendered: document)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding()
                }
                .environment(\.openURL, OpenURLAction { url in
                    if url.scheme == "naro-preview", let destination = url.host {
                        let endpoint = url.path
                        if destination == "file" || destination == "image" {
                            link = PreviewLink(id: endpoint)
                            return .handled
                        }
                        return .discarded
                    }
                    return .systemAction
                })
            } else {
                ScrollView([.horizontal, .vertical]) {
                    Text(highlighted ?? AttributedString(file["text"].string))
                        .font(.system(.subheadline, design: .monospaced))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: true, vertical: false)
                        .padding()
                }
            }
        }
    }

    private func load() async {
        loading = true
        error = nil
        defer { loading = false }
        do {
            let parts = path.split(separator: "/")
            if parts.contains("file-previews") {
                let content = try await client.request(path)
                file = content
                image = nil
                document = content["html"].optionalString.flatMap(FileMarkup.render)
                highlighted = content["code_html"].optionalString.flatMap { FileMarkup.read($0)?.inline(preservingWhitespace: true) }
            } else {
                let (data, _) = try await client.data(path)
                guard let decoded = UIImage(data: data) else {
                    throw NaroProblem(language("图片无法预览。", "This image can’t be previewed.", "この画像はプレビューできません。"))
                }
                image = decoded
                file = nil
            }
        } catch {
            if !Task.isCancelled {
                self.error = error.localizedDescription
                file = nil
                image = nil
            }
        }
    }
}

// Converts the host's escaped Markdown and syntax markup into native text and blocks.
struct FileMarkup {
    var tag: String
    var attributes: [String: String] = [:]
    var text = ""
    var children: [FileMarkup] = []

    private static let renderedCache: NSCache<NSString, RenderedFileMarkup> = {
        let cache = NSCache<NSString, RenderedFileMarkup>()
        cache.countLimit = 256
        cache.totalCostLimit = 16 * 1024 * 1024
        return cache
    }()

    static func read(_ html: String) -> FileMarkup? {
        let parser = XMLParser(data: Data(("<document>" + html + "</document>").utf8))
        let reader = FileMarkupReader()
        parser.delegate = reader
        parser.shouldResolveExternalEntities = false
        return parser.parse() ? reader.result : nil
    }

    static func render(_ html: String) -> RenderedFileMarkup? {
        let key = html as NSString
        if let cached = renderedCache.object(forKey: key) {
            return cached
        }
        guard let root = read(html) else { return nil }
        let rendered = RenderedFileMarkup(node: root)
        renderedCache.setObject(rendered, forKey: key, cost: max(1, html.utf8.count))
        return rendered
    }

    var plain: String {
        if children.isEmpty { return text }
        var output = text
        for child in children { output += child.plain }
        return output
    }

    func inline(preservingWhitespace: Bool = false) -> AttributedString {
        let content = preservingWhitespace ? self.text : Self.collapseWhitespace(self.text)
        var text = AttributedString(content)
        if tag == "br" { return AttributedString("\n") }
        if tag == "input" { return AttributedString(attributes["checked"] == nil ? "☐" : "☑") }
        for child in children { text += child.inline(preservingWhitespace: preservingWhitespace) }
        switch tag {
        case "strong", "b":
            text.inlinePresentationIntent = .stronglyEmphasized
        case "em", "i":
            text.inlinePresentationIntent = .emphasized
        case "del", "s":
            text.inlinePresentationIntent = .strikethrough
        case "code":
            text.inlinePresentationIntent = .code
        case "span":
            text.foregroundColor = tokenColor
        case "a":
            if let href = attributes["href"], let url = Self.link(href) {
                text.link = url
                text.foregroundColor = .accentColor
                text.underlineStyle = .single
            }
        default:
            break
        }
        return text
    }

    private static func collapseWhitespace(_ input: String) -> String {
        var needsCollapse = false
        var previousSpace = false
        for byte in input.utf8 {
            let isSpace = byte == 0x20 || byte == 0x09 || byte == 0x0A || byte == 0x0D || byte == 0x0C
            if isSpace {
                if byte != 0x20 || previousSpace {
                    needsCollapse = true
                    break
                }
                previousSpace = true
            } else {
                previousSpace = false
            }
        }
        guard needsCollapse else { return input }
        var output = String()
        output.reserveCapacity(input.utf8.count)
        var inSpace = false
        for scalar in input.unicodeScalars {
            let v = scalar.value
            if v == 0x20 || v == 0x09 || v == 0x0A || v == 0x0D || v == 0x0C {
                if !inSpace {
                    output.append(" ")
                    inSpace = true
                }
            } else {
                output.unicodeScalars.append(scalar)
                inSpace = false
            }
        }
        return output
    }

    private var tokenColor: Color? {
        switch attributes["class"] {
        case "tok-comment", "tok-operator": .secondary
        case "tok-keyword", "tok-tag", "tok-removed": .red
        case "tok-fn": .purple
        case "tok-type", "tok-escape": .orange
        case "tok-string", "tok-added": .green
        case "tok-number", "tok-constant": .blue
        case "tok-property": .teal
        default: nil
        }
    }

    static func previewURL(_ href: String) -> URL? {
        let file = "/api/file-previews/"
        let image = "/api/previews/"
        let prefix = href.hasPrefix(file) ? file : image
        guard href.hasPrefix(prefix) else { return nil }
        let key = href.dropFirst(prefix.count)
        guard key.utf8.count == 64, key.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else {
            return nil
        }
        return URL(string: "naro-preview://" + (prefix == file ? "file" : "image") + href)
    }

    private static func link(_ href: String) -> URL? {
        if let url = previewURL(href) { return url }
        guard let components = URLComponents(string: href), let scheme = components.scheme,
              ["http", "https"].contains(scheme.lowercased()), components.host != nil,
              components.user == nil, components.password == nil else { return nil }
        return components.url
    }
}

private final class FileMarkupReader: NSObject, XMLParserDelegate {
    var result: FileMarkup?
    private var stack: [FileMarkup] = []

    func parser(_ parser: XMLParser, didStartElement elementName: String, namespaceURI: String?,
                qualifiedName: String?, attributes attributeDict: [String: String]) {
        stack.append(FileMarkup(tag: elementName, attributes: attributeDict))
    }

    func parser(_ parser: XMLParser, foundCharacters string: String) {
        guard let index = stack.indices.last else { return }
        if let last = stack[index].children.indices.last, stack[index].children[last].tag == "#text" {
            stack[index].children[last].text += string
        } else {
            stack[index].children.append(FileMarkup(tag: "#text", text: string))
        }
    }

    func parser(_ parser: XMLParser, didEndElement elementName: String, namespaceURI: String?, qualifiedName: String?) {
        guard let node = stack.popLast() else { return }
        if let index = stack.indices.last {
            stack[index].children.append(node)
        } else {
            result = node
        }
    }
}

final class RenderedFileMarkup: @unchecked Sendable {
    struct TableCell {
        let isHeader: Bool
        let text: AttributedString
    }

    indirect enum Block {
        case blocks([Block])
        case heading(Int, AttributedString)
        case list(ordered: Bool, start: Int, items: [Block])
        case quote([Block])
        case rule
        case code(language: String?, plain: String, attributed: AttributedString)
        case table([[TableCell]])
        case paragraph(AttributedString)
    }

    let root: Block

    init(node: FileMarkup) {
        self.root = Self.build(node)
    }

    private static let inlineTags: Set<String> = [
        "#text", "a", "code", "strong", "b", "em", "i", "del", "s", "br", "span", "input"
    ]

    private static func build(_ node: FileMarkup) -> Block {
        switch node.tag {
        case "document", "li":
            return .blocks(buildBlocks(node.children))
        case "h1": return .heading(1, node.inline())
        case "h2": return .heading(2, node.inline())
        case "h3": return .heading(3, node.inline())
        case "h4": return .heading(4, node.inline())
        case "h5": return .heading(5, node.inline())
        case "h6": return .heading(6, node.inline())
        case "ul", "ol":
            let start = Int(node.attributes["start"] ?? "") ?? 1
            let items = node.children.filter { $0.tag == "li" }.map(build)
            return .list(ordered: node.tag == "ol", start: start, items: items)
        case "blockquote":
            return .quote(buildBlocks(node.children))
        case "hr":
            return .rule
        case "pre":
            let first = node.children.first
            let language: String? = if let cls = first?.attributes["class"], cls.hasPrefix("language-") {
                String(cls.dropFirst(9))
            } else {
                nil
            }
            let attributed = first?.inline(preservingWhitespace: true) ?? node.inline(preservingWhitespace: true)
            return .code(language: language, plain: node.plain, attributed: attributed)
        case "table":
            let rawRows = node.children.flatMap { child in
                child.tag == "tr" ? [child] : child.children.filter { $0.tag == "tr" }
            }
            let rows: [[TableCell]] = rawRows.map { row in
                row.children.filter { $0.tag == "th" || $0.tag == "td" }.map { cell in
                    TableCell(isHeader: cell.tag == "th", text: cell.inline())
                }
            }
            return .table(rows)
        default:
            return .paragraph(node.inline())
        }
    }

    private static func buildBlocks(_ children: [FileMarkup]) -> [Block] {
        var grouped: [FileMarkup] = []
        for child in children {
            if inlineTags.contains(child.tag) {
                if grouped.last?.tag == "inline" {
                    grouped[grouped.count - 1].children.append(child)
                } else if child.tag != "#text" || !child.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    grouped.append(FileMarkup(tag: "inline", children: [child]))
                }
            } else {
                grouped.append(child)
            }
        }
        return grouped.map(build)
    }
}

struct FileMarkupBlock: View, Equatable {
    let rendered: RenderedFileMarkup

    init(rendered: RenderedFileMarkup) {
        self.rendered = rendered
    }

    init(node: FileMarkup) {
        self.rendered = RenderedFileMarkup(node: node)
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.rendered === rhs.rendered
    }

    var body: some View {
        FileMarkupNodeView(block: rendered.root)
    }
}

private struct FileMarkupNodeView: View {
    @Environment(\.naroLanguage) private var language
    let block: RenderedFileMarkup.Block

    var body: some View {
        switch block {
        case .blocks(let children):
            VStack(alignment: .leading, spacing: 13) {
                ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                    FileMarkupNodeView(block: child)
                }
            }
        case .heading(let level, let text):
            Text(text)
                .font(level == 1 ? .title.bold() : level == 2 ? .title2.bold() : .headline)
                .textSelection(.enabled)
                .accessibilityAddTraits(.isHeader)
        case .list(let ordered, let start, let items):
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(ordered ? "\(start.addingReportingOverflow(index).partialValue)." : "•")
                            .foregroundStyle(.secondary)
                            .frame(minWidth: 12, alignment: .trailing)
                            .accessibilityHidden(!ordered)
                        FileMarkupNodeView(block: item)
                    }
                }
            }
        case .quote(let children):
            HStack(alignment: .top, spacing: 10) {
                Rectangle().fill(Color.accentColor.opacity(0.5)).frame(width: 3)
                VStack(alignment: .leading, spacing: 13) {
                    ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                        FileMarkupNodeView(block: child)
                    }
                }
                .foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
        case .rule:
            Divider()
        case .code(let syntax, let plain, let attributed):
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text(syntax?.isEmpty == false ? syntax! : language("代码", "Code", "コード"))
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                    Spacer()
                    ConversationCopy(text: plain) { image in
                        image.font(.system(size: 14))
                            .foregroundStyle(.secondary)
                            .frame(width: 44, height: 38)
                            .contentShape(Rectangle())
                    }
                    .accessibilityIdentifier("conversation.codeCopy")
                }
                .padding(.leading, 12)
                Divider()
                ScrollView(.horizontal) {
                    Text(attributed)
                        .font(.system(.subheadline, design: .monospaced))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: true, vertical: false)
                        .padding(12)
                }
            }
            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 10))
            .clipShape(RoundedRectangle(cornerRadius: 10))
        case .table(let rows):
            ScrollView(.horizontal) {
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        GridRow {
                            ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                                Text(cell.text)
                                    .fontWeight(cell.isHeader ? .semibold : .regular)
                                    .textSelection(.enabled)
                                    .padding(.vertical, 8)
                                    .padding(.horizontal, 7)
                                    .frame(minWidth: 64, maxWidth: 280, alignment: .leading)
                            }
                        }
                        Divider()
                    }
                }
                .padding(.horizontal, 4)
            }
            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 10))
        case .paragraph(let text):
            Text(text)
                .textSelection(.enabled)
        }
    }
}

private struct ZoomableRemoteImage: UIViewRepresentable {
    let image: UIImage

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UIScrollView {
        let scrollView = UIScrollView()
        scrollView.delegate = context.coordinator
        scrollView.maximumZoomScale = 6
        scrollView.minimumZoomScale = 1
        scrollView.bouncesZoom = true

        let picture = context.coordinator.picture
        picture.contentMode = .scaleAspectFit
        picture.translatesAutoresizingMaskIntoConstraints = false
        scrollView.addSubview(picture)
        NSLayoutConstraint.activate([
            picture.leadingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.leadingAnchor),
            picture.trailingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.trailingAnchor),
            picture.topAnchor.constraint(equalTo: scrollView.contentLayoutGuide.topAnchor),
            picture.bottomAnchor.constraint(equalTo: scrollView.contentLayoutGuide.bottomAnchor),
            picture.widthAnchor.constraint(equalTo: scrollView.frameLayoutGuide.widthAnchor),
            picture.heightAnchor.constraint(equalTo: scrollView.frameLayoutGuide.heightAnchor)
        ])
        return scrollView
    }

    func updateUIView(_ scrollView: UIScrollView, context: Context) {
        if context.coordinator.picture.image !== image {
            scrollView.setZoomScale(1, animated: false)
            context.coordinator.picture.image = image
        }
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        let picture = UIImageView()

        func viewForZooming(in scrollView: UIScrollView) -> UIView? {
            picture
        }
    }
}
