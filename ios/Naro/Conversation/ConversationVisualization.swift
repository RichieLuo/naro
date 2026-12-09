import SwiftUI
import WebKit

struct ConversationMarkupPart: Identifiable {
    enum Content {
        case markdown(String)
        case visualization(path: String, title: String)
    }

    let id: Int
    let content: Content

    static func split(_ text: String, offset: Int, references: [JSON]) -> [Self] {
        guard !references.isEmpty else { return [Self(id: offset, content: .markdown(text))] }
        let characters = Array(text.unicodeScalars)
        var result: [Self] = []
        var cursor = 0
        var start = offset
        var markdown = ""
        for reference in references {
            let at = reference["offset"].int - offset
            let source = reference["source"].string
            let end = at + source.unicodeScalars.count
            guard !source.isEmpty, at >= cursor, end <= characters.count,
                  String(String.UnicodeScalarView(characters[at..<end])) == source else { continue }
            markdown += String(String.UnicodeScalarView(characters[cursor..<at]))
            let path = reference["url"].string
            if reference["visualization"].bool, FileMarkup.previewURL(path)?.host == "file" {
                if !markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    result.append(Self(id: start, content: .markdown(markdown)))
                }
                result.append(Self(id: offset + at, content: .visualization(path: path, title: reference["label"].string)))
                start = offset + end
                markdown = ""
            } else {
                markdown += reference["markdown"].string
            }
            cursor = end
        }
        markdown += String(String.UnicodeScalarView(characters[cursor...]))
        if !markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            result.append(Self(id: start, content: .markdown(markdown)))
        }
        return result
    }
}

struct ConversationVisualization: View {
    let client: NaroClient
    let path: String
    let title: String
    let onFile: (String) -> Void

    @Environment(\.naroLanguage) private var language
    @State private var html: String?
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button(title) { onFile(path) }
                .font(.subheadline)
            if let html {
                VisualizationWebView(html: html)
                    .frame(height: 320)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .accessibilityIdentifier("conversation.visualization")
            } else if let error {
                Text(language(error))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ProgressView(language("正在读取文件…"))
                    .font(.caption)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: path) {
            html = nil
            error = nil
            do {
                let response = try await client.request(path + "/visualization")
                try Task.checkCancellation()
                guard let document = response["html"].optionalString, !document.isEmpty else {
                    throw NaroProblem("文件预览已失效，请刷新会话。")
                }
                html = document
            } catch {
                if !Task.isCancelled { self.error = error.localizedDescription }
            }
        }
    }
}

private struct VisualizationWebView: UIViewRepresentable {
    let html: String

    func makeCoordinator() -> Navigation { Navigation() }

    func makeUIView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        view.scrollView.isScrollEnabled = false
        view.scrollView.contentInsetAdjustmentBehavior = .never
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        guard context.coordinator.html != html else { return }
        context.coordinator.html = html
        let escaped = html.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "\"", with: "&quot;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
        view.loadHTMLString("""
            <!doctype html><meta name="viewport" content="width=device-width, initial-scale=1">
            <style>html,body{height:100%;margin:0;color-scheme:light dark}iframe{display:block;width:100%;height:100%;border:0}</style>
            <iframe sandbox="allow-scripts" srcdoc="\(escaped)"></iframe>
            """, baseURL: nil)
    }

    final class Navigation: NSObject, WKNavigationDelegate {
        var html: String?

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
            guard action.targetFrame != nil,
                  let url = action.request.url?.absoluteString,
                  url == "about:blank" || url == "about:srcdoc" else { return .cancel }
            return .allow
        }
    }
}
