#if canImport(SwiftUI)
import AVFoundation
import Foundation
import SwiftUI

/// The composer's microphone (ADR 0377): an OS-only effect. It records one
/// clip as 16 kHz mono 16-bit PCM WAV (both speech-to-text formats accept
/// it), at most `maxSeconds` long, into a private temporary file that is read
/// once and deleted. Shared Rust bounds, sends and transcribes the bytes;
/// nothing here keeps or logs them. Used from the main thread only.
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

    /// Starts a clip after the microphone permission. Throws a message the
    /// composer shows.
    @MainActor
    func start(finished: @escaping (Data?) -> Void) async throws {
        guard !recording else { return }
        guard await Self.permitted() else {
            throw VoiceError("Muster may not use the microphone. Allow it in Settings › Privacy & Security › Microphone.")
        }
        guard !recording else { return }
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
            throw VoiceError("The microphone could not start recording.")
        }
        recorder.delegate = self
        guard recorder.record(forDuration: Self.maxSeconds) else {
            try? FileManager.default.removeItem(at: url)
            deactivate()
            throw VoiceError("The microphone could not start recording.")
        }
        self.recorder = recorder
        self.file = url
        self.finished = finished
        startedAt = Date()
    }

    /// Ends the clip; `finished` receives its bytes.
    @MainActor
    func stop() { recorder?.stop() }

    /// Ends the clip and throws it away (the chat closed or changed).
    @MainActor
    func cancel() {
        guard let current = recorder else { return }
        finished = nil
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

    private static func permitted() async -> Bool {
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
}

struct VoiceError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}
#endif
