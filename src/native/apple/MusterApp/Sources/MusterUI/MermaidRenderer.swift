// Mermaid diagrams drawn offline. A hidden web view that cannot navigate or
// reach the network runs the bundled, pinned mermaid.min.js and returns one
// PNG per diagram; the conversation shows it as a native image. The web view
// is a renderer only: it is never on screen, never takes input and never
// loads anything but its own blank page. Display only; the diagram parts come
// from Shared Rust (`MessagePart.kind == "mermaid"`).
#if canImport(SwiftUI) && canImport(WebKit)
import CryptoKit
import Foundation
import ImageIO
import WebKit

/// The bundled Mermaid release. The renderer refuses to run a file with any
/// other digest, so only this reviewed script ever executes.
enum MermaidResources {
    static let version = "12.4.1"
    static let sha256 = "9b5293fd4b93ee841010d1089147c585d2a29a7f9605070d2a0d8d3c32f90820"

    static func url(_ name: String, _ ext: String) -> URL? {
        Bundle.module.url(forResource: name, withExtension: ext, subdirectory: "Mermaid")
    }

    static func digest(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    /// Mermaid itself and Muster's glue, after checking Mermaid's digest.
    static func scripts() throws -> (mermaid: String, glue: String) {
        guard let mermaid = url("mermaid.min", "js"), let glue = url("mermaid-render", "js") else {
            throw MermaidError.missingResource
        }
        let data = try Data(contentsOf: mermaid)
        guard digest(data) == sha256 else { throw MermaidError.unpinnedScript }
        return (String(decoding: data, as: UTF8.self), try String(contentsOf: glue, encoding: .utf8))
    }
}

enum MermaidError: Error, Equatable {
    case missingResource, unpinnedScript, unavailable, timeout, invalidOutput, tooLarge
}

/// One rendered diagram: its raster and its natural size in points.
final class MermaidImage {
    let image: CGImage
    let size: CGSize
    init(image: CGImage, size: CGSize) {
        self.image = image
        self.size = size
    }
}

enum MermaidOutcome {
    case image(MermaidImage)
    case failed
}

/// What a rendered diagram depends on: its source, light or dark, the widest
/// the conversation column shows it (in 100-point buckets) and the screen
/// scale. Rows that are recycled or re-measured find the same entry.
struct MermaidKey: Hashable {
    let digest: String
    let dark: Bool
    let widthBucket: Int
    /// Pixels per point, in hundredths.
    let scale: Int

    init(source: String, dark: Bool, width: CGFloat, scale: CGFloat) {
        digest = MermaidResources.digest(Data(source.utf8))
        self.dark = dark
        widthBucket = Self.bucket(width)
        self.scale = scale.isFinite && scale > 0 ? Int((scale * 100).rounded()) : 100
    }

    static func bucket(_ width: CGFloat) -> Int {
        guard width.isFinite, width > 0 else { return 100 }
        return Int((width / 100).rounded(.up)) * 100
    }

    var name: NSString { "\(digest):\(dark ? "dark" : "light"):\(widthBucket):\(scale)" as NSString }
}

@MainActor
final class MermaidRenderer {
    static let shared = MermaidRenderer()
    /// Mermaid's own default `maxTextSize`; anything longer stays code.
    static let maxSourceLength = 50_000
    static let timeout: TimeInterval = 15
    /// Below the iOS canvas area limit (4096 × 4096).
    static let maxPixels = 12_000_000.0
    /// The web view goes away after this long without a diagram to draw.
    static let idleSeconds = 60

    private final class Entry {
        let outcome: MermaidOutcome
        init(_ outcome: MermaidOutcome) { self.outcome = outcome }
    }

    private let cache = NSCache<NSString, Entry>()
    /// Natural sizes outlive evicted images, so a row that has to draw its
    /// diagram again reserves the same box and does not jump.
    private var sizes: [NSString: CGSize] = [:]
    private var pending: [MermaidKey: Task<MermaidOutcome, Never>] = [:]
    private var tail: Task<Void, Never>?
    private var engine: MermaidEngine?
    private var idle: Task<Void, Never>?

    init() {
        cache.countLimit = 256
        cache.totalCostLimit = 96 << 20
    }

    func cached(_ key: MermaidKey) -> MermaidOutcome? { cache.object(forKey: key.name)?.outcome }

    func reservedSize(_ key: MermaidKey) -> CGSize? { sizes[key.name] }

