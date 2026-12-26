// AX backend fixture: one AppKit window whose controls append what happened
// to a JSON-lines file, so a case is judged by what the app received and not
// by what Accessibility reads back. It never activates itself.
import AppKit

let log = FileHandle(forWritingAtPath: ProcessInfo.processInfo.environment["AX_FIXTURE_LOG"]!)!
let rows = Int(ProcessInfo.processInfo.environment["AX_FIXTURE_ROWS"] ?? "") ?? 40

/// A menu button whose closed menu is in the tree, as AppKit exposes some.
/// Reading a closed `NSMenu`'s children makes the app fill the menu, on its
/// main thread; this counts such reads.
final class ClosedMenu: NSAccessibilityElement {
  static var reads = 0
  override func accessibilityRole() -> NSAccessibility.Role? { .menu }
  override func accessibilityFrame() -> NSRect { .zero }
  override func accessibilityChildren() -> [Any]? {
    ClosedMenu.reads += 1
    return []
  }
}

final class MenuButton: NSView {
  let menuElement = ClosedMenu()
  override var intrinsicContentSize: NSSize { NSSize(width: 80, height: 20) }
  override func isAccessibilityElement() -> Bool { true }
  override func accessibilityRole() -> NSAccessibility.Role? { .menuButton }
  override func accessibilityLabel() -> String? { "More" }
  override func accessibilityChildren() -> [Any]? {
    menuElement.setAccessibilityParent(self)
    return [menuElement]
  }
}

/// Takes over a second to list its children, once after each arming.
final class SlowView: NSView {
  var armed = false
  override var intrinsicContentSize: NSSize { NSSize(width: 80, height: 20) }
  override func isAccessibilityElement() -> Bool { true }
  override func accessibilityRole() -> NSAccessibility.Role? { .group }
  override func accessibilityLabel() -> String? { "Slow" }
  override func accessibilityChildren() -> [Any]? {
    if armed {
      armed = false
      usleep(1_150_000)
    }
    return []
  }
}

/// A text field that takes a written value only after 1.8 s, longer than a
/// backend waits, and counts the writes.
final class SlowField: NSView {
  var text = "", writes = 0
  override var intrinsicContentSize: NSSize { NSSize(width: 80, height: 20) }
  override func isAccessibilityElement() -> Bool { true }
  override func accessibilityRole() -> NSAccessibility.Role? { .textField }
  override func accessibilityLabel() -> String? { "Slow field" }
  override func accessibilityValue() -> Any? { text }
  override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
    selector == #selector(setAccessibilityValue(_:))
      || super.isAccessibilitySelectorAllowed(selector)
  }
  override func setAccessibilityValue(_ value: Any?) {
    usleep(1_800_000)
    writes += 1
    text = value as? String ?? ""
  }
}

final class Fixture: NSObject, NSApplicationDelegate, NSTextFieldDelegate, NSTextViewDelegate {
  var window: NSWindow!
  let name = NSTextField(), notes = NSTextView(), secret = NSSecureTextField()
  let count = NSTextField(labelWithString: "0")
  let check = NSButton(checkboxWithTitle: "Subscribe", target: nil, action: nil)
  let slider = NSSlider(value: 10, minValue: 0, maxValue: 100, target: nil, action: nil)
  let color = NSPopUpButton()
  var replace: NSButton!
  let slow = SlowView(), slowField = SlowField()
  var clicks = 0, sequence = 0

  func report(_ kind: String, _ target: String, _ extra: [String: Any] = [:]) {
    sequence += 1
    var focus = ""
    if let editor = window.firstResponder as? NSTextView {
      focus = editor === notes ? "notes" : (editor.delegate as? NSView)?.identifier?.rawValue ?? ""
    }
    let state: [String: Any] = [
      "count": clicks, "name": name.stringValue, "notes": notes.string,
      "secret": secret.stringValue, "check": check.state == .on,
      "slider": slider.doubleValue, "color": color.titleOfSelectedItem ?? "",
      "menuReads": ClosedMenu.reads, "slowWrites": slowField.writes, "slowText": slowField.text,
      "focus": focus, "hasFocus": window.isKeyWindow,
      "active": NSApp.isActive,
    ]
    var event: [String: Any] = ["sequence": sequence, "kind": kind, "target": target, "state": state]
    event.merge(extra) { _, new in new }
    log.seekToEndOfFile()
    log.write(try! JSONSerialization.data(withJSONObject: event) + Data("\n".utf8))
  }

