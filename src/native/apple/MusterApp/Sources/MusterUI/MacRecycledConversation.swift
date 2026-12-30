#if os(macOS)
import SwiftUI
import AppKit
import OSLog
import MusterCore

struct RecycledConversation: NSViewControllerRepresentable {
    let chat: Muster_App_ChatView
    let header: AnyView
    let interactions: AnyView
    let showsInteractions: Bool
    let blockContent: (Muster_App_ChatBlock) -> AnyView
    let jumpToLatest: Int
    let holdPosition: Int
    @Binding var atLatest: Bool
    var loadEarlier: () -> Void = {}
    @Environment(\.self) private var environment
    @Environment(\.conversationStyle) private var style
    @Environment(\.conversationRendering) private var rendering
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    func makeNSViewController(context: Context) -> MacConversationController { MacConversationController() }
    func updateNSViewController(_ controller: MacConversationController, context: Context) {
        var environment = self.environment
        environment.transcriptDisclosures = controller.disclosures
        controller.stepEnvironment = environment
        let binding = $atLatest
        controller.onLatest = { if binding.wrappedValue != $0 { binding.wrappedValue = $0 } }
        controller.onEarlier = loadEarlier
        controller.update(chat: chat, showsInteractions: showsInteractions,
            spacing: style == .claude ? 20 : 14, columnWidth: style.columnWidth,
            appearance: "\(style.rawValue):\(rendering.rawValue):\(scheme):\(typeSize)", jump: jumpToLatest, hold: holdPosition,
            header: AnyView(header.transcriptRowEnvironment(environment)),
            interactions: AnyView(interactions.transcriptRowEnvironment(environment)),
            content: { AnyView(blockContent($0).transcriptRowEnvironment(environment)) })
    }
}

final class MacConversationController: NSViewController {
    enum Row: Hashable { case header, block(String, occurrence: Int = 0), step(String, String, parentOccurrence: Int = 0, occurrence: Int = 0), interactions }
    struct Anchor { let row: Row; let offset: CGFloat }
    let disclosures = TranscriptDisclosures()
    let interactionHost = TranscriptHostingView(rootView: AnyView(EmptyView()))
    private(set) var collection: MacConversationCollection!
    private(set) var scroll: MacConversationScrollView!
    private var source: NSCollectionViewDiffableDataSource<Int, Row>!
    private var blocks: [Row: Muster_App_ChatBlock] = [:]
    private var steps: [Row: Muster_App_ChatBlock] = [:]
    var stepEnvironment: EnvironmentValues?
    func path(for row: Row) -> IndexPath? { source.indexPath(for: row) }
    private var header = AnyView(EmptyView())
    private var content: ((Muster_App_ChatBlock) -> AnyView)?
    private var previousChat: Muster_App_ChatView?
    private var appearance = ""
    private var columnWidth: CGFloat = 760
    private var spacing: CGFloat = 14
    private var lastJump = 0
    private var lastHold = 0
    private var following = true
    private var anchors: [Anchor] = []
    /// The offset the current anchors were taken at, or that this controller
    /// last reconciled to. A later difference it never saw is somebody else
    /// moving the viewport, not geometry drifting under a stale anchor.
    private var anchoredOffset: CGFloat?
    private var scheduled = false
    private var settling = false
    private var settlePass = 0
    private var updating = false
    private var reconcilingProjection = false
    private var historyTrigger = HistoryScrollTrigger()
    private var scrollObservers: [NSObjectProtocol] = []
    private static let log = Logger(subsystem: "dev.linsheng.muster", category: "TranscriptLayout")
    private var probing = false
    private var probeAfter: TimeInterval = 0
    private var recovering = false
    private var lastWarning = -Double.infinity
    private(set) var recoveryCount = 0
    var onLatest: ((Bool) -> Void)?
    var onEarlier: (() -> Void)?

