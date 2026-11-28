import Foundation
import Security

struct PairingCredential: Codable {
    let name: String
    let value: String
    let expires: Date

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
