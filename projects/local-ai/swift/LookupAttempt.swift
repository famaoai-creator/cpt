import Synchronization

// A failed attempt stays reserved until the question is discarded.
final class LookupAttempt: Sendable {
    enum Invalid: Error { case duplicate }
    private let state = Mutex<[Int]?>(nil)
    var pending: Bool { state.withLock { $0 == nil } }
    var ids: [Int] { state.withLock { $0 ?? [] } }

    func reserve() throws {
        try state.withLock {
            guard $0 == nil else { throw Invalid.duplicate }
            $0 = []
        }
    }

    func record(_ values: [Int]) throws {
        try state.withLock {
            guard $0 == [], !values.isEmpty else { throw Invalid.duplicate }
            $0 = values
        }
    }
}
