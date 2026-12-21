#if os(macOS)
import Foundation
import MusterCore
import Security
import SystemExtensions

/// The file protection extension's XPC surface (ADR 0023). The extension
/// declares the same selectors in src/native/apple/MusterFileGuard/main.m;
/// keep the two identical. Status and rules are JSON that only Shared Rust
/// reads and writes.
@objc(MusterFileGuardXPC)
protocol MusterFileGuardXPC {
    func status(reply: @escaping (Data) -> Void)
    func apply(_ rules: Data, reply: @escaping (Bool, String) -> Void)
}

/// The OS side of file protection: OSSystemExtensionManager requests and the
/// extension's XPC service. It only reports what it observed in
/// FileGuardFacts; muster-app-core's file_guard decides what the facts mean,
/// and validates every rule set before it asks for APPLY.
@MainActor
final class FileGuardAdapter {
    static let shared = FileGuardAdapter()
    nonisolated static let identifier = "dev.linsheng.muster.fileguard"
    typealias Reply = (_ ok: Bool, _ error: String, _ facts: Muster_App_FileGuardFacts) -> Void

    /// OSSystemExtensionRequest holds its delegate weakly.
    private var requests: [ObjectIdentifier: ExtensionRequest] = [:]

    func perform(_ effect: Muster_App_FileGuardEffect, reply: @escaping Reply) {
        let facts = Self.bundleFacts()
        switch effect.action {
        case .status where facts.embedded:
            status(facts, reply: reply)
        case .status:
            // An extension another build installed keeps running, and
            // enforcing its rules, after this build replaced the app: ask it
            // anyway. Only System Extensions requests need the bundle.
            query(facts, reply: reply)
        case .activate where facts.embedded:
            submit(.activationRequest(forExtensionWithIdentifier: Self.identifier, queue: .main), facts, reply: reply)
        case .deactivate where facts.embedded:
            submit(.deactivationRequest(forExtensionWithIdentifier: Self.identifier, queue: .main), facts, reply: reply)
        case .activate, .deactivate:
            reply(false, String(localized: "This Muster build carries no file protection extension"), facts)
        case .apply:
            apply(effect.rules, facts, reply: reply)
        case .UNRECOGNIZED(let value):
            reply(false, String(localized: "Unknown file protection action \(value)"), facts)
        }
    }

    // MARK: Requests

    private func submit(_ request: OSSystemExtensionRequest, _ base: Muster_App_FileGuardFacts,
                        reply: @escaping Reply) {
        let delegate = ExtensionRequest()
        let key = ObjectIdentifier(request)
        var answered = false
        delegate.outcome = { [weak self] outcome, code, error in
            if outcome != .needsApproval { self?.requests[key] = nil }
            // Approval keeps the request open; the core polls STATUS meanwhile
            // and the later completion only needs to release the delegate.
            guard !answered else { return }
            answered = true
            var facts = base
            facts.outcome = outcome
            facts.errorCode = code
            facts.error = error
            reply(outcome != .failed, error, facts)
        }
        requests[key] = delegate
        request.delegate = delegate
        OSSystemExtensionManager.shared.submitRequest(request)
    }

