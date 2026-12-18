// Terminals: the list, and one session drawn as a grid of styled cells
// (ARCHITECTURE §3.6.3). The shell draws rows and the cursor and forwards
// keys; the core owns the screen state.
#if canImport(SwiftUI)
import MusterCore
import SwiftUI
#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

/// The shared workspace selection presented in the platform navigation bar.
struct WorkspaceSwitcher: View {
    let core: MusterCore
    let vm: ViewModel
    let compactLabel: Bool

    /// The tab the core says the screen belongs to (Home counts as Agents).
    private var selected: Muster_App_Screen {
        [.multica, .terminals, .remote].contains(vm.workspace) ? vm.workspace : .agents
    }

    private var choices: [(screen: Muster_App_Screen, title: LocalizedStringKey)] {
        var items: [(screen: Muster_App_Screen, title: LocalizedStringKey)] = [
            (.agents, "Agents"), (.terminals, "Terminals"), (.remote, "Remote")
        ]
        if vm.multicaWorkspace.visible { items.append((.multica, "Multica")) }
        return items
    }

    var body: some View {
        #if os(iOS)
        let title = choices.first { $0.screen == selected }?.title ?? "Workspace"
        Menu {
            picker.pickerStyle(.inline)
        } label: {
            let icon = Image(systemName: "square.grid.2x2")
            Group {
                if compactLabel {
                    icon
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 5) {
                            Text(title).font(.headline)
                            Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
                        }
                        .fixedSize()
                        icon
                    }
                }
            }
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Rectangle())
        }
        .accessibilityLabel("Switch workspace")
        .accessibilityValue(Text(title))
        .accessibilityIdentifier("workspace-switcher")
        #else
        picker
            .pickerStyle(.segmented)
            .frame(idealWidth: vm.multicaWorkspace.visible ? 320 : 250)
            .accessibilityIdentifier("workspace-switcher")
        #endif
    }

    private var picker: some View {
        Picker("Workspace", selection: Binding(get: { selected }, set: { tab in
            switch tab {
            case .remote: core.send(.openRemote(.init()))
            case .multica: core.navigate(to: .multica)
            case .terminals: core.openTerminals(device: vm.agents.deviceID.isEmpty ? "*" : vm.agents.deviceID)
            default: core.openAgents(device: vm.terminals.deviceID.isEmpty ? "*" : vm.terminals.deviceID)
            }
        })) {
            ForEach(choices, id: \.screen) { choice in
                Text(choice.title).tag(choice.screen)
            }
        }
    }
}

extension Muster_V1_TerminalSession {
    var sourceKey: String { "\(deviceID):\(id)" }
}

struct TerminalsView: View {
    let core: MusterCore
    let vm: ViewModel
    @State private var ssh = false

    var body: some View {
        List {
            if vm.terminals.hasAuthorization && !vm.terminals.authorization.ready {
                TerminalAuthorizationRow(authorization: vm.terminals.authorization) {
                    core.requestTerminalAuthorization()
                }
            }
            if vm.terminals.loading && vm.terminals.sessions.isEmpty {
                ProgressView("Loading terminals…")
            } else if vm.terminals.sessions.isEmpty {
                ContentUnavailableView("No terminals", systemImage: "terminal", description: Text("Terminal sessions on the selected devices show up here."))
            }
            ForEach(vm.terminals.errors, id: \.self) { error in
                Label(error, systemImage: "wifi.exclamationmark").font(.caption).foregroundStyle(.secondary)
            }
            ForEach(vm.terminals.sessions, id: \.sourceKey) { session in
                Button { core.openTerminal(session.id, device: session.deviceID) } label: {
                    HStack {
                        Image(systemName: "terminal")
                        VStack(alignment: .leading) {
                            Text(session.title.isEmpty ? session.id : session.title).font(.headline).lineLimit(1)
                            Text("\(session.deviceName) · \(session.source) · \(session.cols)×\(session.rows)").font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            HStack(spacing: 8) {
                DeviceTabs(picker: vm.devicePicker, selected: vm.terminals.deviceID, select: { core.openTerminals(device: $0) }, details: { core.selectDevice($0) })
                if vm.terminals.canCreate {
                    Menu {
                        ForEach(vm.terminals.sources, id: \.source) { source in
                            Button(source.label) { core.terminalCreate(source: source.source) }
                        }
                    } label: {
                        Label("New session", systemImage: "plus")
                            .labelStyle(.titleAndIcon)
                            .lineLimit(1)
                    }
                    .fixedSize()
                    .disabled(vm.busy)
                    .accessibilityIdentifier("terminal-new-session")
                    .padding(.trailing, 12)
                }
            }
        }
        .navigationTitle("")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .refreshable { core.openTerminals() }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                if vm.terminals.sshAvailable {
                    Button { ssh = true } label: { Label("SSH", systemImage: "lock.shield") }
                }
            }
        }
        .sheet(isPresented: $ssh) {
            SshSheet { user, port in core.openSsh(port: port, user: user, cols: 80, rows: 24) }
        }
    }
}

/// What macOS still withholds from this Mac's terminal source. Rust decides
/// which source is outstanding and what to say; this only renders it and
/// sends the request back.
struct TerminalAuthorizationRow: View {
    let authorization: Muster_App_TerminalAuthorizationView
    let grant: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("\(authorization.app) 自动化授权", systemImage: "terminal.badge.xmark")
                .font(.headline)
            Text(authorization.message).font(.callout).foregroundStyle(.secondary)
            Button(authorization.busy ? "正在检查…" : "授权并检查 \(authorization.app)…", action: grant)
                .buttonStyle(.borderedProminent)
                .disabled(authorization.busy)
        }
        .padding(.vertical, 4)
    }
}

