import Foundation
import Observation

struct NaroDevice: Codable, Identifiable, Equatable {
    let address: URL
    var name: String
    var id: URL { address }

    func title(_ language: NaroLanguage) -> String {
        if name == "Naro 电脑" { return language(name) }
        if !name.isEmpty { return name }
        if address.path == "/" { return language("当前电脑") }
        return language("设备 {id}", ["id": String(address.lastPathComponent.prefix(6))])
    }
}

@MainActor
@Observable
final class DeviceDirectory {
    private(set) var devices: [NaroDevice]
    private(set) var client: NaroClient?
    private(set) var connecting = false
    private let selectedKey = "naro.ios.selected-device"
    private let directoryKey = "naro.ios.devices"

    init() {
        let defaults = UserDefaults.standard
        devices = defaults.data(forKey: "naro.ios.devices")
            .flatMap { try? JSONDecoder().decode([NaroDevice].self, from: $0) } ?? []
        if let selected = defaults.string(forKey: "naro.ios.selected-device"),
           let address = DevicePairingLink(selected)?.address {
            client = NaroClient(address: address)
        }
    }

    var currentDevice: NaroDevice? {
        guard let client else { return nil }
        return devices.first { $0.address == client.address } ?? NaroDevice(address: client.address, name: "")
    }

    func connect(to link: DevicePairingLink, code: String) async throws {
        guard !connecting else { return }
        connecting = true
        defer { connecting = false }
        let desired = NaroClient(address: link.address)
        let access: JSON
        if DevicePairingLink.isCode(code) {
            access = try await desired.request("/pair", body: ["code": .text(code)])
        } else if code.isEmpty {
            access = try await desired.request("/access")
            guard desired.paired else {
                if access["online"].optionalBool == false {
                    throw NaroProblem("目标电脑未连接，请在目标电脑上打开 Naro。")
                }
                throw NaroProblem("请输入电脑端显示的 8 位配对码。")
            }
        } else {
            throw NaroProblem("请输入电脑端显示的 8 位配对码。")
        }

        let existing = devices.first { $0.address == link.address }?.name ?? ""
        save(NaroDevice(address: link.address, name: access["name"].optionalString ?? existing))
        client = desired
        UserDefaults.standard.set(link.address.absoluteString, forKey: selectedKey)
    }

    func select(_ device: NaroDevice) {
        guard client?.address != device.address else { return }
        client = NaroClient(address: device.address)
        UserDefaults.standard.set(device.address.absoluteString, forKey: selectedKey)
    }

    func refresh(_ target: NaroClient) async {
        do {
            let access = try await target.request("/access")
            if client === target, target.paired, let name = access["name"].optionalString,
               name != currentDevice?.name {
                save(NaroDevice(address: target.address, name: name))
            }
        } catch {
            // Transport updates online state while retaining a valid pairing during network loss.
        }
    }

    func disconnect(_ target: NaroClient) async throws {
        do {
            _ = try await target.request("/logout", body: [:])
        } catch let error as NaroProblem where error.status == 401 {
            // The existing pairing has already expired on the computer.
        }
        target.clearCredential()
        devices.removeAll { $0.address == target.address }
        persist()
        if client === target {
            client = nil
            UserDefaults.standard.removeObject(forKey: selectedKey)
        }
    }

    private func save(_ device: NaroDevice) {
        if let index = devices.firstIndex(where: { $0.address == device.address }) {
            devices[index] = device
        } else {
            devices.append(device)
        }
        persist()
    }

    private func persist() {
        if let data = try? JSONEncoder().encode(devices) {
            UserDefaults.standard.set(data, forKey: directoryKey)
        }
    }
}
