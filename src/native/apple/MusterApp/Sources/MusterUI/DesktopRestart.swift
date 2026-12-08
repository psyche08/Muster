#if os(macOS)
import AppKit

/// OS lifecycle adapter. Rust decides when a restart is allowed. A detached
/// relauncher waits for this exact UI PID; it never kills other applications.
@MainActor
enum DesktopRestart {
    private static var relaunching = false

    static func schedule() throws {
        NSLog("muster: restart: scheduling")
        guard !relaunching else {
            throw NSError(domain: "Muster", code: 3, userInfo: [NSLocalizedDescriptionKey: "Muster 正在重启，请稍候。"])
        }
        guard MacInstall.isInstalled else {
            throw NSError(domain: "Muster", code: 1, userInfo: [NSLocalizedDescriptionKey: "请从 /Applications/Muster.app 重启。"])
        }
        // Do not terminate the UI if its launchd service cannot be restarted.
        let service = MacInstall.daemonService
        let probe = Process()
        probe.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        probe.arguments = ["print", service]
        probe.standardOutput = FileHandle.nullDevice
        probe.standardError = FileHandle.nullDevice
        try probe.run()
        probe.waitUntilExit()
        guard probe.terminationStatus == 0 else {
            throw NSError(domain: "Muster", code: 2, userInfo: [NSLocalizedDescriptionKey: "Muster 后台服务未注册，请先允许后台运行。"])
        }
        relaunching = true
        let relaunch = Process()
        relaunch.executableURL = URL(fileURLWithPath: "/bin/sh")
        // Values are separate argv entries, never interpolated shell source.
        relaunch.arguments = ["-c", """
        log="$HOME/Library/Logs/Muster/relaunch.log"
        echo "$(date '+%Y-%m-%dT%H:%M:%S%z') wait app=$1 service=$2" >> "$log"
        i=0
        while kill -0 "$1" 2>/dev/null; do
          i=$((i+1))
          if [ "$i" -ge 10 ]; then
            echo "$(date '+%Y-%m-%dT%H:%M:%S%z') app did not exit; terminating" >> "$log"
            /bin/kill -TERM "$1" 2>/dev/null || true
            sleep 2
            /bin/kill -KILL "$1" 2>/dev/null || true
            break
          fi
          sleep 1
        done
        echo "$(date '+%Y-%m-%dT%H:%M:%S%z') restarting daemon" >> "$log"
        /bin/launchctl kill SIGTERM "$2" 2>/dev/null || true
        sleep 2
        /bin/launchctl kickstart "$2" || echo "$(date '+%Y-%m-%dT%H:%M:%S%z') daemon kickstart failed" >> "$log"
        echo "$(date '+%Y-%m-%dT%H:%M:%S%z') opening app" >> "$log"
        exec /usr/bin/open -n "$3"
        """, "muster-relaunch", String(getpid()), service, Bundle.main.bundleURL.path]
        relaunch.standardInput = FileHandle.nullDevice
        relaunch.standardOutput = FileHandle.nullDevice
        relaunch.standardError = FileHandle.nullDevice
        do {
            try relaunch.run()
        } catch {
            relaunching = false
            throw error
        }
        NSLog("muster: restart: relauncher started for pid %d", getpid())
    }

    /// Ends any presented sheet's modal session, then terminates. If AppKit
    /// defers the termination, the process exits anyway so the relauncher does
    /// not wait for the full timeout.
    static func quit() {
        NSLog("muster: restart: quitting")
        NSApplication.shared.abortModal()
        NSApplication.shared.terminate(nil)
        DispatchQueue.global().asyncAfter(deadline: .now() + 2) {
            NSLog("muster: restart: terminate did not finish; exiting")
            exit(0)
        }
    }
}

/// Platform-only launchd lifecycle for the component's bundle replacement.
@MainActor
enum DesktopUpdateLifecycle {
    private static var stopped = false
    static func prepare() async throws {
        guard MacInstall.isInstalled else {
            throw NSError(domain: "Muster", code: 1, userInfo: [NSLocalizedDescriptionKey: "请从 /Applications/Muster.app 安装更新。"])
        }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        process.arguments = ["bootout", MacInstall.daemonService]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        let status: Int32 = try await withCheckedThrowingContinuation { continuation in
            process.terminationHandler = { child in continuation.resume(returning: child.terminationStatus) }
            do { try process.run() } catch { continuation.resume(throwing: error) }
        }
        guard status == 0 else {
            throw NSError(domain: "Muster", code: Int(status), userInfo: [NSLocalizedDescriptionKey: "无法停止 Muster 后台服务，未安装更新。"])
        }
        stopped = true
    }
    static func restoreService() {
        guard stopped else { return }
        stopped = false
        // A user job also supports installations predating SMAppService.
        let child = Process()
        child.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        child.arguments = ["submit", "-l", MacInstall.daemonLabel, "--", MacInstall.daemon, "--log"]
        do { try child.run() } catch { NSLog("Muster service recovery failed: %@", error.localizedDescription) }
    }
}
#endif
