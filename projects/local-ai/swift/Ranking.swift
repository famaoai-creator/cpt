// Portable provider helpers. No OS frameworks, file or process access.
import Foundation

struct Match: Encodable {
    let id: Int
    let score: Double
}

enum RankingError: Error { case invalidVector }

func rankNotes(query: String, documents: [String], vector: (String) throws -> [Double]) throws -> [Match] {
    func normalized(_ text: String) throws -> [Double] {
        let values = try vector(text)
        let length = sqrt(values.reduce(0) { $0 + $1 * $1 })
        guard length.isFinite, length > 0 else { throw RankingError.invalidVector }
        return values.map { $0 / length }
    }
    let q = try normalized(query)
    return try documents.enumerated().map { index, text in
        let v = try normalized(text)
        guard q.count == v.count else { throw RankingError.invalidVector }
        return Match(id: index, score: zip(q, v).reduce(0.0) { $0 + $1.0 * $1.1 })
    }.sorted { $0.score == $1.score ? $0.id < $1.id : $0.score > $1.score }
}