/// Only displays commands supplied by Shared Rust; never types into a live shell.
struct DesktopTerminalAttachSheet: View {
    let terminal: Muster_App_TerminalView
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text("Run a command in a new terminal on the Mac hosting this session. Both windows connect to the same running shell. Muster controls the viewport size.")
                        .font(.callout)
                }
                Section("Ghostty or iTerm2") {
                    command(terminal.desktopAttachCommand)
                }
                Section("iTerm2 native tabs and panes") {
                    command(terminal.iterm2AttachCommand)
                }
                Section {
                    Text("Closing this view keeps the shell running. Use End terminal in Muster to stop it.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Connect on the host Mac")
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .frame(minWidth: 300, minHeight: 360)
    }

    @ViewBuilder private func command(_ text: String) -> some View {
        Text(text).font(.caption.monospaced()).textSelection(.enabled)
        Button("Copy command") { copyToPasteboard(text) }
            .disabled(text.isEmpty || terminal.ended)
    }
}

struct TerminalScreen: View {
    let core: MusterCore
    let vm: ViewModel
    @Environment(\.workspaceLayout) private var layout
    #if os(iOS)
    @ObservedObject private var keyboardPrefs = KeyboardPrefs.shared
    #endif

    var body: some View {
        VStack(spacing: 0) {
            // Top and bottom: the grid stays above the crease; keys and status go below it.
            TerminalGridView(terminal: vm.terminal, core: core)
                .frame(height: layout.flex ? layout.readingHeight : nil)
            if layout.flex { Color.clear.frame(height: layout.hingeHeight) }
            #if os(iOS)
            // Clipboard access stays visible with either keyboard, including when it is hidden.
            KeyBar(core: core, canPaste: vm.terminal.canPaste, showsKeys: keyboardPrefs.terminalSystemKeyboard)
            #endif
            if vm.terminal.ended || !vm.terminal.status.isEmpty {
                HStack {
                    Text(vm.terminal.ended ? String(localized: "Ended · \(vm.terminal.status)") : vm.terminal.status)
                        .font(.footnote).foregroundStyle(vm.terminal.ended ? .orange : .secondary)
                    Spacer()
                }
                .padding(.horizontal, 8).padding(.vertical, 4)
                .background(.bar)
            }
            if layout.flex { Spacer(minLength: 0) }
        }
        .navigationTitle(vm.terminal.session.isEmpty ? "Terminal" : "\(vm.terminal.source) · \(String(vm.terminal.session.prefix(8)))")
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                #if os(macOS)
                TerminalPasteButton(core: core, canPaste: vm.terminal.canPaste)
                #endif
                Button { core.closeTerminal() } label: { Label("Close", systemImage: "xmark.circle") }
            }
        }
    }
}

/// A user-initiated system clipboard read; Rust owns validation and terminal input semantics.
struct TerminalPasteButton: View {
    let core: MusterCore
    let canPaste: Bool

    var body: some View {
        PasteButton(payloadType: String.self) { strings in
            let text = strings.joined(separator: "\n")
            guard !text.isEmpty else { return }
            Task { @MainActor in core.terminalPaste(text) }
        }
        .labelStyle(.titleAndIcon)
        .buttonBorderShape(.capsule)
        .controlSize(.small)
        .disabled(!canPaste)
        .accessibilityIdentifier("terminal-paste")
    }
}

#if os(iOS)
struct KeyBar: View {
    let core: MusterCore
    let canPaste: Bool
    let showsKeys: Bool

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                TerminalPasteButton(core: core, canPaste: canPaste)
                // The built-in keyboard already carries these special keys.
                if showsKeys {
                    key("esc", .escape); key("tab", .tab)
                    key("^C", .ctrlC); key("^D", .ctrlD); key("^Z", .ctrlZ); key("^L", .ctrlL)
                    key("←", .left); key("↓", .down); key("↑", .up); key("→", .right)
                    key("home", .home); key("end", .end); key("pgup", .pageup); key("pgdn", .pagedown)
                }
            }
            .padding(.horizontal, 8).padding(.vertical, 6)
        }
        .background(.bar)
    }

    private func key(_ label: String, _ key: TerminalKey) -> some View {
        Button(label) { core.terminalKey(key) }
            .font(.system(.footnote, design: .monospaced))
            .buttonStyle(.bordered)
            .controlSize(.small)
    }
}
#endif

