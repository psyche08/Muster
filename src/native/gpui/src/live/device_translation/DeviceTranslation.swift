// The native window supplies the lifetime for Translation's language pack
// sheet. Rust provides prose segments only and owns presentation and sending.
import AppKit
import SwiftUI
import Translation

typealias TranslationReply = @convention(c) (UnsafeMutableRawPointer, UnsafeRawPointer?, Int) -> Void

@_cdecl("muster_gpui_translation_available")
func translationAvailable() -> Bool {
    if #available(macOS 15, *) { return true }
    return false
}

@available(macOS 15, *)
@MainActor
private final class TranslationJob {
    weak var view: NSView?
    var completion: ((Data?) -> Void)?
    private var started = false

    func cancel() {
        completion = nil
        view?.removeFromSuperview()
    }

    func run(_ session: TranslationSession, _ segments: [String]) async {
        guard !started, completion != nil else { return }
        started = true
        var bytes: Data?
        defer {
            let notify = completion
            completion = nil
            notify?(bytes)
        }
        do {
            let batch = segments.enumerated().map {
                TranslationSession.Request(sourceText: $0.element, clientIdentifier: String($0.offset))
            }
            let responses = try await session.translations(from: batch)
            try Task.checkCancellation()
            guard completion != nil, responses.count == batch.count else { return }
            var ordered = Array<String?>(repeating: nil, count: batch.count)
            for response in responses {
                guard let key = response.clientIdentifier, let index = Int(key),
                      segments.indices.contains(index), ordered[index] == nil,
                      response.sourceText == segments[index] else { return }
                ordered[index] = response.targetText
            }
            bytes = try JSONEncoder().encode(ordered)
        } catch {
            // No logging of source, translation or platform error payloads.
        }
    }
}

@available(macOS 15, *)
private struct TaskView: View {
    let job: TranslationJob
    let toEnglish: Bool
    let segments: [String]

    var body: some View {
        let english = Locale.Language(identifier: "en")
        let chinese = Locale.Language(identifier: "zh-Hans")
        Color.clear
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .translationTask(source: toEnglish ? chinese : english, target: toEnglish ? english : chinese) {
                await job.run($0, segments)
            }
    }
}

@_cdecl("muster_gpui_translation_start")
@MainActor
func translationStart(_ parent: UnsafeMutableRawPointer, _ toEnglish: Bool,
                      _ source: UnsafeRawPointer, _ size: Int,
                      _ context: UnsafeMutableRawPointer, _ reply: @escaping TranslationReply) -> UnsafeMutableRawPointer? {
    guard #available(macOS 15, *), size > 0,
          let segments = try? JSONDecoder().decode([String].self, from: Data(bytes: source, count: size)),
          !segments.isEmpty else { return nil }
    let root = Unmanaged<NSView>.fromOpaque(parent).takeUnretainedValue()
    guard root.window != nil else { return nil }
    let job = TranslationJob()
    job.completion = { bytes in
        guard let bytes else { return reply(context, nil, 0) }
        bytes.withUnsafeBytes { reply(context, $0.baseAddress, $0.count) }
    }
    let view = NSHostingView(rootView: TaskView(job: job, toEnglish: toEnglish, segments: segments))
    view.sizingOptions = []
    view.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
    job.view = view
    root.addSubview(view, positioned: .below, relativeTo: nil)
    return Unmanaged.passRetained(job).toOpaque()
}

// Synchronous on the same main actor as the completion. No callbacks after free.
@_cdecl("muster_gpui_translation_free")
@MainActor
func translationFree(_ pointer: UnsafeMutableRawPointer) {
    if #available(macOS 15, *) {
        Unmanaged<TranslationJob>.fromOpaque(pointer).takeRetainedValue().cancel()
    }
}
