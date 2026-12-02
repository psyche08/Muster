#if os(macOS) || os(iOS)
import SwiftUI
import AVFoundation
import MusterCore

struct RemoteWorkspaceView: View {
    let core: MusterCore
    let workspace: Muster_App_RemoteWorkspaceView

    @State private var showingSettings = false
    @State private var inputCaptured = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Picker("Device", selection: Binding(get: { workspace.selectedDevice }, set: { device in
                core.send(.openRemote(.with { $0.deviceID = device }))
            })) {
                Text(workspace.devices.isEmpty ? "No paired desktops" : "Select a desktop").tag("")
                ForEach(workspace.devices, id: \.deviceID) { device in
                    Text(device.connected ? device.name : "\(device.name) · offline").tag(device.deviceID)
                }
            }
            .disabled(workspace.sessionOpen || workspace.devices.isEmpty)
            HStack {
                if workspace.sessionOpen {
                    Button("Disconnect", action: disconnect)
                } else {
                    Button("Stream settings") { showingSettings = true }
                    Button("Connect") { send(.viewNative(1)) }.disabled(!workspace.canConnect)
                }
                Text(statusLine).foregroundStyle(.secondary)
            }
            #if os(iOS)
            if workspace.keyboard {
                RemoteKeyboard { input in
                    send(.keyboard(.with { $0.session = workspace.nativeSession; $0.input = input }))
                }.id(workspace.nativeSession)
            }
            #endif
            if workspace.hasTakeover {
                Text("\(workspace.takeover.controller) is using this desktop.")
                Button("Keep current session", action: disconnect)
                Button("Disconnect and connect") { send(.confirmTakeover(workspace.takeover.confirmation)) }
            }
            if workspace.sessionOpen && !workspace.hasTakeover {
                RemoteSurface(video: core.remoteVideo, session: workspace.nativeSession, mouse: workspace.mouse,
                              captured: $inputCaptured,
                              keyboardInput: workspace.keyboard ? { input in
                    send(.keyboard(.with { $0.session = workspace.nativeSession; $0.input = input }))
                } : nil) { kind, x, y, scroll in
                    send(.pointer(.with {
                        $0.session = workspace.nativeSession
                        $0.kind = kind
                        $0.x = x
                        $0.y = y
                        $0.scroll = scroll
                    }))
                }.id(workspace.nativeSession)
            }
            Spacer(minLength: 0)
        }
        .sheet(isPresented: $showingSettings) {
            StreamSettings(draft: workspace.settings) { core.send(.setDesktopStreamSettings($0)) }
        }
        .padding()
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    /// The release chord is on screen for as long as input is captured.
    private var statusLine: String {
        #if os(macOS)
        if workspace.sessionOpen && workspace.keyboard && !workspace.hasTakeover {
            return inputCaptured
                ? "\(workspace.status) · keyboard and mouse captured — press \(RemoteKeys.releaseChordLabel) (Control+Option+Shift+X) to release"
                : "\(workspace.status) · click the desktop to capture the keyboard and mouse"
        }
        #endif
        return workspace.status
    }

    private func disconnect() { core.send(.endDesktopSession(workspace.selectedDevice)) }
    private func send(_ action: Muster_V1_DesktopSessionRequest.OneOf_Action) {
        core.send(.desktopSession(.with { $0.device = workspace.selectedDevice; $0.action = action }))
    }
}

#if os(iOS)
private struct RemoteKeyboard: View {
    let send: (Muster_V1_DesktopKeyboard.OneOf_Input) -> Void
    @State private var editing = false
    @State private var text = ""
    @FocusState private var focused: Bool

    private var canSend: Bool {
        !text.isEmpty && text.utf8.count <= 512 &&
            text.rangeOfCharacter(from: .controlCharacters) == nil
    }