    private func status(_ base: Muster_App_FileGuardFacts, reply: @escaping Reply) {
        var facts = base
        let request = OSSystemExtensionRequest.propertiesRequest(
            forExtensionWithIdentifier: Self.identifier, queue: .main)
        let delegate = ExtensionRequest()
        let key = ObjectIdentifier(request)
        var done = false
        let finish: (Bool, String) -> Void = { [weak self] known, error in
            guard !done else { return }
            done = true
            self?.requests[key] = nil
            facts.propertiesKnown = known
            if !known { facts.error = error }
            self?.query(facts, reply: reply)
        }
        delegate.properties = { found in
            facts.installed = found.map { item in
                .with {
                    $0.version = item.bundleVersion
                    $0.enabled = item.isEnabled
                    $0.awaitingApproval = item.isAwaitingUserApproval
                    $0.uninstalling = item.isUninstalling
                }
            }
            finish(true, "")
        }
        delegate.outcome = { outcome, _, error in
            finish(outcome != .failed, error)
        }
        requests[key] = delegate
        request.delegate = delegate
        OSSystemExtensionManager.shared.submitRequest(request)
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) {
            finish(false, String(localized: "System Extensions did not answer"))
        }
    }

    /// The extension's own status: rules, client state, recent events.
    private func query(_ base: Muster_App_FileGuardFacts, reply: @escaping Reply) {
        connect(base, reply: reply) { service, done in
            service.status { data in
                done { facts in
                    facts.reachable = true
                    facts.status = data
                    return (true, "")
                }
            }
        }
    }

    private func apply(_ rules: Data, _ base: Muster_App_FileGuardFacts, reply: @escaping Reply) {
        connect(base, reply: reply) { service, done in
            service.apply(rules) { ok, error in
                done { facts in
                    facts.reachable = true
                    facts.applied = ok
                    facts.error = error
                    return (ok, error)
                }
            }
        }
    }

    // MARK: XPC

    private typealias Finish = (@escaping (inout Muster_App_FileGuardFacts) -> (Bool, String)) -> Void

    /// One call to the extension's service, answered exactly once: by the
    /// service, by an XPC error, or after three seconds. An unreachable
    /// service is a fact (reachable=false), not an effect failure.
    private func connect(_ base: Muster_App_FileGuardFacts, reply: @escaping Reply,
                         _ body: (MusterFileGuardXPC, @escaping Finish) -> Void) {
        var answered = false
        var connection: NSXPCConnection?
        let answer: (@escaping (inout Muster_App_FileGuardFacts) -> (Bool, String)) -> Void = { update in
            guard !answered else { return }
            answered = true
            connection?.invalidate()
            var facts = base
            let (ok, error) = update(&facts)
            reply(ok, error, facts)
        }
        let onMain: Finish = { update in DispatchQueue.main.async { answer(update) } }
        guard let service = Self.machServiceName(), let requirement = Self.extensionRequirement() else {
            answer { facts in
                facts.error = facts.error.isEmpty ? String(localized: "This build is not signed with a team") : facts.error
                return (true, "")
            }
            return
        }
        let unreachable: (String) -> Void = { error in
            onMain { facts in
                if facts.error.isEmpty { facts.error = error }
                return (true, "")
            }
        }
        let link = NSXPCConnection(machServiceName: service, options: .privileged)
        link.remoteObjectInterface = NSXPCInterface(with: MusterFileGuardXPC.self)
        // Only Muster's own extension may tell the app what is protected.
        link.setCodeSigningRequirement(requirement)
        link.interruptionHandler = { unreachable(String(localized: "The file protection extension went away")) }
        link.invalidationHandler = { unreachable(String(localized: "The file protection extension is not running")) }
        connection = link
        link.resume()
        guard let proxy = link.remoteObjectProxyWithErrorHandler({ error in
            unreachable(error.localizedDescription)
        }) as? MusterFileGuardXPC else {
            unreachable(String(localized: "No file protection service"))
            return
        }
        body(proxy, onMain)
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
            answer { facts in
                if facts.error.isEmpty { facts.error = String(localized: "The file protection extension did not answer") }
                return (true, "")
            }
        }
    }

    // MARK: Bundle

    private static var extensionURL: URL {
        Bundle.main.bundleURL.appendingPathComponent(
            "Contents/Library/SystemExtensions/\(identifier).systemextension")
    }

    private static func extensionInfo() -> [String: Any]? {
        Bundle(url: extensionURL)?.infoDictionary
    }

    static func bundleFacts() -> Muster_App_FileGuardFacts {
        var facts = Muster_App_FileGuardFacts()
        facts.osMajor = Int32(ProcessInfo.processInfo.operatingSystemVersion.majorVersion)
        // The extension is signed by the same team: the MDM profile names it.
        facts.team = signingTeam ?? ""
        if let info = extensionInfo() {
            facts.embedded = true
            facts.bundleVersion = info["CFBundleVersion"] as? String ?? ""
        }
        facts.defaultPolicy = defaultPolicy
        return facts
    }

    /// The default policy a site build carries (ADR 0023); Shared Rust reads
    /// it. GitHub's builds carry none.
    private static let defaultPolicy: Data = Bundle.main
        .url(forResource: "FileGuardDefaultPolicy", withExtension: "json")
        .flatMap { try? Data(contentsOf: $0) } ?? Data()

    private static func machServiceName() -> String? {
        if let name = extensionInfo()?["NSEndpointSecurityMachServiceName"] as? String, !name.isEmpty {
            return name
        }
        // Not embedded: the name the extension's Info.plist derives from the
        // team, $(TeamIdentifierPrefix)dev.linsheng.muster.fileguard.xpc.
        guard let team = ownTeam() else { return nil }
        return "\(team).\(identifier).xpc"
    }

    /// The extension must carry its identifier and this app's own team.
    private static func extensionRequirement() -> String? {
        guard let team = ownTeam() else { return nil }
        return "identifier \"\(identifier)\" and anchor apple generic "
            + "and certificate leaf[subject.OU] = \"\(team)\""
    }

    /// Read once: the facts are gathered on every status poll.
    private static let signingTeam = ownTeam()

    private static func ownTeam() -> String? {
        var code: SecCode?
        var staticCode: SecStaticCode?
        var info: CFDictionary?
        guard SecCodeCopySelf([], &code) == errSecSuccess, let code,
              SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode,
              SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation),
                                            &info) == errSecSuccess,
              let team = (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String,
              !team.isEmpty
        else { return nil }
        return team
    }
}

/// One OSSystemExtensionRequest's delegate; callbacks arrive on the main queue.
private final class ExtensionRequest: NSObject, OSSystemExtensionRequestDelegate {
    var outcome: ((Muster_App_FileGuardFacts.Outcome, Int64, String) -> Void)?
    var properties: (([OSSystemExtensionProperties]) -> Void)?

    func request(_ request: OSSystemExtensionRequest,
                 actionForReplacingExtension existing: OSSystemExtensionProperties,
                 withExtension ext: OSSystemExtensionProperties) -> OSSystemExtensionRequest.ReplacementAction {
        // The bundled extension is the one this app's rules and status
        // format belong to, older or newer.
        .replace
    }

    func requestNeedsUserApproval(_ request: OSSystemExtensionRequest) {
        outcome?(.needsApproval, 0, "")
    }

    func request(_ request: OSSystemExtensionRequest,
                 didFinishWithResult result: OSSystemExtensionRequest.Result) {
        outcome?(result == .willCompleteAfterReboot ? .afterReboot : .completed, 0, "")
    }

    func request(_ request: OSSystemExtensionRequest, didFailWithError error: Error) {
        let error = error as NSError
        outcome?(.failed, Int64(error.code), error.localizedDescription)
    }

    func request(_ request: OSSystemExtensionRequest,
                 foundProperties properties: [OSSystemExtensionProperties]) {
        self.properties?(properties.filter { $0.bundleIdentifier == FileGuardAdapter.identifier })
    }
}
#endif