// MARK: - Grid

enum TerminalMetrics {
    static let fontSize: CGFloat = 13
    /// The smallest font a fitted grid shrinks to before it scrolls.
    static let minimumFontSize: CGFloat = 8
}

/// How the grid is drawn: the source application's theme when the core sent
/// one (an iTerm2 profile, a Ghostty configuration; ADR 0015), else Muster's
/// defaults. Display only.
struct TerminalAppearance: Equatable {
    enum CursorShape { case block, bar, underline }

    var background = Color.black
    var foreground = Color.white
    var cursor = Color.white.opacity(0.6)
    var cursorText: Color?
    /// Drawn translucent over the selected cells.
    var selection = Color.accentColor
    var bold: Color?
    var boldIsBright = false
    var palette = TerminalPalette.basic
    var cursorShape = CursorShape.block
    /// A font installed on this device, else nil for the system monospaced font.
    var fontName: String?
    var fontSize = TerminalMetrics.fontSize

    init() {}

    init(theme: Muster_V1_TerminalTheme?) {
        guard let theme else { return }
        if let c = Self.rgb(theme.background) { background = c }
        if let c = Self.rgb(theme.foreground) { foreground = c }
        if let c = Self.rgb(theme.cursor) { cursor = c }
        cursorText = Self.rgb(theme.cursorText)
        if let c = Self.rgb(theme.selection) { selection = c }
        bold = Self.rgb(theme.bold)
        boldIsBright = theme.boldIsBright
        for (index, raw) in theme.palette.prefix(16).enumerated() {
            if let c = Self.rgb(raw) { palette[index] = c }
        }
        switch theme.cursorShape {
        case "bar": cursorShape = .bar
        case "underline": cursorShape = .underline
        default: cursorShape = .block
        }
        if theme.fontSize > 0 { fontSize = CGFloat(min(max(theme.fontSize, 6), 48)) }
        fontName = Self.installedFont(theme.fontFamily)
    }

    private static func rgb(_ raw: UInt32) -> Color? {
        guard case .rgb(let r, let g, let b) = TerminalStyleRun.Color(raw: raw) else { return nil }
        return Color(red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255)
    }

    /// The PostScript name of `name` (a PostScript, full or family name) if
    /// that font is installed here. iOS rarely has the Mac's terminal font.
    private static func installedFont(_ name: String) -> String? {
        let name = name.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty else { return nil }
        #if os(macOS)
        if let font = NSFont(name: name, size: 12) { return font.fontName }
        let descriptor = NSFontDescriptor(fontAttributes: [.family: name])
        return NSFont(descriptor: descriptor, size: 12).flatMap { $0.familyName == name ? $0.fontName : nil }
        #elseif os(iOS)
        if let font = UIFont(name: name, size: 12) { return font.fontName }
        let descriptor = UIFontDescriptor(fontAttributes: [.family: name])
        let font = UIFont(descriptor: descriptor, size: 12)
        return font.familyName == name ? font.fontName : nil
        #else
        return nil
        #endif
    }

    func font(_ size: CGFloat) -> Font {
        if let fontName { return .custom(fontName, fixedSize: size) }
        return .system(size: size, design: .monospaced)
    }

    /// Width and height of one cell in points at `size`.
    func cell(_ size: CGFloat) -> CGSize {
        #if os(iOS) || os(macOS)
        #if os(iOS)
        let native = fontName.flatMap { UIFont(name: $0, size: size) } ?? UIFont.monospacedSystemFont(ofSize: size, weight: .regular)
        #else
        let native = fontName.flatMap { NSFont(name: $0, size: size) } ?? NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
        #endif
        let measured = ("M" as NSString).size(withAttributes: [.font: native])
        return CGSize(width: ceil(measured.width * 2) / 2, height: ceil(measured.height))
        #else
        return CGSize(width: size * 0.6, height: size * 1.2)
        #endif
    }

    /// The font that fits `cols` into `width`, between the minimum and the
    /// theme's (or default) size.
    func fittingFontSize(cols: Int, width: CGFloat) -> CGFloat {
        let ratio = cell(fontSize).width / fontSize
        let ideal = width / (CGFloat(max(cols, 1)) * ratio)
        return min(fontSize, max(TerminalMetrics.minimumFontSize, floor(ideal * 2) / 2))
    }

