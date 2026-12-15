#if canImport(SwiftUI)
import AVFoundation
import Foundation
import MusterCore
#if canImport(Speech)
import Speech
#endif
import SwiftUI

/// The composer's microphone (ADR 0377): an OS-only effect. It records one
/// clip as 16 kHz mono 16-bit PCM WAV (Apple's recognizer and both
/// speech-to-text formats accept it), at most `maxSeconds` long, into a
/// private temporary file that is read once and deleted. Shared Rust bounds,
/// sends and transcribes the bytes; nothing here keeps or logs them. When
/// Rust says this device recognizes the clip (ADR 0503), the Speech
/// Recognition permission is asked before recording, not after the person
/// has spoken. Used from the main thread only.
final class VoiceRecorder: NSObject, ObservableObject, AVAudioRecorderDelegate {
    /// Matches `muster_agent::voice::MAX_SECONDS`: about 3.8 MB of audio.
    static let maxSeconds: TimeInterval = 120
    static let mediaType = "audio/wav"
    /// A WAV header and a tenth of a second: anything shorter is a mis-tap.
    static let shortest = 44 + 3_200

    @Published private(set) var startedAt: Date?
    var recording: Bool { startedAt != nil }

    private var recorder: AVAudioRecorder?
    private var file: URL?
    /// Called once per clip with its bytes, or nil when it was discarded.
    private var finished: ((Data?) -> Void)?
    /// Bumped by every cancel, so a start still waiting on the permission
    /// prompt when its composer went away never records.
    private var generation = 0
    /// The microphone permission, asked of the OS (a test answers itself).
    private let permission: () async -> Bool
    /// The Speech Recognition permission, for a clip this device recognizes.
    private let speechPermission: () async -> SpeechPermission

    /// What the OS says about Speech Recognition.
    enum SpeechPermission {
        case allowed
        case denied
        case restricted
    }

    init(permission: @escaping () async -> Bool = VoiceRecorder.systemPermission,
         speechPermission: @escaping () async -> SpeechPermission = VoiceRecorder.systemSpeechPermission) {
        self.permission = permission
        self.speechPermission = speechPermission
        super.init()
    }