    var body: some View {
        if editing {
            VStack(alignment: .leading) {
                HStack {
                    TextField("Text to type", text: $text)
                        .textFieldStyle(.roundedBorder)
                        .focused($focused)
                        .submitLabel(.send)
                        .onSubmit(sendText)
                    Button("Send", action: sendText).disabled(!canSend)
                }
                HStack {
                    Button("Backspace") { send(.key(.backspace)) }
                    Button("Return") { send(.key(.return)) }
                    Spacer()
                    Button("Done") { text = ""; editing = false }
                }
            }
            .onAppear { focused = true }
        } else {
            Button { editing = true } label: {
                Label("Keyboard", systemImage: "keyboard")
            }
        }
    }

    private func sendText() {
        guard canSend else { return }
        send(.text(text))
        text = ""
        focused = true
    }
}
#endif

private struct StreamSettings: View {
    @State var draft: Muster_V1_DesktopStreamSettings
    let save: (Muster_V1_DesktopStreamSettings) -> Void
    @Environment(\.dismiss) private var dismiss

    init(draft: Muster_V1_DesktopStreamSettings, save: @escaping (Muster_V1_DesktopStreamSettings) -> Void) {
        _draft = State(initialValue: draft)
        self.save = save
    }

    var body: some View {
        NavigationStack {
            Form {
                picker("Longest edge", $draft.longEdge, [640, 1280, 1920, 2560]) { "\($0) px" }
                picker("Frame rate limit", $draft.fps, [5, 10, 15, 30, 60]) { "\($0) fps" }
                picker("Bitrate limit", $draft.bitrateKbps, [0, 1000, 3000, 5000, 10000, 20000, 50000]) {
                    $0 == 0 ? "Unlimited" : "\($0 / 1000) Mbps"
                }
                picker("Stream quality", $draft.jpegQuality, [45, 65, 85]) { "\($0)%" }
                Toggle("Show host cursor", isOn: $draft.showCursor)
            }
            .formStyle(.grouped)
            .navigationTitle("Stream settings")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { save(draft); dismiss() }
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 320)
        #endif
    }

    private func picker(_ title: String, _ selection: Binding<UInt32>, _ options: [UInt32],
                        label: @escaping (UInt32) -> String) -> some View {
        Picker(title, selection: selection) {
            ForEach(options, id: \.self) { value in Text(label(value)).tag(value) }
        }
    }
}

typealias PointerKind = Muster_V1_DesktopPointer.Kind
private typealias RemoteInput = (PointerKind, UInt32, UInt32, Int32) -> Void

private struct RemoteSurface: View {
    @ObservedObject var video: RemoteVideo
    let session: UInt64
    let mouse: Bool
    @Binding var captured: Bool
    let keyboardInput: ((Muster_V1_DesktopKeyboard.OneOf_Input) -> Void)?
    let input: RemoteInput
    @State private var heldPoint: (UInt32, UInt32)?
    @State private var lastMove = Date.distantPast

    var body: some View {
        GeometryReader { geometry in
            ZStack {
                Color.black
                if let surface = video.surface, surface.session == session {
                    #if os(iOS)
                    MobileRemoteViewport(surface: surface, mouse: mouse) { kind, pixel, lines in
                        forward(kind, pixel, surface.size, lines)
                    }
                    #else
                    let scale = min(geometry.size.width / surface.size.width, geometry.size.height / surface.size.height)
                    let size = CGSize(width: surface.size.width * scale, height: surface.size.height * scale)
                    VideoLayerView(layer: surface.layer)
                        .frame(width: size.width, height: size.height)
                        .overlay {
                            if mouse {
                                MacPointer(keyboardInput: keyboardInput, captureChanged: { captured = $0 }) { kind, point, lines in
                                    forward(kind, point, size, lines)
                                }
                            }
                        }
                    #endif
                }
            }
        }
        .onDisappear {
            captured = false
            if let point = heldPoint {
                input(.dragEnd, point.0, point.1, 0)
                heldPoint = nil
            }
        }
    }

