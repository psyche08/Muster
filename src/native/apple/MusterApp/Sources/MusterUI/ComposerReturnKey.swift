#if os(macOS)
import AppKit
import SwiftUI

/// Native key adaptation only; the ordinary send callback owns submission.
struct ComposerReturnKey: ViewModifier {
    let send: () -> Void

    func body(content: Content) -> some View {
        content.onKeyPress(.return, phases: .down) { press in
            guard let editor = (NSApp.currentEvent?.window ?? NSApp.keyWindow)?.firstResponder as? NSTextView else { return .ignored }
            return Self.handle(press.modifiers, editor: editor, send: send)
        }
    }

    @MainActor
    static func handle(_ modifiers: EventModifiers, editor: NSTextView, send: () -> Void) -> KeyPress.Result {
        // Return may be accepting an IME candidate rather than submitting text.
        guard !editor.hasMarkedText() else { return .ignored }
        let editingModifiers = modifiers.intersection([.shift, .command, .control, .option])
        if editingModifiers == .shift {
            editor.insertNewlineIgnoringFieldEditor(nil)
            return .handled
        }
        if editingModifiers.isEmpty {
            send()
            return .handled
        }
        return .ignored
    }
}

/// AppKit can consume key equivalents before a multiline SwiftUI field
/// receives onPasteCommand. Listen only in the owning, active window.
struct ConversationKeys: NSViewRepresentable {
    enum Target {
        case composer(focused: Bool, paste: ((Data) -> Void)?)
        case catalog
        case transcript
    }
    let target: Target
    func makeNSView(context: Context) -> Monitor { Monitor() }
    func updateNSView(_ view: Monitor, context: Context) { view.target = target }
    static func dismantleNSView(_ view: Monitor, coordinator: ()) { view.stop() }

    final class Monitor: NSView {
        var target: Target = .catalog
        private var token: Any?
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            stop()
            guard window != nil else { return }
            token = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                self?.consume(event) == true ? nil : event
            }
        }
        func stop() {
            if let token { NSEvent.removeMonitor(token) }
            token = nil
        }

        private func consume(_ event: NSEvent) -> Bool {
            guard let window, window.isKeyWindow, event.window === window,
                  window.attachedSheet == nil, !isHiddenOrHasHiddenAncestor else { return false }
            let flags = event.modifierFlags.intersection([.command, .control, .option, .shift])
            let editor = window.firstResponder as? NSTextView
            guard editor?.hasMarkedText() != true else { return false }
            if case let .composer(focused, paste) = target {
                guard focused, let editor, editor.isEditable else { return false }
                if flags == .command, event.charactersIgnoringModifiers?.lowercased() == "v",
                   let paste, let data = ConversationKeys.image(on: .general) {
                    paste(data)
                    return true
                }
                return ConversationKeys.move(event.keyCode, flags: flags, editor: editor)
            }
            guard flags.isEmpty, event.keyCode == 116 || event.keyCode == 121,
                  let scroll = scrollTarget() else { return false }
            let focused = (window.firstResponder as? NSView)?.isDescendant(of: scroll) == true
            let hovered = convert(visibleRect, to: nil).contains(window.mouseLocationOutsideOfEventStream)
            switch target {
            case .catalog:
                guard focused || hovered || window.firstResponder === window else { return false }
            case .transcript:
                guard focused || hovered || editor?.isEditable == true else { return false }
            case .composer: return false
            }
            ConversationKeys.page(scroll, down: event.keyCode == 121)
            return true
        }

        func scrollTarget() -> NSScrollView? {
            guard let root = window?.contentView, !visibleRect.isEmpty else { return nil }
            let center = NSPoint(x: visibleRect.midX, y: visibleRect.midY)
            var hit = root.hitTest(convert(center, to: root.superview))
            while let view = hit {
                if let scroll = view as? NSScrollView {
                    switch target {
                    case .catalog where scroll.documentView is NSTableView: return scroll
                    case .transcript where scroll is MacConversationScrollView: return scroll
                    default: break
                    }
                }
                hit = view.superview
            }
            return nil
        }
    }

    static func page(_ scroll: NSScrollView, down: Bool) {
        let transcript = scroll as? MacConversationScrollView
        let clip = scroll.contentView
        let distance = max(1, clip.bounds.height - 32)
        var target = clip.bounds
        target.origin.y += down ? distance : -distance
        transcript?.wheelInput?(true, false)
        clip.scroll(to: clip.constrainBoundsRect(target).origin)
        scroll.reflectScrolledClipView(clip)
        transcript?.wheelInput?(false, false)
        transcript?.wheelInput?(false, true)
    }

    static func move(_ code: UInt16, flags: NSEvent.ModifierFlags, editor: NSTextView) -> Bool {
        guard code == 115 || code == 119, flags.subtracting([.command, .shift]).isEmpty,
              !editor.hasMarkedText() else { return false }
        switch (code == 115, flags.contains(.command), flags.contains(.shift)) {
        case (true, false, false): editor.moveToBeginningOfLine(nil)
        case (false, false, false): editor.moveToEndOfLine(nil)
        case (true, true, false): editor.moveToBeginningOfDocument(nil)
        case (false, true, false): editor.moveToEndOfDocument(nil)
        case (true, false, true): editor.moveToBeginningOfLineAndModifySelection(nil)
        case (false, false, true): editor.moveToEndOfLineAndModifySelection(nil)
        case (true, true, true): editor.moveToBeginningOfDocumentAndModifySelection(nil)
        case (false, true, true): editor.moveToEndOfDocumentAndModifySelection(nil)
        }
        return true
    }

    static func image(on board: NSPasteboard) -> Data? {
        // Leave file references and multi-item pastes to the normal importer.
        guard board.pasteboardItems?.count == 1, board.availableType(from: [.fileURL]) == nil else { return nil }
        if let png = board.data(forType: .png) { return png }
        guard let image = NSImage(pasteboard: board), let tiff = image.tiffRepresentation,
              let bitmap = NSBitmapImageRep(data: tiff) else { return nil }
        return bitmap.representation(using: .png, properties: [:])
    }
}
#endif
