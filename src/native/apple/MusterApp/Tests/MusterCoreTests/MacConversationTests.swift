#if os(macOS)
import AppKit
import SwiftUI
import XCTest
import MusterCore
@testable import MusterUI

@MainActor
final class MacConversationTests: XCTestCase {
    func chat(_ range: Range<Int>) -> Muster_App_ChatView {
        var chat = Muster_App_ChatView()
        chat.timeline = range.map { i in
            var b = Muster_App_ChatBlock(); b.id = "row-\(i)"; b.kind = "message"
            b.message.id = b.id; b.message.kind = "text"; b.message.role = "assistant"
            b.message.text = "Message \(i)\n\nSynthetic **Markdown** paragraph with `code`."
            return b
        }
        chat.messageCount = UInt32(chat.timeline.count); return chat
    }
    func settle() { RunLoop.main.run(until: Date().addingTimeInterval(0.3)) }
    func update(_ c: MacConversationController, _ chat: Muster_App_ChatView, jump: Int = 0, hold: Int = 0, settleAfter: Bool = true) {
        c.update(chat: chat, showsInteractions: false, spacing: 14, columnWidth: 760,
            appearance: "test", jump: jump, hold: hold, header: AnyView(Text("Earlier")),
            interactions: AnyView(EmptyView()), content: { AnyView(ConversationBlock(block: $0)) })
        if settleAfter { settle() }
    }
    func show(_ c: MacConversationController) -> NSWindow {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false; w.contentViewController = c; w.setContentSize(NSSize(width: 600, height: 600)); w.orderFront(nil); settle(); return w
    }
    /// The session header's raw-text switch must redraw the conversation that
    /// is open, as reopening it does (ADR 0010 device acceptance).
    func testRawTextSwitchRedrawsTheOpenConversation() throws {
        let defaults = UserDefaults.standard, key = ConversationRendering.preferenceKey
        let saved = defaults.object(forKey: key)
        defer { if let saved { defaults.set(saved, forKey: key) } else { defaults.removeObject(forKey: key) } }
        var value = chat(0..<1)
        value.timeline[0].message.text = "# Heading\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- one\n- two"
        func open() -> (NSWindow, NSHostingController<RenderingSwitchFixture>) {
            let host = NSHostingController(rootView: RenderingSwitchFixture(chat: value))
            let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
            w.isReleasedWhenClosed = false; w.contentViewController = host; w.setContentSize(NSSize(width: 600, height: 600)); w.orderFront(nil); settle()
            return (w, host)
        }
        func height(_ host: NSViewController) throws -> CGFloat {
            let collection = try XCTUnwrap(find(host.view))
            return try XCTUnwrap(collection.layoutAttributesForItem(at: IndexPath(item: 1, section: 0))).frame.height
        }
        func find(_ view: NSView) -> MacConversationCollection? {
            if let found = view as? MacConversationCollection { return found }
            return view.subviews.lazy.compactMap { find($0) }.first
        }
        defaults.set(ConversationRendering.raw.rawValue, forKey: key)
        var (window, host) = open()
        let raw = try height(host)
        window.close()
        defaults.set(ConversationRendering.rendered.rawValue, forKey: key)
        (window, host) = open()
        defer { window.close() }
        let rendered = try height(host)
        XCTAssertGreaterThan(abs(rendered - raw), 4, "The fixture must look different raw")
        defaults.set(ConversationRendering.raw.rawValue, forKey: key); settle(); settle()
        XCTAssertEqual(try height(host), raw, accuracy: 1, "Raw text must reach the open conversation")
        defaults.set(ConversationRendering.rendered.rawValue, forKey: key); settle(); settle()
        XCTAssertEqual(try height(host), rendered, accuracy: 1)
    }

    func testStreamingUpdatesPreserveVisibleHost() throws {
        let c = MacConversationController()
        var value = chat(0..<2)
        update(c, value)
        let window = show(c)
        defer { window.close() }
        let path = IndexPath(item: 2, section: 0)
        let original = try XCTUnwrap(c.collection.item(at: path))
        let host = try XCTUnwrap(original.view.subviews.first)
        let initialHeight = host.bounds.height
        for revision in 1...5 {
            value.timeline[1].message.text += "\nStreaming revision \(revision)"
            if revision == 3 {
                value.timeline.append(chat(2..<3).timeline[0])
                value.messageCount += 1
            }
            update(c, value)
            XCTAssertTrue(c.collection.item(at: path) === original)
            XCTAssertTrue(host.superview === original.view)
            XCTAssertGreaterThan(host.bounds.height, 1)
        }
        XCTAssertGreaterThan(host.bounds.height, initialHeight)
        for i in 3..<9 {
            value.timeline.insert(chat(i..<(i + 1)).timeline[0], at: 2)
            value.messageCount += 1
            update(c, value, settleAfter: false)
        }
        settle()
        XCTAssertEqual(c.collection.numberOfItems(inSection: 0), value.timeline.count + 1)
        XCTAssertTrue(c.collection.item(at: path) === original)
    }

