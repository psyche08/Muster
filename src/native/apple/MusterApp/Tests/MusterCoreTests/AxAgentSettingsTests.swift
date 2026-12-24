// Settings › Integrations › AX agent (archived ADR 0534 D5): the endpoint fields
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

    /// A Save carries only what the owner edited, trimmed: musterd keeps
    /// every other field as it has it, whoever changed it.
    func testASaveCarriesOnlyTheEditedFields() {
        var draft = AxAgentDraft()
        draft.load(status(model: "model-1"))
        var untouched = Muster_V1_AxAgentRequest()
        draft.fill(&untouched, key: "")
        XCTAssertFalse(untouched.hasBaseURL || untouched.hasModel || untouched.hasAuth)

        draft.edit(.model, to: " model-2 ")
        var request = Muster_V1_AxAgentRequest()
        draft.fill(&request, key: "")
        XCTAssertEqual(request.model, "model-2")
        XCTAssertTrue(request.hasModel)
        XCTAssertFalse(request.hasBaseURL || request.hasAuth)
    }

    /// A typed key goes with the API URL and auth style the page shows,
    /// edited or not, so musterd never stores it for an endpoint set
    /// elsewhere since the page loaded.
    func testAKeyGoesWithTheShownEndpoint() {
        var draft = AxAgentDraft()
        draft.load(status(baseURL: "https://llm.example.com", model: "model-1"))
        var request = Muster_V1_AxAgentRequest()
        draft.fill(&request, key: "sk-test")
        XCTAssertEqual(request.apiKey, "sk-test")
        XCTAssertTrue(request.hasBaseURL && request.hasAuth)
        XCTAssertEqual(request.baseURL, "https://llm.example.com")
        XCTAssertEqual(request.auth, AxAgentDraft.apiKeyHeader)
        XCTAssertFalse(request.hasModel)

        // A key is sent trimmed, as musterd stores it.
        var padded = Muster_V1_AxAgentRequest()
        draft.fill(&padded, key: "  sk-test\n")
        XCTAssertEqual(padded.apiKey, "sk-test")
        XCTAssertTrue(padded.hasBaseURL && padded.hasAuth)
    }

    /// A key field holding only white space is no key: an unedited page
    /// then sends neither its API URL nor its auth style.
    func testABlankKeyCarriesNoEndpoint() {
        var draft = AxAgentDraft()
        draft.load(status(baseURL: "https://llm.example.com", model: "model-1"))
        draft.edit(.model, to: "model-2")
        var request = Muster_V1_AxAgentRequest()
        draft.fill(&request, key: " \t\n")
        XCTAssertEqual(request.apiKey, "")
        XCTAssertFalse(request.hasBaseURL || request.hasAuth)
        XCTAssertEqual(request.model, "model-2")
    }

    /// Clearing the API URL saves the default, which musterd reports by
    /// name: that answer ends the edit.
    func testAClearedURLEndsWithTheDefault() {
        var draft = AxAgentDraft()
        draft.load(status(baseURL: "https://llm.example.com"))
        draft.edit(.baseURL, to: "")
        var request = Muster_V1_AxAgentRequest()
        draft.fill(&request, key: "")
        XCTAssertTrue(request.hasBaseURL)
        XCTAssertEqual(request.baseURL, "")

        draft.load(status(baseURL: AxAgentDraft.defaultBaseURL))
        XCTAssertTrue(draft.edited.isEmpty)
        XCTAssertEqual(draft.baseURL, AxAgentDraft.defaultBaseURL)
        draft.load(status(baseURL: "https://other.example.com"))
        XCTAssertEqual(draft.baseURL, "https://other.example.com")
    }

    /// A status whose settings musterd could not read carries none (ADR
    /// 0024 D3): the draft keeps what it last loaded, so a key typed later
    /// goes with the endpoint the owner saw, never with empty fields taken
    /// for the defaults; and a draft that never loaded stays unloaded.
    func testUnreadableSettingsChangeNothing() {
        let unreadable: [Muster_V1_AxAgentStatus.Settings] = [.storeFailed, .unknownForm]
        let blank = unreadable.map { settings in
            Muster_V1_AxAgentStatus.with {
                $0.supported = true
                $0.keyStored = true
                $0.settings = settings
            }
        }
        var draft = AxAgentDraft()
        draft.load(status(baseURL: "https://gateway.example.com", model: "model-1", auth: "bearer"))
        for status in blank {
            draft.load(status)
            XCTAssertEqual(draft.baseURL, "https://gateway.example.com")
            XCTAssertEqual(draft.model, "model-1")
            XCTAssertEqual(draft.auth, AxAgentDraft.bearer)
            XCTAssertTrue(draft.edited.isEmpty)
        }
        var request = Muster_V1_AxAgentRequest()
        draft.fill(&request, key: "sk-test")
        XCTAssertEqual(request.baseURL, "https://gateway.example.com")
        XCTAssertEqual(request.auth, AxAgentDraft.bearer)

        XCTAssertTrue(draft.loaded)
        var fresh = AxAgentDraft()
        for status in blank { fresh.load(status) }
        XCTAssertEqual(fresh, AxAgentDraft())
        XCTAssertFalse(fresh.loaded)
        // Readable again: the stored settings load.
        fresh.load(status(baseURL: "https://gateway.example.com", auth: "bearer"))
        XCTAssertEqual(fresh.baseURL, "https://gateway.example.com")
        XCTAssertEqual(fresh.auth, AxAgentDraft.bearer)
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
