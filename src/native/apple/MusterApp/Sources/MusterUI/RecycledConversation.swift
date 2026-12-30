#if canImport(SwiftUI)
import SwiftUI
import MusterCore
#if os(iOS)
import UIKit
#elseif os(macOS)
import AppKit
#endif

/// A diffable snapshot needs distinct item identifiers even when a history
/// page repeats a block. Scope the ordinal to siblings with the same ID.
/// Never rewrite the IDs used by the core for actions or work detail loads.
struct TranscriptOccurrences {
    private var counts: [String: Int] = [:]

    mutating func next(_ id: String) -> Int {
        counts[id, default: 0] += 1
        return counts[id, default: 0] - 1
    }
}

/// Keep the opened conversation's view identity while another content tab is
/// selected. Reattaching an old controller still discards hosted SwiftUI state.
struct ConversationTabContent<Content: View>: View {
    let active: Bool
    @ViewBuilder var content: () -> Content
    var body: some View {
        content().opacity(active ? 1 : 0)
            .allowsHitTesting(active).accessibilityHidden(!active)
            .onChange(of: active) { _, shown in
                if !shown {
                    #if os(iOS)
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                    #elseif os(macOS)
                    NSApp.keyWindow?.makeFirstResponder(nil)
                    #endif
                }
            }
    }
}

extension View {
    /// Rows are hosted outside this SwiftUI tree, so each gets the
    /// representable's environment. Handed over whole with
    /// `.environment(\.self, …)`, a changed display preference reached a view
    /// at a row's root but not views nested inside it, so an open conversation
    /// stayed rendered after the raw-text switch. The values that make up the
    /// rows' appearance key are therefore also set one by one.
    func transcriptRowEnvironment(_ environment: EnvironmentValues) -> some View {
        self.environment(\.self, environment)
            .environment(\.conversationStyle, environment.conversationStyle)
            .environment(\.conversationRendering, environment.conversationRendering)
            .environment(\.openTranscriptImage, environment.openTranscriptImage)
            .environment(\.translationAction, environment.translationAction)
            .environment(\.colorScheme, environment.colorScheme)
            .environment(\.dynamicTypeSize, environment.dynamicTypeSize)
    }
}

#if os(iOS)
/// UIKit owns only row layout and transient presentation state. Rust supplies the complete
/// presentation window and every load/send/answer decision.
struct RecycledConversation: UIViewControllerRepresentable {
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

    func makeUIViewController(context: Context) -> ConversationCollectionController {
        ConversationCollectionController()
    }

    func updateUIViewController(_ controller: ConversationCollectionController, context: Context) {
        var environment = self.environment
        environment.transcriptDisclosures = controller.disclosures
        controller.onEarlier = loadEarlier
        let binding = $atLatest
        controller.onLatest = { value in if binding.wrappedValue != value { binding.wrappedValue = value } }
        controller.update(chat: chat, showsInteractions: showsInteractions,
                          spacing: style == .claude ? 20 : 14, columnWidth: style.columnWidth,
                          appearance: "\(style.rawValue):\(rendering.rawValue):\(scheme):\(typeSize)", jump: jumpToLatest, hold: holdPosition,
                          header: AnyView(header.transcriptRowEnvironment(environment)),
                          interactions: AnyView(interactions.transcriptRowEnvironment(environment)),
                          content: { AnyView(blockContent($0).transcriptRowEnvironment(environment)) })
    }
}

final class ConversationCollectionController: UIViewController, UICollectionViewDelegate {
    let disclosures = TranscriptDisclosures()
    enum Row: Hashable { case header, block(String, occurrence: Int = 0), interactions }
    struct Anchor { let row: Row; let offset: CGFloat }
    private(set) var collection: ConversationCollectionView!
    private var source: UICollectionViewDiffableDataSource<Int, Row>!
    private var blocks: [Row: Muster_App_ChatBlock] = [:]
    private var content: ((Muster_App_ChatBlock) -> AnyView)?
    private var header = AnyView(EmptyView())
    // Unlike transcript cells, this one host keeps unsent question input alive
    // while its cell is offscreen. It contains only the current interaction area.
    let interactionHost = UIHostingController(rootView: AnyView(EmptyView()))
    private var previousChat: Muster_App_ChatView?
    private var appearance = ""
    private var lastJump = 0
    private var lastHold = 0
    /// Every visible row the reader can see, in order, with its screen offset.
    /// A partially known group is replaced when an older page supplies its
    /// prefix, so one identity is not enough to restore the reading position.
    private var anchors: [Anchor] = []
    /// The offset the current anchors were taken at, or that this controller
    /// last reconciled to. A later difference it never saw is somebody else
    /// moving the viewport, not geometry drifting under a stale anchor.
    private var anchoredOffset: CGFloat?
    private var following = true
    private var updating = false
    private var settling = false
    private var settlePass = 0
    private var scheduled = false
    /// A projection change is a geometry transaction: reconcile it even while
    /// a gesture owns the viewport, and never during plain user scrolling.
    private var reconcilingProjection = false
    private(set) var scrolling = false
    private var columnWidth: CGFloat = 760
    var onLatest: ((Bool) -> Void)?
    var onEarlier: (() -> Void)?
    private var historyTrigger = HistoryScrollTrigger()

