import Foundation
import FoundationModels

struct Request: Decodable {
    let text: String
    let history: [String]?
}

struct Reply: Encodable {
    let schema = "cpt.voice-reply/1"
    let text: String
}

@available(macOS 26, *)
@Generable struct SpokenReply {
    @Guide(description: "A short direct spoken answer to the current utterance.")
    var answer: String
}

#if !CPT_AI_BUNDLE
@main
#endif
struct VoiceReason {
    static func main() async {
        guard #available(macOS 26, *) else { fail("macOS 26 or later is required") }
        let args = CommandLine.arguments
        guard args.count == 4, args[1] == "cpt.voice-reason/1", args[2] == "system" else {
            fail("expected cpt.voice-reason/1 system <language>")
        }
        let model = SystemLanguageModel.default
        guard model.availability == .available, model.supportsLocale(Locale(identifier: args[3])) else {
            fail("the system model or requested language is unavailable")
        }
        do {
            let bytes = try FileHandle.standardInput.read(upToCount: 256 * 1024 + 1) ?? Data()
            guard bytes.count <= 256 * 1024 else { fail("reasoning request is too large") }
            let request = try JSONDecoder().decode(Request.self, from: bytes)
            guard !request.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                fail("reasoning requires nonempty text")
            }
            let session = LanguageModelSession(model: model, instructions: """
                Give a direct answer in one short spoken sentence in language \(args[3]).
                Use the supplied utterances as evidence. Apply the latest explicit correction.
                Preserve names, dates, numbers, and negation. If a required fact is missing,
                ask one short question.
                """)
            let history = (request.history ?? []).joined(separator: "\n")
            let response = try await session.respond(
                to: "Earlier utterances (oldest first):\n\(history)\nCurrent utterance:\n\(request.text)",
                generating: SpokenReply.self
            )
            let text = response.content.answer.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { fail("the model returned an empty answer") }
            print(String(decoding: try JSONEncoder().encode(Reply(text: text)), as: UTF8.self))
        } catch {
            fail("generation failed (\(type(of: error)))")
        }
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("macOS reasoning: \(message)\n".utf8))
        exit(1)
    }
}
