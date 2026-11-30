import CryptoKit
import Foundation
import Security

struct PairingCredential: Codable {
    let name: String
    let value: String
    let expires: Date
    var clientID: String?

    var header: String { name + "=" + value }

    private static let service = "chat.bato.naro.ios.pairing"

    private static func query(for address: URL) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: address.absoluteString,
        ]
    }

    static func read(for address: URL) -> PairingCredential? {
        var item = query(for: address)
        item[kSecReturnData as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(item as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data,
              let credential = try? JSONDecoder().decode(Self.self, from: data) else { return nil }
        guard credential.expires > .now else {
            clear(for: address)
            return nil
        }
        return credential
    }

    func save(for address: URL) throws {
        let data = try JSONEncoder().encode(self)
        let item = Self.query(for: address)
        let update = [kSecValueData as String: data]
        let status = SecItemUpdate(item as CFDictionary, update as CFDictionary)
        if status == errSecSuccess { return }
        guard status == errSecItemNotFound else { throw CredentialError() }
        var newItem = item
        newItem[kSecValueData as String] = data
        newItem[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        guard SecItemAdd(newItem as CFDictionary, nil) == errSecSuccess else { throw CredentialError() }
    }

    static func clear(for address: URL) {
        SecItemDelete(query(for: address) as CFDictionary)
    }

    private struct CredentialError: LocalizedError {
        var errorDescription: String? { "无法保存配对凭证" }
    }
}

struct RelayAccountSession: Codable, Equatable {
    let relayURL: String
    let userID: String
    let provider: String
    let sessionToken: String

    private static let service = "chat.bato.naro.ios.account"
    private static let accountKey = "primary"

    private static var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: accountKey,
        ]
    }

    static func read() -> RelayAccountSession? {
        var item = query
        item[kSecReturnData as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(item as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data,
              let session = try? JSONDecoder().decode(Self.self, from: data) else { return nil }
        return session
    }

    func save() throws {
        let data = try JSONEncoder().encode(self)
        let status = SecItemUpdate(Self.query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if status == errSecSuccess { return }
        var item = Self.query
        item[kSecValueData as String] = data
        item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else {
            throw NaroProblem("无法保存登录状态")
        }
    }

    static func clear() {
        SecItemDelete(query as CFDictionary)
    }
}

enum NaroClientIdentity {
    private static let service = "chat.bato.naro.ios.keypair"
    private static let account = "p256-v2"

    private static var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }

    static func loadOrCreate() throws -> P256.Signing.PrivateKey {
        var item = query
        item[kSecReturnData as String] = true
        item[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        if SecItemCopyMatching(item as CFDictionary, &result) == errSecSuccess,
           let data = result as? Data,
           let key = try? P256.Signing.PrivateKey(rawRepresentation: data) {
            return key
        }
        let key = P256.Signing.PrivateKey()
        var newItem = query
        newItem[kSecValueData as String] = key.rawRepresentation
        newItem[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        SecItemDelete(query as CFDictionary)
        guard SecItemAdd(newItem as CFDictionary, nil) == errSecSuccess else {
            throw NaroProblem("无法生成设备安全密钥")
        }
        return key
    }

    static func uncompressedPublicKeyBytes(for key: P256.Signing.PrivateKey) -> Data {
        Data([0x04]) + key.publicKey.rawRepresentation
    }

    static func signBase64URL(_ message: Data, with key: P256.Signing.PrivateKey) throws -> String {
        let sig = try key.signature(for: message)
        return base64URL(sig.rawRepresentation)
    }

    static func base64URL(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}
