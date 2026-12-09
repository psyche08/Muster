#if os(macOS)
import AppKit
import Darwin

/// OS lifecycle adapter for "重启 Muster" (ADR 0227). Rust decides when a
/// restart is allowed. The app snapshots every process of this user that
/// runs from the installed bundle (musterd, muster-panel and the Locked Use
/// watchdog it hosts, muster-browser-host, add-ons), then hands the list to
/// a detached relauncher that waits for this exact UI PID, stops them,
/// starts musterd and opens the app again. It never touches a process that
/// is not Muster's: a PID is only signalled while it still runs a program of
/// the same name.
enum DesktopRestart {
    /// A restart requested while the first relauncher is still starting.
    @MainActor private static var relaunching = false
    /// Left alone: the command line runs the user's own commands, and the
    /// root helper is root's (signalling it would need the password; it
    /// carries no permission that a restart could renew).
    static let spared = ["Contents/Helpers/muster", "Contents/Library/LaunchServices/muster-helper"]

    /// The processes a restart stops, as `pid:name` arguments.
    static func targets(_ processes: [(pid: pid_t, uid: uid_t, path: String)], own: pid_t, uid: uid_t, bundle: String) -> [String] {
        let contents = bundle + "/Contents/"
        let spared = Set(spared.map { bundle + "/" + $0 })
        return processes
            .filter { $0.pid != own && $0.uid == uid && $0.path.hasPrefix(contents) && !spared.contains($0.path) }
            .map { "\($0.pid):\(($0.path as NSString).lastPathComponent)" }
    }

