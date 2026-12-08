import Foundation
import XCTest

/// Remote screenshots and input for the installed Muster app (ADR 0396).
///
/// This is a UI-test runner, not a test: `testServe` answers requests on
/// 127.0.0.1 until a client posts `/stop`. It drives the app by bundle id,
/// `dev.linsheng.muster` unless `MUSTER_REMOTE_DEBUG_APP` says otherwise, so
/// it works with whichever build is installed (TestFlight, App Store or a
/// development build) and never installs one of its own. Start and use it
/// with scripts/ios-remote-debug.py, which sets the token and port.
final class RemoteDebugTests: XCTestCase {
    private let issues = IssueLog()

    /// While a request is being answered, a failed query or gesture belongs in
    /// that answer; it must not end the session as a test failure.
    override func record(_ issue: XCTIssue) {
        if issues.capture(issue.compactDescription) { return }
        super.record(issue)
    }

    func testServe() throws {
        let environment = ProcessInfo.processInfo.environment
        guard let token = environment["MUSTER_REMOTE_DEBUG_TOKEN"], token.utf8.count >= 32 else {
            throw XCTSkip("MUSTER_REMOTE_DEBUG_TOKEN is unset; start the runner with scripts/ios-remote-debug.py")
        }
        let port = UInt16(environment["MUSTER_REMOTE_DEBUG_PORT"] ?? "") ?? 47_130
        let bundle = environment["MUSTER_REMOTE_DEBUG_APP"].flatMap { $0.isEmpty ? nil : $0 } ?? "dev.linsheng.muster"
        continueAfterFailure = true
        executionTimeAllowance = 7 * 24 * 60 * 60

        let session = RemoteDebugSession(defaultBundle: bundle, issues: issues)
        let server = try LoopbackHTTP(port: port, token: token)
        server.serve { session.answer($0) }
        print("MUSTER_REMOTE_DEBUG_READY port=\(port) app=\(bundle)")
        while !session.stopped {
            _ = RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.5))
        }
        server.close()
    }
}

/// Failures XCTest reports while one request is answered.
final class IssueLog {
    private let lock = NSLock()
    private var open = false
    private var messages: [String] = []

    func begin() {
        lock.lock(); open = true; messages = []; lock.unlock()
    }

    func end() -> [String] {
        lock.lock(); defer { lock.unlock() }
        open = false
        return messages
    }

    func capture(_ message: String) -> Bool {
        lock.lock(); defer { lock.unlock() }
        if open { messages.append(message) }
        return open
    }
}

final class RemoteDebugSession {
    typealias Request = LoopbackHTTP.Request
    typealias Response = LoopbackHTTP.Response
    typealias HTTPError = LoopbackHTTP.HTTPError

    private let defaultBundle: String
    private let issues: IssueLog
    private(set) var stopped = false

    init(defaultBundle: String, issues: IssueLog) {
        self.defaultBundle = defaultBundle
        self.issues = issues
    }

    func answer(_ request: Request) -> Response {
        issues.begin()
        var response: Response
        do {
            response = try route(request)
        } catch let error as HTTPError {
            response = .json(["ok": false, "error": error.message], status: error.status)
        } catch {
            response = .json(["ok": false, "error": "\(error)"], status: 500)
        }
        let failures = issues.end()
        if !failures.isEmpty, response.contentType == "application/json" {
            // XCTest appends the whole element tree to each message; the
            // client can ask for /tree itself.
            let summary = failures.map { $0.components(separatedBy: "\n").first ?? $0 }
            response = .json(["ok": false, "error": summary.joined(separator: "\n")], status: 409)
        }
        return response
    }

    private func route(_ request: Request) throws -> Response {
        switch (request.method, request.path) {
        case ("GET", "/status"): return status()
        case ("GET", "/screenshot"): return screenshot(request.query)
        case ("GET", "/tree"): return try tree(request.query)
        case ("POST", "/tap"): return try tap(request.json())
        case ("POST", "/swipe"): return try swipe(request.json())
        case ("POST", "/type"): return try type(request.json())
        case ("POST", "/press"): return try press(request.json())
        case ("POST", "/app"): return try app(request.json())
        case ("POST", "/stop"):
            stopped = true
            return .json(["ok": true])
        default:
            throw HTTPError(status: 404, message: "no route \(request.method) \(request.path)")
        }
    }

    // MARK: Reading the screen

    private func status() -> Response {
        let app = XCUIApplication(bundleIdentifier: defaultBundle)
        let shot = XCUIScreen.main.screenshot().image
        return .json([
            "ok": true,
            "app": defaultBundle,
            "state": Self.name(app.state),
            "width": shot.size.width,
            "height": shot.size.height,
            "scale": shot.scale,
            "orientation": XCUIDevice.shared.orientation.rawValue,
        ])
    }

