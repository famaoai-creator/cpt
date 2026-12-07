import AVFAudio
import Foundation

struct Request: Decodable {
    let text: String
}

enum WorkerError: String, Error {
    case arguments, input, voiceUnavailable, invalidAudio, cancelled, timeout, conversion
}

final class Synthesis: NSObject, AVSpeechSynthesizerDelegate {
    private let lock = NSLock()
    private var file: AVAudioFile?
    private var frames: AVAudioFramePosition = 0
    private var result: Result<Void, Error>?
    private let url: URL

    init(url: URL) { self.url = url }

    func receive(_ buffer: AVAudioBuffer) {
        lock.lock()
        defer { lock.unlock() }
        guard result == nil else { return }
        do {
            guard let pcm = buffer as? AVAudioPCMBuffer, pcm.format.sampleRate > 0 else {
                throw WorkerError.invalidAudio
            }
            guard pcm.frameLength > 0 else { return }
            frames += AVAudioFramePosition(pcm.frameLength)
            guard Double(frames) <= pcm.format.sampleRate * 30 else { throw WorkerError.invalidAudio }
            if file == nil {
                file = try AVAudioFile(forWriting: url, settings: pcm.format.settings,
                                       commonFormat: pcm.format.commonFormat,
                                       interleaved: pcm.format.isInterleaved)
            }
            try file?.write(from: pcm)
        } catch {
            result = .failure(error)
            file = nil
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        lock.lock()
        defer { lock.unlock() }
        file = nil
        if result == nil {
            result = frames > 0 ? .success(()) : .failure(WorkerError.invalidAudio)
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        lock.lock()
        defer { lock.unlock() }
        file = nil
        if result == nil { result = .failure(WorkerError.cancelled) }
    }

    func wait() throws {
        let deadline = ProcessInfo.processInfo.systemUptime + 20
        repeat {
            let completed = lock.withLock { result }
            if let completed { return try completed.get() }
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        } while ProcessInfo.processInfo.systemUptime < deadline
        throw WorkerError.timeout
    }
}

func run() throws {
    let args = CommandLine.arguments
    guard args.count == 5, args[1] == "cpt.voice-tts/1" else { throw WorkerError.arguments }
    let data = try FileHandle.standardInput.read(upToCount: 128 * 1024 + 1) ?? Data()
    guard data.count <= 128 * 1024 else { throw WorkerError.input }
    let request = try JSONDecoder().decode(Request.self, from: data)
    guard request.text.utf8.count <= 32 * 1024,
          !request.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
        throw WorkerError.input
    }
    let voice = args[2] == "system"
        ? AVSpeechSynthesisVoice(language: args[3])
        : AVSpeechSynthesisVoice(identifier: args[2])
    guard let voice, Locale.Language(identifier: voice.language).languageCode
            == Locale.Language(identifier: args[3]).languageCode else {
        throw WorkerError.voiceUnavailable
    }

    let output = URL(fileURLWithPath: args[4])
    let directory = output.deletingLastPathComponent().appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false,
                                            attributes: [.posixPermissions: 0o700])
    defer { try? FileManager.default.removeItem(at: directory) }
    let original = directory.appendingPathComponent("speech.caf")
    let wav = directory.appendingPathComponent("speech.wav")
    let synthesis = Synthesis(url: original)
    let utterance = AVSpeechUtterance(string: request.text)
    utterance.voice = voice
    let synthesizer = AVSpeechSynthesizer()
    synthesizer.delegate = synthesis
    DispatchQueue.main.async {
        synthesizer.write(utterance) { synthesis.receive($0) }
    }
    try withExtendedLifetime(synthesizer) { try synthesis.wait() }

    let conversion = Process()
    conversion.executableURL = URL(fileURLWithPath: "/usr/bin/afconvert")
    conversion.arguments = ["-f", "WAVE", "-d", "LEI16@16000", "-c", "1", original.path, wav.path]
    try conversion.run()
    conversion.waitUntilExit()
    guard conversion.terminationStatus == 0 else { throw WorkerError.conversion }
    let audio = try AVAudioFile(forReading: wav)
    guard audio.length > 0, audio.length <= 480_000 else { throw WorkerError.invalidAudio }
    try FileManager.default.moveItem(at: wav, to: output)
}

do {
    try run()
} catch let error as WorkerError {
    FileHandle.standardError.write(Data("macOS AVSpeech TTS: \(error.rawValue)\n".utf8))
    exit(1)
} catch {
    FileHandle.standardError.write(Data("macOS AVSpeech TTS failed: \(type(of: error))\n".utf8))
    exit(1)
}
