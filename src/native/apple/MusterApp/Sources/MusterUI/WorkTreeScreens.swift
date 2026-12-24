// The session's working tree: a listing, one file, the git log or a diff.
#if canImport(SwiftUI)
import ImageIO
import MusterCore
import SwiftUI

struct FilesView: View {
    let core: MusterCore
    let vm: ViewModel

    private var files: Muster_App_FilesView { vm.files }

    var body: some View {
        List {
            if files.loading { ProgressView() }
            if !files.path.isEmpty {
                Button { core.openFiles(path: parent(of: files.path)) } label: { Label("..", systemImage: "arrow.turn.left.up") }
            }
            ForEach(files.entries, id: \.name) { entry in
                Button {
                    let path = files.path.isEmpty ? entry.name : files.path + "/" + entry.name
                    if entry.dir { core.openFiles(path: path) } else { core.openFile(path: path) }
                } label: {
                    HStack {
                        Image(systemName: entry.dir ? "folder" : "doc.text").foregroundStyle(entry.dir ? Color.accentColor : Color.secondary)
                        Text(entry.name)
                        Spacer()
                        if !entry.dir { Text(bytes(entry.size)).chatFont(.caption).foregroundStyle(.secondary) }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .navigationTitle(files.path.isEmpty ? String(localized: "Files") : files.path)
    }

    private func parent(of path: String) -> String {
        guard let slash = path.lastIndex(of: "/") else { return "" }
        return String(path[..<slash])
    }
}

func bytes(_ n: UInt64) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file)
}

func previewableImage(_ data: Data) -> Bool {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil),
          CGImageSourceGetType(source) != nil else { return false }
    return CGImageSourceGetCount(source) > 0
}

struct FileView: View {
    let core: MusterCore
    let vm: ViewModel

    private var file: Muster_App_FileView { vm.file }

    var body: some View {
        Group {
            if file.loading {
                ProgressView().padding()
            } else if !file.error.isEmpty {
                ContentUnavailableView("Preview unavailable", systemImage: "doc.questionmark", description: Text(file.error))
            } else if file.transcriptImage {
                ZoomablePreview(data: file.content)
            } else if !file.isDiff, !file.truncated,
                      previewableImage(file.content) {
                ZoomablePreview(data: file.content).id(file.path)
            } else if let text = String(data: file.content, encoding: .utf8) {
                SourcePreview(text: text, diff: file.isDiff)
            } else {
                ContentUnavailableView("Binary file", systemImage: "doc", description: Text("\(bytes(UInt64(file.content.count))) of binary data"))
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                if !file.transcriptImage {
                    Text(file.isDiff ? "Recorded turn changes" : "Current file contents").chatFont(.caption).foregroundStyle(.secondary)
                }
                if file.truncated { Text("Preview truncated").chatFont(.caption).foregroundStyle(.orange) }
            }.frame(maxWidth: .infinity, alignment: .leading).padding(10).background(.bar)
        }
        .navigationTitle(file.transcriptImage ? String(localized: "Image preview") : file.path)
        .toolbar {
            if file.isDiff && !file.currentPath.isEmpty {
                Button("Current file") { core.openFile(path: file.currentPath) }
            }
        }
    }
}

struct TranscriptImage: View {
    let image: CGImage
    let data: Data
    let reference: Muster_V1_TranscriptImage
    @Environment(\.openTranscriptImage) private var open

    var body: some View {
        Button { open(reference, data) } label: {
            Image(decorative: image, scale: 1).resizable().scaledToFit()
                .frame(maxWidth: 320, maxHeight: 260, alignment: .leading)
                .clipShape(RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Image preview")
    }
}

struct ImagePreviewSheet: View {
    let data: Data
    let title: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(title).font(.headline).lineLimit(1).truncationMode(.middle)
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }.padding()
            Divider()
            ZoomablePreview(data: data)
        }
        #if os(macOS)
        .frame(minWidth: 420, idealWidth: 800, minHeight: 340, idealHeight: 600)
        #endif
    }
}

// Use the source extent so ImageIO can honor EXIF orientation without
// a second 4096-pixel reduction of a validated high-resolution image.
func fullSizeRaster(_ data: Data) -> CGImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil),
          let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
          let width = properties[kCGImagePropertyPixelWidth] as? Int,
          let height = properties[kCGImagePropertyPixelHeight] as? Int,
          width > 0, height > 0 else { return nil }
    let edge = max(width, height)
    let limit = edge <= 16384 && width * height <= 24_000_000 ? edge : 4096
    return rasterThumbnail(data, size: limit)
}

private struct ZoomablePreview: View {
    let data: Data
    @State private var image: CGImage?
    @State private var failed = false
    @State private var zoom: CGFloat = 1
    @GestureState private var pinch: CGFloat = 1
    private var scale: CGFloat { min(8, max(1, zoom * pinch)) }

