import Foundation
import ImageIO
import ImagePlayground
import UniformTypeIdentifiers
import Vision

func inspectImage(_ image: CGImage) throws {
    struct Label: Encodable {
        let name: String
        let confidence: Float
    }
    struct Inspection: Encodable {
        let schema = "cpt.apple-ai-vision/1"
        let labels: [Label]
        let barcodes: [String]
    }
    let classify = VNClassifyImageRequest()
    let detect = VNDetectBarcodesRequest()
    try VNImageRequestHandler(cgImage: image).perform([classify, detect])
    let labels = (classify.results ?? []).prefix(5).map { Label(name: $0.identifier, confidence: $0.confidence) }
    let codes = (detect.results ?? []).map { $0.symbology.rawValue }
    guard codes.count <= 128, codes.allSatisfy(validText), labels.allSatisfy({ validText($0.name) }) else { throw Failure.invalidResult }
    try emit(Inspection(labels: labels, barcodes: codes))
}

// ImageCreator is the headless API in the macOS 26 SDK. The newer UI requires an app.
@available(macOS 26, *)
func illustration(_ prompt: String) async throws -> Data {
    do {
        let creator = try await ImageCreator()
        guard creator.availableStyles.contains(.illustration) else { throw Failure.art }
        for try await image in creator.images(for: [.text(prompt)], style: .illustration, limit: 1) {
            let data = NSMutableData()
            guard let dest = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil)
            else { throw Failure.art }
            CGImageDestinationAddImage(dest, image.cgImage, nil)
            guard CGImageDestinationFinalize(dest), data.length <= (8 << 20) else { throw Failure.art }
            return data as Data
        }
    } catch ImageCreator.Error.notSupported { throw Failure.unsupportedArt }
    catch { throw Failure.art }
    throw Failure.art
}