    override func loadView() {
        let layout = UICollectionViewCompositionalLayout { [weak self] _, environment in
            let item = NSCollectionLayoutItem(layoutSize: .init(widthDimension: .fractionalWidth(1), heightDimension: .estimated(100)))
            let group = NSCollectionLayoutGroup.vertical(layoutSize: .init(widthDimension: .fractionalWidth(1), heightDimension: .estimated(100)), subitems: [item])
            let section = NSCollectionLayoutSection(group: group)
            let inset = max(ChatStyle.inset, (environment.container.effectiveContentSize.width - (self?.columnWidth ?? 760)) / 2)
            section.contentInsets = .init(top: 12, leading: inset, bottom: 12, trailing: inset)
            return section
        }
        collection = ConversationCollectionView(frame: .zero, collectionViewLayout: layout)
        collection.backgroundColor = .clear
        collection.alwaysBounceVertical = true
        collection.keyboardDismissMode = .interactive
        collection.contentInsetAdjustmentBehavior = .never
        collection.selfSizingInvalidation = .enabledIncludingConstraints
        collection.accessibilityIdentifier = "conversation-collection"
        collection.delegate = self
        collection.register(UICollectionViewCell.self, forCellWithReuseIdentifier: "message")
        collection.register(InteractionHostingCell.self, forCellWithReuseIdentifier: "interaction")
        view = collection
        addChild(interactionHost)
        interactionHost.sizingOptions = [.intrinsicContentSize]
        interactionHost.view.backgroundColor = .clear
        interactionHost.didMove(toParent: self)
        source = UICollectionViewDiffableDataSource<Int, Row>(collectionView: collection) { [weak self] view, path, row in
            guard let self else { return nil }
            if row == .interactions {
                let cell = view.dequeueReusableCell(withReuseIdentifier: "interaction", for: path) as! InteractionHostingCell
                cell.attach(self.interactionHost.view)
                return cell
            }
            let cell = view.dequeueReusableCell(withReuseIdentifier: "message", for: path)
            let rendered: AnyView
            switch row {
            case .header: rendered = self.header
            case .block:
                guard let block = self.blocks[row], let content = self.content else { return cell }
                rendered = content(block)
            case .interactions: return cell
            }
            let spacing = self.rowSpacing
            let disclosures = self.disclosures
            cell.contentConfiguration = UIHostingConfiguration {
                rendered.id(row).environment(\.transcriptDisclosures, disclosures).padding(.bottom, spacing)
            }.margins(.all, 0).minSize(height: 1)
            return cell
        }
        collection.afterLayout = { [weak self] in self?.scheduleSettle() }
    }

    private var rowSpacing: CGFloat = 14