    private func screenshot(_ query: [String: String]) -> Response {
        let image = XCUIScreen.main.screenshot().image
        if let quality = query["jpeg"].flatMap(Double.init), (0.05...1).contains(quality),
           let data = image.jpegData(compressionQuality: quality) {
            return Response(status: 200, contentType: "image/jpeg", body: data)
        }
        return Response(status: 200, contentType: "image/png", body: image.pngData() ?? Data())
    }

    private func tree(_ query: [String: String]) throws -> Response {
        let app = application(query["app"])
        let depth = query["depth"].flatMap(Int.init) ?? .max
        let snapshot = try app.snapshot()
        return .json(["ok": true, "state": Self.name(app.state), "tree": Self.node(snapshot, depth: depth)])
    }

    private static func node(_ element: XCUIElementSnapshot, depth: Int) -> [String: Any] {
        var node: [String: Any] = [
            "type": name(element.elementType),
            "frame": frame(element.frame),
        ]
        if !element.identifier.isEmpty { node["identifier"] = element.identifier }
        if !element.label.isEmpty { node["label"] = element.label }
        if !element.title.isEmpty { node["title"] = element.title }
        if let value = element.value.map({ "\($0)" }), !value.isEmpty { node["value"] = value }
        if !element.isEnabled { node["enabled"] = false }
        if element.isSelected { node["selected"] = true }
        if element.hasFocus { node["focused"] = true }
        if depth > 0, !element.children.isEmpty {
            node["children"] = element.children.map { Self.node($0, depth: depth - 1) }
        }
        return node
    }

    // MARK: Input

    private func tap(_ body: [String: Any]) throws -> Response {
        let app = application(body["app"] as? String)
        let hold = Self.number(body["hold"]) ?? 0
        let double = body["double"] as? Bool ?? false
        if let element = try element(body, in: app) {
            let frame = Self.frame(element.frame)
            if hold > 0 {
                element.press(forDuration: hold)
            } else if double {
                element.doubleTap()
            } else if element.isHittable {
                element.tap()
            } else {
                element.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
            }
            return .json(["ok": true, "frame": frame])
        }
        let point = try Self.point(body, app: app)
        if hold > 0 {
            point.press(forDuration: hold)
        } else if double {
            point.doubleTap()
        } else {
            point.tap()
        }
        return .json(["ok": true])
    }

    private func swipe(_ body: [String: Any]) throws -> Response {
        let app = application(body["app"] as? String)
        guard let from = body["from"] as? [Any], let to = body["to"] as? [Any] else {
            throw HTTPError(status: 400, message: "swipe needs from: [x, y] and to: [x, y]")
        }
        let start = try Self.point(["x": from.first as Any, "y": from.dropFirst().first as Any], app: app)
        let end = try Self.point(["x": to.first as Any, "y": to.dropFirst().first as Any], app: app)
        let hold = Self.number(body["hold"]) ?? 0.05
        let velocity = Self.number(body["velocity"]).map { XCUIGestureVelocity(rawValue: CGFloat($0)) } ?? .default
        start.press(forDuration: hold, thenDragTo: end, withVelocity: velocity, thenHoldForDuration: 0)
        return .json(["ok": true])
    }

    private func type(_ body: [String: Any]) throws -> Response {
        guard let text = body["text"] as? String else {
            throw HTTPError(status: 400, message: "type needs text")
        }
        let app = application(body["app"] as? String)
        var target: XCUIElement = app
        if let element = try element(body, in: app) {
            element.tap()
            target = element
        }
        // XCTest waits for the app to go idle before each typeText call. A field
        // that works on every keystroke (Muster's search) drops characters from
        // one long call on a phone, so type one character per call unless the
        // client asks for speed.
        if body["fast"] as? Bool == true {
            target.typeText(text)
        } else {
            for character in text {
                target.typeText(String(character))
            }
        }
        return .json(["ok": true])
    }

    private func press(_ body: [String: Any]) throws -> Response {
        var buttons: [String: XCUIDevice.Button] = ["home": .home]
        #if !targetEnvironment(simulator)
        buttons["volumeUp"] = .volumeUp
        buttons["volumeDown"] = .volumeDown
        #endif
        guard let name = body["button"] as? String, let button = buttons[name] else {
            throw HTTPError(status: 400, message: "button must be one of \(buttons.keys.sorted())")
        }
        XCUIDevice.shared.press(button)
        return .json(["ok": true])
    }

    private func app(_ body: [String: Any]) throws -> Response {
        let app = application(body["bundle"] as? String)
        switch body["action"] as? String {
        case "activate": app.activate()
        case "launch":
            app.launchArguments = body["arguments"] as? [String] ?? []
            app.launch()
        case "terminate": app.terminate()
        case "state": break
        default:
            throw HTTPError(status: 400, message: "action must be activate, launch, terminate or state")
        }
        return .json(["ok": true, "state": Self.name(app.state)])
    }

    // MARK: Finding things

    private func application(_ bundle: String?) -> XCUIApplication {
        switch bundle {
        case nil, "": return XCUIApplication(bundleIdentifier: defaultBundle)
        case "springboard": return XCUIApplication(bundleIdentifier: "com.apple.springboard")
        case let bundle?: return XCUIApplication(bundleIdentifier: bundle)
        }
    }