    func color(_ c: TerminalStyleRun.Color) -> Color? {
        if case .palette(let index) = c, index < 16 { return palette[Int(index)] }
        return TerminalPalette.color(c)
    }

    /// Foreground and (non-default) background of a cell.
    func colors(_ style: TerminalStyleRun?) -> (Color, Color?) {
        guard let style else { return (foreground, nil) }
        var foregroundColor = style.foreground
        if style.flags.contains(.bold), boldIsBright, case .palette(let index) = foregroundColor, index < 8 {
            foregroundColor = .palette(index + 8)
        }
        var fg = color(foregroundColor) ?? (style.flags.contains(.bold) ? bold ?? foreground : foreground)
        var bg = color(style.background)
        if style.flags.contains(.inverse) {
            let swapped = fg
            fg = bg ?? background
            bg = swapped
        }
        if style.flags.contains(.dim) { fg = fg.opacity(0.6) }
        return (fg, bg)
    }
}

/// The grid. A resizable terminal (our SSH or PTY session) fills the view
/// and reports its size to the core; somebody's iTerm2 window is drawn at
/// the size it has, shrunk to fit the width and scrolled beyond that.
struct TerminalGridView: View {
    let terminal: Muster_App_TerminalView
    let core: MusterCore
    @Environment(\.workspaceLayout) private var layout
    @State private var reported: (UInt32, UInt32) = (0, 0)
    /// Cells selected for copying (a long press then a drag on iOS, a mouse
    /// drag on macOS); display state only.
    @State private var selection: TerminalSelection?

    private typealias Glyph = (text: String, width: Int, style: TerminalStyleRun?)

    private var appearance: TerminalAppearance {
        TerminalAppearance(theme: terminal.hasTheme ? terminal.theme : nil)
    }

