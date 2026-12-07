import SwiftUI
import UIKit

struct RemoteFilePreview: View {
    let client: NaroClient
    let path: String

    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @State private var file: JSON?
    @State private var document: FileMarkup?
    @State private var highlighted: FileMarkup?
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
                    FileMarkupBlock(node: document)
                        .textSelection(.enabled)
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
                    Text(highlighted?.inline(preservingWhitespace: true) ?? AttributedString(file["text"].string))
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
                document = content["html"].optionalString.flatMap(FileMarkup.read)
                highlighted = content["code_html"].optionalString.flatMap(FileMarkup.read)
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

    static func read(_ html: String) -> FileMarkup? {
        let parser = XMLParser(data: Data(("<document>" + html + "</document>").utf8))
        let reader = FileMarkupReader()
        parser.delegate = reader
        parser.shouldResolveExternalEntities = false
        return parser.parse() ? reader.result : nil
    }

    var plain: String {
        text + children.map(\.plain).joined()
    }

    func inline(preservingWhitespace: Bool = false) -> AttributedString {
        let content = preservingWhitespace ? self.text
            : self.text.replacingOccurrences(of: #"[\t\n\r\f ]+"#, with: " ", options: .regularExpression)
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

struct FileMarkupBlock: View {
    @Environment(\.naroLanguage) private var language
    let node: FileMarkup

    var body: some View {
        switch node.tag {
        case "document", "li":
            blocks(node.children)
        case "h1", "h2", "h3", "h4", "h5", "h6":
            Text(node.inline())
                .font(node.tag == "h1" ? .title.bold() : node.tag == "h2" ? .title2.bold() : .headline)
                .accessibilityAddTraits(.isHeader)
        case "ul", "ol":
            let start = Int(node.attributes["start"] ?? "") ?? 1
            let items = node.children.filter { $0.tag == "li" }
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(node.tag == "ol" ? "\(start.addingReportingOverflow(index).partialValue)." : "•")
                            .foregroundStyle(.secondary)
                            .frame(minWidth: 12, alignment: .trailing)
                            .accessibilityHidden(node.tag == "ul")
                        FileMarkupBlock(node: item)
                    }
                }
            }
        case "blockquote":
            HStack(alignment: .top, spacing: 10) {
                Rectangle().fill(Color.accentColor.opacity(0.5)).frame(width: 3)
                blocks(node.children).foregroundStyle(.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
        case "hr":
            Divider()
        case "pre":
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    if let tag = node.children.first?.attributes["class"],
                       tag.hasPrefix("language-") {
                        Text(tag.dropFirst(9)).font(.caption.monospaced()).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button {
                        UIPasteboard.general.string = node.plain
                    } label: {
                        Image(systemName: "doc.on.doc").accessibilityLabel(language("复制代码"))
                    }
                    .buttonStyle(.borderless)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                Divider()
                ScrollView(.horizontal) {
                    Text(node.children.first?.inline(preservingWhitespace: true) ?? node.inline(preservingWhitespace: true))
                        .font(.system(.subheadline, design: .monospaced))
                        .fixedSize(horizontal: true, vertical: false)
                        .padding(12)
                }
            }
            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 10))
        case "table":
            table
        default:
            Text(node.inline())
        }
    }

    private func blocks(_ children: [FileMarkup]) -> some View {
        let inlineTags = ["#text", "a", "code", "strong", "b", "em", "i", "del", "s", "br", "span", "input"]
        var blocks: [FileMarkup] {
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
            return grouped
        }
        return VStack(alignment: .leading, spacing: 13) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                FileMarkupBlock(node: block)
            }
        }
    }

    private var table: some View {
        let rows = node.children.flatMap { child in
            child.tag == "tr" ? [child] : child.children.filter { $0.tag == "tr" }
        }
        return ScrollView(.horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    GridRow {
                        ForEach(Array(row.children.filter { $0.tag == "th" || $0.tag == "td" }.enumerated()), id: \.offset) { _, cell in
                            Text(cell.inline())
                                .fontWeight(cell.tag == "th" ? .semibold : .regular)
                                .padding(.vertical, 8)
                                .padding(.horizontal, 7)
                        }
                    }
                    Divider()
                }
            }
            .padding(.horizontal, 4)
        }
        .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 10))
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