    override func loadView() {
        disclosures.stepLayoutChanged = { [weak self] group, step in
            guard let self, let chat = self.previousChat, let content = self.content else { return }
            self.update(chat: chat, showsInteractions: self.source.indexPath(for: .interactions) != nil,
                spacing: self.spacing, columnWidth: self.columnWidth, appearance: self.appearance,
                jump: self.lastJump, hold: self.lastHold, header: self.header,
                interactions: AnyView(EmptyView()), toggledGroup: step.map { .step(group, $0) } ?? .block(group), content: content)
        }
        let layout = NSCollectionViewCompositionalLayout { [weak self] _, environment in
            let size = NSCollectionLayoutSize(widthDimension: .fractionalWidth(1), heightDimension: .estimated(100))
            let section = NSCollectionLayoutSection(group: .vertical(layoutSize: size, subitems: [NSCollectionLayoutItem(layoutSize: size)]))
            let inset = max(ChatStyle.inset, (environment.container.effectiveContentSize.width - (self?.columnWidth ?? 760)) / 2)
            section.contentInsets = .init(top: 12, leading: inset, bottom: 12, trailing: inset)
            return section
        }
        collection = MacConversationCollection()
        collection.collectionViewLayout = layout
        collection.backgroundColors = [.clear]
        collection.isSelectable = false
        collection.register(MacConversationItem.self, forItemWithIdentifier: .init("message"))
        scroll = MacConversationScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        collection.autoresizingMask = [.width]
        scroll.documentView = collection
        view = scroll
        source = NSCollectionViewDiffableDataSource<Int, Row>(collectionView: collection) { [weak self] view, path, row in
            guard let self else { return nil }
            let item = view.makeItem(withIdentifier: .init("message"), for: path) as! MacConversationItem
            self.configure(item, for: row)
            return item
        }
        collection.afterLayout = { [weak self] in self?.scheduleSettle() }
        collection.userScroll = { [weak self] began, ended in self?.userScrolled(began: began, ended: ended) }
        scroll.wheelInput = { [weak self] began, ended in
            guard let self else { return }
            if began { self.collection.beginScrolling() }
            else if ended { self.collection.endScrolling() }
            else { self.userScrolled(began: false, ended: false) }
        }
        // Live-scroll notifications also cover native scroller dragging. Wheel
        // bursts are owned by the scroll view to avoid duplicate gesture starts.
        let center = NotificationCenter.default
        scrollObservers = [
            center.addObserver(forName: NSView.boundsDidChangeNotification, object: scroll.contentView, queue: .main) { [weak self] _ in
                self?.scheduleProbe()
            },
            center.addObserver(forName: NSScrollView.willStartLiveScrollNotification, object: scroll, queue: .main) { [weak self] _ in
                guard let self, !self.scroll.wheelActive else { return }; self.collection.beginScrolling()
            },
            center.addObserver(forName: NSScrollView.didLiveScrollNotification, object: scroll, queue: .main) { [weak self] _ in self?.userScrolled(began: false, ended: false) },
            center.addObserver(forName: NSScrollView.didEndLiveScrollNotification, object: scroll, queue: .main) { [weak self] _ in
                guard let self, !self.scroll.wheelActive else { return }; self.collection.endScrolling()
            }
        ]
        scroll.contentView.postsBoundsChangedNotifications = true
    }

    /// Check only the settled viewport. No text, window titles, IDs, images or
    /// provider data go into unified logging. A transient diff is not a fault.
    enum LayoutFault: String { case empty, unmounted, displaced, overlapping }
    func layoutFault() -> LayoutFault? {
        guard !blocks.isEmpty, scroll.window != nil, !scroll.isHiddenOrHasHiddenAncestor,
              let layout = collection.collectionViewLayout else { return nil }
        let rect = scroll.contentView.bounds
        guard rect.height > 40, rect.width > 40, rect.minY >= 0 else { return nil }
        let placed = layout.layoutAttributesForElements(in: rect.insetBy(dx: 0, dy: 2))
            .filter { $0.representedElementCategory == .item && $0.frame.intersects(rect) }
            .sorted { $0.frame.minY < $1.frame.minY }
        if placed.isEmpty { return .empty }
        var bottom = -CGFloat.infinity
        for a in placed {
            if a.frame.minY < bottom - 2 { return .overlapping }
            bottom = a.frame.maxY
            guard let path = a.indexPath, let item = collection.item(at: path),
                  item.view.superview === collection, !item.view.isHidden, item.view.alphaValue > 0.5,
                  let host = item.view.subviews.first, !host.isHidden, host.frame.width > 0
            else { return .unmounted }
            if abs(item.view.frame.minY - a.frame.minY) > 2 || abs(item.view.frame.height - a.frame.height) > 2 {
                return .displaced
            }
        }
        return nil
    }

