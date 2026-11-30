import Foundation

struct DevicePairingLink: Equatable {
    let address: URL
    let code: String?
    let inviteID: String?
    let inviteSecret: String?

    var isRemoteDevice: Bool { address.path != "/" }
    var hasInvite: Bool { inviteID != nil && inviteSecret != nil }

    init?(_ input: String) {
        guard var parts = URLComponents(string: input.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = parts.scheme?.lowercased(),
              let host = parts.host?.lowercased(), !host.isEmpty,
              parts.user == nil, parts.password == nil, parts.query == nil,
              parts.port.map({ (1...65535).contains($0) }) ?? true else { return nil }
        let isLoopback = ["127.0.0.1", "[::1]", "::1"].contains(host)
        guard scheme == "https" || (scheme == "http" && isLoopback) else { return nil }

        var path = parts.percentEncodedPath
        if path.isEmpty { path = "/" }
        if path != "/" {
            if !path.hasSuffix("/") { path += "/" }
            guard path.range(of: "\\A/devices/[0-9a-f]{32}/\\z", options: .regularExpression) != nil else { return nil }
        }

        var parsedCode: String?
        var parsedInviteID: String?
        var parsedInviteSecret: String?
        if let fragment = parts.percentEncodedFragment {
            if fragment.hasPrefix("invite=") {
                let token = String(fragment.dropFirst(7))
                let pieces = token.split(separator: ".", omittingEmptySubsequences: false)
                guard pieces.count == 3, pieces[0] == "v2",
                      pieces[1].count == 32,
                      pieces[1].allSatisfy({ ("0"..."9").contains($0) || ("a"..."f").contains($0) }),
                      pieces[2].count >= 32 else { return nil }
                parsedInviteID = String(pieces[1])
                parsedInviteSecret = String(pieces[2])
            } else if fragment.hasPrefix("pair=") {
                // Legacy 8-digit code is only valid on local loopback; remote requires v2 invite.
                guard path == "/" && isLoopback else { return nil }
                let value = String(fragment.dropFirst(5))
                guard Self.isCode(value) else { return nil }
                parsedCode = value
            } else {
                return nil
            }
        }
        code = parsedCode
        inviteID = parsedInviteID
        inviteSecret = parsedInviteSecret

        parts.scheme = scheme
        parts.host = host
        parts.percentEncodedPath = path
        parts.fragment = nil
        if (scheme == "https" && parts.port == 443) || (scheme == "http" && parts.port == 80) {
            parts.port = nil
        }
        guard let address = parts.url else { return nil }
        self.address = address
    }

    static func isCode(_ code: String) -> Bool {
        code.utf8.count == 8 && code.utf8.allSatisfy { (48...57).contains($0) }
    }
}
