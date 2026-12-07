import Darwin
import Foundation

/// A one-request-per-connection HTTP/1.1 server on 127.0.0.1 (ADR 0396).
///
/// Loopback only: on a phone the Mac reaches it through usbmuxd, on a
/// simulator it is the Mac's own loopback. Every request must carry the
/// session's bearer token, because any other app on the phone can reach the
/// same port.
final class LoopbackHTTP {
    struct Request {
        let method: String
        let path: String
        let query: [String: String]
        let body: Data

        func json() throws -> [String: Any] {
            if body.isEmpty { return [:] }
            guard let value = try JSONSerialization.jsonObject(with: body) as? [String: Any] else {
                throw HTTPError(status: 400, message: "the body must be a JSON object")
            }
            return value
        }
    }

    struct Response {
        var status: Int
        var contentType: String
        var body: Data

        static func json(_ value: [String: Any], status: Int = 200) -> Response {
            let body = (try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys])) ?? Data("{}".utf8)
            return Response(status: status, contentType: "application/json", body: body)
        }
    }

    struct HTTPError: Error {
        let status: Int
        let message: String
    }

    static let maxHeader = 16 * 1024
    static let maxBody = 1 << 20

    private let listener: Int32
    private let token: [UInt8]

    init(port: UInt16, token: String) throws {
        self.token = Array(token.utf8)
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        var on: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &on, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = port.bigEndian
        address.sin_addr.s_addr = INADDR_LOOPBACK.bigEndian
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, listen(fd, 8) == 0 else {
            let code = errno
            Darwin.close(fd)
            throw POSIXError(POSIXErrorCode(rawValue: code) ?? .EIO)
        }
        listener = fd
    }

    /// Accepts connections on a background thread until `close()`. Each
    /// authorized request is answered by `handle`, which runs on the main
    /// queue: XCTest's UI calls belong to the main thread.
    func serve(_ handle: @escaping (Request) -> Response) {
        let listener = listener
        let thread = Thread { [self] in
            while true {
                let connection = accept(listener, nil, nil)
                if connection < 0 {
                    if errno == EINTR || errno == ECONNABORTED { continue }
                    return
                }
                answer(connection, handle)
                Darwin.close(connection)
            }
        }
        thread.name = "MusterRemoteDebug.http"
        thread.start()
    }

    func close() {
        shutdown(listener, SHUT_RDWR)
        Darwin.close(listener)
    }

    private func answer(_ connection: Int32, _ handle: @escaping (Request) -> Response) {
        var on: Int32 = 1
        setsockopt(connection, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        var wait = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(connection, SOL_SOCKET, SO_RCVTIMEO, &wait, socklen_t(MemoryLayout<timeval>.size))
        let response: Response
        do {
            let (request, authorization) = try Self.read(connection)
            guard authorized(authorization) else {
                throw HTTPError(status: 401, message: "missing or wrong bearer token")
            }
            response = DispatchQueue.main.sync { handle(request) }
        } catch let error as HTTPError {
            response = .json(["ok": false, "error": error.message], status: error.status)
        } catch {
            response = .json(["ok": false, "error": "\(error)"], status: 400)
        }
        Self.write(connection, response)
    }

    private func authorized(_ header: String?) -> Bool {
        guard let header, header.hasPrefix("Bearer ") else { return false }
        let given = Array(header.dropFirst("Bearer ".count).utf8)
        guard given.count == token.count else { return false }
        var difference: UInt8 = 0
        for (a, b) in zip(given, token) { difference |= a ^ b }
        return difference == 0
    }

    static func read(_ connection: Int32) throws -> (Request, String?) {
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 64 * 1024)
        let separator = Data("\r\n\r\n".utf8)
        var end: Range<Data.Index>?
        while end == nil {
            let count = Darwin.read(connection, &buffer, buffer.count)
            guard count > 0 else { throw HTTPError(status: 400, message: "the request ended early") }
            data.append(buffer, count: count)
            end = data.range(of: separator)
            if end == nil, data.count > maxHeader { throw HTTPError(status: 431, message: "headers too large") }
        }
        guard let end else { throw HTTPError(status: 400, message: "no header end") }
        let (method, target, headers) = try parseHead(data[data.startIndex..<end.lowerBound])
        let length = Int(headers["content-length"] ?? "0") ?? -1
        guard (0...maxBody).contains(length) else { throw HTTPError(status: 413, message: "bad Content-Length") }
        var body = Data(data[end.upperBound...])
        while body.count < length {
            let count = Darwin.read(connection, &buffer, min(buffer.count, length - body.count))
            guard count > 0 else { throw HTTPError(status: 400, message: "the body ended early") }
            body.append(buffer, count: count)
        }
        let parts = target.split(separator: "?", maxSplits: 1).map(String.init)
        var query: [String: String] = [:]
        if parts.count == 2 {
            for item in URLComponents(string: "?" + parts[1])?.queryItems ?? [] {
                query[item.name] = item.value ?? ""
            }
        }
        let request = Request(method: method, path: parts.first ?? "/", query: query, body: body.prefix(length))
        return (request, headers["authorization"])
    }

    static func parseHead(_ head: Data) throws -> (String, String, [String: String]) {
        var lines = String(decoding: head, as: UTF8.self).components(separatedBy: "\r\n")
        let start = lines.removeFirst().split(separator: " ")
        guard start.count == 3, start[2].hasPrefix("HTTP/1.") else {
            throw HTTPError(status: 400, message: "not an HTTP/1.x request line")
        }
        var headers: [String: String] = [:]
        for line in lines {
            guard let colon = line.firstIndex(of: ":") else { continue }
            headers[line[..<colon].lowercased()] = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
        }
        return (String(start[0]), String(start[1]), headers)
    }

    static func write(_ connection: Int32, _ response: Response) {
        let reason = HTTPURLResponse.localizedString(forStatusCode: response.status)
        var data = Data((
            "HTTP/1.1 \(response.status) \(reason)\r\n" +
            "Content-Type: \(response.contentType)\r\n" +
            "Content-Length: \(response.body.count)\r\n" +
            "Cache-Control: no-store\r\n" +
            "Connection: close\r\n\r\n"
        ).utf8)
        data.append(response.body)
        data.withUnsafeBytes { raw in
            var offset = 0
            while offset < raw.count {
                let sent = Darwin.write(connection, raw.baseAddress! + offset, raw.count - offset)
                if sent <= 0 { return }
                offset += sent
            }
        }
    }
}
