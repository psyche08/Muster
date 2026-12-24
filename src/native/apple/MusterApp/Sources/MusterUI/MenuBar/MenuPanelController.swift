// The menu bar panel's window (archived ADR 0437 §7, menu-bar-ui §2.1): a
// non-activating NSPanel under the status button that takes key focus
// while another app stays frontmost, sized by PanelFrame from its content,
// and closed by a second click on the item, Esc, a click outside, losing
// key focus, a Space change or any action that raises the main window. Each
// open and close is reported to app-core as MenuPanel{open}. Hiding the app
// (⌘H) closes it the same way rather than ordering it out. AppKit glue; the
// decisions are in MenuPanelModel and PanelFrame.
#if os(macOS)
import AppKit
import Combine
import MusterCore
import SwiftUI

/// The borderless, non-activating panel.
final class MenuPanelWindow: NSPanel {
    var onEscape: (() -> Void)?
    var onKeyEquivalent: ((NSEvent) -> Bool)?

    init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: PanelFrame.width, height: 120),
                   styleMask: [.nonactivatingPanel, .borderless, .fullSizeContentView],
                   backing: .buffered, defer: true)
        level = .statusBar
        hidesOnDeactivate = false
        collectionBehavior = [.canJoinAllSpaces, .transient, .ignoresCycle, .fullScreenAuxiliary]
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        isMovable = false
        isReleasedWhenClosed = false
        // Hiding the app must not order the panel out behind the
        // controller's back; the controller closes it instead.
        canHide = false
        becomesKeyOnlyIfNeeded = false
        animationBehavior = .none
        identifier = NSUserInterfaceItemIdentifier("muster.menuPanel")
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    override func cancelOperation(_ sender: Any?) {
        onEscape?()
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if onKeyEquivalent?(event) == true { return true }
        return super.performKeyEquivalent(with: event)
    }
}

@MainActor
public final class MenuPanelController {
    public let panelModel: MenuPanelModel
    let window: MenuPanelWindow
    private let hosting: NSHostingView<AnyView>
    private let report: @MainActor (Bool) -> Void
    /// The status button's screen rect and its screen's visible frame.
    private var anchor: (button: CGRect, visible: CGRect)?
    private var eventMonitors: [Any] = []
    private var observers: [(NotificationCenter, NSObjectProtocol)] = []
    private var subscriptions: Set<AnyCancellable> = []

    public var isOpen: Bool { window.isVisible }

