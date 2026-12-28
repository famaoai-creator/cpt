import Foundation
import Synchronization

@main struct Checks {
    static func main() throws {
        let attempt = LookupAttempt()
        let started = Mutex(0)
        DispatchQueue.concurrentPerform(iterations: 64) { i in
            guard (try? attempt.reserve()) != nil else { return }
            started.withLock { $0 += 1 }
            try! attempt.record([i])
        }
        precondition(started.withLock { $0 } == 1 && attempt.ids.count == 1)
        let failed = LookupAttempt()
        try failed.reserve()
        precondition(!failed.pending && failed.ids.isEmpty && (try? failed.reserve()) == nil)
        let matches = try rankNotes(query: "a", documents: ["b", "a", "a"]) { $0 == "a" ? [1,0] : [0,1] }
        precondition(matches.map(\.id) == [1,2,0])
        do {
            _ = try rankNotes(query: "x", documents: ["y"]) { _ in [0,0] }
            fatalError("zero vector accepted")
        } catch RankingError.invalidVector {}
    }
}