    func update(chat: Muster_App_ChatView, showsInteractions: Bool, spacing: CGFloat, columnWidth: CGFloat,
                appearance: String, jump: Int, hold: Int = 0, header: AnyView, interactions: AnyView,
                content: @escaping (Muster_App_ChatBlock) -> AnyView) {
        loadViewIfNeeded()
        if lastHold != hold { following = false; lastHold = hold; captureAnchor() }
        // Captured before applying a new projection: index paths can move when
        // Rust reveals older history, but the anchored row IDs remain stable.
        // A gesture keeps the anchors its own callbacks captured.
        if !following && (anchors.isEmpty || !gestureActive) { captureAnchor() }
        let restyle = self.appearance != appearance || self.columnWidth != columnWidth
        self.appearance = appearance; self.columnWidth = columnWidth; rowSpacing = spacing
        self.header = header; self.content = content
        let old = blocks
        blocks = [:]
        blocks.reserveCapacity(chat.timeline.count)
        var occurrences = TranscriptOccurrences()
        let ids = chat.timeline.map { block in
            let row = Row.block(block.id, occurrence: occurrences.next(block.id))
            blocks[row] = block
            return row
        }
        let rows: [Row] = [.header] + ids + (showsInteractions && !chat.interactions.isEmpty ? [.interactions] : [])
        let previousRows = source.snapshot().itemIdentifiers
        let changed = rows.filter { row in
            switch row {
            case .header: return restyle || previousChat?.loading != chat.loading || previousChat?.loadError != chat.loadError || previousChat?.hasEarlier_p != chat.hasEarlier_p || previousChat?.messageCount != chat.messageCount || previousChat?.session.transcriptNotice != chat.session.transcriptNotice
            case .block:
                let formChanged = blocks[row]?.message.questions.isEmpty == false && (
                    previousChat?.interactions != chat.interactions ||
                    previousChat?.respondingInteraction != chat.respondingInteraction ||
                    previousChat?.responseError != chat.responseError ||
                    previousChat?.responseUnknown != chat.responseUnknown)
                return restyle || old[row] != blocks[row] || formChanged
            case .interactions: return false
            }
        }
        if previousChat?.compactWrapUpIds != chat.compactWrapUpIds || previousChat?.interactions != chat.interactions || previousChat?.respondingInteraction != chat.respondingInteraction || previousChat?.responseError != chat.responseError || previousChat?.responseUnknown != chat.responseUnknown || restyle {
            interactionHost.rootView = interactions
            interactionHost.view.invalidateIntrinsicContentSize()
        }
        previousChat = chat
        if lastJump != jump { following = true; anchors = []; lastJump = jump }
        updating = true
        if rows != previousRows {
            reconcilingProjection = true
            var snapshot = NSDiffableDataSourceSnapshot<Int, Row>()
            snapshot.appendSections([0]); snapshot.appendItems(rows)
            let existing = Set(previousRows)
            snapshot.reconfigureItems(changed.filter { existing.contains($0) })
            source.apply(snapshot, animatingDifferences: false)
        } else if !changed.isEmpty {
            reconcilingProjection = true
            var snapshot = source.snapshot(); snapshot.reconfigureItems(changed)
            source.apply(snapshot, animatingDifferences: false)
        }
        if restyle { reconcilingProjection = true; collection.collectionViewLayout.invalidateLayout() }
        updating = false
        // Reconcile before another scroll callback can capture newly inserted
        // rows at the old absolute offset: a gesture outlives the history RPC.
        // A binding is never published from inside this update callback.
        if reconcilingProjection { settleViewport(publishLatest: false) }
        scheduleSettle()
    }

    /// Whether the reader, rather than a projection change, owns the viewport.
    private var gestureActive: Bool {
        collection.isDragging || collection.isDecelerating || scrolling
    }

