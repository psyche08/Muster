#if os(macOS)
import AppKit
#if !MUSTER_GPUI
import MusterCore
#endif

/// The video surface of a controlling session. While it holds capture,
/// every key transition goes to the host and the pointer stays on the
/// surface; Control+Option+Shift+X is the only key that releases it.
class MacRemoteSurface: NSView {
    enum KeyPhase { case down, up, flags }

    var action: ((PointerKind, CGPoint, Int32) -> Void)?
    var captureChanged: ((Bool) -> Void)?
    var stroke: ((UInt32, Bool, UInt32) -> Void)? {
        didSet {
            if stroke == nil {
                wantsCapture = false
                endCapture(sendReleases: false)
                if let window, window.firstResponder === self { window.makeFirstResponder(nil) }
            } else if oldValue == nil {
                // A controlling session starts captured.
                wantsCapture = true
                capture()
            }
        }
    }
    private(set) var captured = false
    private var wantsCapture = false
    private var held = Set<UInt16>()
    private var monitor: Any?
    private var tap: CFMachPort?
    private var tapSource: CFRunLoopSource?
    private var observers: [NSObjectProtocol] = []

    deinit {
        // The tap holds an unretained pointer to this view.
        if let tap { CFMachPortInvalidate(tap) }
    }

    override var acceptsFirstResponder: Bool { stroke != nil }

    // Deliver the click that reactivates the viewer to the remote surface.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { action != nil }
    override var isFlipped: Bool { true }

    // MARK: Capture

    /// Take the keyboard and pointer when this window can receive them.
    func capture() {
        guard !captured, stroke != nil, let window, window.isKeyWindow, NSApp.isActive else { return }
        beginCapture(systemKeys: true)
    }

