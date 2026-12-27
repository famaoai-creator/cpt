import Foundation
import FoundationModels
import ImagePlayground
import NaturalLanguage
import SoundAnalysis
import Speech

let workerABI = "cpt.ai-worker/1"

@available(macOS 26, *)
extension Engine {
    func greedy(_ maximum: Int) -> GenerationOptions {
        #if compiler(>=6.4)
        return GenerationOptions(samplingMode: .greedy, maximumResponseTokens: maximum)
        #else
        return GenerationOptions(sampling: .greedy, maximumResponseTokens: maximum)
        #endif
    }

    func capabilities() async -> [String: String] {
        let modelStatus: String
        switch problem {
        case nil: modelStatus = "available"
        case .disabled: modelStatus = "disabled"
        case .preparing: modelStatus = "missing"
        case .language, .device: modelStatus = "unsupported"
        default: modelStatus = "unknown"
        }
        let lang = NLLanguage(rawValue: language)
        let embedding = NLContextualEmbedding(language: lang)
        let vectors = embedding.map { $0.hasAvailableAssets ? "available" : "missing" } ?? "unsupported"
        var caps = Dictionary(uniqueKeysWithValues: ["generate", "summarize", "stream", "extract"].map { ($0, modelStatus) })
        caps["describe"] = modelStatus == "available" ? (vision ? "available" : "unsupported") : modelStatus
        caps["embed"] = vectors
        caps["search"] = vectors
        caps["rerank"] = vectors == "available" ? modelStatus : vectors
        caps["ask"] = caps["rerank"]
        #if compiler(>=6.4)
        if #available(macOS 27, *), modelStatus == "available", !model.capabilities.contains(.toolCalling) {
            caps["ask"] = "unsupported"
        }
        #endif
        caps["entities"] = NLTagger.availableTagSchemes(for: .word, language: lang).contains(.nameType) ? "available" : modelStatus
        caps["inspect"] = "available"
        caps["sound"] = (try? SNClassifySoundRequest(classifierIdentifier: .version1)) == nil ? "unknown" : "available"
        if let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language)) {
            caps["listen"] = await SpeechTranscriber.installedLocales.contains(locale) ? "available" : "missing"
        } else { caps["listen"] = "unsupported" }
        do {
            let creator = try await ImageCreator()
            caps["illustrate"] = creator.availableStyles.contains(.illustration) ? "available" : "unsupported"
        } catch ImageCreator.Error.notSupported { caps["illustrate"] = "unsupported" }
        catch { caps["illustrate"] = "unknown" }
        return caps
    }

    func request(_ operation: String) async throws {
        switch operation {
        case "capabilities":
            struct Status: Encodable {
                let schema = "cpt.ai-capabilities/1"
                let execution = "local"
                let language: String
                let capabilities: [String: String]
            }
            try emit(await Status(language: language, capabilities: capabilities()))
        case "embed":
            struct Embedding: Encodable { let vector: [Double] }
            try emit(Embedding(vector: Notes.embedding(readText(limit: 512), language: language)))
        case "search", "rerank", "ask":
            struct Document: Decodable { let id, text: String }
            struct Query: Decodable { let query: String; let documents: [Document] }
            let request = try JSONDecoder().decode(Query.self, from: readInput(limit: 65536))
            let notes = try Notes(query: request.query, documents: request.documents.map(\.text),
                                  ids: request.documents.map(\.id), language: language)
            guard let task = TaskName(rawValue: operation) else { throw Failure.usage }
            try await lookup(notes, task: task)
        case "extract":
            struct Batch: Decodable { let excerpts: [Excerpt] }
            let batch = try JSONDecoder().decode(Batch.self, from: readInput(limit: 65536))
            try await run(.extract(try checked(batch.excerpts)))
        default:
            guard let task = TaskName(rawValue: operation), task != .doctor else { throw Failure.usage }
            try await execute(task)
        }
    }
}

// The common wire never leaks a vendor-specific schema or engine identifier.
func encoded(_ value: some Encodable) throws -> Data {
    let data = try JSONEncoder().encode(value)
    let args = CommandLine.arguments
    guard args.count == 4, args[1] == workerABI, args[2] != "capabilities" else { return data }
    guard var result = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw Failure.invalidResult }
    result.removeValue(forKey: "schema")
    result.removeValue(forKey: "engine")
    return try JSONSerialization.data(withJSONObject: ["schema": "cpt.ai-result/1", "operation": args[2], "result": result])
}
