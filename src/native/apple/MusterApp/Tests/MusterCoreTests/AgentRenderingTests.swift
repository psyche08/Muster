#if os(macOS)
import AppKit
import SwiftUI
import XCTest
import MusterCore
@testable import MusterUI

final class AgentRenderingTests: XCTestCase {
    /// The Subagents tab shows Rust's groups in Rust's order under Rust's
    /// headings; it never regroups rows by their state.
    func testSubagentSectionsFollowRustGroups() {
        func child(_ id: String, _ state: String) -> Muster_V1_AgentSession {
            Muster_V1_AgentSession.with { $0.id = id; $0.title = id; $0.state = state; $0.readOnly = true }
        }
        func group(_ key: String, _ title: String, _ ids: [String]) -> Muster_App_SubagentGroup {
            Muster_App_SubagentGroup.with { $0.key = key; $0.title = title; $0.sessionIds = ids }
        }
        let rows = [child("a", "idle"), child("b", "running"), child("c", "waiting_approval")]
        let sections = SubagentSection.of([
            group("waiting", "Waiting", ["c"]),
            group("working", "Working", ["b"]),
            // A row the session no longer has is skipped, and so is a group left without one.
            group("done", "Done", ["a", "gone"]),
            group("unknown", "Status unknown", ["gone"]),
        ], in: rows)
        XCTAssertEqual(sections.map(\.id), ["waiting", "working", "done"])
        XCTAssertEqual(sections.map(\.title), ["Waiting", "Working", "Done"])
        XCTAssertEqual(sections.map { $0.sessions.map(\.id) }, [["c"], ["b"], ["a"]])
        XCTAssertTrue(SubagentSection.of([], in: rows).isEmpty)
    }

    /// The Rust token label and the stopwatch beside a running turn's title,
    /// with nothing shown for what Rust left out (ADR 0010).
    func testWorkingTitleShowsTokensAndElapsedTime() {
        XCTAssertEqual([-3, 0, 45, 72, 3599, 3600, 7_510, 36_000].map { TurnProgress.clock($0) },
                       ["0:00", "0:00", "0:45", "1:12", "59:59", "1:00:00", "2:05:10", "10:00:00"])
        var block = Muster_App_ChatBlock(); block.kind = "working"; block.title = "Working"
        let now = Date(timeIntervalSince1970: 1_700_000_072)
        XCTAssertEqual(TurnProgress.title(block, now: now), "Working")
        block.progress.startedUnix = 1_700_000_000
        XCTAssertEqual(TurnProgress.title(block, now: now), "Working · 1:12")
        block.progress.tokensLabel = "3.4k tokens"
        XCTAssertEqual(TurnProgress.title(block, now: now), "Working · 3.4k tokens · 1:12")
        block.progress.startedUnix = 0
        XCTAssertEqual(TurnProgress.title(block, now: now), "Working · 3.4k tokens")
        // A host clock ahead of this device starts the stopwatch now, not later.
        block.progress.startedUnix = 1_700_000_100
        XCTAssertEqual(TurnProgress.start(block.progress, now: now), now)
    }

    @MainActor
    func testInlineCodexQuestionStartsWithItsOptionsExposed() throws {
        let q = Muster_V1_InteractionQuestion.with {
            $0.id = "0"; $0.prompt = "Which desktop should host the test?"
            $0.options = ["First desktop", "Second desktop"].enumerated().map { index, label in
                Muster_V1_QuestionOption.with { $0.id = String(index); $0.label = label }
            }
            $0.allowText = true
        }
        let card = Muster_V1_PendingInteraction.with {
            $0.kind = "question"; $0.id = "question:fixture"; $0.optional = true; $0.questions = [q]
        }
        for width: CGFloat in [320, 736] {
            func render(inline: Bool) throws -> CGImage {
                let view = InteractionCard(interaction: card, inlineQuestion: inline, submitting: false,
                    error: "", outcomeUnknown: false, respond: { _, _ in })
                    .frame(width: width).padding(12).environment(\.colorScheme, .dark)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                return try XCTUnwrap(renderer.cgImage)
            }
            let visible = try render(inline: true)
            let folded = try render(inline: false)
            XCTAssertGreaterThan(visible.height - folded.height, 100)
            try XCTUnwrap(NSBitmapImageRep(cgImage: visible).representation(using: .png, properties: [:]))
                .write(to: FileManager.default.temporaryDirectory.appendingPathComponent("muster-inline-question-\(Int(width)).png"))
        }
    }

