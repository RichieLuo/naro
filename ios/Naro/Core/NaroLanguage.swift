import SwiftUI

enum NaroLanguage: String, CaseIterable, Identifiable {
    case chinese = "zh-CN"
    case english = "en"
    case japanese = "ja"

    var id: Self { self }
    var locale: Locale { Locale(identifier: rawValue) }
    var title: String { callAsFunction("简体中文", "English", "日本語") }

    func callAsFunction(_ chinese: String, _ english: String, _ japanese: String) -> String {
        switch self {
        case .chinese: chinese
        case .english: english
        case .japanese: japanese
        }
    }

    func callAsFunction(_ source: String, _ values: [String: String] = [:]) -> String {
        let entries = Self.translations[source]
        let text = self == .chinese ? source : entries?[safe: self == .english ? 0 : 1] ?? source
        return values.reduce(text) { result, entry in
            result.replacingOccurrences(of: "{" + entry.key + "}", with: entry.value)
        }
    }

    func elapsedLabel(_ seconds: Int, running: Bool) -> String {
        let style = Duration.UnitsFormatStyle(allowedUnits: [.hours, .minutes, .seconds], width: .abbreviated)
        let duration = Duration.seconds(max(0, seconds)).formatted(style.locale(locale))
        return self(running ? "已运行 {duration}" : "用时 {duration}", ["duration": duration])
    }

    private static let translations: [String: [String]] = {
        guard let url = Bundle.main.url(forResource: "i18n", withExtension: "json"),
              let data = try? Data(contentsOf: url),
              let entries = try? JSONDecoder().decode([String: [String]].self, from: data) else { return [:] }
        return entries
    }()
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}

private struct NaroLanguageKey: EnvironmentKey {
    static let defaultValue: NaroLanguage = .chinese
}

extension EnvironmentValues {
    var naroLanguage: NaroLanguage {
        get { self[NaroLanguageKey.self] }
        set { self[NaroLanguageKey.self] = newValue }
    }
}
