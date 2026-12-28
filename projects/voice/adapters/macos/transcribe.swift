import AVFAudio
import Foundation
import Speech

struct Segment: Encodable {
    let start_ms: Int
    let end_ms: Int
    let text: String
}

struct Transcript: Encodable {
    let schema = "cpt.voice-transcript/1"
    let segments: [Segment]
}

enum RecognitionFailure: String, Error {
    case localeUnavailable, assetsNotInstalled, invalidAudio
}

#if !CPT_AI_BUNDLE
@main
#endif
struct VoiceTranscribe {
    static func main() async {
        guard #available(macOS 26, *) else { fail("macOS 26 or later is required") }
        let args = CommandLine.arguments
        let preparing = args.count == 4 && args[1] == "--prepare"
        guard preparing || (args.count == 6 && args[1] == "cpt.voice-transcribe/1") else {
            fail("expected --prepare <speech|dictation> <language> or cpt.voice-transcribe/1 <speech|dictation> <language> <track> <wav>")
        }
        do {
            let language = Locale(identifier: args[3])
            let file = preparing ? nil : URL(fileURLWithPath: args[5])
            let segments: [Segment]
            switch args[2] {
            case "speech":
                guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: language) else {
                    throw RecognitionFailure.localeUnavailable
                }
                let module = SpeechTranscriber(locale: locale, preset: .transcription)
                if let file {
                    guard await SpeechTranscriber.installedLocales.contains(locale) else {
                        throw RecognitionFailure.assetsNotInstalled
                    }
                    segments = try await transcribe(module, file: file) { String($0.text.characters) }
                } else {
                    try await prepare(module)
                    return
                }
            case "dictation":
                guard let locale = await DictationTranscriber.supportedLocale(equivalentTo: language) else {
                    throw RecognitionFailure.localeUnavailable
                }
                let module = DictationTranscriber(locale: locale, preset: .timeIndexedLongDictation)
                if let file {
                    guard await DictationTranscriber.installedLocales.contains(locale) else {
                        throw RecognitionFailure.assetsNotInstalled
                    }
                    segments = try await transcribe(module, file: file) { String($0.text.characters) }
                } else {
                    try await prepare(module)
                    return
                }
            default:
                fail("select speech or dictation as the model")
            }
            print(String(decoding: try JSONEncoder().encode(Transcript(segments: segments)), as: UTF8.self))
        } catch let failure as RecognitionFailure {
            fail(failure.rawValue)
        } catch {
            fail("recognition failed (\(type(of: error)))")
        }
    }

    @available(macOS 26, *)
    static func prepare(_ module: any SpeechModule) async throws {
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [module]) {
            try await request.downloadAndInstall()
        }
    }

    @available(macOS 26, *)
    static func transcribe<Module: SpeechModule>(
        _ module: Module, file: URL, text: @escaping @Sendable (Module.Result) -> String
    ) async throws -> [Segment] {
        let audio = try AVAudioFile(forReading: file)
        let rate = audio.processingFormat.sampleRate
        guard rate > 0 else { throw RecognitionFailure.invalidAudio }
        let duration = Int(Double(audio.length) * 1000 / rate)
        let analyzer = SpeechAnalyzer(modules: [module])
        // Drain final results while the analyzer runs. The input WAV is already on disk.
        async let result: [Segment] = {
            var segments: [Segment] = []
            for try await item in module.results where item.isFinal {
                let startSeconds = item.range.start.seconds
                let endSeconds = item.range.end.seconds
                guard startSeconds.isFinite, endSeconds.isFinite else { continue }
                let start = min(duration, Int((max(0, startSeconds) * 1000).rounded()))
                let end = min(duration, Int((max(0, endSeconds) * 1000).rounded()))
                let nonoverlappingStart = max(start, segments.last?.end_ms ?? 0)
                let value = text(item).trimmingCharacters(in: .whitespacesAndNewlines)
                if nonoverlappingStart < end, !value.isEmpty {
                    segments.append(Segment(start_ms: nonoverlappingStart, end_ms: end, text: value))
                }
            }
            return segments
        }()
        do {
            try await analyzer.start(inputAudioFile: audio, finishAfterFile: true)
            return try await result
        } catch {
            await analyzer.cancelAndFinishNow()
            throw error
        }
    }

    static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("macOS STT: \(message)\n".utf8))
        exit(1)
    }
}
