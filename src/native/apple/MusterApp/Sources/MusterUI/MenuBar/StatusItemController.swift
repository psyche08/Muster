// The menu bar status item (archived ADR 0437 §6): the glyph, tooltip and dimming
// from StatusItemState, the right-click menu from StatusMenu, and the
// MenuPanel report that keeps app-core's ambient session feed alive while
// the item is shown. AppKit glue only; the decisions are in the pure types.
#if os(macOS)
import AppKit
import Combine
import MusterCore

@MainActor
public final class StatusItemController: NSObject {
    private let model: MusterModel
    private let presenter: WindowPresenter
    private let item: NSStatusItem
    private var subscriptions: Set<AnyCancellable> = []
    /// What the item shows now.
    public private(set) var state: StatusItemState?
    /// The panel a left click opens (archived ADR 0437 §7).
    public private(set) var panel: MenuPanelController!
    /// Replaces the panel for a left click that would open it.
    public var onClick: ((StatusItemState.Click, NSStatusBarButton) -> Void)?

    public init(model: MusterModel, presenter: WindowPresenter) {
        self.model = model
        self.presenter = presenter
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        super.init()
        panel = MenuPanelController(model: model, presenter: presenter) { [weak self] open in
            self?.reportPanel(open: open)
        }
        item.autosaveName = "dev.linsheng.muster.status"
        if let button = item.button {
            button.target = self
            button.action = #selector(clicked(_:))
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
            button.imagePosition = .imageOnly
        }
        Self.states(of: model)
            .sink { [weak self] state in self?.apply(state) }
            .store(in: &subscriptions)
        // Once the core exists, app-core learns the item is shown.
        model.$started.removeDuplicates().filter { $0 }
            .sink { [weak self] _ in self?.reportPanel(open: false) }
            .store(in: &subscriptions)
    }

    /// The item's state as the model changes: a chat push that leaves the
    /// menu bar view alone changes nothing.
    static func states(of model: MusterModel) -> AnyPublisher<StatusItemState, Never> {
        let menuBar = model.$vm.map { $0.hasMenuBar ? $0.menuBar : nil }.removeDuplicates()
        return model.$started.combineLatest(model.$gate, model.$startError, menuBar)
            .map { StatusItemState.resolve(started: $0, gate: $1, startError: $2, menuBar: $3) }
            .removeDuplicates()
            .eraseToAnyPublisher()
    }

    /// Tells app-core whether the panel is open, with the item shown: it
    /// stores both fields from every MenuPanel.
    public func reportPanel(open: Bool) {
        model.core?.menuPanel(open: open, statusItemShown: item.isVisible)
    }

    private func apply(_ state: StatusItemState) {
        self.state = state
        // A gate or a failed start lives in the main window, not the panel.
        if state.click == .raiseMain { panel?.close() }
        if let button = item.button { Self.apply(state, to: button) }
    }

    /// Draws a state on the item's button.
    static func apply(_ state: StatusItemState, to button: NSButton) {
        button.image = StatusGlyphs.image(mode: state.mode, badge: state.badge)
        button.toolTip = state.label
        button.setAccessibilityLabel(state.label)
        (button as? NSStatusBarButton)?.appearsDisabled = state.dimmed
    }

    @objc private func clicked(_ sender: NSStatusBarButton) {
        let event = NSApp.currentEvent
        if event?.type == .rightMouseUp || event?.modifierFlags.contains(.control) == true {
            showMenu()
            return
        }
        let click = state?.click ?? .raiseMain
        if click == .raiseMain {
            panel.close()
            presenter.showMain()
        } else if let onClick {
            onClick(click, sender)
        } else {
            panel.toggle(relativeTo: sender)
        }
    }

    private func showMenu() {
        panel.close()
        let menu = NSMenu()
        for entry in StatusMenu.items(started: model.started, desk: model.vm.hasDesk ? model.vm.desk : nil) {
            if entry.kind == .separator {
                menu.addItem(.separator())
                continue
            }
            let menuItem = NSMenuItem(title: entry.title, action: #selector(choose(_:)), keyEquivalent: entry.keyEquivalent)
            menuItem.target = self
            menuItem.isEnabled = entry.enabled
            menuItem.toolTip = entry.toolTip
            menuItem.representedObject = Entry(entry.kind)
            menu.addItem(menuItem)
        }
        menu.autoenablesItems = false
        // Shown under the button as a status item's own menu, then removed,
        // so the next left click reaches `clicked` again.
        item.menu = menu
        item.button?.performClick(nil)
        item.menu = nil
    }

    /// A menu entry's kind, boxed for `representedObject`.
    private final class Entry: NSObject {
        let kind: StatusMenuItem.Kind
        init(_ kind: StatusMenuItem.Kind) { self.kind = kind }
    }

    @objc private func choose(_ sender: NSMenuItem) {
        guard let entry = sender.representedObject as? Entry else { return }
        switch entry.kind {
        case .openMuster: presenter.showMain()
        case .settings: presenter.showSettings()
        case .action(let action, let rowKey): presenter.perform(action, rowKey: rowKey)
        case .quit: NSApp.terminate(nil)
        case .separator: break
        }
    }
}
#endif
