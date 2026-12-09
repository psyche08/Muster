// General settings: what is installed, how it updates, and the open-source
// projects it ships (ADR 0373). Display only: the version and commit are the
// device's own build report from Rust, and the update state is the Rust
// DesktopUpdateView; nothing here decides whether an update is valid.
#if canImport(SwiftUI)
import MusterCore
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// One third-party package in the generated acknowledgements list.
struct Acknowledgement: Hashable, Identifiable {
    let name: String
    let version: String
    let license: String
    let url: String
    var id: String { "\(name) \(version)" }
}

enum Acknowledgements {}

/// The colored tile a settings category shows, like System Settings.
struct SettingsIcon: View {
    let systemImage: String
    let tint: Color
    var size: CGFloat = 22

    var body: some View {
        Image(systemName: systemImage)
            .font(.system(size: size * 0.55, weight: .semibold))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(tint.gradient, in: RoundedRectangle(cornerRadius: size * 0.27, style: .continuous))
            .accessibilityHidden(true)
    }
}

/// The installed build at the top of General: icon, name, version, commit.
struct SettingsAppCard: View {
    let device: Muster_V1_DeviceInfo

    private var version: String {
        if !device.version.isEmpty { return device.version }
        return Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    }

    private var summary: String {
        var lines = ["Muster \(version.isEmpty ? "—" : version)"] // i18n: build identifier copied for reports
        if !device.commit.isEmpty { lines.append("commit \(device.commit)") } // i18n: build identifier copied for reports
        return lines.joined(separator: " · ")
    }

    var body: some View {
        HStack(spacing: 14) {
            MusterMark(size: 56)
            VStack(alignment: .leading, spacing: 3) {
                Text("Muster").font(.title3.weight(.semibold))
                Text(version.isEmpty ? "版本未报告" : "版本 \(version)")
                    .font(.callout).foregroundStyle(.secondary)
                if !device.commit.isEmpty {
                    Text(device.commit)
                        .font(.caption.monospaced()).foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .accessibilityLabel("Commit \(device.commit)")
                }
            }
            Spacer(minLength: 0)
            Button { copyToPasteboard(summary) } label: {
                Label("复制版本信息", systemImage: "doc.on.doc").labelStyle(.iconOnly)
            }
            .buttonStyle(.borderless)
            .help("复制版本与 commit")
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("settings-app-card")
    }
}

/// The Rust DesktopUpdateView rendered as one section of General.
struct SettingsUpdateSection: View {
    let core: MusterCore
    let update: Muster_App_DesktopUpdateView

    var body: some View {
        Section {
            Toggle("自动更新", isOn: Binding(
                get: { update.automatic },
                set: { on in
                    UserDefaults.standard.set(on, forKey: AutoUpdatePreference.key)
                    core.desktopUpdate(on ? .autoOn : .autoOff)
                }
            ))
            LabeledContent("状态") {
                HStack(spacing: 6) {
                    if ["checking", "downloading", "waiting", "installing"].contains(update.status) {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: statusIcon).foregroundStyle(statusTint)
                    }
                    Text(updateStatusText(update.status))
                }
            }
            if !update.version.isEmpty { LabeledContent("新版本", value: update.version) }
            if !update.error.isEmpty {
                Text(update.error).font(.footnote).foregroundStyle(.red).textSelection(.enabled)
            }
            if update.canCheck || update.canDownload || update.canInstall {
                HStack {
                    if update.canCheck { Button("检查更新") { core.desktopUpdate(.check) } }
                    if update.canDownload { Button("下载更新") { core.desktopUpdate(.download) } }
                    if update.canInstall {
                        Button("安装并重启 Muster") { core.desktopUpdate(.install) }.buttonStyle(.borderedProminent)
                    }
                }
            }
        } header: {
            Text("更新")
        } footer: {
            if update.automatic {
                Text("每小时检查一次签名更新，有更新就下载，并在没有进行中的工作（发送、终端连接、Locked Use、CLI 回合、远程桌面）时立即安装并重启 Muster，锁屏时也会进行。")
            }
        }
    }

    private var statusIcon: String {
        switch update.status {
        case "current": "checkmark.circle.fill"
        case "available", "ready", "deferred": "arrow.down.circle.fill"
        case "error": "exclamationmark.triangle.fill"
        default: "arrow.triangle.2.circlepath"
        }
    }

    private var statusTint: Color {
        switch update.status {
        case "current": .green
        case "available", "ready", "deferred": .accentColor
        case "error": .orange
        default: .secondary
        }
    }
}

func updateStatusText(_ status: String) -> String {
    switch status {
    case "checking": String(localized: "正在检查更新…")
    case "available": String(localized: "有新版本可用")
    case "downloading": String(localized: "正在下载并验证更新…")
    case "ready": String(localized: "更新已就绪，安装将短暂中断远程连接")
    case "waiting": String(localized: "正在等待保护事务结束，后台服务保持运行…")
    case "deferred": String(localized: "更新已就绪，当前工作结束后自动安装并重启")
    case "installing": String(localized: "正在安装并重启…")
    case "current": String(localized: "已是最新版本")
    case "error": String(localized: "更新未完成，可重试")
    default: String(localized: "从 linsheng.dev 获取签名更新")
    }
}

/// Every third-party open-source package Muster ships, with its license.
struct AcknowledgementsView: View {
    @State private var query = ""

    private func filtered(_ items: [Acknowledgement]) -> [Acknowledgement] {
        let needle = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !needle.isEmpty else { return items }
        return items.filter { $0.name.lowercased().contains(needle) || $0.license.lowercased().contains(needle) }
    }

    var body: some View {
        List {
            Section {
                Text("Muster 构建于这些开源项目之上，感谢它们的作者与维护者。Muster 本身以 Apache-2.0 许可发布。")
                    .font(.callout).foregroundStyle(.secondary)
            }
            let swift = filtered(Acknowledgements.swiftPackages)
            if !swift.isEmpty {
                Section("Swift 包（\(swift.count)）") { ForEach(swift) { AcknowledgementRow(item: $0) } }
            }
            let rust = filtered(Acknowledgements.rustCrates)
            if !rust.isEmpty {
                Section("Rust crate（\(rust.count)）") { ForEach(rust) { AcknowledgementRow(item: $0) } }
            }
            let scripts = filtered(Acknowledgements.bundledScripts)
            if !scripts.isEmpty {
                Section("内置脚本（\(scripts.count)）") { ForEach(scripts) { AcknowledgementRow(item: $0) } }
            }
        }
        .searchable(text: $query, prompt: "搜索项目或许可证")
        .navigationTitle("开源致谢")
        .accessibilityIdentifier("settings-acknowledgements")
    }
}

private struct AcknowledgementRow: View {
    let item: Acknowledgement
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button {
            // Package metadata links are web pages; nothing else is opened.
            if let url = URL(string: item.url), ["https", "http"].contains(url.scheme?.lowercased()) {
                openURL(url)
            }
        } label: {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name).foregroundStyle(.primary)
                    Text(item.license).font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Text(item.version).font(.caption.monospaced()).foregroundStyle(.secondary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(item.url)
    }
}
#endif
