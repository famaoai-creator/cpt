import Foundation
import Vision

struct ScreenReport: Encodable {
    let schema = "cpt.meeting-screen-ocr/1"
    let lines: [String]
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard arguments.count == 2, arguments[0] == "cpt.meeting-screen-ocr/1" else {
    FileHandle.standardError.write(Data("expected cpt.meeting-screen-ocr/1 <language>\n".utf8))
    exit(EXIT_FAILURE)
}

do {
    let limit = 16 * 1024 * 1024
    var data = Data()
    while data.count <= limit,
          let batch = try FileHandle.standardInput.read(upToCount: min(64 * 1024, limit + 1 - data.count)),
          !batch.isEmpty {
        data.append(batch)
    }
    guard !data.isEmpty, data.count <= limit else {
        FileHandle.standardError.write(Data("invalid PNG size\n".utf8))
        exit(EXIT_FAILURE)
    }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    let available = try request.supportedRecognitionLanguages()
    let language = arguments[1]
    guard let primary = available.first(where: { $0 == language })
        ?? available.first(where: { $0.hasPrefix(language + "-") }) else {
        FileHandle.standardError.write(Data("unsupported OCR language\n".utf8))
        exit(EXIT_FAILURE)
    }
    request.recognitionLanguages = [primary]
    if primary != "en-US", available.contains("en-US") {
        request.recognitionLanguages.append("en-US")
    }
    try VNImageRequestHandler(data: data).perform([request])
    let lines = (request.results ?? []).compactMap { observation -> String? in
        guard let text = observation.topCandidates(1).first?.string,
            !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return nil }
        return String(text.prefix(256))
    }
    FileHandle.standardOutput.write(try JSONEncoder().encode(ScreenReport(lines: Array(lines.prefix(48)))))
    FileHandle.standardOutput.write(Data([10]))
} catch {
    FileHandle.standardError.write(Data("screen OCR failed\n".utf8))
    exit(EXIT_FAILURE)
}
