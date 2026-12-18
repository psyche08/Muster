#if canImport(SwiftUI) && canImport(Speech)
import Foundation
import MusterCore
import Speech

/// Apple's speech recognizer as an OS-only effect (ADR 0010). Shared Rust
/// chose the provider, the locale and whether Apple's server may help; this
/// adapter asks for the Speech Recognition permission when it was never
/// asked, recognizes one recording from a private temporary file that is
/// deleted at once, and reports what it observed as `SpeechFacts`. Rust words
/// every outcome; nothing here keeps or logs the audio or the words.
enum SpeechTranscriber {
    /// Whether this build declares why it asks. The OS ends a process that
    /// asks without it (a `swift run` build has no Info.plist), so such a
    /// build never asks and reports why instead.
    static var described: Bool {
        Bundle.main.object(forInfoDictionaryKey: "NSSpeechRecognitionUsageDescription") != nil
    }

    /// The Speech Recognition permission, asked once if it never was.
    static func authorize() async -> SFSpeechRecognizerAuthorizationStatus {
        let status = SFSpeechRecognizer.authorizationStatus()
        guard status == .notDetermined, described else { return status }
        return await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
        }
    }

    @MainActor
    static func transcribe(_ request: Muster_App_TranscribeSpeech) async -> Muster_App_SpeechFacts {
        var facts = Muster_App_SpeechFacts()
        guard described else {
            facts.error = "this build has no NSSpeechRecognitionUsageDescription" // i18n: diagnostic; Rust words the outcome
            return facts
        }
        let status = await authorize()
        facts.authorization = authorization(status)
        guard status == .authorized else { return facts }
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: request.locale)) else { return facts }
        facts.recognizer = true
        facts.supportsOnDevice = recognizer.supportsOnDeviceRecognition
        facts.available = recognizer.isAvailable
        // On the device whenever it can; the server only where Rust allowed it.
        let onDevice = recognizer.supportsOnDeviceRecognition
        guard onDevice || request.serverFallback, recognizer.isAvailable else { return facts }
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("muster-speech-\(UUID().uuidString).\(fileExtension(request))")
        do {
            try request.audio.write(to: url, options: .atomic)
        } catch {
            describe(error, into: &facts)
            return facts
        }
        defer { try? FileManager.default.removeItem(at: url) }
        let speech = SFSpeechURLRecognitionRequest(url: url)
        speech.requiresOnDeviceRecognition = onDevice
        speech.shouldReportPartialResults = false
        speech.addsPunctuation = true
        speech.taskHint = .dictation
        facts.onDevice = onDevice
        let timeout = TimeInterval(max(request.timeoutMs, 1_000)) / 1_000
        switch await recognize(speech, with: recognizer, timeout: timeout) {
        case .heard(let text):
            facts.recognized = true
            facts.text = text
        case .failed(let error):
            describe(error, into: &facts)
        case .timedOut:
            facts.timedOut = true
        }
        return facts
    }

    private enum Outcome {
        case heard(String)
        case failed(Error)
        case timedOut
    }

    /// The final transcription, the recognizer's error, or a timeout: the
    /// first of them, once.
    @MainActor
    private static func recognize(
        _ request: SFSpeechURLRecognitionRequest,
        with recognizer: SFSpeechRecognizer,
        timeout: TimeInterval
    ) async -> Outcome {
        await withCheckedContinuation { continuation in
            let once = Once(continuation)
            let task = recognizer.recognitionTask(with: request) { result, error in
                if let error {
                    once.finish(.failed(error))
                } else if let result, result.isFinal {
                    once.finish(.heard(result.bestTranscription.formattedString))
                }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + timeout) {
                if once.finish(.timedOut) { task.cancel() }
            }
        }
    }

    private final class Once: @unchecked Sendable {
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Outcome, Never>?

        init(_ continuation: CheckedContinuation<Outcome, Never>) {
            self.continuation = continuation
        }

        /// Whether this call ended the wait.
        @discardableResult
        func finish(_ outcome: Outcome) -> Bool {
            lock.lock()
            let waiting = continuation
            continuation = nil
            lock.unlock()
            waiting?.resume(returning: outcome)
            return waiting != nil
        }
    }

    /// Rust sends a short extension from a fixed list; anything else reads
    /// as WAV rather than reach the file name.
    private static func fileExtension(_ request: Muster_App_TranscribeSpeech) -> String {
        let ext = request.fileExtension
        guard !ext.isEmpty, ext.count <= 8, ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else {
            return "wav"
        }
        return ext
    }

    private static func describe(_ error: Error, into facts: inout Muster_App_SpeechFacts) {
        let error = error as NSError
        facts.errorDomain = error.domain
        facts.errorCode = Int64(error.code)
        facts.error = error.localizedDescription
    }

    private static func authorization(_ status: SFSpeechRecognizerAuthorizationStatus) -> Muster_App_SpeechFacts.Authorization {
        switch status {
        case .authorized: return .authorized
        case .denied: return .denied
        case .restricted: return .restricted
        case .notDetermined: return .notDetermined
        @unknown default: return .notDetermined
        }
    }
}
#endif
