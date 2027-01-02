// Hardware operations only. The viewer must be explicitly provisioned
// for the same data-protection group as the signed macOS app.
import CryptoKit
import Foundation
import LocalAuthentication
import Security

private func authorized(_ info: [String: Any]) -> Bool {
    let viewer = "dev.linsheng.muster.gpui"
    guard let team = info[kSecCodeInfoTeamIdentifier as String] as? String,
          !team.isEmpty,
          info[kSecCodeInfoIdentifier as String] as? String == viewer,
          let ent = info[kSecCodeInfoEntitlementsDict as String] as? [String: Any],
          ent["com.apple.application-identifier"] as? String == team + "." + viewer,
          ent["com.apple.developer.team-identifier"] as? String == team,
          ent["keychain-access-groups"] as? [String] == [team + ".dev.linsheng.muster"],
          ent["com.apple.security.get-task-allow"] as? Bool != true,
          ent["com.apple.security.cs.disable-library-validation"] as? Bool != true
    else { return false }
    return true
}

private let provisioned: Bool = {
    var code: SecCode?
    var disk: SecStaticCode?
    var requirement: SecRequirement?
    var raw: CFDictionary?
    let developerID = "anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    guard SecCodeCopySelf([], &code) == errSecSuccess, let code,
          SecRequirementCreateWithString(developerID as CFString, [], &requirement) == errSecSuccess,
          let requirement, SecCodeCheckValidity(code, [], requirement) == errSecSuccess,
          SecCodeCopyStaticCode(code, [], &disk) == errSecSuccess, let disk,
          SecCodeCopySigningInformation(disk, SecCSFlags(rawValue: kSecCSSigningInformation), &raw) == errSecSuccess,
          let info = raw as? [String: Any], authorized(info)
    else { return false }
    return SecureEnclave.isAvailable
}()

@_cdecl("mg_presence_provisioned")
public func presenceProvisioned() -> Int32 { provisioned ? 1 : 0 }

private final class Prompt: @unchecked Sendable {
    let context = LAContext()
    private let lock = NSLock()
    private var result: Data?
    var task: Task<Void, Never>?

    func complete(_ data: Data?) {
        lock.lock()
        result = data ?? Data()
        lock.unlock()
    }
    func read(_ buffer: UnsafeMutablePointer<UInt8>, _ length: Int) -> Int {
        lock.lock()
        defer { lock.unlock() }
        guard let result else { return 0 }
        guard !result.isEmpty, result.count <= length else { return -1 }
        result.copyBytes(to: buffer, count: result.count)
        return result.count
    }
}

@_cdecl("mg_presence_start")
public func presenceStart(_ reason: UnsafePointer<CChar>, _ bytes: UnsafePointer<UInt8>,
                          _ length: Int, _ candidate: UnsafePointer<UInt8>?) -> UnsafeMutableRawPointer? {
    guard provisioned, length >= 0, (candidate == nil) == (length == 0) else { return nil }
    let reason = String(cString: reason)
    let message = Data(bytes: bytes, count: length)
    let expected = candidate.map { Data(bytes: $0, count: 65) }
    let prompt = Prompt()
    prompt.context.touchIDAuthenticationAllowableReuseDuration = 0
    prompt.task = Task.detached { [weak prompt] in
        guard let prompt, !Task.isCancelled else { return }
        do {
            let blob = try SecureEnclaveKeys.viewerPresence(create: expected == nil)
            let key = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob)
            let point = key.publicKey.x963Representation
            guard let expected else { prompt.complete(point); return }
            guard point == expected, !Task.isCancelled else { prompt.complete(nil); return }
            let signature = try await SecureEnclaveKeys.signPresence(
                blob: blob, message: message, reason: reason, context: prompt.context)
            if !Task.isCancelled { prompt.complete(signature) }
        } catch { prompt.complete(nil) }
    }
    return Unmanaged.passRetained(prompt).toOpaque()
}

@_cdecl("mg_presence_read")
public func presenceRead(_ object: UnsafeMutableRawPointer, _ bytes: UnsafeMutablePointer<UInt8>, _ length: Int) -> Int {
    Unmanaged<Prompt>.fromOpaque(object).takeUnretainedValue().read(bytes, length)
}

@_cdecl("mg_presence_cancel")
public func presenceCancel(_ object: UnsafeMutableRawPointer) {
    let prompt = Unmanaged<Prompt>.fromOpaque(object).takeRetainedValue()
    prompt.task?.cancel()
    prompt.context.invalidate()
}
