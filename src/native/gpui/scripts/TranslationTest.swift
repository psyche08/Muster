// Build with src/live/device_translation/DeviceTranslation.swift.
// Uses installed English and Simplified Chinese packs only. No account,
// service, real conversation or language download is needed.
import AppKit
import Translation

private final class Answers {
    var replies: [[String]] = []
}

@main
struct TranslationTest {
    @MainActor
    static func main() throws {
        guard #available(macOS 15, *), translationAvailable() else {
            print("Requires macOS 15 or later")
            exit(77)
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        let english = Locale.Language(identifier: "en")
        let chinese = Locale.Language(identifier: "zh-Hans")
        var installed: Bool?
        Task { @MainActor in
            let service = LanguageAvailability()
            let forward = await service.status(from: english, to: chinese)
            let reverse = await service.status(from: chinese, to: english)
            installed = forward == .installed && reverse == .installed
        }
        func wait(_ condition: () -> Bool) {
            let deadline = Date().addingTimeInterval(45)
            while !condition() && Date() < deadline {
                RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            }
            precondition(condition(), "translation adapter timed out")
        }
        wait { installed != nil }
        guard installed == true else {
            print("Requires both installed language packs")
            exit(77)
        }
        let window = NSWindow(contentRect: NSRect(x: 20, y: 20, width: 120, height: 80),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        let view = window.contentView!
        let parent = Unmanaged.passUnretained(view).toOpaque()
        let initial = view.subviews.count
        let en = Answers(), zh = Answers(), cancelled = Answers()
        func start(_ toEnglish: Bool, _ input: [String], _ answers: Answers) throws -> UnsafeMutableRawPointer {
            let data = try JSONEncoder().encode(input)
            return data.withUnsafeBytes { bytes in
                translationStart(parent, toEnglish, bytes.baseAddress!, bytes.count,
                    Unmanaged.passUnretained(answers).toOpaque()) { context, data, size in
                        guard let data, let text = try? JSONDecoder().decode(
                            [String].self, from: Data(bytes: data, count: size)
                        ) else { fatalError("system translation failed") }
                        Unmanaged<Answers>.fromOpaque(context).takeUnretainedValue().replies.append(text)
                    }!
            }
        }
        let first = try start(true, ["打开文件。", "关闭窗口。"], en)
        let second = try start(false, ["Open the file.", "Close the window."], zh)
        translationFree(try start(false, ["Discard this request."], cancelled))
        wait { !en.replies.isEmpty && !zh.replies.isEmpty }
        translationFree(first)
        translationFree(second)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        precondition(cancelled.replies.isEmpty && view.subviews.count == initial)
        precondition(en.replies.count == 1 && zh.replies.count == 1)
        precondition(en.replies[0].count == 2 && zh.replies[0].count == 2)
        precondition(en.replies[0][0].lowercased().contains("file"))
        precondition(en.replies[0][1].lowercased().contains("window"))
        precondition(zh.replies[0][0].contains("文件") && zh.replies[0][1].contains("窗"))
        print("Apple translation verified both directions, ordered batches, cancellation and view removal")
    }
}