    /// The element a request names by label, identifier, label substring or
    /// type, or nil when it gives coordinates instead.
    private func element(_ body: [String: Any], in app: XCUIApplication) throws -> XCUIElement? {
        var predicates: [NSPredicate] = []
        if let label = body["label"] as? String { predicates.append(NSPredicate(format: "label == %@", label)) }
        if let identifier = body["identifier"] as? String { predicates.append(NSPredicate(format: "identifier == %@", identifier)) }
        if let contains = body["contains"] as? String { predicates.append(NSPredicate(format: "label CONTAINS %@", contains)) }
        if predicates.isEmpty, body["type"] == nil { return nil }
        var type = XCUIElement.ElementType.any
        if let name = body["type"] as? String {
            guard let found = Self.types.first(where: { Self.name($0) == name }) else {
                throw HTTPError(status: 400, message: "unknown element type \(name)")
            }
            type = found
        }
        let query = predicates.isEmpty ? app.descendants(matching: type)
            : app.descendants(matching: type).matching(NSCompoundPredicate(andPredicateWithSubpredicates: predicates))
        let element = query.element(boundBy: (body["index"] as? Int) ?? 0)
        guard element.waitForExistence(timeout: Self.number(body["timeout"]) ?? 5) else {
            throw HTTPError(status: 404, message: "no matching element (\(query.count) found)")
        }
        return element
    }

    private static func point(_ body: [String: Any], app: XCUIApplication) throws -> XCUICoordinate {
        guard let x = number(body["x"]), let y = number(body["y"]) else {
            throw HTTPError(status: 400, message: "give x and y in points, or label, identifier or contains")
        }
        // Screen points, as in /screenshot divided by its scale. The
        // springboard spans the screen even when the app is not running.
        let base = app.state == .runningForeground ? app : XCUIApplication(bundleIdentifier: "com.apple.springboard")
        return base.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y))
    }

    private static func number(_ value: Any?) -> Double? {
        (value as? NSNumber)?.doubleValue
    }

    private static func frame(_ rect: CGRect) -> [Double] {
        [rect.minX, rect.minY, rect.width, rect.height].map { (Double($0) * 10).rounded() / 10 }
    }

    private static func name(_ state: XCUIApplication.State) -> String {
        switch state {
        case .notRunning: "notRunning"
        case .runningBackgroundSuspended: "suspended"
        case .runningBackground: "background"
        case .runningForeground: "foreground"
        default: "unknown"
        }
    }

    static let types: [XCUIElement.ElementType] = [
        .any, .other, .application, .group, .window, .sheet, .alert, .dialog, .button, .popover,
        .keyboard, .key, .navigationBar, .tabBar, .tabGroup, .toolbar, .statusBar, .table, .tableRow,
        .collectionView, .slider, .pageIndicator, .progressIndicator, .activityIndicator,
        .segmentedControl, .picker, .pickerWheel, .switch, .toggle, .link, .image, .icon,
        .searchField, .scrollView, .scrollBar, .staticText, .textField, .secureTextField,
        .datePicker, .textView, .menu, .menuItem, .map, .webView, .cell, .stepper, .tab,
    ]

    static func name(_ type: XCUIElement.ElementType) -> String {
        switch type {
        case .any: "any"
        case .other: "other"
        case .application: "application"
        case .group: "group"
        case .window: "window"
        case .sheet: "sheet"
        case .alert: "alert"
        case .dialog: "dialog"
        case .button: "button"
        case .popover: "popover"
        case .keyboard: "keyboard"
        case .key: "key"
        case .navigationBar: "navigationBar"
        case .tabBar: "tabBar"
        case .tabGroup: "tabGroup"
        case .toolbar: "toolbar"
        case .statusBar: "statusBar"
        case .table: "table"
        case .tableRow: "tableRow"
        case .collectionView: "collectionView"
        case .slider: "slider"
        case .pageIndicator: "pageIndicator"
        case .progressIndicator: "progressIndicator"
        case .activityIndicator: "activityIndicator"
        case .segmentedControl: "segmentedControl"
        case .picker: "picker"
        case .pickerWheel: "pickerWheel"
        case .switch: "switch"
        case .toggle: "toggle"
        case .link: "link"
        case .image: "image"
        case .icon: "icon"
        case .searchField: "searchField"
        case .scrollView: "scrollView"
        case .scrollBar: "scrollBar"
        case .staticText: "staticText"
        case .textField: "textField"
        case .secureTextField: "secureTextField"
        case .datePicker: "datePicker"
        case .textView: "textView"
        case .menu: "menu"
        case .menuItem: "menuItem"
        case .map: "map"
        case .webView: "webView"
        case .cell: "cell"
        case .stepper: "stepper"
        case .tab: "tab"
        default: "type\(type.rawValue)"
        }
    }
}
