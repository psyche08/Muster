// Settings › Integrations › AX agent (ADR 0534 D5): the endpoint fields
// follow musterd's answers, except those the owner is editing.
#if canImport(SwiftUI)
import MusterCore
import XCTest
@testable import MusterUI

final class AxAgentSettingsTests: XCTestCase {
    private func status(
        baseURL: String = "https://api.anthropic.com",
        model: String = "",
        auth: String = "x-api-key"
    ) -> Muster_V1_AxAgentStatus {
        Muster_V1_AxAgentStatus.with {
            $0.supported = true
            $0.baseURL = baseURL
            $0.model = model
            $0.auth = auth
        }
    }

    /// A change made elsewhere (`muster ax config`) after the page loaded
    /// reaches every field the owner has not touched.
    func testUneditedFieldsFollowEveryAnswer() {
        var draft = AxAgentDraft()
        draft.load(status())
        XCTAssertEqual(draft.baseURL, "https://api.anthropic.com")
        XCTAssertEqual(draft.model, "")
        XCTAssertEqual(draft.auth, AxAgentDraft.apiKeyHeader)

        draft.load(status(baseURL: "https://llm.example.com", model: "model-1", auth: "bearer"))
        XCTAssertEqual(draft.baseURL, "https://llm.example.com")
        XCTAssertEqual(draft.model, "model-1")
        XCTAssertEqual(draft.auth, AxAgentDraft.bearer)
        XCTAssertTrue(draft.edited.isEmpty)
    }

    /// What the owner typed stays until they save it; setting a field to
    /// the value it holds is not an edit.
    func testEditedFieldsKeepWhatTheOwnerTyped() {
        var draft = AxAgentDraft()
        draft.load(status())
        draft.edit(.model, to: "typed")
        draft.edit(.baseURL, to: "https://api.anthropic.com")
        XCTAssertEqual(draft.edited, [.model])

        draft.load(status(baseURL: "https://llm.example.com", model: "elsewhere"))
        XCTAssertEqual(draft.model, "typed")
        XCTAssertEqual(draft.baseURL, "https://llm.example.com")
    }

    /// A Save that landed comes back holding what was typed: the fields
    /// follow musterd again, trimmed as it stored them.
    func testAnAnswerHoldingWhatWasTypedEndsTheEdit() {
        var draft = AxAgentDraft()
        draft.load(status())
        draft.edit(.baseURL, to: " https://llm.example.com ")
        draft.edit(.auth, to: AxAgentDraft.bearer)
        XCTAssertEqual(draft.edited, [.baseURL, .auth])

        draft.load(status(baseURL: "https://llm.example.com", auth: "bearer"))
        XCTAssertEqual(draft.baseURL, "https://llm.example.com")
        XCTAssertEqual(draft.auth, AxAgentDraft.bearer)
        XCTAssertTrue(draft.edited.isEmpty)

        draft.load(status(baseURL: "https://other.example.com"))
        XCTAssertEqual(draft.baseURL, "https://other.example.com")
        XCTAssertEqual(draft.auth, AxAgentDraft.apiKeyHeader)
    }

    /// A refused Save answers with the old settings: what the owner typed
    /// stays, so they can correct it.
    func testARefusedSaveKeepsTheTyping() {
        var draft = AxAgentDraft()
        draft.load(status())
        draft.edit(.baseURL, to: "http://llm.example.com")
        draft.load(status())
        XCTAssertEqual(draft.baseURL, "http://llm.example.com")
        XCTAssertEqual(draft.edited, [.baseURL])
    }

    /// An unsupported status carries no settings; an auth style this build
    /// does not know shows as the API key header.
    func testUnsupportedStatusesAndUnknownAuthStyles() {
        var draft = AxAgentDraft()
        draft.load(status(baseURL: "https://llm.example.com"))
        draft.load(Muster_V1_AxAgentStatus())
        XCTAssertEqual(draft.baseURL, "https://llm.example.com")

        draft.load(status(auth: "other"))
        XCTAssertEqual(draft.auth, AxAgentDraft.apiKeyHeader)
    }
}
#endif