    var body: some View {
        let appearance = appearance
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                if terminal.resizable {
                    canvas(fontSize: appearance.fontSize, appearance: appearance)
                        .onAppear { report(geo.size, appearance: appearance) }
                        .onChange(of: geo.size) { _, size in report(size, appearance: appearance) }
                } else {
                    let fontSize = appearance.fittingFontSize(cols: columns, width: geo.size.width)
                    let cell = appearance.cell(fontSize)
                    ScrollView([.horizontal, .vertical], showsIndicators: true) {
                        canvas(fontSize: fontSize, appearance: appearance)
                            .frame(
                                width: CGFloat(columns) * cell.width,
                                height: CGFloat(max(terminal.rows, 1)) * cell.height
                            )
                    }
                }
            }
            .background(appearance.background)
        }
        .padding(4)
        .background(appearance.background)
        .onChange(of: terminal.session) { _, _ in selection = nil }
    }

    /// The grid's columns: the core's own for a grid it sizes to this view;
    /// for a window the client cannot resize, the cells its rows take.
    private var columns: Int {
        let cols = Int(max(terminal.cols, 1))
        guard !terminal.resizable else { return cols }
        return TerminalRowLayout.gridColumns(
            terminal.lines, cols: cols, cursor: (Int(terminal.cursorX), Int(terminal.cursorY))
        )
    }

    /// The grid, under the view that takes keys, touches and the clipboard.
    private func canvas(fontSize: CGFloat, appearance: TerminalAppearance) -> some View {
        Canvas(rendersAsynchronously: false) { context, _ in
            draw(in: &context, fontSize: fontSize, appearance: appearance)
        }
        .allowsHitTesting(false)
        .overlay {
            TerminalInputView(
                core: core,
                canPaste: terminal.canPaste,
                selectedText: { selection.map { $0.text(in: terminal.lines, columns: columns) } },
                onSelect: { phase, point in select(phase, at: point, cell: appearance.cell(fontSize)) },
                onClear: { selection = nil },
                compactKeyboard: layout.flex
            )
        }
    }

    private func select(_ phase: TerminalSelectPhase, at point: CGPoint, cell size: CGSize) {
        let rows = Int(max(terminal.rows, 1)), cols = columns
        let cell = TerminalCell(
            row: min(max(Int(point.y / size.height), 0), rows - 1),
            col: min(max(Int(point.x / size.width), 0), cols - 1)
        )
        switch phase {
        case .began: selection = TerminalSelection(at: cell)
        case .changed: selection?.head = cell
        case .ended:
            selection?.head = cell
            // A press without a drag selects nothing: its menu offers Paste.
            if selection?.isEmpty == true { selection = nil }
        }
    }

    private func report(_ size: CGSize, appearance: TerminalAppearance) {
        let cell = appearance.cell(appearance.fontSize)
        let cols = UInt32(max(20, Int(size.width / cell.width)))
        let rows = UInt32(max(5, Int(size.height / cell.height)))
        if (cols, rows) != reported {
            reported = (cols, rows)
            core.terminalResize(cols: cols, rows: rows)
        }
    }

    private func draw(in context: inout GraphicsContext, fontSize: CGFloat, appearance: TerminalAppearance) {
        let cell = appearance.cell(fontSize)
        let font = appearance.font(fontSize)
        let cols = columns
        let showCursor = !terminal.ended && !terminal.cursorHidden
        var cursorGlyph: Glyph?
        var cursorColumn = Int(terminal.cursorX)
        for line in terminal.lines {
            let y = CGFloat(line.index) * cell.height
            // The core places every character (ADR 0015): text, style runs
            // and the cursor count characters, `cell_widths` gives their cells.
            let layout = TerminalRowLayout(line)
            let count = layout.scalars.count
            let units = TerminalStyleRun.perCell(line.styles, columns: count + cols)
            let style = { (index: Int) in index < units.count ? units[index] : nil }
            if showCursor, line.index == terminal.cursorY {
                var index = Int(terminal.cursorX)
                cursorColumn = layout.column(ofCharacter: index)
                // Never past the grid, whatever position the core sent: the
                // cursor then stands on the character drawn in the last cells.
                if cursorColumn + layout.width(ofCharacter: index) > cols {
                    index = layout.character(atColumn: cols - 1)
                    cursorColumn = layout.column(ofCharacter: index)
                }
                let text = index < count ? Self.cluster(layout, at: index) : " "
                cursorGlyph = (text, layout.width(ofCharacter: index), style(index))
            }
            // Runs of one-cell characters with one style are drawn together;
            // a wide character, or one with marks drawn on it (whose glyph
            // may be wider than its cell, e.g. an emoji presentation), alone.
            var run = String.UnicodeScalarView()
            var runStart = 0, runCells = 0, runStyle = 0
            func flush(in context: inout GraphicsContext) {
                guard !run.isEmpty else { return }
                drawRun(String(run), at: runStart, cells: runCells, y: y, style: style(runStyle), cell: cell, font: font, appearance: appearance, in: &context)
                run = String.UnicodeScalarView()
                runCells = 0
            }
            var index = 0
            while index < count {
                let column = layout.columns[index]
                if column >= cols { break }
                var end = index + 1
                while end < count, layout.widths[end] == 0 { end += 1 }
                let width = max(layout.widths[index], 1)
                let alone = width > 1 || end > index + 1
                let joins = !alone && !run.isEmpty && runStart + runCells == column && style(index) == style(runStyle)
                if !joins { flush(in: &context) }
                if run.isEmpty { runStart = column; runStyle = index }
                run.append(contentsOf: layout.scalars[index..<end])
                runCells += width
                if alone { flush(in: &context) }
                index = end
            }
            flush(in: &context)
            // Backgrounds of styled cells past the text (e.g. a coloured bar).
            if units.count > count {
                for blank in count..<units.count {
                    let column = layout.column(ofCharacter: blank)
                    if column >= cols { break }
                    if let bg = appearance.colors(units[blank]).1 {
                        context.fill(Path(CGRect(x: CGFloat(column) * cell.width, y: y, width: cell.width, height: cell.height)), with: .color(bg))
                    }
                }
            }
        }
        if let selection {
            for row in selection.start.row...selection.end.row {
                guard let columns = selection.columns(inRow: row, columns: cols) else { continue }
                let rect = CGRect(
                    x: CGFloat(columns.lowerBound) * cell.width, y: CGFloat(row) * cell.height,
                    width: CGFloat(columns.count) * cell.width, height: cell.height
                )
                context.fill(Path(rect), with: .color(appearance.selection.opacity(0.4)))
            }
        }
        if showCursor {
            drawCursor(glyph: cursorGlyph, column: cursorColumn, cell: cell, font: font, appearance: appearance, in: &context)
        }
    }

    /// Character `index` with the marks drawn on it.
    private static func cluster(_ layout: TerminalRowLayout, at index: Int) -> String {
        var end = index + 1
        while end < layout.scalars.count, layout.widths[end] == 0 { end += 1 }
        var view = String.UnicodeScalarView()
        view.append(contentsOf: layout.scalars[index..<end])
        return String(view)
    }

    // swiftlint:disable:next function_parameter_count
    private func drawRun(
        _ text: String, at column: Int, cells: Int, y: CGFloat, style: TerminalStyleRun?,
        cell: CGSize, font: Font, appearance: TerminalAppearance, in context: inout GraphicsContext
    ) {
        let rect = CGRect(x: CGFloat(column) * cell.width, y: y, width: CGFloat(cells) * cell.width, height: cell.height)
        let (fg, bg) = appearance.colors(style)
        if let bg { context.fill(Path(rect), with: .color(bg)) }
        guard text.contains(where: { $0 != " " }) else { return }
        var t = Text(text).font(font).foregroundColor(fg)
        if let style {
            if style.flags.contains(.bold) { t = t.bold() }
            if style.flags.contains(.italic) { t = t.italic() }
            if style.flags.contains(.underline) { t = t.underline() }
            if style.flags.contains(.strike) { t = t.strikethrough() }
        }
        // One run is one line: never wrap inside the rect.
        context.draw(context.resolve(t), at: CGPoint(x: rect.minX, y: rect.midY), anchor: .leading)
    }

    // swiftlint:disable:next function_parameter_count
    private func drawCursor(
        glyph: Glyph?, column: Int, cell: CGSize, font: Font,
        appearance: TerminalAppearance, in context: inout GraphicsContext
    ) {
        let cells = glyph?.width ?? 1
        let column = max(column, 0)
        let width = CGFloat(cells) * cell.width
        let origin = CGPoint(x: CGFloat(column) * cell.width, y: CGFloat(terminal.cursorY) * cell.height)
        switch appearance.cursorShape {
        case .bar:
            let bar = CGRect(x: origin.x, y: origin.y, width: max(1.5, cell.width * 0.12), height: cell.height)
            context.fill(Path(bar), with: .color(appearance.cursor))
        case .underline:
            let thickness = max(1.5, cell.height * 0.1)
            let line = CGRect(x: origin.x, y: origin.y + cell.height - thickness, width: width, height: thickness)
            context.fill(Path(line), with: .color(appearance.cursor))
        case .block:
            let rect = CGRect(origin: origin, size: CGSize(width: width, height: cell.height))
            context.fill(Path(rect), with: .color(appearance.cursor))
            // The character under a block cursor stays readable.
            if let glyph, glyph.text != " " {
                var t = Text(glyph.text).font(font).foregroundColor(appearance.cursorText ?? appearance.background)
                if glyph.style?.flags.contains(.bold) == true { t = t.bold() }
                context.draw(context.resolve(t), at: CGPoint(x: rect.minX, y: rect.midY), anchor: .leading)
            }
        }
    }
}

