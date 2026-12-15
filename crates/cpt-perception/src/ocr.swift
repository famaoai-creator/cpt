import Foundation
import Vision
import ImageIO
import CoreGraphics
// Flatten onto white at 2x: transparent backgrounds and small text defeat recognition.
let url = URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL
guard let src = CGImageSourceCreateWithURL(url, nil), let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else {
    FileHandle.standardError.write("cannot open image\n".data(using: .utf8)!); exit(1)
}
let w = img.width * 2, h = img.height * 2
let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                    space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
ctx.interpolationQuality = .high
ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
let req = VNRecognizeTextRequest()
req.recognitionLevel = .accurate
req.recognitionLanguages = CommandLine.arguments[2].split(separator: ",").map(String.init)
req.usesLanguageCorrection = true
do { try VNImageRequestHandler(cgImage: ctx.makeImage()!).perform([req]) } catch {
    FileHandle.standardError.write("\(error)\n".data(using: .utf8)!); exit(1)
}
for o in req.results ?? [] { if let t = o.topCandidates(1).first { print(t.string) } }