    @MainActor
    func testInlineThumbnailIsVisibleInPhoneAndDesktopBubbles() throws {
        let source = NSImage(size: NSSize(width: 80, height: 40), flipped: false) { rect in
            NSColor.red.setFill()
            rect.fill()
            return true
        }
        let bitmap = try XCTUnwrap(NSBitmapImageRep(data: XCTUnwrap(source.tiffRepresentation)))
        let jpeg = try XCTUnwrap(bitmap.representation(using: .jpeg, properties: [:]))
        let message = Muster_V1_AgentMessage.with {
            $0.id = "photo"; $0.role = "user"; $0.text = "Image"; $0.previewJpegs = [jpeg]
        }
        for width in [CGFloat(320), 736] {
            let renderer = ImageRenderer(content: MessageBubble(message: message).frame(width: width))
            let result = NSBitmapImageRep(cgImage: try XCTUnwrap(renderer.cgImage))
            var redPixels = 0
            for y in stride(from: 0, to: result.pixelsHigh, by: 4) {
                for x in stride(from: 0, to: result.pixelsWide, by: 4) {
                    if let c = result.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB),
                       c.redComponent > 0.8, c.greenComponent < 0.2, c.blueComponent < 0.2 {
                        redPixels += 1
                    }
                }
            }
            XCTAssertGreaterThan(redPixels, 50)
        }
    }

    @MainActor
    func testRenderWorkingAndWrappedToolContentAtPhoneWidth() throws {
        let code = "{\n  \"command\": \"cargo test --offline -p muster-agent -p muster-platform --lib\",\n  \"message\": \"中文和 emoji 🛠️ 同样换行，保留原始内容和行号\",\n  \"enabled\": true,\n  \"timeout_ms\": 10000\n}\n\n# A comment\nexport TARGET=\"mac-c\"\n@@ -1 +1 @@\n-old_value\n+new_value\n" + String(repeating: "long_unbroken_path/", count: 12)
        // The core always prepares activity rows (muster-app-core timeline).
        let row = Muster_App_ChatActivityRow.with {
            $0.id = "tool"; $0.title = "Ran cargo test"; $0.category = "shell"; $0.toolName = "exec_command"
            $0.detail = code; $0.output = code; $0.isResult = true
        }
        let activity = Muster_App_ChatBlock.with {
            $0.id = "working"; $0.kind = "activity"; $0.title = "Ran 1 command"; $0.activityRows = [row]
        }
        for scheme in [ColorScheme.light, .dark] {
            let content = VStack(alignment: .leading, spacing: 16) {
                ActivityGroup(block: activity, expanded: true)
                Divider()
                Text("展开后的工具内容").font(.headline)
                ToolActivityRow(row: row, expanded: true)
            }.padding(16).frame(width: 390)
                .background(scheme == .dark ? Color.black : Color.white)
                .environment(\.colorScheme, scheme)
            let host = NSHostingView(rootView: content)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            XCTAssertEqual(host.frame.width, 390, accuracy: 1)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false; window.contentView = host
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.2))
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
                .write(to: URL(fileURLWithPath: "/private/tmp/muster-tool-\(scheme == .dark ? "dark" : "light").png"))
            window.close()
        }
    }

    @MainActor
    func testRenderDesktopSetup() throws {
        let setup = Muster_App_DesktopSetupView.with {
            $0.visible = true; $0.canInstall = true
            $0.pluginMessage = "需要授权系统 helper 安装或验证 Locked Use 插件。在系统设置 → 通用 → 登录项与扩展中允许 Muster 后台运行，随后将自动安装，最多等待约一分钟。"
            // The strings and flags Rust produces for a Mac that is missing
            // the grant: the restart is offered, because only a new process
            // reads a new grant (ADR 0018).
            $0.screenRecordingMessage = "在系统设置 → 隐私与安全性 → 屏幕录制中启用 Muster；列表中的 musterd 属于同一项授权，一并启用。macOS 只把新授权交给新进程，所以启用后要用下方的「重启 Muster」才生效。原生发送失败时，Muster 才能看一眼应用窗口并说明原因。"
            $0.restartRequired = true; $0.canRestart = true
        }
        var refreshCount = 0
        let host = NSHostingView(rootView: DesktopSetupView(setup: setup, accessibility: {}, screenRecording: {}, install: {}, later: {}, refresh: { refreshCount += 1 }, restart: {}).environment(\.colorScheme, .light).tint(.blue))
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false; window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        NotificationCenter.default.post(name: NSApplication.didBecomeActiveNotification, object: NSApp)
        XCTAssertEqual(refreshCount, 1)
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            .write(to: URL(fileURLWithPath: "/private/tmp/muster-desktop-setup-preview.png"))
        window.close()
    }

    @MainActor
    func testRenderConversationStylesAndDiff() throws {
        let user = Muster_V1_AgentMessage.with { $0.role = "user"; $0.kind = "text"; $0.text = "把移动设备从 Agent 标签中隐藏，保留在网络设置。" }
        let result = Muster_V1_AgentMessage.with { $0.role = "assistant"; $0.kind = "text"; $0.text = "已完成。设备筛选由 **Shared Rust** 统一处理，网络设置仍显示所有设备。\n\n- 主界面只显示桌面与服务器\n- 移动端隐藏 Agent / Terminal 入口\n\n验证通过，点击下方文件可查看修改。" }
        let activity = Muster_App_ChatBlock.with {
            $0.id = "activity"; $0.completed = true
            $0.activity = (0..<8).map { index in Muster_V1_AgentMessage.with { $0.id = "tool-\(index)"; $0.kind = "tool_result"; $0.toolName = "exec_command"; $0.text = "DETAILS_MUST_START_COLLAPSED" } }
        }
        let diff = "@@ -2,3 +2,4 @@\n fn service_devices() {\n-    all_members()\n+    all_members().filter(|m| {\n+        m.kind == Desktop\n+    })\n }"
        let summary = Muster_V1_AgentMessage.with {
            $0.id = "summary"; $0.tsUnix = 1790572994
            $0.usage = Muster_V1_TurnUsage.with {
                $0.model = "gpt-6-astra"; $0.tokensKnown = true; $0.inputTokens = 34658; $0.outputTokens = 8
                $0.cacheHitPercent = 99.3; $0.costKnown = true; $0.costUsd = 0.037092; $0.costSource = "estimated"
                $0.changes = [Muster_V1_TurnFileChange.with {
                    $0.path = "src/state.rs"; $0.kind = "update"; $0.additions = 3; $0.deletions = 1; $0.countsKnown = true; $0.diff = diff
                }, Muster_V1_TurnFileChange.with {
                    $0.path = "Sources/MusterUI/AgentScreens.swift"; $0.kind = "update"; $0.additions = 2; $0.deletions = 2; $0.countsKnown = true
                }]
            }
        }
        for style in ConversationStyle.allCases {
            for scheme in [ColorScheme.light, .dark] {
                let palette = ChatPalette(scheme: scheme, style: style)
                let content = HStack(alignment: .top, spacing: 20) {
                    VStack(alignment: .leading, spacing: 12) {
                        Text("Mac 和 iOS 开发").font(.title2.bold())
                        MessageBubble(message: user)
                        ActivityGroup(block: activity)
                        MessageBubble(message: result)
                        TurnChanges(message: summary)
                        TurnFooter(message: summary)
                    }.padding(16).frame(width: 402)
                    VStack(alignment: .leading, spacing: 12) {
                        Text("src/state.rs").font(.title2.bold())
                        Text("Recorded turn changes").font(.caption).foregroundStyle(.secondary)
                        SourcePreview(text: diff, diff: true).frame(width: 370, height: 340)
                        Text("Current file →").font(.subheadline).foregroundStyle(.blue)
                    }.padding(16).frame(width: 402)
                }.background(palette.canvas).foregroundStyle(palette.text)
                    .environment(\.colorScheme, scheme).environment(\.conversationStyle, style)
                let host = NSHostingView(rootView: content)
                host.frame = NSRect(origin: .zero, size: host.fittingSize)
                let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false; window.contentView = host
                host.layoutSubtreeIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.2))
                let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
                    .write(to: URL(fileURLWithPath: "/private/tmp/muster-\(style.rawValue)-\(scheme == .dark ? "dark" : "light")-preview.png"))
                window.close()
            }
        }
    }

    @MainActor
    func testSingleQueuedMessageKeepsAVisibleViewportInFixedSizeComposer() throws {
        let message = Muster_V1_PendingInteraction.with {
            $0.id = "queued:one"; $0.kind = "queued_message"
            $0.prompt = "这条排队消息应该始终可见"; $0.optional = true
        }
        let content = QueuedMessages(messages: [message], submitting: false, error: "", outcomeUnknown: false, respond: { _, _ in })
            .frame(width: 390).fixedSize(horizontal: false, vertical: true)
        let host = NSHostingView(rootView: content)
        XCTAssertGreaterThan(host.fittingSize.height, 110)
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        host.layoutSubtreeIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            .write(to: URL(fileURLWithPath: "/private/tmp/muster-queue-single-preview.png"))
    }

    @MainActor
    func testQueuedMessagesAtPhoneWidth() throws {
        let messages = ["请检查 Mac-B 与 Mac-C 的发送日志，修复问题后运行完整验证。", "随后整理修改说明，并提交代码。"].enumerated().map { index, text in
            Muster_V1_PendingInteraction.with {
                $0.id = "queued:\(index)"; $0.kind = "queued_message"; $0.prompt = text
                $0.options = ["Send now", "Delete"]; $0.optional = true
                $0.actions = [("Send now", "立即发送", .normal), ("Delete", "删除", .destructive)].map { id, label, role in
                    Muster_V1_InteractionAction.with { $0.id = id; $0.label = label; $0.role = role }
                }
            }
        }
        let content = QueuedMessages(messages: messages, submitting: false, error: "", outcomeUnknown: false, respond: { _, _ in })
            .padding(12).frame(width: 390).environment(\.colorScheme, .light)
        let host = NSHostingView(rootView: content)
        host.frame = NSRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false; window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        XCTAssertGreaterThan(host.bounds.height, 100)
        XCTAssertLessThan(host.bounds.height, 330)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            .write(to: URL(fileURLWithPath: "/private/tmp/muster-queue-phone-preview.png"))
        window.close()
    }

    @MainActor
    func testCompactWrapUpFitsPhoneAndDesktopWidths() throws {
        let interaction = Muster_V1_PendingInteraction.with {
            $0.id = "question:wrap"; $0.kind = "question"; $0.optional = true
            $0.prompt = "六轮检查已完成。恢复后连接正常，仍有一项需要复测。"
            $0.questions = [.with {
                $0.id = "next"; $0.prompt = "要调整设置并再次运行检查吗？"
                $0.allowText = true
                $0.options = ["调整并复测", "先不改"].map { label in
                    .with { $0.id = label; $0.label = label; $0.description_p = label }
                }
            }]
        }
        for width: CGFloat in [320, 736] {
            let view = InteractionCard(interaction: interaction, compactWrapUp: true, submitting: false,
                                       error: "", outcomeUnknown: false, respond: { _, _ in })
                .frame(width: width).environment(\.colorScheme, .dark)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let image = try XCTUnwrap(renderer.cgImage)
            XCTAssertEqual(image.width, Int(width * renderer.scale))
            let height = CGFloat(image.height) / renderer.scale
            XCTAssertGreaterThan(height, 85, "The wrap-up should open with its actions visible")
            XCTAssertLessThan(height, 180, "A single choice should not require a full questionnaire")
            try XCTUnwrap(NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]))
                .write(to: FileManager.default.temporaryDirectory
                    .appendingPathComponent("muster-wrap-up-\(Int(width)).png"))
        }
    }

    @MainActor
    func testRenderQuestionCardsAtPhoneWidth() throws {
        let interaction = Muster_V1_PendingInteraction.with {
            $0.id = "question:render"; $0.kind = "question"
            $0.questions = [Muster_V1_InteractionQuestion.with {
                $0.id = "key"; $0.header = "密钥方向"; $0.prompt = "新密钥机制中，应该向沙箱提供哪种密钥？"; $0.allowText = true
                $0.options = [Muster_V1_QuestionOption.with {
                    $0.id = "0"; $0.label = "公钥给沙箱（推荐）"; $0.description_p = "私钥保留在受保护的服务端，沙箱仅验证签名。"
                }, Muster_V1_QuestionOption.with { $0.id = "1"; $0.label = "其他配置" }]
            }, Muster_V1_InteractionQuestion.with {
                $0.id = "clients"; $0.header = "客户端"; $0.prompt = "需要支持哪些设备？"; $0.multiSelect = true; $0.allowText = true
                $0.options = ["Mac", "iPhone"].map { value in Muster_V1_QuestionOption.with { $0.id = value; $0.label = value } }
            }]
        }
        var optional = interaction
        optional.optional = true
        let folded = NSHostingView(rootView: InteractionCard(interaction: optional, submitting: false, error: "", outcomeUnknown: false, respond: { _, _ in }).frame(width: 390))
        XCTAssertLessThan(folded.fittingSize.height, 100, "Optional questions must start collapsed")
        for style in ConversationStyle.allCases {
            let content = InteractionCard(interaction: interaction, submitting: false, error: "提交失败时保留所选答案，可检查后重试。", outcomeUnknown: false, respond: { _, _ in })
                .padding(12).frame(width: 390)
                .environment(\.conversationStyle, style).environment(\.colorScheme, .light)
            let host = NSHostingView(rootView: content)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false; window.contentView = host
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.2))
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            XCTAssertGreaterThan(bitmap.pixelsHigh, 400)
            try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
                .write(to: URL(fileURLWithPath: "/private/tmp/muster-question-\(style.rawValue)-preview.png"))
            window.close()
        }
    }

    @MainActor
    func testCatalogRowsHaveConsistentHeightAcrossProviders() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("catalog-layout-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let core = try MusterCore(config: .phone(dir: directory, name: "catalog fixture"),
                                  keys: SoftwareKeys(), onViewModel: { _ in }, onEffect: { _, _ in })
        defer { core.shutdown() }

        for width: CGFloat in [320, 736] {
            var heights: [Int] = []
            for provider in ["Claude", "Codex", "DeepSeek"] {
                let row = Muster_App_AgentCatalogRow.with {
                    $0.sourceLabel = "\(provider) · Device A"
                    // A launch badge must not change the row height.
                    $0.launchLabel = provider == "Claude" ? "CLI" : ""
                    $0.session = .with {
                        $0.provider = provider.lowercased()
                        $0.title = "Review the build output and the pending changes"
                        $0.state = "waiting_approval"
                        $0.cwd = "/Projects/Example/Modules/Components"
                        $0.updatedUnix = 1_790_572_800
                        $0.searchSnippet = "One matching line from the conversation"
                    }
                }
                let view = CatalogSessionRow(core: core, row: row, displayMinute: 0).frame(width: width)
                let image = try XCTUnwrap(ImageRenderer(content: view).cgImage)
                XCTAssertEqual(image.width, Int(width))
                heights.append(image.height)
            }
            XCTAssertEqual(Set(heights).count, 1, "Provider rows differ at width \(width)")
        }
    }

    @MainActor
    func testRenderPhoneWidthCatalogAndMarkdownTurn() throws {
        var vm = ViewModel()
        vm.agents.deviceID = "*"
        vm.network.members = ["Mac-B", "Mac-C", "Mac-A"].map { name in
            Muster_V1_MemberView.with { $0.deviceID = name; $0.name = name; $0.kind = "desktop"; $0.connected = true }
        }
        vm.serviceDevices = vm.network.members
        vm.devicePicker = Muster_App_DevicePickerView.with { picker in
            picker.devices = vm.serviceDevices.map { m in
                Muster_App_DeviceChoice.with { $0.deviceID = m.deviceID; $0.name = m.name; $0.kind = m.kind; $0.online = true; $0.detail = "Online" }
            }
            picker.online = 3
        }
        vm.network.members.append(Muster_V1_MemberView.with { $0.deviceID = "phone"; $0.name = "iPhone"; $0.kind = "phone" })
        let session = Muster_V1_AgentSession.with {
            $0.id = "session"; $0.provider = "codex"; $0.title = "Mac and iOS development"
            $0.deviceName = "Mac-B"; $0.cwd = "/Projects/Muster"; $0.state = "idle"
        }
        let markdown = Muster_V1_AgentMessage.with {
            $0.id = "reply"; $0.role = "assistant"; $0.kind = "text"
            $0.text = """
            ## Live chat is ready
            **Markdown** supports lists, links and `inline code`.
            - Device tabs above the agent list
            - Collapsed tools by default

            ```rust
            let ready = true;
            ```

            | Check | Result |
            | --- | --- |
            | Reconnect | Passed |
            | Messages | In order |
            """
        }
        let footer = Muster_V1_AgentMessage.with {
            $0.id = "summary"; $0.kind = "turn_summary"; $0.tsUnix = 1790572991
            $0.usage = Muster_V1_TurnUsage.with {
                $0.model = "gpt-6-astra"; $0.tokensKnown = true
                $0.inputTokens = 34658; $0.outputTokens = 8; $0.cacheHitPercent = 99.35
                $0.costKnown = true; $0.costSource = "estimated"; $0.costUsd = 0.037092
                $0.pricingDate = "2026-09-28"
            }
        }
        let content = VStack(alignment: .leading, spacing: 16) {
            Text("Agents").font(.largeTitle.bold())
            DeviceTabs(picker: vm.devicePicker, selected: "*", select: { _ in }, details: { _ in })
            SessionRow(session: session, source: "Codex · Mac-B")
            Divider()
            MessageBubble(message: markdown)
            TurnFooter(message: footer)
        }.padding(16).frame(width: 402).background(Color.white).environment(\.colorScheme, .light)
        let host = NSHostingView(rootView: content)
        let size = host.fittingSize
        host.frame = NSRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        XCTAssertGreaterThan(bitmap.pixelsHigh, 500)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            .write(to: URL(fileURLWithPath: "/private/tmp/muster-agent-interface-preview.png"))
        window.close()
    }
}
#endif

