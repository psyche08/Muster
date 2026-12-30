// Settings pages as Rust state (archived ADR 0438 §1): the sidebar's categories and
// the one-shot `settings_section`.
#if canImport(SwiftUI)
import MusterCore
import XCTest
import SwiftUI
@testable import MusterUI

final class SettingsNavigationTests: XCTestCase {
    private func target(_ section: Muster_App_SettingsSection, _ id: UInt64) -> Muster_App_SettingsTarget {
        Muster_App_SettingsTarget.with { $0.section = section; $0.id = id }
    }

    func testSharedMacsAndDisplaysSitAfterThisDeviceAndBeforeIntegrations() {
        let order = SettingsCategory.allCases
        XCTAssertEqual(order, [
            .general, .appearance, .providers, .agent, .members, .sharing, .device,
            .sharedMacs, .displays, .integrations, .fileProtection,
        ])
    }

    @MainActor
    func testGatewayEditorSurvivesReorderRemovalAndReload() {
        var draft = Muster_V1_LlmConfig()
        draft.gateways = ["first", "second"].map { id in .with { $0.id = id; $0.name = id } }
        let config = Binding(get: { draft }, set: { draft = $0 })
        let field = GatewaySettings.field(config, "second", \.name)
        draft.gateways.removeFirst()
        XCTAssertEqual(field.wrappedValue, "second")
        field.wrappedValue = "renamed"
        XCTAssertEqual(draft.gateways.first?.name, "renamed")
        draft = .init()
        XCTAssertEqual(field.wrappedValue, "")
        draft.gateways = [.with { $0.id = "replacement"; $0.name = "new" }]
        field.wrappedValue = "stale edit"
        XCTAssertEqual(draft.gateways.first?.name, "new")
    }

    func testRouteProtectsProvidersBeforeAServiceIsBound() {
        var draft = Muster_V1_LlmConfig()
        draft.routes = [.with { $0.id = "route"; $0.members = [.with { $0.gateway = "provider" }] }]
        XCTAssertTrue(GatewaySettings.inUse("provider", in: draft))
        XCTAssertFalse(GatewaySettings.inUse("route", in: draft))
        draft.translationGateway = "route"
        XCTAssertTrue(GatewaySettings.inUse("route", in: draft))
        draft.routes.removeAll()
        XCTAssertFalse(GatewaySettings.inUse("provider", in: draft))
    }

    func testVoiceEditorDoesNotForwardPresetFieldsToAGateway() {
        var saved = Muster_V1_VoiceInputStatus()
        saved.enabled = true
        saved.apiFormat = "apple"
        saved.language = "zh"
        saved.presets = [.with { $0.id = "apple"; $0.apiFormat = "apple"; $0.onDevice = true }]
        var draft = VoiceDraft()
        draft.load(saved)
        XCTAssertNil(draft.changes(from: saved, usingGateway: false))
        draft.apiKey = "unsaved"
        draft.baseURL = "https://example.com"
        draft.model = "different"
        XCTAssertNil(draft.changes(from: saved, usingGateway: true))
        draft.enabled = false
        let edit = draft.changes(from: saved, usingGateway: true)
        XCTAssertEqual(edit?.apiKey, "")
        XCTAssertEqual(edit?.baseURL, "")
        XCTAssertEqual(edit?.language, "zh")
        XCTAssertEqual(edit?.enabled, false)
    }

    @MainActor
    func testAllFourServiceSelectionsProtectTheirGatewayFromRemoval() {
        for field in [\Muster_V1_LlmConfig.axGateway, \.translationGateway, \.asrGateway, \.ttsGateway] {
            var config = Muster_V1_LlmConfig()
            config[keyPath: field] = "used"
            XCTAssertTrue(GatewaySettings.inUse("used", in: config))
            XCTAssertFalse(GatewaySettings.inUse("unused", in: config))
        }
    }

    @MainActor
    func testSystemReaderQueuesBothLanguagesWithoutPlayback() throws {
        let speech = Muster_App_DeviceSpeech.with { request in
            request.runs = [.with { $0.locale = "zh-CN"; $0.text = "就绪" },
                            .with { $0.locale = "en-US"; $0.text = "Ready" }]
        }
        XCTAssertNil(MusterModel.utterances(.init()))
        let runs = try XCTUnwrap(MusterModel.utterances(speech))
        XCTAssertEqual(runs.map(\.speechString), ["就绪", "Ready"])
        XCTAssertEqual(runs.map { $0.voice?.language }, ["zh-CN", "en-US"])
    }