    /// The diagram for `key`, rendering it once. Renders run one at a time;
    /// a row that scrolls away does not cancel its render, so the result is
    /// cached for when it comes back.
    func outcome(for key: MermaidKey, source: String) async -> MermaidOutcome {
        if let cached = cached(key) { return cached }
        if let task = pending[key] { return await task.value }
        let previous = tail
        let task = Task { @MainActor () -> MermaidOutcome in
            _ = await previous?.value
            let outcome = await self.render(key: key, source: source)
            self.store(outcome, for: key)
            self.pending[key] = nil
            return outcome
        }
        pending[key] = task
        tail = Task { _ = await task.value }
        return await task.value
    }

    private func store(_ outcome: MermaidOutcome, for key: MermaidKey) {
        switch outcome {
        case .image(let diagram):
            cache.setObject(Entry(outcome), forKey: key.name, cost: diagram.image.bytesPerRow * diagram.image.height)
            if sizes.count > 1024 { sizes.removeAll() }
            sizes[key.name] = diagram.size
        case .failed:
            cache.setObject(Entry(outcome), forKey: key.name, cost: 0)
        }
    }

    private func render(key: MermaidKey, source: String) async -> MermaidOutcome {
        defer { scheduleIdle() }
        guard !source.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              source.utf16.count <= Self.maxSourceLength else { return .failed }
        do {
            let engine = try await readyEngine()
            return .image(try await engine.render(source: source, dark: key.dark, maxWidth: Double(key.widthBucket),
                                                  scale: Double(key.scale) / 100, maxPixels: Self.maxPixels,
                                                  timeout: Self.timeout))
        } catch {
            if engine?.alive == false { engine = nil }
            return .failed
        }
    }

    private func readyEngine() async throws -> MermaidEngine {
        if let engine, engine.alive { return engine }
        engine = nil
        let scripts = try await Task.detached(priority: .userInitiated) { try MermaidResources.scripts() }.value
        let fresh = try await MermaidEngine.make(scripts: scripts)
        engine = fresh
        return fresh
    }

    private func scheduleIdle() {
        idle?.cancel()
        idle = Task { @MainActor in
            try? await Task.sleep(for: .seconds(Self.idleSeconds))
            guard !Task.isCancelled, self.pending.isEmpty else { return }
            self.engine?.invalidate()
            self.engine = nil
        }
    }
}

/// The hidden renderer. Locked down in layers: a page whose Content Security
/// Policy allows no script, connection, frame or remote resource; a content
/// rule list that blocks every load except `about:` and `data:`; a navigation
/// delegate that allows only the initial blank document; a non-persistent
/// data store; no UI delegate (no windows, alerts or file pickers). Scripts
/// come only from the app bundle as user scripts, and the diagram source is
/// a call argument, never script text.
@MainActor
final class MermaidEngine: NSObject, WKNavigationDelegate {
    static let page = """
    <!DOCTYPE html><html><head><meta charset="utf-8">\
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'none'; \
    style-src 'unsafe-inline'; img-src data:; font-src data:; connect-src 'none'; frame-src 'none'; \
    form-action 'none'; base-uri 'none'"></head><body></body></html>
    """
    static let rules = """
    [{"trigger":{"url-filter":".*"},"action":{"type":"block"}},\
    {"trigger":{"url-filter":"^about:"},"action":{"type":"ignore-previous-rules"}},\
    {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}}]
    """
    static let call = "return await window.musterRenderMermaid(source, dark, maxWidth, scale, maxPixels);"

    private var webView: WKWebView?
    private var loading: CheckedContinuation<Void, Error>?
    private var started = false
    private(set) var alive = true
    /// Navigations refused after the blank page loaded (tests read it).
    private(set) var refusedNavigations = 0

    /// Only the first main-frame load of the blank page is allowed.
    nonisolated static func allows(url: URL?, mainFrame: Bool, first: Bool) -> Bool {
        guard first, mainFrame else { return false }
        return url == nil || url?.absoluteString == "about:blank"
    }

    static func make(scripts: (mermaid: String, glue: String)) async throws -> MermaidEngine {
        let engine = MermaidEngine()
        do {
            try await engine.load(scripts: scripts)
        } catch {
            engine.invalidate()
            throw error
        }
        return engine
    }