    /// Starts a clip after the microphone permission and, when `onDevice`,
    /// the Speech Recognition permission. Throws a message the composer shows.
    @MainActor
    func start(onDevice: Bool = false, finished: @escaping (Data?) -> Void) async throws {
        guard !recording else { return }
        let ticket = generation
        guard await permission() else {
            throw VoiceError(String(localized: "Muster may not use the microphone. Allow it in Settings › Privacy & Security › Microphone."))
        }
        if onDevice {
            switch await speechPermission() {
            case .allowed:
                break
            case .denied:
                throw VoiceError(String(localized: "Muster may not use speech recognition. Allow it in Settings › Privacy & Security › Speech Recognition."))
            case .restricted:
                throw VoiceError(String(localized: "Speech recognition is restricted on this device."))
            }
        }
        guard !recording, ticket == generation else { return }
        #if os(iOS)
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.record, mode: .spokenAudio)
        try session.setActive(true)
        #endif
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("muster-voice-\(UUID().uuidString).wav")
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: 16_000,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
        ]
        let recorder: AVAudioRecorder
        do {
            recorder = try AVAudioRecorder(url: url, settings: settings)
        } catch {
            deactivate()
            throw VoiceError(String(localized: "The microphone could not start recording."))
        }
        recorder.delegate = self
        guard recorder.record(forDuration: Self.maxSeconds) else {
            try? FileManager.default.removeItem(at: url)
            deactivate()
            throw VoiceError(String(localized: "The microphone could not start recording."))
        }
        self.recorder = recorder
        self.file = url
        self.finished = finished
        startedAt = Date()
    }

    /// Ends the clip; `finished` receives its bytes.
    @MainActor
    func stop() { recorder?.stop() }

    /// Ends the clip and throws it away (the chat closed or changed). Also
    /// stops a start that is still waiting for the permission prompt.
    @MainActor
    func cancel() {
        generation &+= 1
        finished = nil
        guard let current = recorder else { return }
        current.stop()
        complete(ObjectIdentifier(current), keep: false)
    }

    func audioRecorderDidFinishRecording(_ recorder: AVAudioRecorder, successfully flag: Bool) {
        let clip = ObjectIdentifier(recorder)
        Task { @MainActor in self.complete(clip, keep: flag) }
    }

    func audioRecorderEncodeErrorDidOccur(_ recorder: AVAudioRecorder, error: Error?) {
        let clip = ObjectIdentifier(recorder)
        Task { @MainActor in self.complete(clip, keep: false) }
    }

    /// Only the clip still recording completes; a late callback for one
    /// already cancelled is ignored.
    @MainActor
    private func complete(_ clip: ObjectIdentifier, keep: Bool) {
        guard let current = recorder, ObjectIdentifier(current) == clip, let url = file else { return }
        let callback = finished
        let data = keep ? try? Data(contentsOf: url) : nil
        try? FileManager.default.removeItem(at: url)
        recorder = nil; file = nil; finished = nil; startedAt = nil
        deactivate()
        callback?(data)
    }

    private func deactivate() {
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        #endif
    }

    static func systemPermission() async -> Bool {
        #if os(iOS)
        switch AVAudioApplication.shared.recordPermission {
        case .granted: return true
        case .undetermined: return await AVAudioApplication.requestRecordPermission()
        default: return false
        }
        #else
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return true
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: .audio)
        default: return false
        }
        #endif
    }

    static func systemSpeechPermission() async -> SpeechPermission {
        #if canImport(Speech)
        switch await SpeechTranscriber.authorize() {
        case .authorized: return .allowed
        case .restricted: return .restricted
        case .denied: return .denied
        // Only a build that cannot ask stays undetermined: it records, and
        // the recognizer's answer says why nothing was recognized.
        case .notDetermined: return .allowed
        @unknown default: return .denied
        }
        #else
        return .allowed
        #endif
    }
}

/// What the composer makes of the chat's voice slot while it waits for the
/// words of recording `id` (ADR 0377).
enum VoiceSlot: Equatable {
    /// Not this recording's answer yet.
    case wait
    /// Rust emptied the slot (another conversation): no words will come.
    case discarded
    /// The answer is in: the words, or none when the slot holds an error.
    case arrived(String)

    /// The recording still in flight when a composer opens on its chat
    /// (reopened, or shown on another device): the new composer takes it
    /// over, so its words reach the draft rather than block the mic.
    static func inFlight(_ answer: Muster_App_ComposerVoiceView) -> String {
        answer.transcribing ? answer.transcriptID : ""
    }

    /// The composers waiting for each recording, first come first. Every
    /// composer on the chat waits, but only the first takes the words, so a
    /// second window on the same chat never adds them again; when the first
    /// goes away, the next takes its place.
    @MainActor private static var waiting: [String: [UUID]] = [:]

    @MainActor static func wait(for id: String, by composer: UUID) {
        guard !id.isEmpty, waiting[id]?.contains(composer) != true else { return }
        waiting[id, default: []].append(composer)
    }

    /// Whether `composer` takes recording `id`'s words: it waited first.
    /// Taking them ends the wait for every composer.
    @MainActor static func take(_ id: String, by composer: UUID) -> Bool {
        guard waiting[id]?.first == composer else {
            release(id, by: composer)
            return false
        }
        waiting[id] = nil
        return true
    }

    @MainActor static func release(_ id: String, by composer: UUID) {
        waiting[id]?.removeAll { $0 == composer }
        if waiting[id]?.isEmpty == true { waiting[id] = nil }
    }

    static func read(_ answer: Muster_App_ComposerVoiceView, waitingFor id: String) -> VoiceSlot {
        guard !id.isEmpty, !answer.transcribing else { return .wait }
        if answer.transcriptID.isEmpty { return .discarded }
        return answer.transcriptID == id ? .arrived(answer.text) : .wait
    }
}

struct VoiceError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}
#endif