#if os(macOS)
extension AgentRenderingTests {
    @MainActor
    func testOrcaPresentationAtPhoneAndDesktopWidths() throws {
        let reasoning = Muster_App_ChatBlock.with {
            $0.id = "reason"; $0.defaultExpanded = true; $0.kind = "reasoning"; $0.title = "Reasoning"
            $0.message = .with { $0.text = "检查失败的测试，并核对变更范围。" }
        }
        let reply = Muster_V1_AgentMessage.with {
            $0.id = "answer"; $0.role = "assistant"
            $0.text = "已修复会话展示。**正文保持可见**，工具详情按需展开。\n\n- 保留流式更新\n- 显示准确的文件差异"
        }
        let activity = Muster_App_ChatBlock.with {
            $0.id = "tools"; $0.defaultExpanded = true; $0.kind = "activity"; $0.title = "1 command · 2 file reads"
            $0.activityRows = [.with {
                $0.id = "call"; $0.title = "shell · cargo test -p muster-agent"; $0.toolName = "shell"
                $0.category = "shell"; $0.detail = "cargo test -p muster-agent"; $0.status = "failed"
                $0.output = "1 test failed: stale prompt revision"; $0.isResult = true
            }]
        }
        let diff = Muster_App_ChatDiffFile.with {
            $0.id = "file"; $0.path = "src/session/render.rs"; $0.added = 2; $0.removed = 1
            $0.patch = "@@ -41 +41,2 @@\n-old\n+new\n+你好 🛠️"
            $0.lines = [
                .with { $0.kind = "meta"; $0.text = "@@ -41 +41,2 @@" },
                .with { $0.kind = "delete"; $0.oldLine = 41; $0.text = "let collapsed = true;" },
                .with { $0.kind = "add"; $0.newLine = 41; $0.text = "let collapsed = false;" },
                .with { $0.kind = "add"; $0.newLine = 42; $0.text = "// 你好 🛠️" }
            ]
        }
        for width: CGFloat in [390, 760] {
            for scheme in [ColorScheme.light, .dark] {
                let content = VStack(alignment: .leading, spacing: 16) {
                    MessageBubble(message: .with { $0.role = "user"; $0.text = "优化会话展示" })
                    ReasoningRow(block: reasoning)
                    ActivityGroup(block: activity)
                    SessionDiffCard(file: diff, expanded: true)
                    MessageBubble(message: reply)
                }.padding(20).frame(width: width)
                    .background(scheme == .dark ? Color(white: 0.13) : .white)
                    .environment(\.colorScheme, scheme)
                let host = NSHostingView(rootView: content)
                host.frame = NSRect(origin: .zero, size: host.fittingSize)
                XCTAssertEqual(host.frame.width, width, accuracy: 1)
                XCTAssertGreaterThan(host.frame.height, 200)
                let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false; window.contentView = host
                host.layoutSubtreeIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.2))
                let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
                    .write(to: URL(fileURLWithPath: "/private/tmp/muster-orca-render-\(Int(width))-\(scheme == .dark ? "dark" : "light").png"))
                window.close()
            }
        }
    }
}