    private static func blockingRules() async throws -> WKContentRuleList {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("MusterMermaidRules", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        guard let store = WKContentRuleListStore(url: directory) else { throw MermaidError.unavailable }
        return try await withCheckedThrowingContinuation { continuation in
            store.compileContentRuleList(forIdentifier: "MusterMermaidOffline", encodedContentRuleList: rules) { list, error in
                if let list { continuation.resume(returning: list) }
                else { continuation.resume(throwing: error ?? MermaidError.unavailable) }
            }
        }
    }

    private func load(scripts: (mermaid: String, glue: String)) async throws {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        configuration.defaultWebpagePreferences.allowsContentJavaScript = true
        configuration.suppressesIncrementalRendering = true
        #if os(iOS)
        configuration.dataDetectorTypes = []
        configuration.mediaTypesRequiringUserActionForPlayback = .all
        #endif
        let controller = configuration.userContentController
        controller.add(try await Self.blockingRules())
        controller.addUserScript(WKUserScript(source: scripts.mermaid, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        controller.addUserScript(WKUserScript(source: scripts.glue, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        let view = WKWebView(frame: CGRect(x: 0, y: 0, width: 1024, height: 768), configuration: configuration)
        view.navigationDelegate = self
        webView = view
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            loading = continuation
            view.loadHTMLString(Self.page, baseURL: nil)
        }
    }

    func render(source: String, dark: Bool, maxWidth: Double, scale: Double, maxPixels: Double,
                timeout: TimeInterval) async throws -> MermaidImage {
        guard alive, let webView else { throw MermaidError.unavailable }
        let arguments: [String: Any] = ["source": source, "dark": dark, "maxWidth": maxWidth,
                                        "scale": scale, "maxPixels": maxPixels]
        let value: Any = try await withCheckedThrowingContinuation { continuation in
            let once = Once(continuation)
            webView.callAsyncJavaScript(Self.call, arguments: arguments, in: nil, in: .page) { result in
                once.resume(with: result)
            }
            // A diagram that never finishes takes the web view with it, so
            // the next one starts in a fresh process.
            DispatchQueue.main.asyncAfter(deadline: .now() + timeout) { [weak self] in
                if once.resume(with: .failure(MermaidError.timeout)) { self?.invalidate() }
            }
        }
        return try Self.image(from: value)
    }

    nonisolated static func image(from value: Any) throws -> MermaidImage {
        let prefix = "data:image/png;base64,"
        guard let result = value as? [String: Any], let png = result["png"] as? String, png.hasPrefix(prefix),
              let width = (result["width"] as? NSNumber)?.doubleValue,
              let height = (result["height"] as? NSNumber)?.doubleValue,
              width.isFinite, height.isFinite, width > 0, height > 0,
              let data = Data(base64Encoded: String(png.dropFirst(prefix.count))),
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
        else { throw MermaidError.invalidOutput }
        return MermaidImage(image: image, size: CGSize(width: width, height: height))
    }

    func invalidate() {
        alive = false
        webView?.navigationDelegate = nil
        webView?.stopLoading()
        webView = nil
        finishLoading(.failure(MermaidError.unavailable))
    }

    #if DEBUG
    /// Tests only: ask the page to leave, which the delegate must refuse.
    func attemptNavigation(to url: String) async {
        _ = try? await webView?.callAsyncJavaScript("window.location.href = target;", arguments: ["target": url],
                                                    in: nil, contentWorld: .page)
    }
    #endif

    private func finishLoading(_ result: Result<Void, Error>) {
        guard let loading else { return }
        self.loading = nil
        loading.resume(with: result)
    }

    // MARK: WKNavigationDelegate

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        let allowed = Self.allows(url: navigationAction.request.url,
                                  mainFrame: navigationAction.targetFrame?.isMainFrame == true, first: !started)
        if allowed { started = true } else { refusedNavigations += 1 }
        return allowed ? .allow : .cancel
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        finishLoading(.success(()))
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        finishLoading(.failure(error))
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        finishLoading(.failure(error))
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        invalidate()
    }
}

/// Resumes a continuation for whichever of the script and the timeout ends
/// first. Both callbacks run on the main thread.
private final class Once {
    private var continuation: CheckedContinuation<Any, Error>?
    init(_ continuation: CheckedContinuation<Any, Error>) { self.continuation = continuation }

    @discardableResult
    func resume(with result: Result<Any, Error>) -> Bool {
        guard let continuation else { return false }
        self.continuation = nil
        continuation.resume(with: result)
        return true
    }
}
#endif
