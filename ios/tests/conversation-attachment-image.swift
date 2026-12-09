import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

@main
struct ConversationAttachmentImageTests {
    static func main() {
        let small = makePNG(width: 7, height: 4, transparent: true)
        let unchanged = ConversationAttachmentImage.prepare(small)
        precondition(unchanged?.0 == small && unchanged?.1 == "png")

        for (transparent, format) in [(false, "jpg"), (true, "png")] {
            let original = makePNG(width: 1400, height: 900, transparent: transparent)
            precondition(original.count > 1_000_000)
            guard let (packed, extensionName) = ConversationAttachmentImage.prepare(original),
                  let source = CGImageSourceCreateWithData(packed as CFData, nil),
                  let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
                preconditionFailure("Expected a decodable compressed image")
            }
            precondition(packed.count < 1_000_000 && extensionName == format)
            precondition(abs(Double(image.width) / Double(image.height) - 1400.0 / 900.0) < 0.01)
            if transparent {
                precondition(image.alphaInfo == .premultipliedLast || image.alphaInfo == .premultipliedFirst || image.alphaInfo == .last)
            }
            print("\(format): \(original.count) -> \(packed.count) bytes")
        }
        precondition(ConversationAttachmentImage.prepare(Data(repeating: 0, count: 1_100_000)) == nil)
    }

    private static func makePNG(width: Int, height: Int, transparent: Bool) -> Data {
        var seed: UInt32 = 132
        var pixels = [UInt8](repeating: transparent ? 165 : 255, count: width * height * 4)
        for index in pixels.indices where index % 4 != 3 {
            seed = seed &* 1_664_525 &+ 1_013_904_223
            pixels[index] = UInt8(seed >> 24) % (transparent ? 165 : 255)
        }
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let alpha: CGImageAlphaInfo = transparent ? .premultipliedLast : .noneSkipLast
        let provider = CGDataProvider(data: Data(pixels) as CFData)!
        let image = CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
            bytesPerRow: width * 4, space: colorSpace, bitmapInfo: CGBitmapInfo(rawValue: alpha.rawValue),
            provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
        )!
        let encoded = NSMutableData()
        let destination = CGImageDestinationCreateWithData(encoded, UTType.png.identifier as CFString, 1, nil)!
        CGImageDestinationAddImage(destination, image, nil)
        precondition(CGImageDestinationFinalize(destination))
        return encoded as Data
    }
}