    func testGatewayAndAXLinksOpenTheSameAgentPage() {
        var vm = ViewModel()
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.agent))
        vm.gateway.supported = true
        let visible = SettingsCategory.visible(vm)
        XCTAssertEqual(Array(visible.prefix(3)), [.general, .providers, .agent])
        XCTAssertEqual(SettingsCategory(section: .providerRoutes), .providers)
        var navigation = SettingsNavigation()
        XCTAssertEqual(navigation.choose(.agent), .llmApi)
        navigation.apply(target(.llmApi, 1))
        XCTAssertFalse(navigation.apply(target(.axAgent, 2)))
        XCTAssertEqual(navigation.appliedID, 2)
        XCTAssertEqual(navigation.shown(in: visible), .agent)
        XCTAssertEqual(navigation.pushed(in: visible), .agent)
        XCTAssertEqual(navigation.choose(nil), .unspecified)
        XCTAssertNil(navigation.pushed(in: visible))
    }

    func testEveryCategoryIsOneSectionAndBack() {
        let sections = SettingsCategory.allCases.map(\.section)
        XCTAssertEqual(Set(sections).count, sections.count)
        for category in SettingsCategory.allCases {
            XCTAssertEqual(SettingsCategory(section: category.section), category)
        }
        XCTAssertEqual(SettingsCategory.sharedMacs.section, .sharedMacs)
        XCTAssertEqual(SettingsCategory.sharing.section, .access)
        XCTAssertEqual(SettingsCategory.device.section, .thisDevice)
        XCTAssertNil(SettingsCategory(section: .unspecified))
        XCTAssertNil(SettingsCategory(section: .UNRECOGNIZED(42)))
    }

    func testNewPagesShowOnlyWhileTheirViewsAreSupported() {
        var vm = ViewModel()
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.sharedMacs))
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.displays))

        vm.desk = Muster_App_DeskView.with { $0.supported = true }
        XCTAssertTrue(SettingsCategory.visible(vm).contains(.sharedMacs))
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.displays))

        vm.workDisplay = .init()
        XCTAssertTrue(SettingsCategory.visible(vm).contains(.appearance))
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.displays))
        vm.clearWorkDisplay()
        vm.monitors = Muster_App_MonitorsView.with { $0.supported = true }
        let visible = SettingsCategory.visible(vm)
        XCTAssertTrue(visible.contains(.displays))
        // Sidebar order holds among the visible ones.
        XCTAssertEqual(visible, SettingsCategory.allCases.filter(visible.contains))
        XCTAssertLessThan(visible.firstIndex(of: .device)!, visible.firstIndex(of: .sharedMacs)!)
        XCTAssertLessThan(visible.firstIndex(of: .displays)!, visible.firstIndex(of: .fileProtection) ?? visible.count)
    }

    func testViewerTranslationPreferencesHaveAnAgentPageWithoutHostServices() {
        var vm = ViewModel()
        vm.embedded = true
        vm.translationPreferences = .init()
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.providers))
        XCTAssertEqual(SettingsCategory.visible(vm).filter { $0 == .agent }.count, 1)
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.appearance))
        XCTAssertFalse(AxAgentSettings.shows(vm))
        vm.translationPreferences.replyToEnglish = true
        vm.translationPreferences.draftToChinese = true
        vm.translationPreferences.excludedLanguage = .japanese
        XCTAssertEqual(vm.translationPreferences.excludedLanguage, .japanese)
        XCTAssertTrue(vm.translationPreferences.replyToEnglish)
        XCTAssertTrue(vm.translationPreferences.draftToChinese)
    }

    func testAgentVisibilityWithAXOnlyAndBothServices() {
        var vm = ViewModel()
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.integrations))
        XCTAssertFalse(AxAgentSettings.shows(vm))

        vm.axAgent = Muster_V1_AxAgentStatus.with { $0.supported = true }
        XCTAssertFalse(vm.multica.supported)
        #if os(macOS)
        XCTAssertTrue(AxAgentSettings.shows(vm))
        XCTAssertTrue(SettingsCategory.visible(vm).contains(.agent))
        vm.gateway.supported = true
        XCTAssertEqual(SettingsCategory.visible(vm).filter { $0 == .agent }.count, 1)
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.integrations))
        #else
        XCTAssertFalse(AxAgentSettings.shows(vm))
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.integrations))
        #endif

        vm.embedded = true
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.agent))
        XCTAssertFalse(AxAgentSettings.shows(vm))
        XCTAssertFalse(SettingsCategory.visible(vm).contains(.integrations))
    }

    @MainActor
    func testOnlyTheSelectedAXConnectionIsEditable() {
        var ax = Muster_V1_AxAgentStatus()
        var view = Muster_App_GatewayView()
        var draft = Muster_V1_LlmConfig()
        func custom() -> Bool { AxAgentSettings.showsEndpoint(status: ax, gateways: view, draft: draft) }
        XCTAssertFalse(custom())
        ax.supported = true
        XCTAssertTrue(custom())
        view.supported = true
        XCTAssertFalse(custom())
        view.config = .init()
        XCTAssertFalse(AxAgentSettings.showsEndpoint(status: ax, gateways: view, draft: draft, loaded: false))
        XCTAssertTrue(custom())
        draft.axGateway = "selected"
        XCTAssertFalse(custom())
        view.config = draft
        draft.axGateway = ""
        XCTAssertTrue(custom())
        XCTAssertEqual(view.config.axGateway, "selected")
    }

    func testGroupRenamingKeepsThePickerTagAndPreviewUsesTheExactDraft() throws {
        var group = Muster_App_WorkDisplay.Group.with {
            $0.id = .groupD
            $0.defaultName = "Group D"
        }
        XCTAssertEqual(group.label, "Group D")
        let id = group.id
        group.name = "检查"
        group.heading = "{if commands}{name} · {commands}{else}{types}{end}"
        group.presentation = .expanded
        XCTAssertEqual(group.label, "检查")
        XCTAssertEqual(group.id, id)
        let edit = Muster_App_SetWorkDisplay.with { $0.group = group; $0.preview = true }
        let decoded = try Muster_App_SetWorkDisplay(serializedBytes: edit.serializedData())
        XCTAssertEqual(decoded.group, group)
        XCTAssertTrue(decoded.preview)
        XCTAssertFalse(decoded.hasRows)
    }

    func testTargetAppliesOncePerID() {
        var navigation = SettingsNavigation()
        XCTAssertNil(navigation.category)
        XCTAssertTrue(navigation.apply(target(.sharedMacs, 1)))
        XCTAssertEqual(navigation.category, .sharedMacs)

        // The person moves on locally; the same target pushed again (any
        // other ViewModel change) does not pull the page back.
        _ = navigation.choose(.general)
        XCTAssertFalse(navigation.apply(target(.sharedMacs, 1)))
        XCTAssertEqual(navigation.category, .general)

        // The same page asked again is a new request.
        XCTAssertTrue(navigation.apply(target(.sharedMacs, 2)))
        XCTAssertEqual(navigation.category, .sharedMacs)
        XCTAssertEqual(navigation.appliedID, 2)
    }

    func testAbsentTargetChoosesNothing() {
        var navigation = SettingsNavigation()
        XCTAssertFalse(navigation.apply(Muster_App_SettingsTarget()))
        XCTAssertNil(navigation.category)
        XCTAssertEqual(navigation.shown(in: SettingsCategory.allCases), .general)
        XCTAssertNil(navigation.pushed(in: SettingsCategory.allCases))
    }

    func testSidebarChoiceIsSentAndItsEchoKeepsThePage() {
        var navigation = SettingsNavigation()
        navigation.apply(target(.general, 4))
        XCTAssertEqual(navigation.choose(.displays), .displays)
        XCTAssertEqual(navigation.category, .displays)
        // Rust echoes the choice with the next id.
        XCTAssertFalse(navigation.apply(target(.displays, 5)))
        XCTAssertEqual(navigation.category, .displays)
        // iOS Back: no choice, sent as UNSPECIFIED.
        XCTAssertEqual(navigation.choose(nil), .unspecified)
        XCTAssertNil(navigation.category)
    }

    func testUnspecifiedOrHiddenShowsGeneralOnAMacAndTheListOnAPhone() {
        var navigation = SettingsNavigation()
        let withoutSharing = SettingsCategory.allCases.filter { $0 != .sharedMacs }
        navigation.apply(target(.sharedMacs, 1))
        XCTAssertEqual(navigation.shown(in: withoutSharing), .general)
        XCTAssertNil(navigation.pushed(in: withoutSharing))
        XCTAssertEqual(navigation.shown(in: SettingsCategory.allCases), .sharedMacs)

        navigation.apply(target(.unspecified, 2))
        XCTAssertNil(navigation.category)
        XCTAssertEqual(navigation.shown(in: SettingsCategory.allCases), .general)
    }

    func testAViewThatAppearsReopensOnThePageRustHolds() {
        // A new Settings view starts with nothing applied, so the current
        // target selects its page.
        var reopened = SettingsNavigation()
        XCTAssertTrue(reopened.apply(target(.displays, 9)))
        XCTAssertEqual(reopened.category, .displays)
    }
}
#endif