/// Rendering of the DSH-style session chrome and trace page (ADR 0007).
@MainActor
final class SessionChromeRenderingTests: XCTestCase {
    private func render<V: View>(_ view: V, size: CGSize, scheme: ColorScheme, name: String) throws {
        let content = view
            .environment(\.colorScheme, scheme)
            .frame(width: size.width, height: size.height)
        let host = NSHostingView(rootView: content)
        host.frame = NSRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.25))
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            .write(to: URL(fileURLWithPath: "/private/tmp/\(name).png"))
        window.close()
    }

    private var headerModel: SessionChromeModel {
        var model = SessionChromeModel()
        model.title = "Daily macOS log analysis and automatic repair"
        model.parentTitle = "Parent session"
        model.providerLabel = "DeepSeek"
        model.deviceName = "Studio Mac"
        model.state = "running"
        model.cwd = "/Volumes/Workspace/Projects/muster-logs"
        model.subagentCount = 3
        model.subsessionCount = 2
        model.canInterrupt = true
        model.canChooseModel = true
        model.canBrowseFiles = true
        model.terminalAvailable = true
        return model
    }

    private func traceFixture() -> [Muster_App_TraceSpan] {
        func span(_ id: String, _ kind: String, _ title: String, _ detail: String, _ status: String,
                  _ start: UInt64, duration: UInt64 = 0, known: Bool = false) -> Muster_App_TraceSpan {
            Muster_App_TraceSpan.with {
                $0.id = id; $0.kind = kind; $0.title = title; $0.detail = detail; $0.status = status
                $0.startedUnix = start; $0.endedUnix = start + duration
                $0.durationKnown = known; $0.durationSeconds = duration
                $0.userMessage = kind == "turn" && title == "User message" // Rust flags the opening span
            }
        }
        return [
            span("s1", "turn", "User message", "Please review last night's kernel log and fix the recurring shutdown panic.", "", 1_790_572_800),
            span("s2", "reasoning", "Reasoning", "The panic repeats after sleep/wake. Check the GPU driver frames first.", "", 1_790_572_802),
            span("s3", "tool", "exec_command", "log show --last 6h --predicate 'eventMessage CONTAINS \"panic\"'", "completed", 1_790_572_805, duration: 4, known: true),
            span("s4", "tool", "read_file", "Sources/Driver/Wake.swift", "failed", 1_790_572_812, duration: 2, known: true),
            span("s5", "turn", "Turn completed", "gpt-5 · input 8931 · output 2", "completed", 1_790_572_820, duration: 20, known: true),
            span("s6", "turn", "User message", "Apply the fix and verify it with the synthetic sleep test.", "", 1_790_572_900),
            span("s7", "tool", "write_file", "Sources/Driver/Wake.swift", "completed", 1_790_572_905, duration: 3, known: true),
            span("s8", "turn", "Turn completed", "gpt-5 · input 10422 · output 180", "completed", 1_790_572_930, duration: 25, known: true),
        ]
    }

    private func chatFixture() -> Muster_App_ChatView {
        var chat = Muster_App_ChatView()
        chat.session.id = "session-synthetic"
        chat.session.provider = "deepseek"
        chat.session.title = "Daily macOS log analysis and automatic repair"
        chat.session.state = "running"
        chat.session.deviceID = "studio"
        chat.session.deviceName = "Studio Mac"
        chat.session.cwd = "/Volumes/Workspace/Projects/muster-logs"
        chat.providerLabel = "DeepSeek"
        chat.hasEarlier_p = true
        chat.trace = traceFixture()
        return chat
    }

    func testRenderSessionChromeInBothAppearances() throws {
        for width in [420.0, 1180.0] {
            for scheme in [ColorScheme.light, .dark] {
                let suffix = scheme == .dark ? "dark" : "light"
                let header = SessionChromeFixture(model: headerModel)
                let host = NSHostingView(rootView: header.environment(\.colorScheme, scheme).frame(width: width))
                host.frame = NSRect(origin: .zero, size: host.fittingSize)
                let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.contentView = host
                host.layoutSubtreeIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.25))
                XCTAssertGreaterThanOrEqual(host.bounds.height, 70, "The chrome header must keep its 76pt DSH height")
                let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
                    .write(to: URL(fileURLWithPath: "/private/tmp/muster-session-chrome-\(Int(width))-\(suffix).png"))
                window.close()
            }
        }
    }

    func testRenderIntegratedSessionScreen() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("muster-session-chrome-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let core = try MusterCore(config: .phone(dir: dir, name: "chrome fixture"),
                                  keys: SoftwareKeys(),
                                  onViewModel: { _ in },
                                  onEffect: { _, _ in })
        defer { core.shutdown() }
        var vm = ViewModel()
        var chat = chatFixture()
        chat.messageCount = 2
        chat.timeline = [
            Muster_App_ChatBlock.with {
                $0.id = "user"; $0.kind = "message"
                $0.message = Muster_V1_AgentMessage.with {
                    $0.id = "user"; $0.role = "user"; $0.kind = "text"
                    $0.text = "The shutdown panic repeated again last night. Please check the driver and apply the fix."
                    $0.tsUnix = 1_790_572_800
                }
            },
            Muster_App_ChatBlock.with {
                $0.id = "assistant"; $0.kind = "message"
                $0.message = Muster_V1_AgentMessage.with {
                    $0.id = "assistant"; $0.role = "assistant"; $0.kind = "text"
                    $0.text = "I checked the wake path. The GPU driver frames point at a race after sleep; the fix is queued and the synthetic sleep test is running."
                    $0.tsUnix = 1_790_572_830
                }
            },
        ]
        vm.chat = chat
        for scheme in [ColorScheme.light, .dark] {
            let suffix = scheme == .dark ? "dark" : "light"
            try render(ChatView(core: core, vm: vm).environment(\.conversationStyle, .deepseek),
                       size: CGSize(width: 1180, height: 760), scheme: scheme,
                       name: "muster-session-integrated-\(suffix)")
        }
    }

    /// ADR 0012: the compact header keeps every view tab visible at phone
    /// width, and the DeepSeek style draws process rows as DSH's Chat does.
    func testRenderCompactHeaderAndDeepSeekProcessRows() throws {
        let reasoning = Muster_App_ChatBlock.with {
            $0.id = "reason"; $0.kind = "reasoning"; $0.title = "Thought for 4s"
            $0.message = .with { $0.text = "The panic repeats after sleep/wake. Check the GPU driver frames first." }
        }
        let row = Muster_App_ChatActivityRow.with {
            $0.id = "call"; $0.title = "Ran log show --last 6h"; $0.toolName = "bash"; $0.category = "shell"
            $0.detail = "log show --last 6h --predicate 'eventMessage CONTAINS \"panic\"'"
            $0.output = "panic(cpu 2 caller 0xfffffe0012345678): GPU wake timeout"
            $0.status = "completed"; $0.isResult = true
        }
        let failed = Muster_App_ChatActivityRow.with {
            $0.id = "read"; $0.title = "Read Sources/Driver/Wake.swift"; $0.toolName = "read"
            $0.category = "read"; $0.detail = "Sources/Driver/Wake.swift"; $0.status = "failed"
            $0.output = "No such file or directory"; $0.isResult = true
        }
        let activity = Muster_App_ChatBlock.with {
            $0.id = "tools"; $0.kind = "activity"; $0.title = "1 command · 1 file read"
            $0.activityRows = [row, failed]
        }
        for scheme in [ColorScheme.light, .dark] {
            let suffix = scheme == .dark ? "dark" : "light"
            let content = VStack(alignment: .leading, spacing: 12) {
                CompactChromeFixture(model: headerModel)
                VStack(alignment: .leading, spacing: DeepSeekChat.rowGap) {
                    MessageBubble(message: .with { $0.role = "user"; $0.text = "Check last night's shutdown panic." })
                    ReasoningRow(block: reasoning, expanded: true)
                    ActivityGroup(block: activity, expanded: true)
                    ToolActivityRow(row: row, expanded: true)
                    MessageBubble(message: .with { $0.role = "assistant"; $0.text = "The GPU wake path times out after sleep." })
                }.padding(.horizontal, 16)
                Spacer(minLength: 0)
            }
            .background(ChatPalette(scheme: scheme, style: .deepseek).canvas)
            .environment(\.conversationStyle, .deepseek)
            try render(content, size: CGSize(width: 390, height: 760), scheme: scheme,
                       name: "muster-deepseek-rows-390-\(suffix)")
        }
    }

    func testRenderTracePageInBothAppearances() throws {
        let chat = chatFixture()
        for scheme in [ColorScheme.light, .dark] {
            let suffix = scheme == .dark ? "dark" : "light"
            try render(SessionTraceScreen(chat: chat, loadEarlier: {}),
                       size: CGSize(width: 1180, height: 720), scheme: scheme,
                       name: "muster-session-trace-\(suffix)")
        }
    }
}

private struct SessionChromeFixture: View {
    let model: SessionChromeModel
    @State private var selected = "Conversation"

    var body: some View {
        SessionChromeHeader(model: model, selected: $selected, actions: SessionChromeActions())
    }
}

private struct CompactChromeFixture: View {
    let model: SessionChromeModel
    @State private var selected = "Subagents"

    var body: some View {
        SessionChromeHeader(model: model, selected: $selected, actions: SessionChromeActions(), compact: true)
    }
}
#endif