    /// Every process the system lets this user see, with its owner and program.
    static func processes() -> [(pid: pid_t, uid: uid_t, path: String)] {
        let count = proc_listallpids(nil, 0)
        guard count > 0 else { return [] }
        var pids = [pid_t](repeating: 0, count: Int(count) + 64)
        let filled = proc_listallpids(&pids, Int32(pids.count * MemoryLayout<pid_t>.size))
        guard filled > 0 else { return [] }
        var found: [(pid: pid_t, uid: uid_t, path: String)] = []
        var path = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        for pid in pids.prefix(Int(filled)) where pid > 0 {
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.size)
            guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size,
                  proc_pidpath(pid, &path, UInt32(path.count)) > 0 else { continue }
            found.append((pid, info.pbi_uid, String(cString: path)))
        }
        return found
    }

    /// The relauncher. Arguments: the app's PID, the launchd service, the
    /// bundle, then `pid:name` targets. Values are separate argv entries,
    /// never shell source. The app gets ten seconds to exit before SIGTERM,
    /// then two more before SIGKILL; each target gets SIGTERM and ten
    /// seconds, then SIGKILL. Only a PID that still runs a program of the
    /// same name is signalled. MUSTER_LAUNCHCTL, MUSTER_OPEN,
    /// MUSTER_APP_TICKS, MUSTER_STOP_TICKS (tenths of a second) and
    /// MUSTER_RELAUNCH_LOG stand in for the real tools, waits and log in
    /// tests.
    static let script = #"""
    app=$1; service=$2; bundle=$3; shift 3
    launchctl=${MUSTER_LAUNCHCTL:-/bin/launchctl}
    log=${MUSTER_RELAUNCH_LOG:-$HOME/Library/Logs/Muster/relaunch.log}
    note() { echo "$(date '+%Y-%m-%dT%H:%M:%S%z') $*" >> "$log" 2>/dev/null || true; }
    mkdir -p "${log%/*}" 2>/dev/null || true
    alive() { n=$(ps -p "$1" -o comm= 2>/dev/null) && [ "$(basename "$n")" = "$2" ]; }
    app_alive() { alive "$1" Muster; }
    each() { for t in "$@"; do pid=${t%%:*}; name=${t#*:}; alive "$pid" "$name" && return 0; done; return 1; }
    note "wait app=$app service=$service"
    i=0
    while app_alive "$app"; do
      i=$((i+1))
      if [ "$i" -ge "${MUSTER_APP_TICKS:-100}" ]; then
        note "app did not exit; terminating"
        app_alive "$app" && kill -TERM "$app" 2>/dev/null || true
        sleep 2
        app_alive "$app" && kill -KILL "$app" 2>/dev/null || true
        break
      fi
      sleep 0.1
    done
    note "restarting daemon"
    "$launchctl" kill SIGTERM "$service" 2>/dev/null || true
    for t in "$@"; do pid=${t%%:*}; name=${t#*:}; alive "$pid" "$name" && kill -TERM "$pid" 2>/dev/null; done
    i=0
    while each "$@"; do
      i=$((i+1)); [ "$i" -lt "${MUSTER_STOP_TICKS:-100}" ] || break
      sleep 0.1
    done
    for t in "$@"; do pid=${t%%:*}; name=${t#*:}; alive "$pid" "$name" && kill -KILL "$pid" 2>/dev/null; done
    "$launchctl" kickstart "$service" || note "daemon kickstart failed"
    note "opening app"
    exec "${MUSTER_OPEN:-/usr/bin/open}" -n "$bundle" --args --muster-restarted
    """#

    @MainActor
    static func schedule() throws {
        NSLog("muster: restart: scheduling")
        guard !relaunching else {
            throw NSError(domain: "Muster", code: 3, userInfo: [NSLocalizedDescriptionKey: String(localized: "Muster 正在重启，请稍候。")])
        }
        guard MacInstall.isInstalled else {
            throw NSError(domain: "Muster", code: 1, userInfo: [NSLocalizedDescriptionKey: String(localized: "请从 /Applications/Muster.app 重启。")])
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
            throw NSError(domain: "Muster", code: 2, userInfo: [NSLocalizedDescriptionKey: String(localized: "Muster 后台服务未注册，请先完成启动。")])
        }
        let bundle = Bundle.main.bundleURL.path
        let targets = targets(processes(), own: getpid(), uid: getuid(), bundle: bundle)
        NSLog("muster: desktop restart: stopping %@", targets.joined(separator: " "))
        relaunching = true
        let relaunch = Process()
        relaunch.executableURL = URL(fileURLWithPath: "/bin/sh")
        relaunch.arguments = ["-c", script, "muster-relaunch", String(getpid()), service, bundle] + targets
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

    /// Ends a presented sheet's modal session, then terminates. A request
    /// made inside that session can be deferred; the process still exits so
    /// the relauncher does not wait for its timeout.
    @MainActor
    static func quit() {
        NSLog("muster: app exit: quitting")
        NSApplication.shared.abortModal()
        NSApplication.shared.terminate(nil)
        DispatchQueue.global().asyncAfter(deadline: .now() + 2) {
            NSLog("muster: app exit: terminate did not finish; exiting")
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
            throw NSError(domain: "Muster", code: 1, userInfo: [NSLocalizedDescriptionKey: String(localized: "请从 /Applications/Muster.app 安装更新。")])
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
            throw NSError(domain: "Muster", code: Int(status), userInfo: [NSLocalizedDescriptionKey: String(localized: "无法停止 Muster 后台服务，未安装更新。")])
        }
        stopped = true
    }
    static func restoreService() {
        guard stopped else { return }
        stopped = false
        // The system LaunchAgent when it is there (ADR 0227); otherwise a
        // user job, so an installation that has not moved yet keeps a daemon.
        let child = Process()
        child.executableURL = URL(fileURLWithPath: "/bin/launchctl")
        child.arguments = FileManager.default.fileExists(atPath: DaemonAgent.systemPath)
            ? ["bootstrap", "gui/\(getuid())", DaemonAgent.systemPath]
            : ["submit", "-l", MacInstall.daemonLabel, "--", MacInstall.daemon, "--log"]
        do { try child.run() } catch { NSLog("Muster service recovery failed: %@", error.localizedDescription) }
    }
}
#endif