enum TerminalPalette {
    static let basic: [Color] = [
        Color(red: 0, green: 0, blue: 0), Color(red: 0.8, green: 0.2, blue: 0.2), Color(red: 0.2, green: 0.7, blue: 0.2), Color(red: 0.8, green: 0.7, blue: 0.2),
        Color(red: 0.3, green: 0.4, blue: 0.9), Color(red: 0.7, green: 0.3, blue: 0.7), Color(red: 0.2, green: 0.7, blue: 0.7), Color(red: 0.85, green: 0.85, blue: 0.85),
        Color(red: 0.4, green: 0.4, blue: 0.4), Color(red: 1, green: 0.4, blue: 0.4), Color(red: 0.4, green: 0.9, blue: 0.4), Color(red: 1, green: 0.9, blue: 0.4),
        Color(red: 0.5, green: 0.6, blue: 1), Color(red: 0.9, green: 0.5, blue: 0.9), Color(red: 0.4, green: 0.9, blue: 0.9), Color(red: 1, green: 1, blue: 1),
    ]

    static func color(_ c: TerminalStyleRun.Color) -> Color? {
        switch c {
        case .default: return nil
        case .rgb(let r, let g, let b): return Color(red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255)
        case .palette(let index):
            let i = Int(index)
            if i < 16 { return basic[i] }
            if i < 232 {
                let n = i - 16
                let steps: [Double] = [0, 0.37, 0.53, 0.68, 0.84, 1]
                return Color(red: steps[n / 36], green: steps[(n / 6) % 6], blue: steps[n % 6])
            }
            let gray = Double(8 + (i - 232) * 10) / 255
            return Color(red: gray, green: gray, blue: gray)
        }
    }
}

// MARK: - Key input

enum TerminalSelectPhase { case began, changed, ended }

#if os(macOS)
struct TerminalInputView: NSViewRepresentable {
    let core: MusterCore
    var canPaste = false
    var selectedText: () -> String? = { nil }
    var onSelect: (TerminalSelectPhase, CGPoint) -> Void = { _, _ in }
    var onClear: () -> Void = {}
    var compactKeyboard = false

    func makeNSView(context: Context) -> KeyCatcher {
        let view = KeyCatcher()
        update(view)
        DispatchQueue.main.async { view.window?.makeFirstResponder(view) }
        return view
    }

    func updateNSView(_ view: KeyCatcher, context: Context) { update(view) }

    private func update(_ view: KeyCatcher) {
        view.core = core
        view.canPaste = canPaste
        view.selectedText = selectedText
        view.onSelect = onSelect
        view.onClear = onClear
    }

    final class KeyCatcher: NSView, NSUserInterfaceValidations {
        var core: MusterCore?
        var canPaste = false
        var selectedText: () -> String? = { nil }
        var onSelect: (TerminalSelectPhase, CGPoint) -> Void = { _, _ in }
        var onClear: () -> Void = {}
        override var acceptsFirstResponder: Bool { true }
        // Top-left origin, like the canvas.
        override var isFlipped: Bool { true }