    private func scheduleSettle() {
        guard !scheduled, !settling else { return }
        scheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.scheduled = false
            self.settleViewport()
        }
    }

    /// Reconciles the reading position with the current geometry. Fresh anchors
    /// make this a no-op during plain scrolling, so it also runs under a
    /// gesture: that is what keeps rows measured on the way up from displacing
    /// the reader, exactly as a SwiftUI ScrollView would.
    private func settleViewport(publishLatest: Bool = true) {
        guard !updating, !settling else { return }
        settling = true
        var changedGeometry = false
        defer {
            settling = false
            anchoredOffset = collection.contentOffset.y
            // Scrolling to estimated offscreen rows makes them self-size. Keep
            // reconciling the same ID/offset while that changes the geometry.
            if changedGeometry && settlePass < 6 { settlePass += 1; scheduleSettle() }
            else { settlePass = 0; reconcilingProjection = false }
        }
        // The viewport also moves in ways no callback reports: keyboard
        // avoidance, Accessibility, scroll-to-visible. Any offset this
        // controller did not itself reconcile to is the new reading position,
        // not a reason to pull the transcript back to an older anchor.
        if !following, !reconcilingProjection,
           let anchored = anchoredOffset, abs(collection.contentOffset.y - anchored) > 0.5 {
            captureAnchor()
        }
        collection.layoutIfNeeded()
        let minY = -collection.adjustedContentInset.top
        let maxY = max(minY, collection.contentSize.height - collection.bounds.height + collection.adjustedContentInset.bottom)
        var target: CGFloat?
        if following { target = maxY }
        else {
            for anchor in anchors {
                guard let path = source.indexPath(for: anchor.row),
                      let frame = collection.layoutAttributesForItem(at: path)?.frame else { continue }
                target = min(maxY, max(minY, frame.minY - anchor.offset))
                break
            }
        }
        if let target, abs(collection.contentOffset.y - target) > 0.5 {
            changedGeometry = true
            collection.setContentOffset(CGPoint(x: 0, y: target), animated: false)
        }
        if publishLatest { onLatest?(following) }
    }

    private func captureAnchor() {
        let top = collection.contentOffset.y + collection.adjustedContentInset.top
        let visible = collection.indexPathsForVisibleItems.sorted().filter {
            (collection.layoutAttributesForItem(at: $0)?.frame.maxY ?? 0) > top
        }
        // The load-earlier header stays at index zero when history is inserted;
        // anchoring that header would move every message the reader can see.
        let messages = visible.filter { if case .block = source.itemIdentifier(for: $0) { return true }; return false }
        let candidates = messages.isEmpty ? visible : messages
        // A row that starts above the viewport keeps its origin when its own
        // height changes, so pinning it pushes everything the reader can see
        // down. Prefer rows that start on screen; keep the rest as fallbacks.
        let started = candidates.filter { (collection.layoutAttributesForItem(at: $0)?.frame.minY ?? 0) >= top - 0.5 }
        // A partially known group is replaced when an older page supplies its
        // prefix. Keep every surviving visible row as an ordered geometry
        // fallback; the permanent header would pin the new page's top instead.
        anchors = (started + candidates.filter { !started.contains($0) }).compactMap { path in
            guard let row = source.itemIdentifier(for: path),
                  let frame = collection.layoutAttributesForItem(at: path)?.frame else { return nil }
            return Anchor(row: row, offset: frame.minY - collection.contentOffset.y)
        }
        anchoredOffset = collection.contentOffset.y
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        scrolling = true
        historyTrigger.beginGesture()
        following = false; anchors = []; onLatest?(false)
    }
    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard !updating, !settling, gestureActive else { return }
        // Estimated rows self-size over the passes that follow a projection
        // change. Adopting that intermediate geometry loses the reader's row.
        if !reconcilingProjection || anchors.isEmpty { captureAnchor() }
        requestEarlierIfNeeded()
    }
    private func requestEarlierIfNeeded() {
        guard let chat = previousChat, historyTrigger.request(offset: collection.contentOffset.y + collection.adjustedContentInset.top,
            hasEarlier: chat.hasEarlier_p, loading: chat.loading, failed: !chat.loadError.isEmpty) else { return }
        following = false
        if !reconcilingProjection { captureAnchor() }
        onEarlier?()
    }
    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { finishedScrolling() }
    }
    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { finishedScrolling() }
    func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) { finishedScrolling() }
    private func finishedScrolling() {
        scrolling = false
        requestEarlierIfNeeded()
        following = collection.contentSize.height - collection.bounds.height + collection.adjustedContentInset.bottom - collection.contentOffset.y <= 48
        // Gesture end must not adopt a row a projection change just inserted.
        if !reconcilingProjection { captureAnchor() }
        onLatest?(following)
        scheduleSettle()
    }
}

final class ConversationCollectionView: UICollectionView {
    var afterLayout: (() -> Void)?
    override func layoutSubviews() { super.layoutSubviews(); afterLayout?() }
}

private final class InteractionHostingCell: UICollectionViewCell {
    private weak var hosted: UIView?
    private var pins: [NSLayoutConstraint] = []
    func attach(_ view: UIView) {
        guard hosted !== view else { return }
        NSLayoutConstraint.deactivate(pins)
        hosted?.removeFromSuperview()
        hosted = view
        view.removeFromSuperview()
        view.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(view)
        pins = [view.leadingAnchor.constraint(equalTo: contentView.leadingAnchor), view.trailingAnchor.constraint(equalTo: contentView.trailingAnchor), view.topAnchor.constraint(equalTo: contentView.topAnchor), view.bottomAnchor.constraint(equalTo: contentView.bottomAnchor)]
        NSLayoutConstraint.activate(pins)
    }
    override func prepareForReuse() {
        super.prepareForReuse()
        NSLayoutConstraint.deactivate(pins); pins = []
        // Another cell may already own this retained view.
        if hosted?.superview === contentView { hosted?.removeFromSuperview() }
        hosted = nil
    }
}
#endif
#endif
