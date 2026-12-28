import Foundation

// Voice owns the device and session. This codec accepts only 20ms PCM packets and end.
struct VoicePackets {
    enum Invalid: Error { case packet }
    private var sequence: UInt64 = 0
    private var ended = false

    private func exactly(_ size: Int) throws -> Data {
        var data = Data()
        while data.count < size {
            guard let chunk = try FileHandle.standardInput.read(upToCount: size - data.count), !chunk.isEmpty
            else { throw Invalid.packet }
            data.append(chunk)
        }
        return data
    }

    mutating func next() throws -> Data? {
        if ended { return nil }
        let header = try exactly(5)
        let size = Int(header.dropFirst().reversed().reduce(UInt32(0)) { ($0 << 8) | UInt32($1) })
        if header[0] == 2 {
            guard (1...8192).contains(size),
                  let event = try JSONSerialization.jsonObject(with: exactly(size)) as? [String: String],
                  event == ["type": "end"],
                  (try FileHandle.standardInput.read(upToCount: 1) ?? Data()).isEmpty else { throw Invalid.packet }
            ended = true
            return nil
        }
        guard header[0] == 1, (18...656).contains(size), size.isMultiple(of: 2), sequence < 720000
        else { throw Invalid.packet }
        let body = try exactly(size)
        func number(_ offset: Int) -> UInt64 {
            body[offset..<(offset + 8)].reversed().reduce(0) { ($0 << 8) | UInt64($1) }
        }
        guard number(0) == sequence, number(8) == sequence * 20 else { throw Invalid.packet }
        sequence += 1
        return Data(body.dropFirst(16))
    }

    static func send(_ event: some Encodable) throws {
        let payload = try JSONEncoder().encode(event)
        guard payload.count <= 8192 else { throw Invalid.packet }
        var packet = Data([2, UInt8(payload.count & 255), UInt8(payload.count >> 8), 0, 0])
        packet.append(payload)
        try FileHandle.standardOutput.write(contentsOf: packet)
    }
}
