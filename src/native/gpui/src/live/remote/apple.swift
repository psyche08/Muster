import AppKit
import AVFoundation
import Combine

enum PointerKind: Int32 { case move, primary, secondary, scroll, dragStart, dragMove, dragEnd }
typealias InputCallback = @convention(c) (UnsafeMutableRawPointer, Int32, UInt32, UInt32, Int32) -> Void

// One decoder per socket connection. Session numbers come from AppCore's
// increasing revision counter. A slow final callback cannot replace a new stream.
final class Decoder {
    let video = RemoteVideo()
    private let lock = NSLock()
    private var latest: UInt64 = 0
    private var ended = false

    func submit(_ session: UInt64, _ bytes: Data) {
        lock.lock()
        defer { lock.unlock() }
        guard session > latest || (session == latest && !ended) else { return }
        latest = session
        ended = bytes.isEmpty
        video.submit(session: session, bytes: bytes)
    }
}

@_cdecl("muster_gpui_video_new")
func videoNew() -> UnsafeMutableRawPointer {
    Unmanaged.passRetained(Decoder()).toOpaque()
}

@_cdecl("muster_gpui_video_submit")
func videoSubmit(_ ptr: UnsafeMutableRawPointer, _ session: UInt64, _ data: UnsafePointer<UInt8>, _ count: Int) {
    autoreleasepool {
        Unmanaged<Decoder>.fromOpaque(ptr).takeUnretainedValue()
            .submit(session, count == 0 ? Data() : Data(bytes: data, count: count))
    }
}

@_cdecl("muster_gpui_video_free")
func videoFree(_ ptr: UnsafeMutableRawPointer) {
    Unmanaged<Decoder>.fromOpaque(ptr).release()
}

/// GPUI owns the surrounding controls. Cocoa owns only the fitted image
/// rectangle, so letterboxing and toolbar clicks cannot become remote input.
@MainActor
final class Mount {
    let decoder: Decoder
    let session: UInt64
    let host = NSView()
    let input = MacRemoteSurface()
    private var observation: AnyCancellable?
    private var video: RemoteVideo.Surface?
    private weak var parent: NSView?
    private var rect = CGRect.zero
    private var mouse = false
    private var keyboard = false
    private var drag: (UInt32, UInt32)?
    private var lastMove: TimeInterval = 0
    private var send: ((Int32, UInt32, UInt32, Int32) -> Void)?

    init(_ decoder: Decoder, _ session: UInt64, _ context: UnsafeMutableRawPointer, _ callback: @escaping InputCallback) {
        self.decoder = decoder
        self.session = session
        send = { callback(context, $0, $1, $2, $3) }
        host.wantsLayer = true
        input.captureChanged = { [weak self] captured in
            if !captured, let self, !self.input.captured { self.endDrag() }
        }
        observation = decoder.video.$surface.sink { [weak self] surface in
            guard let self else { return }
            if self.video?.layer !== surface?.layer { self.detach() }
            self.video = surface?.session == session ? surface : nil
            self.layout()
        }
    }

    func place(_ view: NSView, _ bounds: CGRect, _ mouse: Bool, _ keyboard: Bool) {
        var target = bounds
        if !view.isFlipped { target.origin.y = view.bounds.height - bounds.maxY }
        guard parent !== view || rect != target || self.mouse != mouse || self.keyboard != keyboard else { return }
        if parent !== view { detach() }
        parent = view
        rect = target
        self.mouse = mouse
        self.keyboard = keyboard
        layout()
    }

    private func layout() {
        guard let parent, let video, rect.width > 1, rect.height > 1 else { detach(); return }
        let frame = AVMakeRect(aspectRatio: video.size, insideRect: rect)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        host.frame = frame
        if host.superview !== parent { parent.addSubview(host) }
        if video.layer.superlayer !== host.layer { host.layer?.addSublayer(video.layer) }
        video.layer.frame = host.bounds
        if !mouse { endDrag() }
        if !keyboard { input.endCapture(); input.stroke = nil }
        guard mouse || keyboard else { input.removeFromSuperview(); return }
        input.frame = frame
        if input.superview !== parent { parent.addSubview(input) }
        if mouse {
            input.action = { [weak self] kind, point, lines in self?.pointer(kind, point, lines) }
        } else {
            input.action = nil
        }
        if keyboard && input.stroke == nil {
            input.stroke = { [weak self] code, down, modifiers in self?.send?(7, code, down ? 1 : 0, Int32(modifiers)) }
        }
    }

    private func pointer(_ kind: PointerKind, _ point: CGPoint, _ lines: Int32) {
        let size = input.bounds.size
        guard mouse, size.width > 1, size.height > 1 else { return }
        if kind == .dragMove || kind == .move {
            let now = ProcessInfo.processInfo.systemUptime
            guard now - lastMove >= 0.05 else { return }
            lastMove = now
        }
        let x = UInt32(min(1, max(0, point.x / (size.width - 1))) * 65535)
        let y = UInt32(min(1, max(0, point.y / (size.height - 1))) * 65535)
        if kind == .dragStart { drag = (x, y) }
        if kind == .dragMove || kind == .dragEnd {
            guard drag != nil else { return }
            drag = kind == .dragEnd ? nil : (x, y)
        }
        send?(kind.rawValue, x, y, lines)
    }

    private func endDrag() {
        if let (x, y) = drag { send?(PointerKind.dragEnd.rawValue, x, y, 0) }
        drag = nil
    }

    private func detach() {
        endDrag()
        input.endCapture()
        input.stroke = nil
        input.action = nil
        input.removeFromSuperview()
        video?.layer.removeFromSuperlayer()
        host.removeFromSuperview()
    }

    func close() {
        observation?.cancel()
        observation = nil
        detach()
        send = nil
        input.captureChanged = nil
        parent = nil
    }
}

@MainActor @_cdecl("muster_gpui_surface_new")
func surfaceNew(_ ptr: UnsafeMutableRawPointer, _ session: UInt64, _ context: UnsafeMutableRawPointer,
                _ callback: @escaping InputCallback) -> UnsafeMutableRawPointer {
    let decoder = Unmanaged<Decoder>.fromOpaque(ptr).takeUnretainedValue()
    return Unmanaged.passRetained(Mount(decoder, session, context, callback)).toOpaque()
}

@MainActor @_cdecl("muster_gpui_surface_place")
func surfacePlace(_ ptr: UnsafeMutableRawPointer, _ parent: UnsafeMutableRawPointer, _ x: Double, _ y: Double,
                  _ width: Double, _ height: Double, _ mouse: Bool, _ keyboard: Bool) {
    let view = Unmanaged<NSView>.fromOpaque(parent).takeUnretainedValue()
    Unmanaged<Mount>.fromOpaque(ptr).takeUnretainedValue().place(
        view, CGRect(x: x, y: y, width: width, height: height), mouse, keyboard)
}

@MainActor @_cdecl("muster_gpui_surface_free")
func surfaceFree(_ ptr: UnsafeMutableRawPointer) {
    Unmanaged<Mount>.fromOpaque(ptr).takeRetainedValue().close()
}
