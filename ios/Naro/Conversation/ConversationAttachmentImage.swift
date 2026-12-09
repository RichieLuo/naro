import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum ConversationAttachmentImage {
    static let uploadLimit = 1_000_000
    static let compressionFailed = "图片无法压缩到 1 MB 以下。"

    static func prepare(_ data: Data) -> (Data, String)? {
        if data.count < uploadLimit, let ext = fileExtension(data) { return (data, ext) }
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              CGImageSourceGetCount(source) > 0 else { return nil }
        var maxDimension = 2304
        while true {
            let options: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: maxDimension,
            ]
            guard let pixels = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
            let transparent = hasTransparency(pixels)
            let format = transparent ? UTType.png : UTType.jpeg
            let qualities: [Double?] = transparent ? [nil] : [0.87, 0.76, 0.65]
            for quality in qualities {
                let encoded = NSMutableData()
                guard let destination = CGImageDestinationCreateWithData(
                    encoded, format.identifier as CFString, 1, nil
                ) else { continue }
                let settings: [CFString: Any] = quality.map { [kCGImageDestinationLossyCompressionQuality: $0] } ?? [:]
                CGImageDestinationAddImage(destination, pixels, settings as CFDictionary)
                if CGImageDestinationFinalize(destination), encoded.length > 0, encoded.length < uploadLimit {
                    return (encoded as Data, transparent ? "png" : "jpg")
                }
            }
            let edge = max(pixels.width, pixels.height)
            guard edge > 1 else { return nil }
            maxDimension = max(1, edge * 3 / 4)
        }
    }

    private static func fileExtension(_ data: Data) -> String? {
        let header = [UInt8](data.prefix(12))
        if header.starts(with: [137, 80, 78, 71, 13, 10, 26, 10]) { return "png" }
        if header.starts(with: [255, 216, 255]) { return "jpg" }
        if header.starts(with: [71, 73, 70, 56]) { return "gif" }
        if header.count == 12, header.starts(with: [82, 73, 70, 70]),
           Array(header.suffix(4)) == [87, 69, 66, 80] { return "webp" }
        return nil
    }

    private static func hasTransparency(_ image: CGImage) -> Bool {
        switch image.alphaInfo {
        case .none, .noneSkipFirst, .noneSkipLast:
            return false
        default:
            break
        }
        guard let alpha = CGContext(data: nil, width: image.width, height: image.height,
                                    bitsPerComponent: 8, bytesPerRow: image.width,
                                    space: CGColorSpaceCreateDeviceGray(),
                                    bitmapInfo: CGImageAlphaInfo.alphaOnly.rawValue),
              let bytes = alpha.data else { return true }
        alpha.setBlendMode(.copy)
        alpha.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        let buffer = bytes.assumingMemoryBound(to: UInt8.self)
        for y in 0..<image.height {
            let row = UnsafeBufferPointer(start: buffer + y * alpha.bytesPerRow, count: image.width)
            if row.contains(where: { $0 != 255 }) { return true }
        }
        return false
    }
}