    /// `report` sends MenuPanel{open} with the item's shown flag.
    public convenience init(model: MusterModel, presenter: WindowPresenter, report: @escaping @MainActor (Bool) -> Void) {
        let host = PanelHost(
            menuAction: { [weak model] in model?.core?.menuAction(rowKey: $0, actionID: $1) },
            desk: { [weak model] op in model?.core?.send(.desk(Muster_App_DeskIntent.with { $0.op = op })) },
            monitors: { [weak model] op in model?.core?.send(.monitors(Muster_App_MonitorsIntent.with { $0.op = op })) },
            selectDevice: { [weak model] in model?.core?.selectDevice($0) },
            openAgents: { [weak model] in model?.core?.openAgents(device: $0) },
            showMain: { [weak presenter] in presenter?.showMain() },
            showSettings: { [weak presenter] in presenter?.showSettings() },
            close: {},
            announce: { text in
                NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested,
                                     userInfo: [.announcement: text,
                                                .priority: NSAccessibilityPriorityLevel.high.rawValue])
            })
        self.init(panelModel: MenuPanelModel(host: host), report: report)
        Self.views(of: model)
            .sink { [weak self] views in self?.panelModel.update(menuBar: views.0, desk: views.1, monitors: views.2) }
            .store(in: &subscriptions)
    }

    init(panelModel: MenuPanelModel, report: @escaping @MainActor (Bool) -> Void) {
        self.panelModel = panelModel
        self.report = report
        window = MenuPanelWindow()
        hosting = NSHostingView(rootView: AnyView(MenuPanelView(model: panelModel).modifier(SessionLanguage())))
        hosting.sizingOptions = []
        window.contentView = hosting
        panelModel.host.close = { [weak self] in self?.close() }
        window.onEscape = { [weak self] in
            guard let self, !self.panelModel.escape() else { return }
            self.close()
        }
        window.onKeyEquivalent = { [weak self] event in
            guard let self else { return false }
            let flags = event.modifierFlags
            guard let command = PanelLayout.command(key: event.charactersIgnoringModifiers ?? "",
                                                    command: flags.contains(.command), option: flags.contains(.option),
                                                    control: flags.contains(.control),
                                                    pauseAvailable: self.panelModel.pauseAndQuitLabel != nil)
            else { return false }
            self.panelModel.run(command)
            return true
        }
        panelModel.$contentHeight.removeDuplicates()
            .sink { [weak self] _ in DispatchQueue.main.async { self?.resize() } }
            .store(in: &subscriptions)
    }

    /// Rust's three views as the model changes, without repeats: a chat push
    /// that leaves them alone does nothing here.
    static func views(of model: MusterModel)
        -> AnyPublisher<(Muster_App_MenuBarView?, Muster_App_DeskView?, Muster_App_MonitorsView?), Never> {
        model.$vm
            .map { vm in (vm.hasMenuBar ? vm.menuBar : nil, vm.hasDesk ? vm.desk : nil, vm.hasMonitors ? vm.monitors : nil) }
            .removeDuplicates { $0 == $1 }
            .eraseToAnyPublisher()
    }

    /// A click on the status item: opens the panel under it, or closes it.
    public func toggle(relativeTo button: NSStatusBarButton) {
        if isOpen { close() } else { show(relativeTo: button) }
    }

    public func show(relativeTo button: NSView) {
        guard !isOpen, let buttonWindow = button.window,
              let screen = buttonWindow.screen ?? NSScreen.main else { return }
        let buttonRect = buttonWindow.convertToScreen(button.convert(button.bounds, to: nil))
        anchor = (buttonRect, screen.visibleFrame)
        panelModel.opened()
        panelModel.setOptionHeld(NSEvent.modifierFlags.contains(.option))
        hosting.layoutSubtreeIfNeeded()
        let height = panelModel.contentHeight > 0 ? panelModel.contentHeight : hosting.fittingSize.height
        window.setFrame(PanelFrame.frame(contentHeight: height, button: buttonRect, visible: screen.visibleFrame), display: true)
        window.makeKeyAndOrderFront(nil)
        installMonitors()
        report(true)
    }

    public func close() {
        guard isOpen else { return }
        window.orderOut(nil)
        removeMonitors()
        anchor = nil
        panelModel.closed()
        report(false)
    }

    private func resize() {
        guard isOpen, let anchor, panelModel.contentHeight > 0 else { return }
        let frame = PanelFrame.frame(contentHeight: panelModel.contentHeight, button: anchor.button,
                                     visible: anchor.visible, current: window.frame)
        if frame != window.frame { window.setFrame(frame, display: true) }
    }

    private func installMonitors() {
        // A click in another app's window.
        if let outside = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown],
                                                           handler: { [weak self] _ in
                                                               MainActor.assumeIsolated { self?.close() }
                                                           }) {
            eventMonitors.append(outside)
        }
        // ⌥ turns Quit into Pause Sharing and Quit.
        if let option = NSEvent.addLocalMonitorForEvents(matching: .flagsChanged, handler: { [weak self] event in
            MainActor.assumeIsolated { self?.panelModel.setOptionHeld(event.modifierFlags.contains(.option)) }
            return event
        }) {
            eventMonitors.append(option)
        }
        let center = NotificationCenter.default
        observers.append((center, center.addObserver(forName: NSWindow.didResignKeyNotification, object: window,
                                                     queue: .main) { [weak self] _ in
            // Key focus went to a window that is not the panel's own.
            MainActor.assumeIsolated {
                guard let self, !self.window.isKeyWindow else { return }
                self.close()
            }
        }))
        // ⌘H, or anything else that hides the app.
        observers.append((center, center.addObserver(forName: NSApplication.willHideNotification, object: nil,
                                                     queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.close() }
        }))
        let workspace = NSWorkspace.shared.notificationCenter
        observers.append((workspace, workspace.addObserver(forName: NSWorkspace.activeSpaceDidChangeNotification,
                                                           object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.close() }
        }))
    }

    private func removeMonitors() {
        eventMonitors.forEach(NSEvent.removeMonitor)
        eventMonitors = []
        for (center, observer) in observers { center.removeObserver(observer) }
        observers = []
    }
}
#endif
