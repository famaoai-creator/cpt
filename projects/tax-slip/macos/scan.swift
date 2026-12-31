// Private helper for cpt-tax-slip. stdout is a bounded pipe to the parent only.
import Foundation
import ImageIO
import Vision

func recognize(_ data: Data) throws -> [String: Any]? {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil),
          CGImageSourceGetCount(source) == 1,
          let meta = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
          let width = meta[kCGImagePropertyPixelWidth] as? Int,
          let height = meta[kCGImagePropertyPixelHeight] as? Int,
          width > 0, height > 0, width <= 24000000 / height else { return nil }
    let codes = VNDetectBarcodesRequest()
    codes.symbologies = [.qr]
    let text = VNRecognizeTextRequest()
    text.recognitionLanguages = ["ja-JP", "en-US"]
    text.usesLanguageCorrection = false
    try VNImageRequestHandler(data: data).perform([codes, text])
    guard let results = codes.results, results.count == 1,
          let qr = results.first?.payloadStringValue,
          let rows = text.results, rows.count <= 256 else { return nil }

    return verify(qr, rows.compactMap { $0.topCandidates(1).first?.string })
}

func verify(_ qr: String, _ lines: [String]) -> [String: Any]? {
    guard qr.utf8.count == 255, qr.utf8.allSatisfy({ (48...57).contains($0) }) else { return nil }
    // Observed Tokyo layout only. Require independent printed matches for every field.
    let digits = Array(qr.utf8)
    func field(_ range: Range<Int>) -> String { String(decoding: digits[range], as: UTF8.self) }
    let agency = field(97..<102), category = field(60..<63), number = field(78..<90)
    let formatted = field(78..<83) + "-" + field(83..<88) + "-" + field(88..<90)
    let amounts = lines.filter { $0.hasPrefix("¥") || $0.hasPrefix("￥") }
    let values = amounts.map {
        $0.dropFirst().replacingOccurrences(of: ",", with: "").replacingOccurrences(of: "円", with: "")
    }
    guard lines.contains(agency), lines.contains(category), lines.contains(field(90..<96)),
          lines.filter({ $0 == formatted }).count >= 2,
          values.count >= 2, let value = values.first, values.allSatisfy({ $0 == value }),
          let tax = Int(value), (1..<10000000).contains(tax),
          field(46..<53) == String(format: "%07d", tax) else { return nil }
    return ["agency": agency, "number": number, "category": category, "tax_yen": tax]
}

#if SCAN_TEST
var sample = Array(repeating: Character("0"), count: 255)
for (offset, digits) in [(46,"0012000"), (60,"123"), (78,"111112222233"), (90,"444444"), (97,"55555")] {
    sample.replaceSubrange(offset..<(offset + digits.count), with: digits)
}
let code = String(sample)
let printRows = ["55555","123","11111-22222-33","11111-22222-33","444444","¥12,000円","¥12,000円"]
precondition(verify(code, printRows)?["tax_yen"] as? Int == 12000)
for i in printRows.indices {
    var mismatch = printRows
    mismatch[i] = "wrong"
    precondition(verify(code, mismatch) == nil)
}
precondition(verify(code, printRows + ["¥11,000円"]) == nil)
precondition(verify(String(code.dropFirst()), printRows) == nil)
precondition(verify(code.replacingOccurrences(of: "55555", with: "55556"), printRows) == nil)
#else
do {
    guard isatty(STDOUT_FILENO) == 0,
          let data = try FileHandle.standardInput.read(upToCount: 10485761), data.count <= 10485760,
          let result = try recognize(data) else { exit(2) }
    try FileHandle.standardOutput.write(contentsOf: JSONSerialization.data(withJSONObject: result))
} catch { exit(2) }
#endif