        override func mouseDown(with event: NSEvent) {
            window?.makeFirstResponder(self)
            onClear()
            onSelect(.began, convert(event.locationInWindow, from: nil))
        }
        override func mouseDragged(with event: NSEvent) { onSelect(.changed, convert(event.locationInWindow, from: nil)) }
        override func mouseUp(with event: NSEvent) { onSelect(.ended, convert(event.locationInWindow, from: nil)) }

        // The Edit menu's Copy and Paste (⌘C, ⌘V) reach the first responder.
        @objc func copy(_ sender: Any?) {
            if let text = selectedText(), !text.isEmpty { copyToPasteboard(text) }
        }
        @objc func paste(_ sender: Any?) {
            guard canPaste, let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
            core?.terminalPaste(text)
        }
        func validateUserInterfaceItem(_ item: NSValidatedUserInterfaceItem) -> Bool {
            switch item.action {
            case #selector(copy(_:)): return selectedText().map { !$0.isEmpty } ?? false
            case #selector(paste(_:)): return canPaste && NSPasteboard.general.string(forType: .string) != nil
            default: return false
            }
        }

        override func keyDown(with event: NSEvent) {
            guard let core else { return }
            if event.modifierFlags.contains(.control),
               let letter = event.charactersIgnoringModifiers?.first,
               let key = TerminalKey.control(letter)
            {
                core.terminalKey(key)
                return
            }
            if let key = special(event.keyCode) {
                core.terminalKey(key)
                return
            }
            if let text = event.characters, !text.isEmpty, !event.modifierFlags.contains(.command) {
                core.terminalText(text)
            }
        }

        private func special(_ keyCode: UInt16) -> TerminalKey? {
            switch keyCode {
            case 36, 76: return .enter
            case 48: return .tab
            case 51: return .backspace
            case 53: return .escape
            case 117: return .delete
            case 115: return .home
            case 119: return .end
            case 116: return .pageup
            case 121: return .pagedown
            case 123: return .left
            case 124: return .right
            case 125: return .down
            case 126: return .up
            default: return nil
            }
        }
    }
}
#elseif os(iOS)
struct TerminalInputView: UIViewRepresentable {
    let core: MusterCore
    var canPaste = false
    var selectedText: () -> String? = { nil }
    var onSelect: (TerminalSelectPhase, CGPoint) -> Void = { _, _ in }
    var onClear: () -> Void = {}
    /// A shorter in-app keyboard, below a half-fold crease.
    var compactKeyboard = false
    @ObservedObject var keyboardPrefs = KeyboardPrefs.shared

