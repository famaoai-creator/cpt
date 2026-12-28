import AVFAudio
import Foundation
import SoundAnalysis
import Speech

// Read at most 100 ms at a time. Pipe writes may split individual Int16 samples.
actor PCM {
    let format: AVAudioFormat
    private var count = 0
    private var packets = VoicePackets()
    let framed: Bool
    let live: Bool
    init(framed: Bool = false, live: Bool = false) throws {
        self.framed = framed
        self.live = live
        guard let format = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000,
                                         channels: 1, interleaved: false) else { throw Failure.audio }
        self.format = format
    }

    func next() throws -> AVAudioPCMBuffer? {
        var data = Data()
        if framed {
            guard let block = try packets.next() else { return nil }
            data = block
        }
        while !framed && data.count < 3200 {
            guard let block = try FileHandle.standardInput.read(upToCount: 3200 - data.count),
                  !block.isEmpty else { break }
            data.append(block)
        }
        count += data.count
        guard count > 0, count <= (live ? 460800000 : 960000), data.count.isMultiple(of: 2) else { throw Failure.audio }
        if data.isEmpty { return nil }
        let frames = AVAudioFrameCount(data.count / 2)
        guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames),
              let samples = buffer.int16ChannelData?.pointee else { throw Failure.audio }
        buffer.frameLength = frames
        for i in 0..<Int(frames) {
            samples[i] = Int16(bitPattern: UInt16(data[i * 2]) | UInt16(data[i * 2 + 1]) << 8)
        }
        return buffer
    }
}

@available(macOS 26, *)
func listen(language: String, framed: Bool = false) async throws {
    let live = framed || CommandLine.arguments.dropFirst().first == workerABI
    struct Final: Encodable {
        let type = "caption"
        let seq: Int
        let text: String
    }
    struct Caption: Encodable {
        let schema = "cpt.apple-ai-caption/1"
        let seq, utterance, startMs, endMs: Int
        let text: String
        let final: Bool
    }
    guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language)),
          await SpeechTranscriber.installedLocales.contains(locale) else { throw Failure.assets }
    let transcriber = SpeechTranscriber(locale: locale, preset: .progressiveTranscription)
    let analyzer = SpeechAnalyzer(modules: [transcriber])
    let pcm = try PCM(framed: framed, live: live)
    try await analyzer.prepareToAnalyze(in: pcm.format)
    if framed { try VoicePackets.send(["type":"ready"]) }
    let stream = AsyncThrowingStream<AnalyzerInput, Error>(unfolding: {
        try await pcm.next().map { AnalyzerInput(buffer: $0) }
    })
    async let drain: Void = {
        var events = 0
        var utterance = 0
        var pending = false
        for try await item in transcriber.results {
            events += 1
            let start = item.range.start.seconds
            let end = item.range.end.seconds
            guard events <= (live ? 500000 : 1024), start >= 0, end >= start, end <= (live ? 14401 : 31) else { throw Failure.invalidResult }
            let text = String(item.text.characters)
            if validText(text) {
                if framed {
                    if item.isFinal { try VoicePackets.send(Final(seq: utterance, text: text)) }
                } else {
                    try emit(Caption(seq: events - 1, utterance: utterance, startMs: Int(start * 1000),
                                     endMs: Int(end * 1000), text: text, final: item.isFinal))
                }
                pending = !item.isFinal
                if item.isFinal { utterance += 1 }
            }
        }
        guard !pending else { throw Failure.invalidResult }
    }()
    do {
        _ = try await analyzer.analyzeSequence(stream)
        try await analyzer.finalizeAndFinishThroughEndOfInput()
        try await drain
        if framed { try VoicePackets.send(["type":"end"]) }
        else if live { try emit(["end": true]) }
    } catch {
        await analyzer.cancelAndFinishNow()
        throw error
    }
}

private final class Sounds: NSObject, SNResultsObserving {
    struct Detection: Encodable {
        let name: String
        let confidence: Double
        let startMs: Int
    }
    let events = AsyncThrowingStream<Detection, Error>.makeStream(bufferingPolicy: .bufferingOldest(129))
    func request(_ request: SNRequest, didProduce result: SNResult) {
        guard let window = result as? SNClassificationResult, let top = window.classifications.first,
              validText(top.identifier),
              (0...31).contains(window.timeRange.start.seconds) else { events.continuation.finish(throwing: Failure.invalidResult); return }
        events.continuation.yield(Detection(name: top.identifier, confidence: top.confidence,
                                    startMs: Int(window.timeRange.start.seconds * 1000)))
    }
    func request(_ request: SNRequest, didFailWithError error: Error) { events.continuation.finish(throwing: Failure.audio) }
    func requestDidComplete(_ request: SNRequest) { events.continuation.finish() }
}

func sound() async throws {
    struct Report: Encodable {
        let schema = "cpt.apple-ai-sound/1"
        let windows: [Sounds.Detection]
    }
    let pcm = try PCM()
    let analyzer = SNAudioStreamAnalyzer(format: pcm.format)
    let observer = Sounds()
    try analyzer.add(SNClassifySoundRequest(classifierIdentifier: .version1), withObserver: observer)
    var offset: AVAudioFramePosition = 0
    while let buffer = try await pcm.next() {
        analyzer.analyze(buffer, atAudioFramePosition: offset)
        offset += AVAudioFramePosition(buffer.frameLength)
    }
    analyzer.completeAnalysis()
    var windows = [Sounds.Detection]()
    for try await event in observer.events.stream {
        guard windows.count < 128 else { throw Failure.invalidResult }
        windows.append(event)
    }
    guard !windows.isEmpty else { throw Failure.audio }
    try emit(Report(windows: windows))
}