    private func forward(_ kind: PointerKind, _ p: CGPoint, _ size: CGSize, _ lines: Int32 = 0) {
        guard size.width > 1, size.height > 1 else { return }
        if kind == .dragMove || kind == .move {
            let now = Date()
            guard now.timeIntervalSince(lastMove) >= 0.05 else { return }
            lastMove = now
        }
        let x = UInt32(min(1, max(0, p.x / (size.width-1))) * 65535)
        let y = UInt32(min(1, max(0, p.y / (size.height-1))) * 65535)
        if kind == .dragStart || kind == .dragMove { heldPoint = (x, y) }
        if kind == .dragEnd {
            guard heldPoint != nil else { return }
            heldPoint = nil
        }
        input(kind, x, y, lines)
    }
}

#if os(macOS)
private struct VideoLayerView: NSViewRepresentable {
    let layer: AVSampleBufferDisplayLayer
    func makeNSView(context: Context) -> NSView { NSView() }
    func updateNSView(_ view: NSView, context: Context) {
        if view.layer !== layer { view.layer = layer; view.wantsLayer = true }
    }
}
struct MacPointer: NSViewRepresentable {
    let keyboardInput: ((Muster_V1_DesktopKeyboard.OneOf_Input) -> Void)?
    var captureChanged: ((Bool) -> Void)?
    let action: (PointerKind, CGPoint, Int32) -> Void
    func makeNSView(context: Context) -> Surface { Surface() }
    func updateNSView(_ view: Surface, context: Context) {
        view.action = action
        view.captureChanged = captureChanged
        view.keyboardInput = keyboardInput
    }
    static func dismantleNSView(_ view: Surface, coordinator: ()) {
        view.keyboardInput = nil
        view.captureChanged = nil
        view.action = nil
    }

    /// The video surface of a controlling session. While it holds capture,
    /// every key transition goes to the host and the pointer stays on the
    /// surface; Control+Option+Shift+X is the only key that releases it.
    final class Surface: NSView {
        enum KeyPhase { case down, up, flags }

