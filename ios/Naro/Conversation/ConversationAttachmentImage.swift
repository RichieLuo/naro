import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum ConversationAttachmentImage {
    static func prepare(_ data: Data, originalExtension: String?) -> (Data, String)? {
        let original = originalExtension.map { (data, $0) }
        guard data.count > 256 * 1024 || original == nil else { return original }
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return original }
        // Preserve animated images and their encoding.
        guard CGImageSourceGetCount(source) == 1 else { return original }
        var best = original
        for maxDimension in [2304, 1800, 1440] {
            let options: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: maxDimension,
            ]
            guard let pixels = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { continue }
            let transparent = hasTransparency(pixels)
            let format = transparent ? UTType.png : UTType.jpeg
            let encoded = NSMutableData()
            guard let destination = CGImageDestinationCreateWithData(
                encoded, format.identifier as CFString, 1, nil
            ) else { continue }
            let settings: [CFString: Any] = transparent ? [:] : [kCGImageDestinationLossyCompressionQuality: 0.87]
            CGImageDestinationAddImage(destination, pixels, settings as CFDictionary)
            guard CGImageDestinationFinalize(destination) else { continue }
            let candidate = encoded as Data
            if best.map({ candidate.count < $0.0.count }) ?? true {
                best = (candidate, transparent ? "png" : "jpg")
            }
            if let best, best.0.count <= 384 * 1024 { break }
        }
        return best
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
