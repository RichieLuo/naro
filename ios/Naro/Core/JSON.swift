import Foundation

struct JSON: Codable, Equatable, Sendable, ExpressibleByNilLiteral, ExpressibleByStringLiteral,
    ExpressibleByBooleanLiteral, ExpressibleByIntegerLiteral, ExpressibleByFloatLiteral,
    ExpressibleByArrayLiteral, ExpressibleByDictionaryLiteral {
    private enum Storage: Equatable, Sendable {
        case null
        case text(String)
        case integer(Int)
        case number(Double)
        case flag(Bool)
        case list([JSON])
        case record([String: JSON])
    }

    private let value: Storage

    private init(_ value: Storage) { self.value = value }

    static let null = JSON(.null)
    static func text(_ value: String) -> JSON { JSON(.text(value)) }
    static func number(_ value: Double) -> JSON { JSON(.number(value)) }
    static func number(_ value: Int) -> JSON { JSON(.integer(value)) }
    static func flag(_ value: Bool) -> JSON { JSON(.flag(value)) }
    static func list(_ value: [JSON]) -> JSON { JSON(.list(value)) }
    static func record(_ value: [String: JSON]) -> JSON { JSON(.record(value)) }

    init(nilLiteral: ()) { self = .null }
    init(stringLiteral value: String) { self = .text(value) }
    init(booleanLiteral value: Bool) { self = .flag(value) }
    init(integerLiteral value: Int) { self = .number(value) }
    init(floatLiteral value: Double) { self = .number(value) }
    init(arrayLiteral elements: JSON...) { self = .list(elements) }
    init(dictionaryLiteral elements: (String, JSON)...) {
        self = .record(Dictionary(elements, uniquingKeysWith: { _, last in last }))
    }

    var isNull: Bool { value == .null }
    var optionalString: String? { if case .text(let text) = value { return text }; return nil }
    var optionalBool: Bool? { if case .flag(let flag) = value { return flag }; return nil }
    var optionalInt: Int? {
        switch value {
        case .integer(let integer): integer
        case .number(let number): Int(exactly: number)
        default: nil
        }
    }
    var optionalDouble: Double? {
        switch value {
        case .integer(let integer): Double(integer)
        case .number(let number): number
        default: nil
        }
    }
    var string: String { optionalString ?? "" }
    var bool: Bool { optionalBool ?? false }
    var int: Int { optionalInt ?? 0 }
    var double: Double { optionalDouble ?? 0 }
    var array: [JSON] { if case .list(let items) = value { return items }; return [] }
    var optionalArray: [JSON]? { if case .list(let items) = value { return items }; return nil }
    var object: [String: JSON] { if case .record(let fields) = value { return fields }; return [:] }

    subscript(_ key: String) -> JSON { object[key] ?? .null }
    func contains(_ key: String) -> Bool { object[key] != nil }

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() { self = .null }
        else if let boolean = try? container.decode(Bool.self) { self = .flag(boolean) }
        else if let integer = try? container.decode(Int.self) { self = .number(integer) }
        else if let number = try? container.decode(Double.self) { self = .number(number) }
        else if let text = try? container.decode(String.self) { self = .text(text) }
        else if let array = try? container.decode([JSON].self) { self = .list(array) }
        else { self = try .record(container.decode([String: JSON].self)) }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch value {
        case .null: try container.encodeNil()
        case .text(let text): try container.encode(text)
        case .integer(let integer): try container.encode(integer)
        case .number(let number): try container.encode(number)
        case .flag(let flag): try container.encode(flag)
        case .list(let array): try container.encode(array)
        case .record(let object): try container.encode(object)
        }
    }
}