        var action: ((PointerKind, CGPoint, Int32) -> Void)?
        var captureChanged: ((Bool) -> Void)?
        var keyboardInput: ((Muster_V1_DesktopKeyboard.OneOf_Input) -> Void)? {
            didSet {
                if keyboardInput == nil {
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

        override var acceptsFirstResponder: Bool { keyboardInput != nil }

        // Deliver the click that reactivates the viewer to the remote surface.
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { action != nil }
        override var isFlipped: Bool { true }

        // MARK: Capture

        /// Take the keyboard and pointer when this window can receive them.
        func capture() {
            guard !captured, keyboardInput != nil, let window, window.isKeyWindow, NSApp.isActive else { return }
            beginCapture(systemKeys: true)
        }

        /// `systemKeys` adds a session event tap, which needs the Accessibility
        /// permission; without it the shortcuts macOS reserves stay local.
        func beginCapture(systemKeys: Bool) {
            guard !captured, keyboardInput != nil else { return }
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
            if sendReleases, let keyboardInput {
                for code in held.sorted() {
                    guard let key = RemoteKeys.virtualKey(macKeyCode: code) else { continue }
                    keyboardInput(.stroke(.with { $0.code = key; $0.down = false }))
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
            guard captured, let keyboardInput else { return false }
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
                keyboardInput(.stroke(.with { $0.code = key; $0.down = down; $0.modifiers = modifiers }))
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
}

private func remoteKeyTap(proxy: CGEventTapProxy, type: CGEventType, event: CGEvent,
                          refcon: UnsafeMutableRawPointer?) -> Unmanaged<CGEvent>? {
    guard let refcon else { return Unmanaged.passUnretained(event) }
    let surface = Unmanaged<MacPointer.Surface>.fromOpaque(refcon).takeUnretainedValue()
    return surface.tapped(type, event) ? nil : Unmanaged.passUnretained(event)
}
#elseif os(iOS)
struct MobileRemoteViewport: UIViewRepresentable {
    let surface: RemoteVideo.Surface
    let mouse: Bool
    let action: (PointerKind, CGPoint, Int32) -> Void

    func makeUIView(context: Context) -> Viewport { Viewport() }
    func updateUIView(_ view: Viewport, context: Context) {
        view.show(surface.layer, pixels: surface.size, mouse: mouse, action: action)
    }

    final class Viewport: UIScrollView {
        private let canvas = TouchCanvas()
        private var videoLayer: AVSampleBufferDisplayLayer?
        private var pixels = CGSize.zero

        override init(frame: CGRect) {
            super.init(frame: frame)
            clipsToBounds = true
            backgroundColor = .black
            contentInsetAdjustmentBehavior = .never
            bounces = false
            delaysContentTouches = false
            showsHorizontalScrollIndicator = false
            showsVerticalScrollIndicator = false
            panGestureRecognizer.minimumNumberOfTouches = 3
            panGestureRecognizer.maximumNumberOfTouches = 3
            addSubview(canvas)
        }
        required init?(coder: NSCoder) { nil }

        func show(_ layer: AVSampleBufferDisplayLayer, pixels newSize: CGSize, mouse: Bool,
                  action: @escaping (PointerKind, CGPoint, Int32) -> Void) {
            if videoLayer !== layer {
                videoLayer?.removeFromSuperlayer()
                canvas.layer.addSublayer(layer)
                videoLayer = layer
                setNeedsLayout()
            }
            if pixels != newSize {
                pixels = newSize
                setNeedsLayout()
            }
            canvas.isUserInteractionEnabled = mouse
            canvas.action = { kind, point, lines in
                action(kind, CGPoint(x: floor(point.x), y: floor(point.y)), lines)
            }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            guard pixels.width > 0, pixels.height > 0 else { return }
            let content = CGSize(width: max(bounds.width, pixels.width), height: max(bounds.height, pixels.height))
            if contentSize != content { contentSize = content }
            let origin = CGPoint(x: (content.width - pixels.width) / 2, y: (content.height - pixels.height) / 2)
            canvas.frame = CGRect(origin: origin, size: pixels)
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            videoLayer?.frame = canvas.bounds
            CATransaction.commit()
        }
    }

    final class TouchCanvas: UIView {
        var action: ((PointerKind, CGPoint, Int32) -> Void)?
        override init(frame: CGRect) {
            super.init(frame: frame)
            let tap = UITapGestureRecognizer(target: self, action: #selector(tap(_:)))
            addGestureRecognizer(tap)
            let secondary = UITapGestureRecognizer(target: self, action: #selector(secondary(_:)))
            secondary.numberOfTouchesRequired = 2
            addGestureRecognizer(secondary)
            let drag = UIPanGestureRecognizer(target: self, action: #selector(drag(_:)))
            drag.maximumNumberOfTouches = 1
            addGestureRecognizer(drag)
            let scroll = UIPanGestureRecognizer(target: self, action: #selector(scroll(_:)))
            scroll.minimumNumberOfTouches = 2
            scroll.maximumNumberOfTouches = 2
            addGestureRecognizer(scroll)
        }
        required init?(coder: NSCoder) { nil }
        @objc func tap(_ g: UITapGestureRecognizer) { action?(.primary, g.location(in: self), 0) }
        @objc func secondary(_ g: UITapGestureRecognizer) { action?(.secondary, g.location(in: self), 0) }
        @objc func drag(_ g: UIPanGestureRecognizer) {
            let point = g.location(in: self)
            switch g.state {
            case .began:
                let delta = g.translation(in: self)
                action?(.dragStart, CGPoint(x: point.x-delta.x, y: point.y-delta.y), 0)
            case .changed: action?(.dragMove, point, 0)
            case .ended, .cancelled, .failed: action?(.dragEnd, point, 0)
            default: break
            }
        }
        @objc func scroll(_ g: UIPanGestureRecognizer) {
            let distance = g.translation(in: self).y
            if abs(distance) >= 12 {
                action?(.scroll, g.location(in: self), distance > 0 ? 1 : -1)
                g.setTranslation(.zero, in: self)
            }
        }
    }
}
#endif
#endif