    func makeUIView(context: Context) -> KeyCatcher {
        let view = KeyCatcher()
        view.backgroundColor = .clear
        update(view)
        view.addGestureRecognizer(UITapGestureRecognizer(target: view, action: #selector(KeyCatcher.tapped)))
        let press = UILongPressGestureRecognizer(target: view, action: #selector(KeyCatcher.pressed(_:)))
        press.minimumPressDuration = 0.35
        view.addGestureRecognizer(press)
        view.addInteraction(view.menu)
        DispatchQueue.main.async { view.becomeFirstResponder() }
        return view
    }

    func updateUIView(_ view: KeyCatcher, context: Context) { update(view) }

    private func update(_ view: KeyCatcher) {
        view.core = core
        view.canPaste = canPaste
        view.selectedText = selectedText
        view.onSelect = onSelect
        view.onClear = onClear
        view.attachKeyboard(systemKeyboard: keyboardPrefs.terminalSystemKeyboard, compact: compactKeyboard)
    }

    final class KeyCatcher: UIView, UIKeyInput, UIEditMenuInteractionDelegate {
        var core: MusterCore?
        var canPaste = false
        /// The Muster keyboard, when Settings asks for it; the system keyboard otherwise.
        private var keyboard: KeyboardInputView?
        private var keyboardCompact = false
        private var customInputView: UIView?
        override var inputView: UIView? { customInputView }

        /// The in-app keyboard types straight into the session: text as
        /// typed, everything else as named keys the core maps to bytes.
        func attachKeyboard(systemKeyboard: Bool, compact: Bool) {
            if systemKeyboard {
                if customInputView != nil {
                    customInputView = nil
                    if isFirstResponder { reloadInputViews() }
                }
                return
            }
            if keyboard == nil || keyboardCompact != compact {
                keyboardCompact = compact
                keyboard = KeyboardInputView(target: KeyboardTarget(
                    insert: { [weak self] text in self?.core?.terminalText(text) },
                    backspace: { [weak self] in self?.core?.terminalKey(.backspace) },
                    enter: { [weak self] in self?.core?.terminalKey(.enter) },
                    hide: { [weak self] in self?.resignFirstResponder() },
                    key: { [weak self] name in self?.core?.terminalKey(TerminalKey(rawValue: name)) },
                    edit: nil,
                    // The edit row's copy and paste: the selection, and the core's paste path.
                    copy: { [weak self] in self?.copy(nil) },
                    paste: { [weak self] in self?.paste(nil) }
                ), enterLabel: "回车", compact: compact) // i18n: sentinel, never shown (MusterKeyboard.returnHint)
            }
            if customInputView !== keyboard {
                customInputView = keyboard
                if isFirstResponder { reloadInputViews() }
            }
        }
        var selectedText: () -> String? = { nil }
        var onSelect: (TerminalSelectPhase, CGPoint) -> Void = { _, _ in }
        var onClear: () -> Void = {}
        lazy var menu = UIEditMenuInteraction(delegate: self)
        /// The fitted grid's scroll view, held still while a selection is dragged.
        private var held: UIScrollView?
        override var canBecomeFirstResponder: Bool { true }
        var hasText: Bool { true }
        var keyboardType: UIKeyboardType = .asciiCapable
        var autocorrectionType: UITextAutocorrectionType = .no
        var autocapitalizationType: UITextAutocapitalizationType = .none
        var smartQuotesType: UITextSmartQuotesType = .no
        var smartDashesType: UITextSmartDashesType = .no
        var spellCheckingType: UITextSpellCheckingType = .no

        /// A tap ends a selection and brings the keyboard back.
        @objc func tapped() {
            menu.dismissMenu()
            onClear()
            becomeFirstResponder()
        }

        /// A long press starts a selection where it lands; dragging extends
        /// it; lifting the finger shows Copy (and Paste) there.
        @objc func pressed(_ gesture: UILongPressGestureRecognizer) {
            let point = gesture.location(in: self)
            switch gesture.state {
            case .began:
                becomeFirstResponder()
                menu.dismissMenu()
                held = sequence(first: superview, next: { $0?.superview }).compactMap { $0 as? UIScrollView }.first
                held?.panGestureRecognizer.isEnabled = false
                onSelect(.began, point)
            case .changed:
                onSelect(.changed, point)
            case .ended:
                onSelect(.ended, point)
                release()
                DispatchQueue.main.async { [weak self] in
                    self?.menu.presentEditMenu(with: UIEditMenuConfiguration(identifier: nil, sourcePoint: point))
                }
            default:
                release()
            }
        }

        private func release() {
            held?.panGestureRecognizer.isEnabled = true
            held = nil
        }

        @objc override func copy(_ sender: Any?) {
            if let text = selectedText(), !text.isEmpty { UIPasteboard.general.string = text }
        }

        @objc override func paste(_ sender: Any?) {
            guard canPaste, let text = UIPasteboard.general.string, !text.isEmpty else { return }
            core?.terminalPaste(text)
        }

        // Only Copy and Paste, for the edit menu and a hardware ⌘C / ⌘V.
        override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
            switch action {
            case #selector(copy(_:)): return selectedText().map { !$0.isEmpty } ?? false
            case #selector(paste(_:)): return canPaste && UIPasteboard.general.hasStrings
            default: return false
            }
        }

        func insertText(_ text: String) {
            if text == "\n" { core?.terminalKey(.enter) } else { core?.terminalText(text) }
        }

        func deleteBackward() { core?.terminalKey(.backspace) }

        override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            var handled = false
            for press in presses {
                guard let key = press.key else { continue }
                if key.modifierFlags.contains(.control), let letter = key.charactersIgnoringModifiers.first,
                   let control = TerminalKey.control(letter)
                {
                    core?.terminalKey(control); handled = true; continue
                }
                let special: TerminalKey? = switch key.keyCode {
                case .keyboardUpArrow: .up
                case .keyboardDownArrow: .down
                case .keyboardLeftArrow: .left
                case .keyboardRightArrow: .right
                case .keyboardEscape: .escape
                case .keyboardTab: .tab
                case .keyboardHome: .home
                case .keyboardEnd: .end
                case .keyboardPageUp: .pageup
                case .keyboardPageDown: .pagedown
                case .keyboardDeleteForward: .delete
                default: nil
                }
                if let special { core?.terminalKey(special); handled = true }
            }
            if !handled { super.pressesBegan(presses, with: event) }
        }
    }
}
#else
struct TerminalInputView: View {
    let core: MusterCore
    var canPaste = false
    var selectedText: () -> String? = { nil }
    var onSelect: (TerminalSelectPhase, CGPoint) -> Void = { _, _ in }
    var onClear: () -> Void = {}
    var compactKeyboard = false
    var body: some View { Color.clear }
}
#endif
#endif