    private func scheduleProbe() {
        guard !blocks.isEmpty else { return }
        probeAfter = ProcessInfo.processInfo.systemUptime + 0.09
        armProbe()
    }

    private func armProbe() {
        guard !probing else { return }
        probing = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            guard let self else { return }
            self.probing = false
            if ProcessInfo.processInfo.systemUptime < self.probeAfter || self.scheduled {
                self.armProbe()
                return
            }
            guard !self.collection.scrolling, !self.updating, !self.settling else { return }
            guard let fault = self.layoutFault() else { self.recovering = false; return }
            let now = ProcessInfo.processInfo.systemUptime
            if now - self.lastWarning > 10 {
                self.lastWarning = now
                let count = self.collection.numberOfItems(inSection: 0)
                let visible = self.collection.indexPathsForVisibleItems().count
                let height = Int(self.scroll.contentView.bounds.height)
                Self.log.warning("fault=\(fault.rawValue, privacy: .public) rows=\(count) visible=\(visible) viewportHeight=\(height)")
            }
            guard !self.recovering else { return }
            self.recovering = true
            self.recoveryCount += 1
            // Re-establish geometry at this offset. Keep the diffable snapshot,
            // retained forms and disclosure choices. No history request.
            self.collection.collectionViewLayout?.invalidateLayout()
            if fault == .empty || fault == .unmounted { self.collection.reloadData() }
            self.settleViewport()
        }
    }

    private func configure(_ item: MacConversationItem, for row: Row) {
        if row == .interactions { item.attach(interactionHost) }
        else {
            let rendered: AnyView
            switch row {
            case .header: rendered = header
            case .block:
                guard let block = blocks[row], let content = self.content else { return }
                rendered = content(block)
            case .step(let parent, _, _, _):
                guard let step = steps[row] else { return }
                let item = WorkStep(child: step)
                    .environment(\.transcriptDisclosurePath, [parent])
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
                if let environment = stepEnvironment {
                    rendered = AnyView(item.transcriptRowEnvironment(environment))
                } else { rendered = AnyView(item) }
            case .interactions: return
            }
            item.render(AnyView(rendered.id(row).environment(\.transcriptDisclosures, disclosures)
                .padding(.bottom, steps[row] == nil ? spacing : 12)))
        }
    }

    deinit { scrollObservers.forEach(NotificationCenter.default.removeObserver) }

    override func viewDidLayout() {
        super.viewDidLayout()
        let width = scroll.contentSize.width
        if abs(collection.frame.width - width) > 0.5 {
            collection.setFrameSize(NSSize(width: width, height: max(collection.frame.height, scroll.contentSize.height)))
            collection.collectionViewLayout?.invalidateLayout()
        }
        scheduleSettle()
    }

    func update(chat: Muster_App_ChatView, showsInteractions: Bool, spacing: CGFloat, columnWidth: CGFloat,
                appearance: String, jump: Int, hold: Int = 0, header: AnyView, interactions: AnyView,
                toggledGroup: Row? = nil, content: @escaping (Muster_App_ChatBlock) -> AnyView) {
        _ = view
        if hold != lastHold { following = false; lastHold = hold; captureAnchor() }
        // Captured before applying a new projection. Only an active gesture
        // owns its own anchors; otherwise earlier geometry work may have moved
        // the reader since, and stale offsets would restore the wrong place.
        if !following && (anchors.isEmpty || !collection.scrolling) { captureAnchor() }
        // Opening hundreds of steps must keep the clicked header on screen.
        // A following sibling would move by the full inserted height.
        if let row = toggledGroup, let path = source.indexPath(for: row),
           let frame = collection.layoutAttributesForItem(at: path)?.frame,
           frame.intersects(scroll.contentView.bounds) {
            following = false
            anchors = [Anchor(row: row, offset: max(0, frame.minY - scroll.contentView.bounds.minY))]
        }
        let restyle = self.appearance != appearance || self.columnWidth != columnWidth
        self.appearance = appearance; self.columnWidth = columnWidth; self.spacing = spacing
        self.header = header; self.content = content
        let old = blocks
        blocks = [:]
        blocks.reserveCapacity(chat.timeline.count)
        var occurrences = TranscriptOccurrences()
        let oldSteps = steps
        steps = [:]
        var rows: [Row] = [.header]
        for b in chat.timeline {
            let occurrence = occurrences.next(b.id)
            let block = Row.block(b.id, occurrence: occurrence)
            blocks[block] = b
            rows.append(block)
            guard b.kind == "working", disclosures.recyclesSteps(b.children.count) else { continue }
            let choice = disclosures.choice([b.id, b.completed ? "worked" : "working", b.id])
            choice.changed = { [weak disclosures, id = b.id] in disclosures?.stepLayoutChanged?(id, nil) }
            if choice.override ?? b.defaultExpanded {
                var childOccurrences = TranscriptOccurrences()
                for step in b.children {
                    // Hidden steps must not renumber visible siblings on expansion.
                    let childOccurrence = childOccurrences.next(step.id)
                    let group = step.stepGroup
                    if !group.id.isEmpty {
                        let merged = disclosures.choice([b.id, "merge", group.id])
                        if !group.title.isEmpty {
                            merged.changed = { [weak disclosures, parent = b.id, id = step.id] in
                                disclosures?.stepLayoutChanged?(parent, id)
                            }
                        } else if !(merged.override ?? group.expanded) {
                            continue
                        }
                    }
                    let row = Row.step(b.id, step.id, parentOccurrence: occurrence, occurrence: childOccurrence)
                    steps[row] = step
                    rows.append(row)
                }
            }
        }
        if showsInteractions && !chat.interactions.isEmpty { rows.append(.interactions) }
        let previousRows = source.snapshot().itemIdentifiers
        let changed = rows.filter { row in
            switch row {
            case .header: return restyle || previousChat?.loading != chat.loading || previousChat?.loadError != chat.loadError || previousChat?.hasEarlier_p != chat.hasEarlier_p || previousChat?.hasNewer_p != chat.hasNewer_p || (previousChat?.messageCount == 0) != (chat.messageCount == 0) || previousChat?.session.transcriptNotice != chat.session.transcriptNotice
            case .block:
                let formChanged = blocks[row]?.message.questions.isEmpty == false && (
                    previousChat?.interactions != chat.interactions ||
                    previousChat?.respondingInteraction != chat.respondingInteraction ||
                    previousChat?.responseError != chat.responseError ||
                    previousChat?.responseUnknown != chat.responseUnknown)
                return restyle || old[row] != blocks[row] || formChanged
            case .step: return restyle || oldSteps[row] != steps[row]
            case .interactions: return false
            }
        }
        if previousChat?.compactWrapUpIds != chat.compactWrapUpIds || previousChat?.interactions != chat.interactions || previousChat?.respondingInteraction != chat.respondingInteraction || previousChat?.responseError != chat.responseError || previousChat?.responseUnknown != chat.responseUnknown || restyle {
            interactionHost.setContent(interactions)
        }
        previousChat = chat
        if lastJump != jump { following = true; anchors = []; lastJump = jump }
        updating = true
        if rows != previousRows || !changed.isEmpty {
            reconcilingProjection = true
            // Update surviving visible items before their index paths move.
            // Offscreen items read the current projection when AppKit asks for them.
            for row in changed {
                guard let path = source.indexPath(for: row),
                      let item = collection.item(at: path) as? MacConversationItem else { continue }
                configure(item, for: row)
            }
            if rows != previousRows {
                var snapshot = NSDiffableDataSourceSnapshot<Int, Row>()
                snapshot.appendSections([0]); snapshot.appendItems(rows)
                if !previousRows.isEmpty {
                    // A non-diffed apply replaces surviving items even for a single insertion.
                    NSAnimationContext.runAnimationGroup { context in
                        context.duration = 0
                        source.apply(snapshot, animatingDifferences: true)
                    }
                } else {
                    source.apply(snapshot, animatingDifferences: false)
                }
            }
        }
        if restyle { reconcilingProjection = true; collection.collectionViewLayout?.invalidateLayout() }
        updating = false
        // Reconcile before another wheel callback can capture newly inserted
        // rows at the old absolute offset. A gesture may outlive the RPC.
        if reconcilingProjection { settleViewport(publishLatest: false) }
        scheduleSettle()
    }

    private func captureAnchor() {
        let top = scroll.contentView.bounds.minY
        let visible = collection.indexPathsForVisibleItems().sorted().filter {
            (collection.layoutAttributesForItem(at: $0)?.frame.maxY ?? 0) > top
        }
        let messages = visible.filter {
            switch source.itemIdentifier(for: $0) {
            case .block, .step: return true
            default: return false
            }
        }
        let candidates = messages.isEmpty ? visible : messages
        // A row that starts above the viewport keeps its origin when its own
        // height changes, so pinning it pushes everything the reader can see
        // down. Prefer rows that start on screen; keep the rest as fallbacks.
        let started = candidates.filter { (collection.layoutAttributesForItem(at: $0)?.frame.minY ?? 0) >= top - 0.5 }
        // A partially known group can be replaced when an older network page
        // supplies its prefix. Keep surviving visible rows as geometry fallbacks;
        // the permanent header would incorrectly pin the top of the new page.
        anchors = (started + candidates.filter { !started.contains($0) }).compactMap { path in
            guard let row = source.itemIdentifier(for: path),
                  let frame = collection.layoutAttributesForItem(at: path)?.frame else { return nil }
            return Anchor(row: row, offset: frame.minY - top)
        }
        anchoredOffset = top
    }

    private func scheduleSettle() {
        guard !scheduled, !settling else { return }
        scheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.scheduled = false; self.settleViewport()
        }
    }
    /// Reconciles the reading position with the current geometry. Fresh anchors
    /// make this a no-op during plain scrolling, so it also runs under a
    /// gesture: AppKit never preserves the viewport when an off-screen row is
    /// first measured, and that is what displaces a reader scrolling up.
    private func settleViewport(publishLatest: Bool = true) {
        guard !updating, !settling else { return }
        settling = true
        var changedGeometry = false
        defer {
            settling = false
            anchoredOffset = scroll.contentView.bounds.minY
            if changedGeometry && settlePass < 6 { settlePass += 1; scheduleSettle() }
            else {
                settlePass = 0
                reconcilingProjection = false
                if checkAfterScroll && !collection.scrolling {
                    checkAfterScroll = false
                    realizeVisibleItems()
                }
                scheduleProbe()
            }
        }
        // The viewport also moves in ways no callback reports: keyboard
        // scrolling, Accessibility, scroll-to-visible. Any offset this
        // controller did not itself reconcile to is the new reading position,
        // not a reason to pull the transcript back to an older anchor.
        if !following, !reconcilingProjection,
           let anchored = anchoredOffset, abs(scroll.contentView.bounds.minY - anchored) > 0.5 {
            captureAnchor()
        }
        collection.layoutSubtreeIfNeeded()
        let height = max(scroll.contentSize.height, collection.collectionViewLayout!.collectionViewContentSize.height)
        if abs(collection.frame.height - height) > 0.5 {
            changedGeometry = true
            collection.setFrameSize(NSSize(width: scroll.contentSize.width, height: height))
            collection.layoutSubtreeIfNeeded()
        }
        let maximum = max(0, collection.collectionViewLayout!.collectionViewContentSize.height - scroll.contentView.bounds.height)
        var target: CGFloat?
        if following { target = maximum }
        else {
            for anchor in anchors {
                guard let path = source.indexPath(for: anchor.row),
                      let frame = collection.layoutAttributesForItem(at: path)?.frame else { continue }
                target = min(maximum, max(0, frame.minY - anchor.offset))
                break
            }
        }
        // No surviving anchor (a replaced page, rows that left the live
        // window) must not leave the reader past the end of a shorter
        // transcript, looking at an empty column.
        if target == nil, scroll.contentView.bounds.minY > maximum + 0.5 { target = maximum }
        if let target, abs(scroll.contentView.bounds.minY - target) > 0.5 {
            changedGeometry = true
            scroll.contentView.scroll(to: NSPoint(x: 0, y: target))
            scroll.reflectScrolledClipView(scroll.contentView)
        }
        if publishLatest { onLatest?(following) }
    }
    private var checkAfterScroll = false

    // Estimated heights may leave a partly visible edge item unmounted when
    // scrolling stops. Ask AppKit to realize just the missing items before
    // the delayed diagnostic probe, without resetting the reading position.
    private func realizeVisibleItems() {
        guard let layout = collection.collectionViewLayout else { return }
        collection.layoutSubtreeIfNeeded()
        let visible = scroll.contentView.bounds.insetBy(dx: 0, dy: 2)
        let missing = layout.layoutAttributesForElements(in: visible).compactMap { item -> IndexPath? in
            guard item.representedElementCategory == .item, item.frame.intersects(visible),
                  let path = item.indexPath, collection.item(at: path) == nil else { return nil }
            return path
        }
        guard !missing.isEmpty else { return }
        let invalidation = NSCollectionViewLayoutInvalidationContext()
        invalidation.invalidateItems(at: Set(missing))
        layout.invalidateLayout(with: invalidation)
        collection.layoutSubtreeIfNeeded()
        if missing.contains(where: { collection.item(at: $0) == nil }) {
            collection.reloadData()
            collection.layoutSubtreeIfNeeded()
        }
    }

    private func userScrolled(began: Bool, ended: Bool) {
        guard !updating, !settling else { return }
        if began {
            historyTrigger.beginGesture(); following = false; anchors = []
            // A fresh gesture supersedes the previous disclosure's geometry.
            reconcilingProjection = false
        }
        // Estimated rows self-size over the passes that follow a geometry
        // transaction. Adopting that intermediate state loses the reader's row.
        if !reconcilingProjection || anchors.isEmpty { captureAnchor() }
        if let chat = previousChat, historyTrigger.request(offset: scroll.contentView.bounds.minY,
            hasEarlier: chat.hasEarlier_p, loading: chat.loading, failed: !chat.loadError.isEmpty) {
            onEarlier?()
        }
        if ended {
            checkAfterScroll = true
            following = collection.collectionViewLayout!.collectionViewContentSize.height - scroll.contentView.bounds.height - scroll.contentView.bounds.minY <= 48
            scheduleSettle()
        }
        onLatest?(following)
    }
}

