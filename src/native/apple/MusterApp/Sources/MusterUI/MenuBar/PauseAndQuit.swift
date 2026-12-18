// Pause Sharing and Quit (archived ADR 0437 §8, archived ADR 0436 §8): send
// DeskIntent.pause_for_quit with a fresh id and quit when DeskView echoes
// that id in `paused_for_quit`, which app-core sets only after musterd
// answers the set_enabled(false) it sent. With no echo after 2 s, log a
// warning and quit anyway: the person asked to quit. Any other push, even
// one with sharing off, is not the answer.
#if os(macOS)
import AppKit
import Foundation

@MainActor
public final class PauseAndQuit {
    /// How long the quit waits for the echo.
    public static let timeout: TimeInterval = 2

    /// What the quit asks of the app; tests replace it.
    struct Host {
        /// Sends DeskIntent.pause_for_quit(id).
        var send: @MainActor (UInt64) -> Void
        var terminate: @MainActor () -> Void
        var warn: @MainActor (String) -> Void
        /// Runs the closure after the delay, on the main actor.
        var after: @MainActor (TimeInterval, @escaping @MainActor () -> Void) -> Void
        var newID: @MainActor () -> UInt64

        static func app(send: @escaping @MainActor (UInt64) -> Void) -> Host {
            Host(send: send,
                 terminate: { NSApp.terminate(nil) },
                 warn: { NSLog("muster: %@", $0) },
                 after: { delay, run in
                     DispatchQueue.main.asyncAfter(deadline: .now() + delay) { MainActor.assumeIsolated { run() } }
                 },
                 newID: { UInt64.random(in: 1...UInt64.max) })
        }
    }

    private let host: Host
    /// The id sent and not yet echoed.
    public private(set) var waiting: UInt64?
    /// The app was asked to terminate.
    public private(set) var finished = false

    init(host: Host) {
        self.host = host
    }

    /// Sends the pause with a fresh id and starts the 2 s bound. A second
    /// press while one waits does nothing.
    public func start() {
        guard waiting == nil, !finished else { return }
        let id = host.newID()
        waiting = id
        host.send(id)
        host.after(Self.timeout) { [weak self] in self?.timedOut(id) }
    }

    /// Every DeskView push: quits when it echoes the id this sent.
    public func observe(pausedForQuit: UInt64) {
        guard let waiting, pausedForQuit == waiting else { return }
        finish()
    }

    /// Quit Muster without pausing: musterd and sharing keep running
    /// (menu-bar-ui §4.12).
    public func quitNow() {
        guard !finished else { return }
        finish()
    }

    private func timedOut(_ id: UInt64) {
        guard waiting == id, !finished else { return }
        host.warn("Pause Sharing and Quit had no answer from musterd in \(Int(Self.timeout)) s; quitting anyway")
        finish()
    }

    private func finish() {
        waiting = nil
        finished = true
        host.terminate()
    }
}
#endif
