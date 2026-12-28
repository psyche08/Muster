// VoiceRecorder needs AVFoundation and SwiftUI, so these run on Apple
// platforms only.
#if canImport(SwiftUI)
import XCTest
import MusterCore
@testable import MusterUI

/// ADR 0010: the composer's microphone stays under the composer's control.
final class VoiceInputTests: XCTestCase {
    /// A permission answer held by the test.
    private final class Prompt: @unchecked Sendable {
        private var answer: CheckedContinuation<Bool, Never>?
        let asked = XCTestExpectation(description: "permission asked")
        func ask() async -> Bool {
            await withCheckedContinuation { continuation in
                answer = continuation
                asked.fulfill()
            }
        }
        func allow() { answer?.resume(returning: true) }
    }

    /// A composer that went away while the permission prompt was open
    /// cancelled its start: allowing afterwards records nothing.
    @MainActor
    func testACancelDuringThePermissionPromptNeverRecords() async throws {
        let prompt = Prompt()
        let recorder = VoiceRecorder(permission: prompt.ask)
        var delivered = false
        let start = Task { @MainActor in
            try await recorder.start { _ in delivered = true }
        }
        await fulfillment(of: [prompt.asked], timeout: 5)
        recorder.cancel()
        prompt.allow()
        try await start.value
        XCTAssertFalse(recorder.recording)
        XCTAssertNil(recorder.startedAt)
        XCTAssertFalse(delivered)
    }

    /// ADR 0010: a clip this device recognizes needs the Speech Recognition
    /// permission before anything is recorded; refused, nothing records and
    /// the composer says why. A refused microphone never asks for it.
    @MainActor
    func testARefusedSpeechPermissionNeverRecords() async {
        for refusal in [VoiceRecorder.SpeechPermission.denied, .restricted] {
            let recorder = VoiceRecorder(permission: { true }, speechPermission: { refusal })
            var delivered = false
            do {
                try await recorder.start(onDevice: true) { _ in delivered = true }
                XCTFail("recorded without the Speech Recognition permission")
            } catch {
                XCTAssertFalse(error.localizedDescription.isEmpty)
            }
            XCTAssertFalse(recorder.recording)
            XCTAssertFalse(delivered)
        }
        var asked = false
        let muted = VoiceRecorder(permission: { false }, speechPermission: { asked = true; return .allowed })
        do {
            try await muted.start(onDevice: true) { _ in }
            XCTFail("recorded without the microphone permission")
        } catch {}
        XCTAssertFalse(asked)
    }

    /// ADR 0010: the form asks for a key when the address is not the one the
    /// stored key was saved for, also after the on-device recognizer.
    func testAnotherServiceNeedsItsOwnKey() {
        var status = Muster_V1_VoiceInputStatus.with {
            $0.keyStored = true
            $0.keyBaseURL = "https://api.example.com/v1"
            $0.apiFormat = "apple"
        }
        var draft = VoiceDraft()
        draft.baseURL = " https://api.example.com/v1/ "
        XCTAssertTrue(draft.keepsKey(of: status))
        draft.baseURL = "https://api.example.net/v1"
        XCTAssertFalse(draft.keepsKey(of: status))
        // A key from before its service was recorded: nobody knows whose.
        status.keyBaseURL = ""
        XCTAssertFalse(draft.keepsKey(of: status))
        draft.baseURL = "https://api.example.com/v1"
        status.keyBaseURL = draft.baseURL
        status.keyStored = false
        XCTAssertFalse(draft.keepsKey(of: status))
    }

    /// Only this recording's answer is taken; an emptied slot means the
    /// words will not come, so nothing may be sent for them.
    func testTheVoiceSlotIsReadOnlyForTheAwaitedRecording() {
        let slot = { (id: String, transcribing: Bool, text: String) in
            Muster_App_ComposerVoiceView.with {
                $0.transcriptID = id; $0.transcribing = transcribing; $0.text = text
            }
        }
        XCTAssertEqual(VoiceSlot.read(slot("r1", false, "hi"), waitingFor: ""), .wait)
        XCTAssertEqual(VoiceSlot.read(slot("r1", true, ""), waitingFor: "r1"), .wait)
        XCTAssertEqual(VoiceSlot.read(slot("r0", false, "old"), waitingFor: "r1"), .wait)
        XCTAssertEqual(VoiceSlot.read(slot("r1", false, "hi"), waitingFor: "r1"), .arrived("hi"))
        XCTAssertEqual(VoiceSlot.read(slot("", false, ""), waitingFor: "r1"), .discarded)
        // A composer opened on a chat with a recording in flight takes it over.
        XCTAssertEqual(VoiceSlot.inFlight(slot("r1", true, "")), "r1")
        XCTAssertEqual(VoiceSlot.inFlight(slot("r1", false, "hi")), "")
        XCTAssertEqual(VoiceSlot.inFlight(slot("", false, "")), "")
    }

    /// Two windows on one chat: one composer takes a recording's words, and
    /// the next takes over when it goes away first.
    @MainActor
    func testOneComposerTakesARecordingAndTheNextTakesOver() {
        let first = UUID(), second = UUID()
        VoiceSlot.wait(for: "r9", by: first)
        VoiceSlot.wait(for: "r9", by: second)
        XCTAssertFalse(VoiceSlot.take("r9", by: second), "the first waited first")
        XCTAssertTrue(VoiceSlot.take("r9", by: first))
        XCTAssertFalse(VoiceSlot.take("r9", by: second), "taken once")
        // The recorder's window closes before the words come.
        VoiceSlot.wait(for: "r8", by: first)
        VoiceSlot.wait(for: "r8", by: second)
        VoiceSlot.release("r8", by: first)
        XCTAssertTrue(VoiceSlot.take("r8", by: second))
        // Nothing waits for an empty id.
        VoiceSlot.wait(for: "", by: first)
        XCTAssertFalse(VoiceSlot.take("", by: first))
    }
}
#endif