/// Phase-less mouse wheels do not reliably post NSScrollView's live-scroll
/// notifications. Observe the event before scrolling so layout cannot snap back
/// to latest. Coalesce a wheel/momentum burst into one paging gesture.
final class MacConversationScrollView: NSScrollView {
    var wheelInput: ((_ began: Bool, _ ended: Bool) -> Void)?
    private(set) var wheelActive = false
    private var wheelEnd: DispatchWorkItem?
    override func scrollWheel(with event: NSEvent) {
        // Horizontal code-block scrolling must not request transcript history.
        guard abs(event.scrollingDeltaY) > 0 || wheelActive else {
            super.scrollWheel(with: event); return
        }
        wheelEnd?.cancel()
        if !wheelActive { wheelActive = true; wheelInput?(true, false) }
        super.scrollWheel(with: event)
        wheelInput?(false, false)
        let phased = !event.phase.isEmpty || !event.momentumPhase.isEmpty
        let ended = !event.phase.intersection([.ended, .cancelled]).isEmpty
            || !event.momentumPhase.intersection([.ended, .cancelled]).isEmpty
        // A paused trackpad gesture still owns its paging intent. Only wheels
        // without phases use inactivity; delay terminal phases for momentum.
        guard !phased || ended else { return }
        let end = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.wheelActive = false; self.wheelEnd = nil
            self.wheelInput?(false, true)
        }
        wheelEnd = end
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.18, execute: end)
    }
    deinit { wheelEnd?.cancel() }
}