  func button(_ title: String, _ action: Selector) -> NSButton {
    NSButton(title: title, target: self, action: action)
  }

  func applicationDidFinishLaunching(_: Notification) {
    window = NSWindow(
      contentRect: NSRect(x: 80, y: 80, width: 620, height: 640),
      styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
    window.title = "AX native fixture"
    let stack = NSStackView()
    stack.orientation = .vertical
    stack.alignment = .leading
    name.placeholderString = "Your name"
    for (view, id) in [(name as NSView, "name"), (notes, "notes"), (secret, "secret"),
      (count, "count"), (check, "check"), (slider, "slider"), (color, "color")]
    {
      view.identifier = NSUserInterfaceItemIdentifier(id)
      view.setAccessibilityIdentifier(id)
    }
    name.delegate = self
    notes.delegate = self
    secret.delegate = self
    secret.stringValue = "hunter2-fixture"
    check.target = self
    check.action = #selector(checked)
    slider.target = self
    slider.action = #selector(slid)
    color.addItems(withTitles: ["Red", "Green", "Blue"])
    color.target = self
    color.action = #selector(picked)
    let disabled = button("Disabled", #selector(increment))
    disabled.isEnabled = false
    replace = button("Replace", #selector(replaced))
    let scroll = NSScrollView()
    notes.isVerticallyResizable = true
    notes.autoresizingMask = [.width]
    notes.frame = NSRect(x: 0, y: 0, width: 400, height: 60)
    scroll.documentView = notes
    let list = NSStackView()
    list.orientation = .vertical
    list.alignment = .leading
    for i in 0..<rows {
      let row = NSStackView(views: [
        NSTextField(labelWithString: "Row \(i)"), button("Open \(i)", #selector(opened)),
      ])
      list.addArrangedSubview(row)
    }
    let listScroll = NSScrollView()
    listScroll.hasVerticalScroller = true
    list.frame = NSRect(origin: .zero, size: list.fittingSize)
    listScroll.documentView = list
    for view in [button("Increment", #selector(increment)), count, disabled, replace!, check, name,
      secret, scroll, slider, color, MenuButton(), button("Make slow", #selector(armed)), slow,
      slowField, listScroll]
    {
      stack.addArrangedSubview(view)
    }
    for view in [name, secret, scroll, listScroll] as [NSView] {
      view.widthAnchor.constraint(equalToConstant: 420).isActive = true
    }
    scroll.heightAnchor.constraint(equalToConstant: 60).isActive = true
    listScroll.heightAnchor.constraint(equalToConstant: 160).isActive = true
    stack.edgeInsets = NSEdgeInsets(top: 12, left: 12, bottom: 12, right: 12)
    window.contentView = stack
    // Behind every other window, without activating.
    window.orderBack(nil)
    NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [self] event in
      report("keydown", "window", ["keyCode": Int(event.keyCode)])
      return event
    }
    report("ready", "window", ["pid": Int(ProcessInfo.processInfo.processIdentifier)])
    // Focus and value changes that call no delegate in a background window.
    Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [self] _ in
      report("state", "window")
    }
  }

  @objc func increment() {
    clicks += 1
    count.stringValue = String(clicks)
    report("click", "increment")
  }
  @objc func opened(_ sender: NSButton) { report("click", sender.title) }
  @objc func checked() { report("change", "check") }
  @objc func slid() { report("change", "slider") }
  @objc func picked() { report("change", "color") }
  @objc func armed() {
    slow.armed = true
    report("click", "slow")
  }
  /// Another control takes its place: a kept reference must not reach it.
  @objc func replaced() {
    let stack = window.contentView as! NSStackView
    let index = stack.arrangedSubviews.firstIndex(of: replace)!
    let next = button("Replaced", #selector(pressedReplacement))
    replace.removeFromSuperview()
    stack.insertArrangedSubview(next, at: index)
    replace = next
    report("click", "replace")
  }
  @objc func pressedReplacement() { report("click", "replaced") }
  func controlTextDidChange(_ note: Notification) {
    report("input", (note.object as? NSView)?.identifier?.rawValue ?? "")
  }
  func controlTextDidBeginEditing(_ note: Notification) {
    report("focus", (note.object as? NSView)?.identifier?.rawValue ?? "")
  }
  func textDidChange(_: Notification) { report("input", "notes") }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let fixture = Fixture()
app.delegate = fixture
app.run()
