import Foundation
import Vision

@main struct DocumentOCR {
    static func main() async {
        do {
            guard #available(macOS 26, *) else {
                fail("macOS 26 or later is required")
            }
            guard CommandLine.arguments.count == 2 else { fail("expected an image path") }
            let input = URL(fileURLWithPath: CommandLine.arguments[1])
            var request = RecognizeDocumentsRequest()
            request.textRecognitionOptions.automaticallyDetectLanguage = true
            let observations = try await request.perform(on: input)
            for observation in observations {
                let document = observation.document
                print(document.text.transcript)
                for table in document.tables {
                    let width = table.columns.count
                    guard width > 0, !table.rows.isEmpty else { continue }
                    print()
                    for row in table.rows.indices {
                        let cells = (0..<width).map { column -> String in
                            guard let cell = table.cell(row: row, col: column),
                                  cell.rowRange.lowerBound == row,
                                  cell.columnRange.lowerBound == column else { return "" }
                            return cell.content.text.transcript
                                .replacingOccurrences(of: "\\", with: "\\\\")
                                .replacingOccurrences(of: "|", with: "\\|")
                                .split(whereSeparator: \.isNewline).joined(separator: " ")
                        }
                        print("| " + cells.joined(separator: " | ") + " |")
                        if row == 0 {
                            print("| " + Array(repeating: "---", count: width).joined(separator: " | ") + " |")
                        }
                    }
                }
            }
        } catch {
            fail("Vision document recognition failed: \(error)")
        }
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("\(message)\n".utf8))
        exit(1)
    }
}