final class MacConversationCollection: NSCollectionView {
    var afterLayout: (() -> Void)?
    var userScroll: ((_ began: Bool, _ ended: Bool) -> Void)?
    private(set) var scrolling = false
    override var isFlipped: Bool { true }
    override func layout() { super.layout(); afterLayout?() }
    func beginScrolling() { guard !scrolling else { return }; scrolling = true; userScroll?(true, false) }
    func endScrolling() { guard scrolling else { return }; scrolling = false; userScroll?(false, true) }

}

final class MacConversationItem: NSCollectionViewItem {
    private var host: TranscriptHostingView?
    private weak var retained: NSView?
    private var pins: [NSLayoutConstraint] = []
    private var measuredSize: NSSize?
    override func loadView() { view = NSView() }
    func render(_ content: AnyView) {
        if let host, host.superview === view {
            host.setContent(content)
            invalidateHeight()
            return
        }
        detach()
        let host = self.host ?? TranscriptHostingView(rootView: content)
        host.setContent(content); self.host = host
        pin(host)
    }
    func attach(_ content: NSView) { detach(); host = nil; retained = content; pin(content) }
    private func pin(_ content: NSView) {
        (content as? TranscriptHostingView)?.sizeChanged = { [weak self] in self?.invalidateHeight() }
        content.removeFromSuperview(); content.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(content)
        pins = [content.leadingAnchor.constraint(equalTo: view.leadingAnchor), content.trailingAnchor.constraint(equalTo: view.trailingAnchor), content.topAnchor.constraint(equalTo: view.topAnchor), content.bottomAnchor.constraint(equalTo: view.bottomAnchor)]
        NSLayoutConstraint.activate(pins)
    }
    private func detach() {
        measuredSize = nil
        host?.sizeChanged = nil
        NSLayoutConstraint.deactivate(pins); pins = []
        if retained?.superview === view {
            (retained as? TranscriptHostingView)?.sizeChanged = nil
            retained?.removeFromSuperview()
        }
        retained = nil; host?.removeFromSuperview()
    }
    private var heightCheckScheduled = false
    private func invalidateHeight() {
        measuredSize = nil
        guard !heightCheckScheduled else { return }
        heightCheckScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.heightCheckScheduled = false
            guard let collection = self.collectionView,
                  let path = collection.indexPath(for: self),
                  let attributes = collection.layoutAttributesForItem(at: path),
                  let layout = collection.collectionViewLayout else { return }
            let preferred = self.preferredLayoutAttributesFitting(attributes)
            guard abs(preferred.size.height - attributes.size.height) > 0.5 else { return }
            // Invalidating the entire layout for every arriving translation
            // discards neighboring measurements and resurrects 100pt estimates.
            let change = layout.invalidationContext(forPreferredLayoutAttributes: preferred,
                                                    withOriginalAttributes: attributes)
            layout.invalidateLayout(with: change)
        }
    }
    override func prepareForReuse() { super.prepareForReuse(); detach(); host?.setContent(AnyView(EmptyView())) }
    private func measuredHeight(width: CGFloat) -> CGFloat {
        // AppKit asks repeatedly while scrolling and reconciling estimated
        // rows. A fitting request alone is not a content change: do not walk
        // the entire SwiftUI/Markdown subtree again at the same width.
        if let measuredSize, measuredSize.width == width { return measuredSize.height }
        let content = host ?? (retained as? TranscriptHostingView)
        content?.setColumnWidth(width)
        view.setFrameSize(NSSize(width: width, height: view.frame.height))
        view.layoutSubtreeIfNeeded()
        let height = max(1, content?.fittingSize.height ?? view.fittingSize.height)
        measuredSize = NSSize(width: width, height: height)
        return height
    }
    override func preferredLayoutAttributesFitting(_ attributes: NSCollectionViewLayoutAttributes) -> NSCollectionViewLayoutAttributes {
        let result = attributes.copy() as! NSCollectionViewLayoutAttributes
        result.size.height = measuredHeight(width: attributes.size.width)
        return result
    }
}
/// Give SwiftUI a definite horizontal proposal before asking AppKit for height.
/// `fittingSize` alone measures the unwrapped ideal width, even when all four
/// host edges are pinned to a collection item of a different width.
final class TranscriptHostingView: NSHostingView<AnyView> {
    var sizeChanged: (() -> Void)?
    private var content: AnyView
    private var columnWidth: CGFloat?
    required init(rootView: AnyView) {
        content = rootView
        super.init(rootView: rootView)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    func setContent(_ content: AnyView) { self.content = content; updateRoot() }
    func setColumnWidth(_ width: CGFloat) {
        guard width > 0, columnWidth != width else { return }
        columnWidth = width; updateRoot()
    }
    private func updateRoot() {
        rootView = AnyView(content.frame(width: columnWidth, alignment: .topLeading)
            .fixedSize(horizontal: false, vertical: true))
    }
    override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        sizeChanged?()
    }
}
#endif
