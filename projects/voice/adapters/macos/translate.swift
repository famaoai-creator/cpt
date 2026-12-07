import Foundation
import Translation

struct Request: Decodable {
    let text: String
}

struct Reply: Encodable {
    let schema = "cpt.voice-text-translation/1"
    let text: String
}

@main struct Worker {
    static func main() async {
        guard #available(macOS 26, *) else { fail("macOS 26 or later is required") }
        let args = CommandLine.arguments
        guard args.count == 5, args[1] == "cpt.voice-text-translate/1", args[2] == "system" else {
            fail("expected cpt.voice-text-translate/1 system <source-language> <target-language>")
        }
        let source = Locale.Language(identifier: args[3])
        let target = Locale.Language(identifier: args[4])
        do {
            let bytes = try FileHandle.standardInput.read(upToCount: 128 * 1024 + 1) ?? Data()
            guard bytes.count <= 128 * 1024 else { fail("translation request is too large") }
            let request = try JSONDecoder().decode(Request.self, from: bytes)
            guard !request.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                fail("translation requires nonempty text")
            }
            let availability = await LanguageAvailability().status(from: source, to: target)
            guard availability == .installed else {
                fail("install the source and target language assets in macOS before use")
            }
            let session = TranslationSession(installedSource: source, target: target)
            let text = try await session.translate(request.text).targetText
            guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                fail("translation returned empty text")
            }
            print(String(decoding: try JSONEncoder().encode(Reply(text: text)), as: UTF8.self))
        } catch {
            // Translation failures can include source text from the system service.
            fail("translation failed (\(type(of: error)))")
        }
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("macOS translation: \(message)\n".utf8))
        exit(1)
    }
}