    func testRepeatedFittingReusesHeightUntilContentOrWidthChanges() throws {
        let item = MacConversationItem()
        let probe = MacMeasurementProbe(frame: NSRect(x: 0, y: 0, width: 500, height: 200))
        item.view = probe
        let model = MacSizingFixtureModel()
        item.render(AnyView(MacSizingFixture(model: model)))
        let window = NSWindow(contentRect: probe.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false; window.contentView = probe; window.orderFront(nil)
        defer { window.contentView = nil; window.close() }
        settle()
        func height(_ width: CGFloat) -> CGFloat {
            let attributes = NSCollectionViewLayoutAttributes(forItemWith: IndexPath(item: 0, section: 0))
            attributes.size = NSSize(width: width, height: 100)
            return item.preferredLayoutAttributesFitting(attributes).size.height
        }
        _ = height(500); settle()
        let original = height(500)
        let before = probe.layoutRequests
        for _ in 0..<30 { XCTAssertEqual(height(500), original, accuracy: 0.5) }
        XCTAssertEqual(probe.layoutRequests, before,
            "Scrolling must not lay out unchanged hosted content again for each fitting request")

        let narrow = height(250)
        XCTAssertGreaterThan(narrow, original + 20, "A different column width needs a fresh measurement")
        model.text += String(repeating: " More streamed content that wraps.", count: 30)
        settle()
        let grown = height(250)
        XCTAssertGreaterThan(grown, narrow + 100, "Intrinsic changes must invalidate the measured height")

        item.render(AnyView(Text("Short replacement"))); settle()
        XCTAssertLessThan(height(250), grown - 100, "A replacement cannot reuse the old content's height")
        item.prepareForReuse()
        let retained = TranscriptHostingView(rootView: AnyView(Text("Retained interaction").frame(height: 180)))
        item.attach(retained); settle()
        XCTAssertEqual(height(250), 180, accuracy: 1)
        retained.setContent(AnyView(Text("Expanded interaction").frame(height: 300))); settle()
        XCTAssertEqual(height(250), 300, accuracy: 1)

        // Diffable reuse can move the retained input host to another item
        // before its former item receives prepareForReuse.
        let next = MacConversationItem()
        next.attach(retained); window.contentView = next.view; settle()
        let attributes = NSCollectionViewLayoutAttributes(forItemWith: IndexPath(item: 1, section: 0))
        attributes.size = NSSize(width: 250, height: 100)
        XCTAssertEqual(next.preferredLayoutAttributesFitting(attributes).size.height, 300, accuracy: 1)
        item.prepareForReuse()
        retained.setContent(AnyView(Text("Moved interaction").frame(height: 420))); settle()
        XCTAssertEqual(next.preferredLayoutAttributesFitting(attributes).size.height, 420, accuracy: 1,
            "The former item must not detach the new owner's intrinsic-size callback")
    }

    func testLongTableScrollKeepsStableGeometry() throws {
        let c = MacConversationController(); var value = chat(0..<40)
        value.timeline[20].message.text = "| Item | Description | Result |\n| --- | --- | --- |\n" +
            (0..<30).map { "| Row \($0) | Synthetic **Markdown** text that wraps in a narrow column. | Complete |\n" }.joined()
        update(c, value); let window = show(c); defer { window.close() }
        let path = IndexPath(item: 21, section: 0)
        c.collection.beginScrolling()
        c.collection.scrollToItems(at: [path], scrollPosition: .top)
        settle(); c.collection.endScrolling(); settle()
        let originalHeight = try XCTUnwrap(c.collection.layoutAttributesForItem(at: path)).size.height
        XCTAssertGreaterThan(originalHeight, 600)
        for delta: Int32 in [-80, 80, -80, 80] {
            let before = c.scroll.contentView.bounds.minY
            try wheel(c, .began, delta: 0); try wheel(c, .changed, delta: delta); settle()
            try wheel(c, .ended, delta: 0); settle()
            XCTAssertEqual(c.scroll.contentView.bounds.minY, before - CGFloat(delta), accuracy: 4)
            XCTAssertEqual(try XCTUnwrap(c.collection.layoutAttributesForItem(at: path)).size.height,
                originalHeight, accuracy: 1)
        }
    }
    func testRecyclingPrependGrowthResizeAndRelease() throws {
        var c: MacConversationController? = MacConversationController()
        var value = chat(200..<700)
        update(c!, value); let window = show(c!)
        let view = c!.collection!
        XCTAssertEqual(view.numberOfItems(inSection: 0), 501)
        XCTAssertFalse(view.visibleItems().isEmpty)
        XCTAssertLessThan(view.visibleItems().count, 35)
        c!.collection.beginScrolling()
        view.scrollToItems(at: [IndexPath(item: 250, section: 0)], scrollPosition: .top)
        settle(); c!.collection.endScrolling(); settle()
        // The reading anchor is the first row that starts on screen, which is
        // also the row whose position the reader actually watches.
        let first = try XCTUnwrap(view.indexPathsForVisibleItems().sorted().first { $0.item > 0 && (view.layoutAttributesForItem(at: $0)?.frame.minY ?? 0) >= c!.scroll.contentView.bounds.minY - 0.5 })
        func position(_ index: Int) -> CGFloat { view.layoutAttributesForItem(at: IndexPath(item: index, section: 0))!.frame.minY - c!.scroll.contentView.bounds.minY }
        let before = position(first.item)
        value = chat(0..<700); update(c!, value)
        XCTAssertEqual(position(first.item + 200), before, accuracy: 4)
        value.timeline[699].message.text = String(repeating: "Growing **Markdown** text.\n", count: 35)
        update(c!, value)
        XCTAssertEqual(position(first.item + 200), before, accuracy: 4)
        update(c!, value, jump: 1)
        XCTAssertLessThan(abs(view.collectionViewLayout!.collectionViewContentSize.height - c!.scroll.contentView.bounds.height - c!.scroll.contentView.bounds.minY), 5)
        window.setContentSize(NSSize(width: 420, height: 500)); settle()
        XCTAssertLessThanOrEqual(view.collectionViewLayout!.collectionViewContentSize.width, 421)
        window.contentViewController = nil; window.close(); c = nil; settle()
    }
    func testEarlierResponseDuringLiveScrollKeepsOriginalRowInPlace() throws {
        let c = MacConversationController(); var value = chat(200..<260)
        value.hasEarlier_p = true
        var requests = 0; c.onEarlier = { requests += 1 }
        update(c, value); let window = show(c); defer { window.close() }
        let view = c.collection!
        func position(_ index: Int) throws -> CGFloat {
            try XCTUnwrap(view.layoutAttributesForItem(at: IndexPath(item: index, section: 0))).frame.minY
                - c.scroll.contentView.bounds.minY
        }
        c.collection.beginScrolling()
        view.scrollToItems(at: [IndexPath(item: 1, section: 0)], scrollPosition: .top)
        settle()
        NotificationCenter.default.post(name: NSScrollView.didLiveScrollNotification, object: c.scroll)
        XCTAssertEqual(requests, 1)
        // The reading anchor is the first row that starts on screen, which is
        // also the row whose position the reader actually watches.
        let anchored = try XCTUnwrap(view.indexPathsForVisibleItems().sorted().first {
            $0.item > 0 && (view.layoutAttributesForItem(at: $0)?.frame.minY ?? 0) >= c.scroll.contentView.bounds.minY - 0.5
        }).item
        let before = try position(anchored)
        // A cached page may arrive before the wheel debounce or trackpad ends.
        value = chat(0..<260); value.hasEarlier_p = true
        update(c, value, hold: 1)
        XCTAssertTrue(c.collection.scrolling)
        XCTAssertEqual(try position(anchored + 200), before, accuracy: 4,
            "Loading history must preserve the old row while the gesture is active")
        NotificationCenter.default.post(name: NSScrollView.didLiveScrollNotification, object: c.scroll)
        c.collection.endScrolling(); settle()
        XCTAssertEqual(try position(anchored + 200), before, accuracy: 4,
            "Gesture end must not adopt a newly inserted row as the reading anchor")
        XCTAssertEqual(requests, 1)
        // The correction must not freeze the reader: another gesture can move.
        c.collection.beginScrolling()
        view.scrollToItems(at: [IndexPath(item: 170, section: 0)], scrollPosition: .top)
        settle()
        let moved = try position(170)
        NotificationCenter.default.post(name: NSScrollView.didLiveScrollNotification, object: c.scroll)
        c.collection.endScrolling(); settle()
        XCTAssertEqual(try position(170), moved, accuracy: 4)
        XCTAssertLessThan(abs(moved), 100)
        XCTAssertGreaterThan(try position(anchored + 200), before + 1000)
    }
    func testTrackpadHistoryResponsesPreserveAnchorAcrossPages() throws {
        let c = MacConversationController(); var value = chat(400..<460)
        value.hasEarlier_p = true
        var requests = 0; c.onEarlier = { requests += 1 }
        update(c, value); let window = show(c); defer { window.close() }
        func wheel(_ phase: CGScrollPhase, delta: Int32) throws {
            let cg = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel,
                wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0))
            cg.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(phase.rawValue))
            c.scroll.scrollWheel(with: try XCTUnwrap(NSEvent(cgEvent: cg)))
        }
        func position(_ index: Int) throws -> CGFloat {
            try XCTUnwrap(c.collection.layoutAttributesForItem(at: IndexPath(item: index, section: 0))).frame.minY
                - c.scroll.contentView.bounds.minY
        }
        for page in 1...2 {
            try wheel(.began, delta: 100_000); settle()
            XCTAssertTrue(c.scroll.wheelActive)
            XCTAssertEqual(requests, page)
            let before = try position(1)
            value = chat((400 - page * 200)..<460); value.hasEarlier_p = true
            // Different heights require stable identity anchoring, not an offset
            // based on an estimated height multiplied by the inserted row count.
            for i in 0..<200 {
                value.timeline[i].message.text += String(repeating: "\n\nWrapped **earlier** paragraph.", count: i % 7)
            }
            update(c, value, hold: page)
            XCTAssertEqual(try position(201), before, accuracy: 4)
            try wheel(.ended, delta: 0); settle()
            XCTAssertEqual(try position(201), before, accuracy: 4)
            XCTAssertEqual(requests, page)
            // A subsequent real event must move rather than freeze at the anchor.
            try wheel(.began, delta: -80); try wheel(.changed, delta: -800); settle()
            try wheel(.ended, delta: 0); settle()
            XCTAssertLessThan(try position(201), before - 20)
        }
    }
    private func wheel(_ c: MacConversationController, _ phase: CGScrollPhase, delta: Int32) throws {
        let cg = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel,
            wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0))
        cg.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(phase.rawValue))
        c.scroll.scrollWheel(with: try XCTUnwrap(NSEvent(cgEvent: cg)))
    }
    private func offset(_ c: MacConversationController, _ index: Int) throws -> CGFloat {
        try XCTUnwrap(c.collection.layoutAttributesForItem(at: IndexPath(item: index, section: 0)))
            .frame.minY - c.scroll.contentView.bounds.minY
    }

    func testRowsMeasuredWhileScrollingUpDoNotDisplaceTheReader() throws {
        let c = MacConversationController(); var value = chat(0..<120)
        // Heights far from the layout's estimate: each row above the viewport
        // is first measured when the reader scrolls it into view.
        for index in value.timeline.indices {
            value.timeline[index].message.text = String(repeating:
                "A long **Markdown** paragraph that wraps across the reading column.\n\n",
                count: 2 + (index % 9) * 3)
        }
        update(c, value); let window = show(c); defer { window.close() }
        c.collection.beginScrolling()
        c.collection.scrollToItems(at: [IndexPath(item: 100, section: 0)], scrollPosition: .top)
        settle(); c.collection.endScrolling(); settle()
        for _ in 0..<8 {
            let before = try offset(c, 100)
            try wheel(c, .began, delta: 120)
            settle()
            XCTAssertEqual(try offset(c, 100) - before, 120, accuracy: 100,
                "A row measured on the way up must not move the reader's row")
            try wheel(c, .ended, delta: 0); settle()
        }
    }

    /// Every row the layout places in the viewport must be realized and
    /// hosting its content: a reader must never see an empty transcript.
    private func assertViewportCovered(_ c: MacConversationController, _ step: String,
                                       file: StaticString = #filePath, line: UInt = #line) {
        let visible = c.scroll.contentView.bounds
        let layout = c.collection.collectionViewLayout!
        let maximum = max(0, layout.collectionViewContentSize.height - visible.height)
        XCTAssertLessThanOrEqual(visible.minY, maximum + 1, "viewport beyond content at \(step)", file: file, line: line)
        let placed = layout.layoutAttributesForElements(in: visible.insetBy(dx: 0, dy: 2))
            .filter { $0.representedElementCategory == .item }
        XCTAssertFalse(placed.isEmpty, "no row placed in the viewport at \(step)", file: file, line: line)
        for attributes in placed {
            guard let path = attributes.indexPath else { continue }
            guard let item = c.collection.item(at: path) else {
                XCTFail("row \(path.item) placed but not realized at \(step)", file: file, line: line); continue
            }
            XCTAssertFalse(item.view.isHidden, "row \(path.item) hidden at \(step)", file: file, line: line)
            XCTAssertGreaterThan(item.view.alphaValue, 0.5, "row \(path.item) transparent at \(step)", file: file, line: line)
            XCTAssertTrue(item.view.superview === c.collection, "row \(path.item) detached at \(step)", file: file, line: line)
            XCTAssertEqual(item.view.frame.minY, attributes.frame.minY, accuracy: 2,
                "row \(path.item) drawn away from its layout frame at \(step)", file: file, line: line)
            let host = item.view.subviews.first
            XCTAssertNotNil(host, "row \(path.item) has no content at \(step)", file: file, line: line)
            if let host {
                XCTAssertGreaterThan(host.frame.height, 1, "row \(path.item) content collapsed at \(step)", file: file, line: line)
            }
        }
    }

    func testScrollingWhileTheAgentStreamsNeverShowsAnEmptyViewport() throws {
        try scrollWhileStreaming(slides: false)
    }
    /// A page that shares no row with the one being read (latest after
    /// browsing, a reset, a shorter window) must not leave the viewport past
    /// its end: no anchor survives, and the old offset points at nothing.
    func testAReplacedPageWithoutSurvivingRowsKeepsContentOnScreen() throws {
        let c = MacConversationController(); var value = chat(0..<300)
        for index in value.timeline.indices {
            value.timeline[index].message.text = String(repeating: "Paragraph that wraps across the column.\n\n", count: 1 + index % 6)
        }
        update(c, value); let window = show(c); defer { window.close() }
        c.collection.beginScrolling()
        c.collection.scrollToItems(at: [IndexPath(item: 150, section: 0)], scrollPosition: .top)
        settle(); c.collection.endScrolling(); settle()
        XCTAssertGreaterThan(c.scroll.contentView.bounds.minY, 2000)
        // During a gesture, while the rows are replaced and afterwards.
        try wheel(c, .began, delta: 40)
        value = chat(900..<910); value.hasEarlier_p = true
        update(c, value, settleAfter: false)
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        assertViewportCovered(c, "replaced under a gesture")
        try wheel(c, .ended, delta: 0); settle()
        assertViewportCovered(c, "replaced page")
        // And with no gesture at all.
        value = chat(0..<300); update(c, value)
        c.scroll.contentView.scroll(to: NSPoint(x: 0, y: 6000)); c.scroll.reflectScrolledClipView(c.scroll.contentView); settle()
        value = chat(2000..<2004); update(c, value, hold: 1)
        assertViewportCovered(c, "replaced while held")
    }

    func testScrollingWhileTheLiveWindowSlidesNeverShowsAnEmptyViewport() throws {
        try scrollWhileStreaming(slides: true)
    }
    private func scrollWhileStreaming(slides: Bool) throws {
        let c = MacConversationController(); var value = chat(0..<160)
        // Short tool rows and very long replies, far from the 100-point estimate.
        for index in value.timeline.indices {
            value.timeline[index].message.text = index % 4 == 0
                ? "Ran `tool \(index)`"
                : String(repeating: "A long **Markdown** paragraph that wraps across the reading column.\n\n",
                         count: 1 + (index * 7) % 23)
        }
        update(c, value); let window = show(c); defer { window.close() }
        assertViewportCovered(c, "initial")
        var streamed = 0
        func stream() {
            streamed += 1
            value.timeline[value.timeline.count - 1].message.text += "\n\nStreamed paragraph \(streamed)."
            if streamed % 3 == 0 {
                var b = Muster_App_ChatBlock(); b.id = "live-\(streamed)"; b.kind = "message"
                b.message.id = b.id; b.message.kind = "text"; b.message.role = "assistant"
                b.message.text = "Live row \(streamed)"
                value.timeline.append(b)
                // Rust's live window keeps the latest turns: the oldest rows
                // leave the top while the agent works.
                if slides { value.timeline.removeFirst(2) }
                value.messageCount = UInt32(value.timeline.count)
            }
            update(c, value, settleAfter: false)
        }
        // Fling up through unmeasured rows while the agent keeps writing.
        for step in 0..<30 {
            try wheel(c, step == 0 ? .began : .changed, delta: 900)
            if step % 2 == 0 { stream() }
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            assertViewportCovered(c, "up \(step)")
        }
        try wheel(c, .ended, delta: 0); settle()
        assertViewportCovered(c, "after up")
        // And back down past rows measured on the way up.
        for step in 0..<30 {
            try wheel(c, step == 0 ? .began : .changed, delta: -700)
            if step % 2 == 1 { stream() }
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            assertViewportCovered(c, "down \(step)")
        }
        try wheel(c, .ended, delta: 0); settle()
        assertViewportCovered(c, "after down")
        // Scroller drags jump straight to unmeasured history.
        for fraction in [0.1, 0.8, 0.3, 0.0, 0.6] {
            NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: c.scroll)
            let height = c.collection.collectionViewLayout!.collectionViewContentSize.height - c.scroll.contentView.bounds.height
            c.scroll.contentView.scroll(to: NSPoint(x: 0, y: height * fraction))
            c.scroll.reflectScrolledClipView(c.scroll.contentView)
            NotificationCenter.default.post(name: NSScrollView.didLiveScrollNotification, object: c.scroll)
            stream()
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            assertViewportCovered(c, "drag \(fraction)")
            NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: c.scroll)
            settle()
            assertViewportCovered(c, "drag end \(fraction)")
        }
    }

    func testAViewportMoveWithoutACallbackIsAdoptedNotPulledBack() throws {
        let c = MacConversationController(); var value = chat(200..<500)
        update(c, value); let window = show(c); defer { window.close() }
        c.collection.beginScrolling()
        c.collection.scrollToItems(at: [IndexPath(item: 250, section: 0)], scrollPosition: .top)
        settle(); c.collection.endScrolling(); settle()
        // Keyboard scrolling, Accessibility and scroll-to-visible move the clip
        // view with no live-scroll notification at all.
        let origin = c.scroll.contentView.bounds.minY
        let moved = origin - 900
        c.scroll.contentView.scroll(to: NSPoint(x: 0, y: moved))
        c.scroll.reflectScrolledClipView(c.scroll.contentView)
        settle()
        XCTAssertLessThan(c.scroll.contentView.bounds.minY, origin - 400,
            "A viewport move this controller never saw must be kept, not pulled back")
        let top = c.scroll.contentView.bounds.minY
        let first = try XCTUnwrap(c.collection.indexPathsForVisibleItems().sorted().first {
            $0.item > 0 && (c.collection.layoutAttributesForItem(at: $0)?.frame.minY ?? 0) >= top - 0.5
        }).item
        let before = try offset(c, first)
        value = chat(0..<500); update(c, value, hold: 1)
        XCTAssertEqual(try offset(c, first + 200), before, accuracy: 4,
            "Revealed history anchors the adopted position, not the last callback's")
    }

    func testReplacedBoundaryRowRetainsFollowingVisibleContent() throws {
        let c = MacConversationController(); var value = chat(200..<260)
        value.timeline[0].id = "partial-boundary"
        update(c, value); let window = show(c); defer { window.close() }
        c.collection.beginScrolling()
        c.scroll.contentView.scroll(to: .zero)
        c.collection.endScrolling(); settle()
        func position(_ index: Int) throws -> CGFloat {
            try XCTUnwrap(c.collection.layoutAttributesForItem(at: IndexPath(item: index, section: 0))).frame.minY
                - c.scroll.contentView.bounds.minY
        }
        let before = try position(2)
        value = chat(0..<260)
        value.timeline[200].id = "complete-boundary"
        update(c, value, hold: 1)
        XCTAssertEqual(try position(202), before, accuracy: 4,
            "A replaced boundary row must not discard surviving visible content anchors")
    }
    func testDisclosuresResizeAndSurviveReuseAndHistory() throws {
        let c = MacConversationController(); var value = chat(0..<150)
        var work = Muster_App_ChatBlock(); work.id = "work"; work.kind = "working"
        work.title = "Working"; work.defaultExpanded = true; work.children = [value.timeline[0]]
        // A running turn's title ticks every second (ADR 0010).
        work.progress.startedUnix = UInt64(Date().timeIntervalSince1970) - 59
        work.progress.tokensLabel = "3.4k tokens"
        value.timeline[0] = work
        update(c, value); let window = show(c); defer { window.close() }
        func read(_ index: Int) {
            c.collection.beginScrolling()
            c.collection.scrollToItems(at: [IndexPath(item: index, section: 0)], scrollPosition: .top)
            settle(); c.collection.endScrolling(); settle()
        }
        func height(_ index: Int) -> CGFloat { c.collection.layoutAttributesForItem(at: IndexPath(item: index, section: 0))!.frame.height }
        read(1); let expanded = height(1)
        c.disclosures.choice(["work", "working", "work"]).override = false
        settle(); let collapsed = height(1)
        XCTAssertGreaterThan(expanded, collapsed + 30)
        RunLoop.main.run(until: Date().addingTimeInterval(1.2)); settle()
        XCTAssertEqual(height(1), collapsed, accuracy: 1, "The ticking clock keeps the row's height")
        read(130); XCTAssertFalse(c.collection.indexPathsForVisibleItems().contains(IndexPath(item: 1, section: 0)))
        value.timeline[0].children[0].message.text += " Streaming update."
        update(c, value); read(1)
        XCTAssertEqual(height(1), collapsed, accuracy: 3)
        value.timeline.insert(contentsOf: chat(200..<210).timeline, at: 0)
        update(c, value); read(11)
        XCTAssertEqual(height(11), collapsed, accuracy: 3)
        c.disclosures.choice(["work", "working", "work"]).override = true
        settle(); XCTAssertGreaterThan(height(11), collapsed + 30)
        let row = c.collection.layoutAttributesForItem(at: IndexPath(item: 11, section: 0))!
        let next = c.collection.layoutAttributesForItem(at: IndexPath(item: 12, section: 0))!
        XCTAssertGreaterThanOrEqual(next.frame.minY, row.frame.maxY - 1)
        read(140); read(11); XCTAssertGreaterThan(height(11), collapsed + 30)
    }
    func testTabsAndRecyclingRetainUnsentAnswer() throws {
        let c = MacConversationController(); var value = chat(0..<150)
        var question = Muster_V1_PendingInteraction(); question.id = "synthetic-question"
        value.interactions = [question]
        let host = NSHostingController(rootView: MacTabFixture(controller: c, chat: value))
        let window = NSWindow(contentViewController: host)
        window.isReleasedWhenClosed = false
        window.setContentSize(NSSize(width: 600, height: 600)); window.orderFront(nil); settle()
        defer { window.contentViewController = nil; window.close() }
        func fields(_ view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap(fields)
        }
        let field = try XCTUnwrap(fields(c.interactionHost).first)
        field.stringValue = "Unsent synthetic answer"
        field.delegate?.controlTextDidChange?(Notification(name: NSControl.textDidChangeNotification, object: field))
        settle()
        c.collection.beginScrolling()
        c.collection.scrollToItems(at: [IndexPath(item: 1, section: 0)], scrollPosition: .top)
        settle(); c.collection.endScrolling(); settle()
        let offset = c.scroll.contentView.bounds.minY
        for _ in 0..<3 {
            host.rootView = MacTabFixture(controller: c, chat: value, visible: false); settle()
            XCTAssertTrue(c.view.window === window, "Inactive tabs keep the native view mounted")
            host.rootView = MacTabFixture(controller: c, chat: value); settle()
            XCTAssertEqual(c.scroll.contentView.bounds.minY, offset, accuracy: 3)
        }
        c.collection.beginScrolling()
        c.collection.scrollToItems(at: [IndexPath(item: 151, section: 0)], scrollPosition: .bottom)
        settle(); c.collection.endScrolling(); settle()
        XCTAssertEqual(fields(c.interactionHost).first?.stringValue, "Unsent synthetic answer")
    }
    func testMultilineRowsFitTheirRenderedColumn() throws {
        let c = MacConversationController(); var value = chat(0..<8)
        for i in value.timeline.indices {
            value.timeline[i].message.text = String(repeating:
                "A long **Markdown** paragraph with several words that must wrap to the displayed column. 中文正文也必须按照实际宽度换行。\n\n", count: 4)
        }
        value.timeline[3].kind = "provider_card"
        value.timeline[3].title = "Next step"
        value.timeline[3].message.text += "\n- First **nested** list item with wrapping text.\n- Second item with `code`."
        update(c, value); let window = show(c); defer { window.close() }
        for width in [600.0, 420.0, 1000.0] {
            window.setContentSize(NSSize(width: width, height: 600)); settle()
            c.collection.beginScrolling()
            c.collection.scrollToItems(at: [IndexPath(item: 4, section: 0)], scrollPosition: .top)
            settle(); c.collection.endScrolling(); settle()
            let path = IndexPath(item: 4, section: 0)
            let attributes = try XCTUnwrap(c.collection.layoutAttributesForItem(at: path))
            let reference = NSHostingView(rootView: ConversationBlock(block: value.timeline[3])
                .environment(\.displayScale, window.backingScaleFactor)
                .padding(.bottom, 14).frame(width: attributes.size.width)
                .fixedSize(horizontal: false, vertical: true))
            // Markdown resolves margin preferences after its first mounted layout.
            reference.frame = NSRect(x: -2000, y: 0, width: attributes.size.width, height: 1000)
            window.contentView?.addSubview(reference); settle()
            let expected = reference.fittingSize.height
            reference.removeFromSuperview()
            XCTAssertGreaterThan(expected, 150)
            XCTAssertEqual(attributes.size.height, expected, accuracy: 3,
                "Row height must contain the actual wrapped content at width \(width)")
        }
    }
    func testPhaseLessWheelReleasesLatestAndLoadsEarlier() throws {
        let c = MacConversationController(); var value = chat(0..<40); value.hasEarlier_p = true
        var requests = 0; c.onEarlier = { requests += 1 }
        update(c, value); let window = show(c); defer { window.close() }
        let bottom = c.scroll.contentView.bounds.minY
        XCTAssertGreaterThan(bottom, 300)
        let cg = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel,
            wheelCount: 1, wheel1: 100_000, wheel2: 0, wheel3: 0))
        let event = try XCTUnwrap(NSEvent(cgEvent: cg))
        XCTAssertTrue(event.phase.isEmpty)
        for _ in 0..<3 { c.scroll.scrollWheel(with: event) }
        settle()
        XCTAssertFalse(c.scroll.wheelActive)
        XCTAssertFalse(c.collection.scrolling)
        XCTAssertLessThan(c.scroll.contentView.bounds.minY, bottom - 100,
            "A mouse wheel must release latest following before scrolling")
        XCTAssertEqual(requests, 1, "Reaching the top by wheel must request earlier history")
        let top = c.scroll.contentView.bounds.minY
        update(c, value)
        XCTAssertEqual(c.scroll.contentView.bounds.minY, top, accuracy: 3)
        XCTAssertEqual(requests, 1, "Projection updates must not fetch more history")
        value.loading = true; update(c, value)
        c.scroll.scrollWheel(with: event); settle()
        XCTAssertEqual(requests, 1)
        value.loading = false; value.loadError = "Synthetic offline"; update(c, value)
        c.scroll.scrollWheel(with: event); settle()
        XCTAssertEqual(requests, 1)
        value.loadError = ""; update(c, value)
        c.scroll.scrollWheel(with: event); settle()
        XCTAssertEqual(requests, 2, "A new gesture may request the next page")
    }
    func testTrackpadPauseDoesNotRearmHistoryGesture() throws {
        let c = MacConversationController(); var value = chat(0..<10); value.hasEarlier_p = true
        var requests = 0; c.onEarlier = { requests += 1 }
        update(c, value); let window = show(c); defer { window.close() }
        func wheel(_ phase: CGScrollPhase) throws {
            let cg = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel,
                wheelCount: 1, wheel1: 100_000, wheel2: 0, wheel3: 0))
            cg.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(phase.rawValue))
            let event = try XCTUnwrap(NSEvent(cgEvent: cg))
            XCTAssertFalse(event.phase.isEmpty)
            c.scroll.scrollWheel(with: event)
        }
        try wheel(.began); settle()
        XCTAssertTrue(c.scroll.wheelActive, "A paused trackpad remains the same gesture")
        XCTAssertEqual(requests, 1)
        try wheel(.changed); settle()
        XCTAssertEqual(requests, 1)
        try wheel(.ended); settle()
        XCTAssertFalse(c.scroll.wheelActive)
        try wheel(.began); try wheel(.ended); settle()
        XCTAssertEqual(requests, 2)
    }
    func testControllerAndDisclosureStoreRelease() {
        weak var controller: MacConversationController?
        weak var disclosures: TranscriptDisclosures?
        autoreleasepool {
            let c = MacConversationController(); controller = c; disclosures = c.disclosures
            update(c, chat(0..<10)); let window = show(c)
            window.contentViewController = nil; window.contentView = nil; window.close()
        }
        settle(); XCTAssertNil(controller); XCTAssertNil(disclosures)
    }
    func testHistoryTriggerRequiresGestureAndStopsAfterOneRequest() {
        var gate = HistoryScrollTrigger()
        XCTAssertFalse(gate.request(offset: 0, hasEarlier: true, loading: false, failed: false))
        gate.beginGesture()
        XCTAssertFalse(gate.request(offset: 200, hasEarlier: true, loading: false, failed: false))
        XCTAssertTrue(gate.request(offset: 100, hasEarlier: true, loading: false, failed: false))
        XCTAssertFalse(gate.request(offset: 0, hasEarlier: true, loading: false, failed: false))
        gate.beginGesture()
        XCTAssertFalse(gate.request(offset: 0, hasEarlier: true, loading: true, failed: false))
        XCTAssertFalse(gate.request(offset: 0, hasEarlier: true, loading: false, failed: true))
        XCTAssertFalse(gate.request(offset: 0, hasEarlier: false, loading: false, failed: false))
        XCTAssertTrue(gate.request(offset: 0, hasEarlier: true, loading: false, failed: false))
    }
    func testAutomaticEarlierDoesNotRunOnProjectionOrTabRestoration() {
        let c = MacConversationController(); var value = chat(0..<5); value.hasEarlier_p = true
        var requests = 0; c.onEarlier = { requests += 1 }
        update(c, value); let window = show(c); defer { window.close() }
        XCTAssertEqual(requests, 0)
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: c.scroll)
        c.scroll.contentView.scroll(to: .zero); NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: c.scroll)
        XCTAssertEqual(requests, 1)
        update(c, value); NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: c.scroll)
        XCTAssertEqual(requests, 1)
        value.loadError = "Synthetic offline error"; update(c, value)
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: c.scroll); NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: c.scroll)
        XCTAssertEqual(requests, 1)
    }
}
private struct MacDraftFixture: View {
    @State private var text = ""
    var body: some View { TextField("Answer", text: $text).textFieldStyle(.roundedBorder).padding() }
}
private final class MacMeasurementProbe: NSView {
    var layoutRequests = 0
    override func layoutSubtreeIfNeeded() { layoutRequests += 1; super.layoutSubtreeIfNeeded() }
}
private final class MacSizingFixtureModel: ObservableObject {
    @Published var text = String(repeating: "Synthetic wrapping content. ", count: 20)
}
private struct MacSizingFixture: View {
    @ObservedObject var model: MacSizingFixtureModel
    var body: some View { Text(model.text).fixedSize(horizontal: false, vertical: true) }
}
private struct MacTabFixture: View {
    let controller: MacConversationController
    let chat: Muster_App_ChatView
    var visible = true
    var body: some View {
        ZStack {
            ConversationTabContent(active: visible) { MacCollectionFixture(controller: controller, chat: chat) }
            if !visible { Text("Activity") }
        }
    }
}
private struct MacCollectionFixture: NSViewControllerRepresentable {
    let controller: MacConversationController
    let chat: Muster_App_ChatView
    func makeNSViewController(context: Context) -> MacConversationController { controller }
    func updateNSViewController(_ controller: MacConversationController, context: Context) {
        controller.update(chat: chat, showsInteractions: true, spacing: 14, columnWidth: 760,
            appearance: "test", jump: 0, header: AnyView(Text("Earlier")),
            interactions: AnyView(MacDraftFixture()), content: { AnyView(ConversationBlock(block: $0)) })
    }
}
private struct RenderingSwitchFixture: View {
    @AppStorage(ConversationRendering.preferenceKey) private var rendering = ConversationRendering.rendered
    let chat: Muster_App_ChatView
    @State private var atLatest = true
    var body: some View {
        RecycledConversation(chat: chat, header: AnyView(Text("Earlier")), interactions: AnyView(EmptyView()),
                             showsInteractions: false, blockContent: { AnyView(ConversationBlock(block: $0)) },
                             jumpToLatest: 0, holdPosition: 0, atLatest: $atLatest)
            .environment(\.conversationRendering, rendering)
    }
}

#endif
