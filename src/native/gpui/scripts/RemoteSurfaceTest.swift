// Run with the four Swift sources listed in build.rs. The fixture is one
// synthetic Annex B keyframe. No host, system event tap or live input.
import AppKit
import AVFoundation

private final class Recorded {
    var events: [[Int]] = []
}

@main
struct RemoteSurfaceTest {
    @MainActor
    static func main() throws {
        _ = NSApplication.shared
        let bytes = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))
        let decoder = videoNew()
        defer { videoFree(decoder) }
        let recorded = Recorded()
        let parent = NSView(frame: CGRect(x: 0, y: 0, width: 900, height: 720))
        let ptr = surfaceNew(decoder, 5, Unmanaged.passUnretained(recorded).toOpaque()) { ptr, kind, x, y, d in
            Unmanaged<Recorded>.fromOpaque(ptr).takeUnretainedValue().events.append([Int(kind), Int(x), Int(y), Int(d)])
        }
        let mount = Unmanaged<Mount>.fromOpaque(ptr).takeUnretainedValue()
        func place(mouse: Bool, keyboard: Bool) {
            surfacePlace(ptr, Unmanaged.passUnretained(parent).toOpaque(), 20, 30, 800, 600, mouse, keyboard)
        }
        func submit(_ session: UInt64, end: Bool = false) {
            bytes.withUnsafeBytes { data in
                videoSubmit(decoder, session, data.bindMemory(to: UInt8.self).baseAddress!, end ? 0 : bytes.count)
            }
        }
        func wait(_ ready: () -> Bool) {
            let deadline = Date().addingTimeInterval(4)
            while !ready() && Date() < deadline { RunLoop.main.run(until: Date().addingTimeInterval(0.01)) }
            precondition(ready())
        }
        place(mouse: false, keyboard: false)
        submit(4)
        wait { mount.decoder.video.surface?.session == 4 }
        precondition(parent.subviews.isEmpty)
        submit(5)
        wait { mount.host.superview === parent && mount.decoder.video.surface?.layer.isReadyForDisplay == true }
        precondition(mount.host.frame == CGRect(x: 20, y: 165, width: 800, height: 450))
        precondition(mount.input.superview == nil)
        place(mouse: true, keyboard: true)
        precondition(mount.input.frame == mount.host.frame && !mount.input.captured)
        mount.input.beginCapture(systemKeys: false)
        mount.input.key(0, .down, flags: 0)
        mount.input.action?(.dragStart, CGPoint(x: 799, y: 449), 0)
        place(mouse: false, keyboard: false)
        precondition(recorded.events == [[7, 65, 1, 0], [4, 65535, 65535, 0], [6, 65535, 65535, 0], [7, 65, 0, 0]])
        precondition(!mount.input.captured && mount.input.superview == nil)
        submit(4, end: true)
        precondition(mount.host.superview === parent)
        submit(5, end: true)
        submit(5)
        wait { parent.subviews.isEmpty }
        surfaceFree(ptr)
        submit(6)
        wait { mount.decoder.video.surface?.session == 6 }
        precondition(parent.subviews.isEmpty && recorded.events.count == 4)
        print("Decoded frame ready, aspect fit, input release, stale sessions and teardown passed")
    }
}
