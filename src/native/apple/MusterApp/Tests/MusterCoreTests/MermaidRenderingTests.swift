// Rendered/raw message text and offline Mermaid diagrams. Synthetic diagrams
// only; the renderer runs the bundled, pinned mermaid.min.js with no network.
#if canImport(SwiftUI) && canImport(WebKit) && os(macOS)
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class MermaidRenderingTests: XCTestCase {
    private func part(_ kind: String, _ text: String = "x") -> Muster_App_MessagePart {
        .with { $0.kind = kind; $0.text = text }
    }

    func testPartsChooseMarkdownCodeOrDiagram() {
        XCTAssertEqual(MessagePartDisplay(part("markdown"), rendering: .rendered), .markdown)
        XCTAssertEqual(MessagePartDisplay(part("code"), rendering: .rendered), .code)
        XCTAssertEqual(MessagePartDisplay(part("mermaid"), rendering: .rendered), .diagram)
        // Raw text never draws a diagram, and a kind this shell does not know
        // still shows as code rather than disappearing.
        XCTAssertEqual(MessagePartDisplay(part("mermaid"), rendering: .raw), .code)
        XCTAssertEqual(MessagePartDisplay(part("plantuml"), rendering: .rendered), .code)
    }

    func testRenderedMessagesPreserveBilingualParagraphsAndCodeParts() {
        let prose = [part("markdown")]
        let diagram = [part("markdown"), part("mermaid")]
        var paired = part("markdown", "Ready.")
        paired.chinese = "已就绪。"
        XCTAssertTrue(MessagePartDisplay.usesParts([paired], rendering: .rendered))
        XCTAssertFalse(MessagePartDisplay.usesParts([paired], rendering: .raw))
        paired.rawTranslation = "**已就绪。**"
        XCTAssertTrue(MessagePartDisplay.usesParts([paired], rendering: .raw))
        XCTAssertFalse(MessagePartDisplay.usesParts([], rendering: .rendered))
        XCTAssertFalse(MessagePartDisplay.usesParts(prose, rendering: .rendered))
        XCTAssertTrue(MessagePartDisplay.usesParts(prose + prose, rendering: .rendered))
        XCTAssertTrue(MessagePartDisplay.usesParts(diagram, rendering: .rendered))
        XCTAssertTrue(MessagePartDisplay.usesParts([part("future")], rendering: .rendered))
        XCTAssertFalse(MessagePartDisplay.usesParts(diagram, rendering: .raw))
    }

    func testRenderingPreferenceDefaultsToRendered() {
        XCTAssertEqual(ConversationRendering.preferenceKey, "conversationRendering")
        XCTAssertEqual(EnvironmentValues().conversationRendering, .rendered)
        XCTAssertEqual(ConversationRendering(rawValue: "raw"), .raw)
    }

    func testCacheKeyFollowsSourceSchemeWidthBucketAndScale() {
        let source = "graph TD\n  A-->B\n"
        let light = MermaidKey(source: source, dark: false, width: 740, scale: 2)
        XCTAssertEqual(light, MermaidKey(source: source, dark: false, width: 760, scale: 2))
        XCTAssertEqual(light.widthBucket, 800)
        XCTAssertNotEqual(light, MermaidKey(source: source, dark: true, width: 740, scale: 2))
        XCTAssertNotEqual(light, MermaidKey(source: source, dark: false, width: 860, scale: 2))
        XCTAssertNotEqual(light, MermaidKey(source: source, dark: false, width: 740, scale: 3))
        XCTAssertNotEqual(light, MermaidKey(source: source + " ", dark: false, width: 740, scale: 2))
        XCTAssertEqual(MermaidKey.bucket(0), 100)
        XCTAssertEqual(MermaidKey.bucket(.nan), 100)
        XCTAssertEqual(MermaidKey.bucket(801), 900)
    }

    func testBundledMermaidIsThePinnedRelease() throws {
        let script = try XCTUnwrap(MermaidResources.url("mermaid.min", "js"))
        XCTAssertEqual(MermaidResources.digest(try Data(contentsOf: script)), MermaidResources.sha256)
        let license = try String(contentsOf: XCTUnwrap(MermaidResources.url("mermaid-LICENSE", "txt")), encoding: .utf8)
        XCTAssertTrue(license.contains("MIT License"))
        XCTAssertNotNil(MermaidResources.url("mermaid-render", "js"))
    }

    func testOnlyTheInitialBlankPageMayLoad() {
        XCTAssertTrue(MermaidEngine.allows(url: URL(string: "about:blank"), mainFrame: true, first: true))
        XCTAssertTrue(MermaidEngine.allows(url: nil, mainFrame: true, first: true))
        XCTAssertFalse(MermaidEngine.allows(url: URL(string: "about:blank"), mainFrame: true, first: false))
        XCTAssertFalse(MermaidEngine.allows(url: URL(string: "about:blank"), mainFrame: false, first: true))
        XCTAssertFalse(MermaidEngine.allows(url: URL(string: "https://example.com/"), mainFrame: true, first: true))
        XCTAssertFalse(MermaidEngine.allows(url: URL(string: "file:///etc/hosts"), mainFrame: true, first: true))
    }

    @MainActor
    func testRendersDiagramsOfflineAndRefusesNavigation() async throws {
        let engine = try await MermaidEngine.make(scripts: MermaidResources.scripts())
        defer { engine.invalidate() }
        for (dark, source) in [(false, "graph TD\n  A[Start] --> B{Ready?}\n  B -->|yes| C[Ship]\n"),
                               (true, "sequenceDiagram\n  Alice->>Bob: Hello\n  Bob-->>Alice: Hi\n")] {
            let diagram = try await engine.render(source: source, dark: dark, maxWidth: 800, scale: 2,
                                                  maxPixels: MermaidRenderer.maxPixels, timeout: 15)
            XCTAssertGreaterThan(diagram.size.width, 20)
            XCTAssertGreaterThan(diagram.size.height, 20)
            XCTAssertGreaterThan(diagram.image.width, Int(diagram.size.width))
        }
        do {
            _ = try await engine.render(source: "graph TD\n  A-->\n  ((", dark: false, maxWidth: 800, scale: 2,
                                        maxPixels: MermaidRenderer.maxPixels, timeout: 15)
            XCTFail("An invalid diagram must not produce an image")
        } catch {}
        // The page cannot leave its blank document, and still renders after.
        await engine.attemptNavigation(to: "https://example.com/")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertGreaterThan(engine.refusedNavigations, 0)
        XCTAssertTrue(engine.alive)
        _ = try await engine.render(source: "pie\n  \"a\" : 1\n  \"b\" : 2\n", dark: false, maxWidth: 800, scale: 1,
                                    maxPixels: MermaidRenderer.maxPixels, timeout: 15)
    }

    @MainActor
    func testRendererCachesOutcomesIncludingFailures() async {
        let renderer = MermaidRenderer()
        let source = "graph LR\n  One --> Two\n"
        let key = MermaidKey(source: source, dark: false, width: 760, scale: 2)
        XCTAssertNil(renderer.cached(key))
        guard case .image(let first) = await renderer.outcome(for: key, source: source) else {
            return XCTFail("The fixture diagram should render")
        }
        guard case .image(let again)? = renderer.cached(key) else { return XCTFail("Not cached") }
        XCTAssertTrue(first === again)
        XCTAssertEqual(renderer.reservedSize(key), first.size)
        let broken = "graph TD\n  A-->\n  (("
        let failedKey = MermaidKey(source: broken, dark: false, width: 760, scale: 2)
        guard case .failed = await renderer.outcome(for: failedKey, source: broken) else {
            return XCTFail("The broken diagram should fail")
        }
        guard case .failed? = renderer.cached(failedKey) else { return XCTFail("Failure not cached") }
    }
}
#endif