    var body: some View {
        VStack(spacing: 0) {
            if let image {
                GeometryReader { geo in
                    let width = CGFloat(image.width)
                    let height = CGFloat(image.height)
                    let fit = min(geo.size.width / width, geo.size.height / height)
                    ScrollView([.vertical, .horizontal]) {
                        Image(decorative: image, scale: 1).resizable()
                            .frame(width: width * fit * scale, height: height * fit * scale)
                            .frame(minWidth: geo.size.width, minHeight: geo.size.height)
                            .contentShape(Rectangle())
                            .onTapGesture(count: 2) { zoom = zoom > 1 ? 1 : 2 }
                    }
                    .defaultScrollAnchor(.center)
                    .simultaneousGesture(MagnifyGesture()
                        .updating($pinch) { value, state, _ in state = value.magnification }
                        .onEnded { zoom = min(8, max(1, zoom * $0.magnification)) })
                }
                Divider()
                HStack(spacing: 16) {
                    Text(verbatim: "\(image.width) × \(image.height)").font(.caption).monospacedDigit()
                    Button { zoom = max(1, zoom / 1.5) } label: {
                        Label("Zoom out", systemImage: "minus.magnifyingglass")
                    }.disabled(zoom <= 1)
                    Button { zoom = 1 } label: {
                        Text(scale, format: .percent.precision(.fractionLength(0))).monospacedDigit()
                    }.help("Fit to window")
                    Button { zoom = min(8, zoom * 1.5) } label: {
                        Label("Zoom in", systemImage: "plus.magnifyingglass")
                    }.disabled(zoom >= 8)
                }.labelStyle(.iconOnly).padding(10)
            } else if failed {
                ContentUnavailableView("Preview unavailable", systemImage: "photo")
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: data) {
            zoom = 1
            failed = false
            image = nil
            let decoded = await Task.detached(priority: .userInitiated) { [data] in
                fullSizeRaster(data)
            }.value
            guard !Task.isCancelled else { return }
            image = decoded
            failed = decoded == nil
        }
    }
}

struct SourcePreview: View {
    let text: String
    let diff: Bool
    @State private var wrap = true
    @State private var query = ""
    @State private var match = 0

    var body: some View {
        let lines = text.components(separatedBy: "\n")
        let hits = query.isEmpty ? [] : lines.indices.filter { lines[$0].localizedCaseInsensitiveContains(query) }
        let current = hits.indices.contains(match) ? hits[match] : nil
        ScrollViewReader { proxy in
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    TextField("Find in preview", text: $query).textFieldStyle(.roundedBorder)
                        .onSubmit { if !hits.isEmpty { match = (match + 1) % hits.count } }
                    if !query.isEmpty {
                        Text("\(current == nil ? 0 : match + 1)/\(hits.count)").monospacedDigit().font(.caption)
                        Button { match = (match + hits.count - 1) % hits.count } label: {
                            Label("Previous match", systemImage: "chevron.up")
                        }.disabled(hits.isEmpty)
                        Button { match = (match + 1) % hits.count } label: {
                            Label("Next match", systemImage: "chevron.down")
                        }.disabled(hits.isEmpty)
                    }
                    Toggle(isOn: $wrap) { Label("Wrap lines", systemImage: "text.justify.left") }
                        .toggleStyle(.button)
                    Button { copyToPasteboard(text) } label: { Label("Copy", systemImage: "doc.on.doc") }
                }.labelStyle(.iconOnly).padding(8)
                Divider()
                ScrollView(wrap ? .vertical : [.vertical, .horizontal]) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(lines.indices, id: \.self) { index in
                            let line = lines[index]
                            HStack(alignment: .top, spacing: 12) {
                                if !diff {
                                    Text("\(index + 1)").foregroundStyle(.tertiary).monospacedDigit()
                                        .frame(minWidth: 32, alignment: .trailing)
                                }
                                Text(verbatim: line.isEmpty ? " " : line).textSelection(.enabled)
                                    .fixedSize(horizontal: !wrap, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.horizontal, 12).padding(.vertical, 2)
                            .foregroundStyle(color(line))
                            .background(current == index ? Color.accentColor.opacity(0.2) : color(line).opacity(diff ? 0.08 : 0))
                            .id(index)
                        }
                    }.chatFont(.code).padding(.vertical, 8)
                }
            }
            .onChange(of: query) { _, _ in match = 0 }
            .onChange(of: text) { _, _ in match = 0; query = ""; proxy.scrollTo(0, anchor: .top) }
            .onChange(of: current) { _, line in
                if let line { proxy.scrollTo(line, anchor: .center) }
            }
        }
    }

    private func color(_ line: String) -> Color {
        guard diff else { return .primary }
        if line.hasPrefix("+") && !line.hasPrefix("+++") { return .green }
        if line.hasPrefix("-") && !line.hasPrefix("---") { return .red }
        if line.hasPrefix("@@") { return .blue }
        return .primary
    }
}

struct GitView: View {
    let core: MusterCore
    let vm: ViewModel

    private var git: Muster_App_GitView { vm.git }

    var body: some View {
        Group {
            if git.loading {
                ProgressView()
            } else if !git.diff.isEmpty {
                SourcePreview(text: git.diff, diff: true)
            } else {
                List(git.commits, id: \.hash) { commit in
                    Button { core.openGit(diffCommit: commit.hash) } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(commit.subject).chatFont(.body.weight(.medium)).lineLimit(2)
                            Text("\(String(commit.hash.prefix(8))) · \(commit.author) · \(relative(commit.tsUnix))")
                                .chatFont(.caption).foregroundStyle(.secondary)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .navigationTitle(git.diffCommit.isEmpty ? String(localized: "Git log") : String(git.diffCommit.prefix(8)))
    }
}
#endif
