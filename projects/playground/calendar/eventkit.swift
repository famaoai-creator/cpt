import EventKit
import Foundation

struct Binding: Decodable {
    let id: String
    let calendarIdentifier: String
    let externalIdentifier: String
    let startUnix: Int64
}

struct Occurrence: Encodable {
    let id: String
    let start_unix: Int64
    let end_unix: Int64
    let confirmed: Bool
}

struct Snapshot: Encodable {
    let schema = "cpt.meeting-calendar/1"
    let generated_at_unix = Int64(Date().timeIntervalSince1970)
    let events: [Occurrence]
}

struct CalendarPermission: Encodable {
    let schema = "cpt.calendar-permission/1"
    let status: String
    let canReadEvents: Bool

    init(_ authorization: EKAuthorizationStatus) {
        canReadEvents = authorization == .fullAccess
        switch authorization {
        case .notDetermined: status = "not-determined"
        case .restricted: status = "restricted"
        case .denied: status = "denied"
        case .writeOnly: status = "write-only"
        case .fullAccess: status = "full-access"
        @unknown default: status = "unknown"
        }
    }
}

struct CalendarChoice: Encodable {
    let calendarIdentifier: String
    let title: String
}

struct EventChoice: Encodable {
    let externalIdentifier: String
    let startUnix: Int64
    let title: String
}

enum CalendarFailure: Error {
    case usage
    case authorizationRequired
    case invalidBindings
    case calendarUnavailable(String)
    case ambiguousOccurrence(String)
}

@main
struct CalendarProvider {
    static func main() async {
        do {
            let arguments = Array(CommandLine.arguments.dropFirst())
            let authorization = EKEventStore.authorizationStatus(for: .event)
            if arguments == ["--check-permission"] {
                let permission = CalendarPermission(authorization)
                try emit(permission)
                if !permission.canReadEvents { exit(EXIT_FAILURE) }
                return
            }
            if arguments == ["--authorize"] {
                let store = EKEventStore()
                guard try await store.requestFullAccessToEvents() else {
                    throw CalendarFailure.authorizationRequired
                }
                return
            }
            guard authorization == .fullAccess else {
                throw CalendarFailure.authorizationRequired
            }
            let store = EKEventStore()
            if arguments == ["--calendars"] {
                try emit(store.calendars(for: .event).map {
                    CalendarChoice(calendarIdentifier: $0.calendarIdentifier, title: $0.title)
                })
                return
            }
            if arguments.count == 3, arguments[0] == "--events",
               let start = Int64(arguments[2]), start > 0,
               let calendar = store.calendar(withIdentifier: arguments[1]) {
                let date = Date(timeIntervalSince1970: TimeInterval(start))
                let predicate = store.predicateForEvents(
                    withStart: date, end: date.addingTimeInterval(86400), calendars: [calendar])
                try emit(store.events(matching: predicate).filter { !$0.isAllDay }.map {
                    EventChoice(externalIdentifier: $0.calendarItemExternalIdentifier,
                                startUnix: Int64($0.startDate.timeIntervalSince1970), title: $0.title ?? "")
                })
                return
            }
            guard arguments.count == 1 else { throw CalendarFailure.usage }
            let bindings = try JSONDecoder().decode(
                [Binding].self, from: Data(contentsOf: URL(fileURLWithPath: arguments[0])))
            guard bindings.count <= 256, Set(bindings.map(\.id)).count == bindings.count,
                  bindings.allSatisfy({ !$0.id.isEmpty && !$0.calendarIdentifier.isEmpty
                      && !$0.externalIdentifier.isEmpty && $0.startUnix > 0 })
            else { throw CalendarFailure.invalidBindings }

            var occurrences: [Occurrence] = []
            for binding in bindings {
                guard let calendar = store.calendar(withIdentifier: binding.calendarIdentifier) else {
                    throw CalendarFailure.calendarUnavailable(binding.id)
                }
                let start = Date(timeIntervalSince1970: TimeInterval(binding.startUnix))
                let predicate = store.predicateForEvents(
                    withStart: start, end: start.addingTimeInterval(1), calendars: [calendar])
                let matches = store.events(matching: predicate).filter {
                    $0.calendarItemExternalIdentifier == binding.externalIdentifier
                        && Int64($0.startDate.timeIntervalSince1970) == binding.startUnix
                        && !$0.isAllDay
                }
                guard matches.count <= 1 else {
                    throw CalendarFailure.ambiguousOccurrence(binding.id)
                }
                if let event = matches.first {
                    let end = Int64(event.endDate.timeIntervalSince1970)
                    if end > binding.startUnix {
                        let eventConfirmed = event.status == .confirmed || event.status == .none
                        let participant = event.attendees?.first { $0.isCurrentUser }
                        let participationConfirmed = participant.map { $0.participantStatus == .accepted } ?? true
                        occurrences.append(Occurrence(
                            id: binding.id, start_unix: binding.startUnix, end_unix: end,
                            confirmed: eventConfirmed && participationConfirmed))
                    }
                }
            }
            try emit(Snapshot(events: occurrences))
        } catch {
            FileHandle.standardError.write(Data("CPT EventKit provider: \(error)\n".utf8))
            exit(EXIT_FAILURE)
        }
    }

    static func emit(_ value: some Encodable) throws {
        FileHandle.standardOutput.write(try JSONEncoder().encode(value))
        FileHandle.standardOutput.write(Data([10]))
    }
}