    /// `systemKeys` adds a session event tap, which needs the Accessibility
    /// permission; without it the shortcuts macOS reserves stay local.
    func beginCapture(systemKeys: Bool) {
        guard !captured, stroke != nil else { return }
        captured = true
        wantsCapture = false
        window?.makeFirstResponder(self)
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp, .flagsChanged]) { [weak self] event in
            guard let self, self.captured, event.window === self.window else { return event }
            let phase: KeyPhase = event.type == .keyDown ? .down : event.type == .keyUp ? .up : .flags
            return self.key(event.keyCode, phase, flags: event.modifierFlags.rawValue) ? nil : event
        }
        if systemKeys { installTap() }
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: NSWindow.didResignKeyNotification, object: window, queue: .main) { [weak self] _ in
                self?.endCapture()
            },
            center.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
                self?.endCapture()
            },
        ]
        confinePointer()
        notifyCapture(true)
    }

    /// Release the keyboard and pointer. Keys still down are released on
    /// the host first, unless the session is already gone.
    func endCapture(sendReleases: Bool = true) {
        guard captured else { return }
        captured = false
        if sendReleases, let stroke {
            for code in held.sorted() {
                guard let key = RemoteKeys.virtualKey(macKeyCode: code) else { continue }
                stroke(key, false, 0)
            }
        }
        held.removeAll()
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        removeTap()
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        notifyCapture(false)
    }

    private func notifyCapture(_ value: Bool) {
        guard let captureChanged else { return }
        // Capture can change inside a SwiftUI update; publish it afterwards.
        DispatchQueue.main.async { captureChanged(value) }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {
            endCapture()
        } else if wantsCapture {
            capture()
        }
    }

    // MARK: Keys

    /// One key transition while captured. Returns whether it was consumed;
    /// an unconsumed event continues to the viewer's own Mac.
    @discardableResult
    func key(_ code: UInt16, _ phase: KeyPhase, flags: UInt) -> Bool {
        guard captured, let stroke else { return false }
        if RemoteKeys.isForceQuit(keyCode: code, flags: flags) { return false }
        if phase == .down, RemoteKeys.isReleaseChord(keyCode: code, flags: flags) {
            endCapture()
            return true
        }
        // Fn and media keys have no remote counterpart; they are swallowed
        // so that capture never leaks a key to the local application.
        guard let key = RemoteKeys.virtualKey(macKeyCode: code) else { return true }
        let modifiers = RemoteKeys.modifiers(flags: flags)
        func send(_ down: Bool) {
            stroke(key, down, modifiers)
        }
        switch phase {
        case .down:
            held.insert(code)
            send(true)
        case .up:
            // A key pressed before capture began was never sent down.
            if held.remove(code) != nil { send(false) }
        case .flags:
            if code == 57 {
                // Caps Lock reports each toggle as one change.
                send(true)
                send(false)
            } else if let flag = RemoteKeys.modifierFlag(keyCode: code) {
                if held.contains(code) {
                    held.remove(code)
                    send(false)
                } else if flags & flag != 0 {
                    held.insert(code)
                    send(true)
                }
            }
        }
        return true
    }

    private func installTap() {
        guard tap == nil, AXIsProcessTrusted() else { return }
        let mask = CGEventMask(1 << CGEventType.keyDown.rawValue | 1 << CGEventType.keyUp.rawValue
            | 1 << CGEventType.flagsChanged.rawValue)
        guard let port = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
                                           eventsOfInterest: mask, callback: remoteKeyTap,
                                           userInfo: Unmanaged.passUnretained(self).toOpaque()) else { return }
        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: port, enable: true)
        tap = port
        tapSource = source
    }

    private func removeTap() {
        if let tap { CGEvent.tapEnable(tap: tap, enable: false); CFMachPortInvalidate(tap) }
        if let tapSource { CFRunLoopRemoveSource(CFRunLoopGetMain(), tapSource, .commonModes) }
        tap = nil
        tapSource = nil
    }

    /// A session-level event, seen before macOS acts on its own shortcuts.
    fileprivate func tapped(_ type: CGEventType, _ event: CGEvent) -> Bool {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            return false
        }
        guard captured, NSApp.isActive, window?.isKeyWindow == true else { return false }
        let phase: KeyPhase
        switch type {
        case .keyDown: phase = .down
        case .keyUp: phase = .up
        case .flagsChanged: phase = .flags
        default: return false
        }
        let code = UInt16(truncatingIfNeeded: event.getIntegerValueField(.keyboardEventKeycode))
        return key(code, phase, flags: UInt(event.flags.rawValue))
    }

    // MARK: Pointer

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                                       owner: self, userInfo: nil))
    }

    /// Keep the pointer on the surface while input is captured.
    private func confinePointer() {
        guard captured, let window, bounds.width > 2, bounds.height > 2,
              let primary = NSScreen.screens.first else { return }
        let location = convert(window.mouseLocationOutsideOfEventStream, from: nil)
        let inside = bounds.insetBy(dx: 1, dy: 1)
        guard !inside.contains(location) else { return }
        let clamped = CGPoint(x: min(max(location.x, inside.minX), inside.maxX),
                              y: min(max(location.y, inside.minY), inside.maxY))
        let onScreen = window.convertPoint(toScreen: convert(clamped, to: nil))
        // Quartz global coordinates start at the top-left of the primary display.
        CGWarpMouseCursorPosition(CGPoint(x: onScreen.x, y: primary.frame.maxY - onScreen.y))
        CGAssociateMouseAndMouseCursorPosition(1)
    }

    func send(_ kind: PointerKind, _ e: NSEvent, _ lines: Int32 = 0) {
        action?(kind, convert(e.locationInWindow, from: nil), lines)
    }
    override func mouseExited(with e: NSEvent) { confinePointer() }
    override func mouseMoved(with e: NSEvent) { send(.move,e) }
    override func mouseDown(with e: NSEvent) {
        capture()
        send(.dragStart,e)
    }
    override func mouseDragged(with e: NSEvent) { send(.dragMove,e) }
    override func mouseUp(with e: NSEvent) {
        send(.dragEnd,e)
        confinePointer()
    }
    override func rightMouseDown(with e: NSEvent) { send(.secondary,e) }
    override func scrollWheel(with e: NSEvent) {
        let delta = e.scrollingDeltaY
        if delta != 0 { send(.scroll,e,delta > 0 ? 1 : -1) }
    }
}

private func remoteKeyTap(proxy: CGEventTapProxy, type: CGEventType, event: CGEvent,
                          refcon: UnsafeMutableRawPointer?) -> Unmanaged<CGEvent>? {
    guard let refcon else { return Unmanaged.passUnretained(event) }
    let surface = Unmanaged<MacRemoteSurface>.fromOpaque(refcon).takeUnretainedValue()
    return surface.tapped(type, event) ? nil : Unmanaged.passUnretained(event)
}
#endif
