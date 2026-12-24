# Muster

[English](README.md) | **简体中文**

Muster 是一个跨设备的智能体工作区。它把你的 Mac、Windows 电脑、Linux
服务器和手机连成一个私有网络，网络成员以硬件密钥标识；你可以在任何一台设备上
查看和操作另一台设备上的编程智能体、终端和桌面。

- [功能与使用](#功能与使用)：[功能](#功能)、[支持的平台](#支持的平台)、
  [安装](#安装)、[开始使用](#开始使用)、[使用 Muster](#使用-muster)
- [开发与文档](#开发与文档)

本文是 [README.md](README.md) 的中文译本，两者内容一致；其余仓库文档均为英文。

## 功能与使用

### 功能

- **私有设备网络。** 每台设备都有一把不可导出的硬件密钥（Secure Enclave、
  Android Keystore/StrongBox、HUKS 或 TPM）。设备之间通过二维码或文本邀请配对，
  通信端到端加密，帮助设备相互连接的中继服务器不被信任。管理员决定每个成员能做
  什么，被撤销的设备会在数秒内断开。
- **桌面之间的虚拟 IP。** 每台桌面成员都有一个稳定的虚拟 IP，SSH、VNC 等普通软件
  可以直接使用，访问范围限于你授权的端口。手机不使用 VPN，而是用内置的 SSH 客户端。
- **在其他设备上使用智能体会话。** 在手机或另一台电脑上查看和控制 Codex、Claude
  桌面应用（以及 DeepSeek Harness 和 Orca 应用）中的会话：阅读对话、发送提示、
  处理审批、中断执行。Muster 也可以在你指定的目录里自己运行 Codex 和 Claude Code
  命令行，并列出 ChatGPT 和 Claude 桌面应用中的普通对话。
- **远程终端。** 查看并输入 Mac 上的 iTerm2、Ghostty 和 tmux 终端，以及 Windows
  和 Linux 上的 shell（包括 WSL）。
- **锁屏使用（Locked Use）。** 在屏幕已锁定的 Mac 上操作桌面应用：在短时有效的
  签名授权下，Mac 在黑色遮罩下短暂解锁、完成操作后重新锁定。
- **远程桌面。** 从另一台电脑、iPhone 或鸿蒙手机查看或控制 Mac、Windows 桌面，
  仅查看和可控制两种权限按设备分别授予。
- **文件保护（macOS）。** 通过可选的 Endpoint Security 扩展，阻止指定程序访问
  指定的文件和文件夹。
- **键鼠与显示器（macOS）。** 在多台 Mac 之间共用一套键盘鼠标，并在菜单栏调节
  显示器亮度。
- **Chrome 集成。** 浏览器扩展让智能体在同一套授权下操作网页。

### 支持的平台

| 平台 | 功能 |
|---|---|
| macOS 14 及以上，Apple 芯片 | 完整桌面端：应用、守护进程和命令行；提供智能体、终端、锁屏使用、远程桌面和文件保护 |
| Windows x64 | 完整桌面端：应用、守护进程和命令行；提供 Claude 和 ChatGPT 桌面应用中的对话、终端和远程桌面 |
| Linux | 无界面的网络节点和服务器，带终端仪表盘（`muster tui`）；需要 TPM 2.0 |
| iPhone 和 iPad | 客户端：智能体、终端、远程桌面查看、SSH |
| Android | 客户端：智能体、终端、SSH |
| 鸿蒙（HarmonyOS） | 客户端：智能体、终端、远程桌面查看、SSH |

手机只作为客户端：它们连接桌面，自身不提供智能体或终端服务。

### 安装

Muster 在两个地方发布，两处提供相同的版本；详见
[Desktop updates](docs/DESKTOP_UPDATES.md) 和
[ADR 0021](docs/adr/0021-updates-and-distribution.md)（英文）。

- **[GitHub Releases](https://github.com/psyche08/Muster/releases)** 提供 Mac 安装包
  （`Muster-<version>-macos-arm64.zip`）和 `SHA256SUMS` 文件；该版本发布了的话，
  还有 Android APK、鸿蒙 HAP 和 Windows MSI。每个 Release 都列出了它包含的文件。
- **下载页 <https://linsheng.dev:8443/muster/>** 提供 Mac 安装包、面向已登记设备的
  iPhone 和 iPad 安装，以及（协同发布时的）Windows MSI 和 Android APK。

**macOS。** 从任一处下载 Mac 安装包，解压后把 `Muster.app` 移到 `/Applications`。
两处的安装包都是同一提交的公证构建，都从同一个签名更新源自动更新（设置 ›
Muster Updates；**Automatic updates** 默认开启）。两者只有一处不同：下载站的构建会把
发布者的策略作为可编辑的草稿填入[文件保护](docs/FILE_PROTECTION.md)页面，GitHub
的构建则从空白开始。在你安装之前，草稿不会生效；从 GitHub 安装的 Mac 会在第一次
自动更新时换成下载站的构建。请安装发布的安装包，不要用自己编译的版本：只有发布的
安装包能自动更新。

**Windows。** 下载 x64 MSI 和对应的 `Install-MsiChannel-<version>.ps1` 脚本，核对
发布的 SHA-256 值，然后按 [Windows README](src/native/windows/README.md#install-or-update)
在管理员 PowerShell 中运行脚本。之后的更新通过 `MusterUpdate` 服务安装，无需再次
提供管理员权限。

**iPhone 和 iPad。** 在已登记的设备上从下载页安装。另有通过 TestFlight 单独分发的构建。

**Android。** 从 GitHub Release 安装 `Muster-<version>-android.apk`。

**鸿蒙。** 安装走华为的指定设备发布，只有列在其描述文件中、并打开了开发者模式的
设备才能安装；详见[鸿蒙 README](src/native/harmonyos/muster/README.md)（英文）。

手机不会自动更新。发布新版本后，应用每天最多提醒一次，并打开对应的安装页面。

### 开始使用

1. **在一台桌面上安装 Muster 并授予权限。** 在 Mac 上，首次启动会显示设置面板：
   在“隐私与安全性 › 辅助功能”中允许 `musterd`，在“登录项”中批准 Muster 的后台服务
   （用于锁屏使用）；如需 iTerm2 终端，再打开 iTerm2 的 Python API。详见
   [Mac setup](docs/MAC_SETUP.md)。
2. **配对其他设备。** 管理员设备显示二维码，用新设备扫码。两台桌面之间改用文本
   邀请：在桌面应用中选择 **Join with an invite**，或在命令行运行 `muster invite`
   和 `muster join <invite>`。管理员在接受新设备前会审核它，并选择它能做什么。详见
   [Identity and trust](docs/architecture/identity-and-trust.md)。
3. **开启每台桌面提供的服务。** 新的 Windows 桌面默认关闭智能体和终端共享，需要
   手动开启；每台桌面自行决定哪些成员可以使用它的服务。

### 使用 Muster

下表链接的文档均为英文。

| 想要 | 阅读 |
|---|---|
| 打开、跟进和回复智能体会话 | [Agent interface](docs/AGENT_INTERFACE.md)、[Conversation workbench](docs/CONVERSATION_WORKBENCH.md) |
| 启动由 Muster 运行的 Codex 或 Claude Code 命令行会话 | [Native CLI sessions](docs/NATIVE_CLI.md) |
| 在桌面应用中新建、恢复和结束会话 | [Native sessions](docs/NATIVE_SESSIONS.md) |
| 浏览桌面应用的对话和会话 | [Session catalog](docs/CHAT_CATALOG.md) |
| 使用 Orca 应用或 DeepSeek Harness | [Orca adapter](docs/ORCA_ADAPTER.md)、[DeepSeek Harness](docs/DEEPSEEK_HARNESS.md) |
| 使用远程终端 | [Terminals](docs/TERMINAL_DEV.md) |
| 在锁屏的 Mac 上工作 | [Locked Use](docs/LOCKED_USE.md)、[Presence enrollment](docs/PRESENCE_ENROLLMENT.md) |
| 查看或控制另一台桌面 | [Remote desktop](docs/REMOTE_DESKTOP.md) |
| 保护 Mac 上的文件 | [File protection](docs/FILE_PROTECTION.md) |
| 用 Muster 设备密钥登录 SSH | [OpenSSH](docs/OPENSSH.md) |
| 运行 Mac 应用、守护进程和命令行 | [Mac app](docs/MAC_APP.md) |
| 运行 Windows 应用 | [Windows app](docs/WINDOWS_APP.md)、[Windows README](src/native/windows/README.md) |
| 使用手机应用 | [Mobile apps](docs/MOBILE_APPS.md) |
| 使用 Chrome 扩展 | [Browser extension](src/browser/agenthalo-extension/README.md) |
| 在 Mac 上运行 Multica 任务 | [Multica runbook](src/muster/deploy/multica/README.md) |
| 更新 Muster | [Desktop updates](docs/DESKTOP_UPDATES.md) |
| 发送问题报告或查看日志 | [Diagnostics](docs/DIAGNOSTICS.md) |
| 查看每个版本发布了什么 | [Releases](docs/RELEASES.md) |

在 Mac 上，命令行程序是 `Muster.app/Contents/Helpers/muster`，它与本机守护进程通信；
`Contents/MacOS/muster` 是应用本身。

## 开发与文档

- **贡献者和编程智能体须遵守的规则：** [AGENTS.md](AGENTS.md)。业务逻辑放在
  Shared Rust 中，各平台应用保持轻薄。
- **文档索引：** [docs/README.md](docs/README.md)。
- **架构：** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)；crate 结构见
  [docs/MODULES.md](docs/MODULES.md)，传输格式见 [docs/PROTOCOL.md](docs/PROTOCOL.md)，
  威胁模型见 [docs/SECURITY.md](docs/SECURITY.md)。
- **决策记录：** [docs/adr/](docs/adr/README.md)，每个领域一份。
- **构建与测试：**
  - Rust 核心：[src/muster/README.md](src/muster/README.md)（在 `src/muster` 中运行
    `cargo test --workspace`）。
  - 原生应用：先看 [src/native/README.md](src/native/README.md)，再看
    [macOS 和 iOS](src/native/apple/MusterApp/README.md)、
    [Windows](src/native/windows/README.md)、
    [Android](src/native/android/muster/README.md) 和
    [鸿蒙](src/native/harmonyos/muster/README.md) 的 README。
  - 仓库检查：`python3 scripts/check-public-content.py` 和
    `scripts/check-adr.sh origin/main`；CI 运行
    [`.github/workflows/muster.yml`](.github/workflows/muster.yml)。
- **公开内容规则：** [docs/PUBLIC_CONTENT.md](docs/PUBLIC_CONTENT.md)。

## 许可证

[Apache License 2.0](LICENSE)。
