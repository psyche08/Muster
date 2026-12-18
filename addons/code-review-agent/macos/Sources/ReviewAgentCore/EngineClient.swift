// The engine's local HTTP API (app.py). Every call carries the token from
// the ready line; the engine refuses any other Host than its own address,
// which URLSession sends by itself for 127.0.0.1 URLs.
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

public enum EngineError: Error, Equatable, LocalizedError {
    /// The engine answered with an error status: its `error` text.
    case refused(status: Int, message: String)
    case unreachable(String)
    case unreadable(String)
    /// The engine process could not start or stopped.
    case process(String)

    public var errorDescription: String? {
        switch self {
        case let .refused(status, message): return "\(message) (HTTP \(status))"
        case let .unreachable(text), let .unreadable(text), let .process(text): return text
        }
    }
}

public final class EngineClient: Sendable {
    public let base: URL
    private let token: String
    private let session: URLSession

    public init(ready: EngineReady) {
        base = URL(string: "http://\(ready.host):\(ready.port)")!
        token = ready.token
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 30
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        session = URLSession(configuration: config)
    }

    // MARK: Reading

    public func overview() async throws -> Overview {
        try await get("/api/overview")
    }

    public func review(key: String) async throws -> ReviewDetail {
        try await get("/api/review", ["key": key])
    }

    /// Activity entries of one log after the byte offset.
    public func activity(key: String, log: String, offset: Int) async throws -> ActivityPage {
        try await get("/api/activity", ["key": key, "log": log, "offset": String(offset)])
    }

    public func memories(status: MemoryStatus?) async throws -> [Memory] {
        try await get("/api/memories", ["status": status?.rawValue ?? "all"])
    }

    /// Nil when no knowledge repository is configured.
    public func knowledgeRepo() async throws -> KnowledgeRepoStatus? {
        try await get("/api/knowledge")
    }

    // MARK: Acting (each queues an event for the engine's worker)

    @discardableResult
    public func send(message: String, key: String, mode: MessageMode) async throws -> Int {
        try await queued("/api/message", ["key": key, "body": message, "mode": mode.rawValue])
    }

    @discardableResult
    public func reviewNow(key: String) async throws -> Int {
        try await queued("/api/review-now", ["key": key])
    }

    @discardableResult
    public func feedback(finding: String, verdict: FeedbackVerdict, note: String) async throws -> Int {
        try await queued("/api/feedback", ["finding": finding, "verdict": verdict.rawValue, "note": note])
    }

    /// Starts reviewing a PR the engine has not seen yet.
    @discardableResult
    public func openPR(project: String, number: Int, title: String?, requirement: String?) async throws -> Int {
        var body: [String: Any] = ["project": project, "pr": number]
        if let title, !title.isEmpty { body["title"] = title }
        if let requirement, !requirement.isEmpty { body["requirement"] = requirement }
        return try await queued("/api/open-pr", body)
    }

    public func setMemory(id: Int, status: MemoryStatus) async throws {
        _ = try await post("/api/memory", ["id": id, "status": status.rawValue])
    }

    /// Runs at once rather than queued: git and gh can take a while.
    public func knowledge(_ action: KnowledgeAction) async throws {
        _ = try await post("/api/knowledge", ["action": action.rawValue], timeout: 300)
    }

    // MARK: Transport

    private struct Queued: Decodable { var eventId: Int }

    private func queued(_ path: String, _ body: [String: Any]) async throws -> Int {
        let data = try await post(path, body)
        return try Self.decode(Queued.self, data).eventId
    }

    private func get<T: Decodable>(_ path: String, _ query: [String: String] = [:]) async throws -> T {
        var request = URLRequest(url: url(path, query))
        request.httpMethod = "GET"
        return try Self.decode(T.self, try await send(request))
    }

    private func post(_ path: String, _ body: [String: Any], timeout: TimeInterval? = nil) async throws -> Data {
        var request = URLRequest(url: url(path, [:]))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        if let timeout { request.timeoutInterval = timeout }
        return try await send(request)
    }

    private func url(_ path: String, _ query: [String: String]) -> URL {
        // Keys look like "pr:api#11": encode everything but unreserved characters.
        let allowed = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
        let pairs = query.sorted { $0.key < $1.key }.map { name, value in
            "\(name)=\(value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value)"
        }
        return URL(string: base.absoluteString + path + (pairs.isEmpty ? "" : "?" + pairs.joined(separator: "&")))!
    }

    // A callback task rather than `session.data(for:)`, which older
    // FoundationNetworking releases do not have.
    private func send(_ request: URLRequest) async throws -> Data {
        var request = request
        request.setValue(token, forHTTPHeaderField: "X-Review-Token")
        let (data, response): (Data, URLResponse) = try await withCheckedThrowingContinuation { done in
            session.dataTask(with: request) { data, response, error in
                if let error {
                    done.resume(throwing: EngineError.unreachable(error.localizedDescription))
                } else if let data, let response {
                    done.resume(returning: (data, response))
                } else {
                    done.resume(throwing: EngineError.unreachable("no response"))
                }
            }.resume()
        }
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200 else {
            let message = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
            throw EngineError.refused(status: status, message: message ?? HTTPURLResponse.localizedString(forStatusCode: status))
        }
        return data
    }

    static func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        do {
            return try decoder.decode(type, from: data)
        } catch {
            throw EngineError.unreadable("unexpected answer from the engine: \(error)")
        }
    }
}
