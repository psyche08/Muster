#if os(macOS)
import XCTest
import MusterCore
@testable import MusterUI

/// The macOS adapters of ADR 0018: what launchd and the file system report,
/// and the restart that stops every Muster process (archived ADR 0227 §4).
final class DesktopLaunchAgentTests: XCTestCase {
    func testStartupCodesMatchTheCABI() {
        XCTAssertEqual(DesktopStartup(code: 0), .ready)
        XCTAssertEqual(DesktopStartup(code: 1), .start(needsAdmin: false, automatic: false))
        XCTAssertEqual(DesktopStartup(code: 1 | 16), .start(needsAdmin: true, automatic: false))
        XCTAssertEqual(DesktopStartup(code: 1 | 32), .start(needsAdmin: false, automatic: true))
        XCTAssertEqual(DesktopStartup(code: 2), .migrate(needsAdmin: false))
        XCTAssertEqual(DesktopStartup(code: 2 | 16), .migrate(needsAdmin: true))
        for code: Int32 in [-1, 3, 4, 16, 32, 2 | 32, 64, 1 | 8] {
            XCTAssertNil(DesktopStartup(code: code), "\(code)")
        }
    }

    func testJobOriginComesFromItsPath() {
        let smAppService = """
        gui/501/dev.linsheng.musterd = {
        \tactive count = 2
        \tpath = (submitted by smd.114)
        \ttype = Submitted
        \tmanaged_by = com.apple.xpc.ServiceManagement
        \tstate = running

        \tpid = 4242
        \tstdout path = /dev/null
        }
        """
        XCTAssertEqual(DaemonAgent.job(status: 0, output: smAppService), .init(state: .running, origin: .other))
        let system = """
        gui/501/dev.linsheng.musterd = {
        \tactive count = 0
        \tpath = /Library/LaunchAgents/dev.linsheng.musterd.plist
        \ttype = LaunchAgent
        \tstate = not running
        \tlast exit code = 0
        }
        """
        XCTAssertEqual(DaemonAgent.job(status: 0, output: system), .init(state: .stopped, origin: .system))
        XCTAssertEqual(DaemonAgent.job(status: 113, output: "Bad request.\nCould not find service \"dev.linsheng.musterd\" in domain for user gui: 501\n"),
                       .init(state: .absent, origin: .none))
        // Anything else is not proof the job is gone.
        XCTAssertNil(DaemonAgent.job(status: 1, output: "Operation not permitted"))
    }

    func testMissingSystemJobDoesNotUnregisterTheSharedLabel() throws {
        var operations: [String] = []
        func register(_ job: DaemonAgent.Job) throws -> Int32 {
            try DaemonAgent.register(job: job, bootstrap: { operations.append("bootstrap"); return 0 },
                                     kickstart: { operations.append("kickstart"); return 0 },
                                     removeLegacy: { operations.append("unregister") })
        }
        XCTAssertEqual(try register(.init(state: .absent, origin: .none)), 0)
        XCTAssertEqual(operations, ["bootstrap"])
        operations.removeAll()
        XCTAssertEqual(try register(.init(state: .running, origin: .system)), 0)
        XCTAssertEqual(try register(.init(state: .stopped, origin: .system)), 0)
        XCTAssertEqual(try register(.init(state: .running, origin: .other)), 0)
        XCTAssertEqual(operations, ["kickstart", "unregister", "bootstrap"])
    }

    func testOnlyAnIdenticalRootOwnedFileIsCurrent() {
        let template = Data("<plist/>".utf8)
        XCTAssertEqual(DaemonAgent.agentFile(installed: nil, owner: 0, mode: 0o100644, template: template), .missing)
        XCTAssertEqual(DaemonAgent.agentFile(installed: template, owner: 0, mode: 0o100644, template: template), .current)
        XCTAssertEqual(DaemonAgent.agentFile(installed: Data("<old/>".utf8), owner: 0, mode: 0o100644, template: template), .outdated)
        XCTAssertEqual(DaemonAgent.agentFile(installed: template, owner: 501, mode: 0o100644, template: template), .outdated)
        XCTAssertEqual(DaemonAgent.agentFile(installed: template, owner: 0, mode: 0o100664, template: template), .outdated)
        // launchd refuses a quarantined file, even with the right bytes.
        XCTAssertEqual(DaemonAgent.agentFile(installed: template, owner: 0, mode: 0o100644,
                                             quarantined: true, template: template), .outdated)
        XCTAssertEqual(DaemonAgent.encode(agent: .outdated, job: .init(state: .running, origin: .other)), 2 | 2 << 2 | 2 << 4)
    }

    func testQuarantineAttributeIsDetected() throws {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("muster-xattr-\(UUID().uuidString)")
        try Data().write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        XCTAssertFalse(try DaemonAgent.isQuarantined(url.path))
        let value = "0081;00000000;Muster;"
        XCTAssertEqual(setxattr(url.path, "com.apple.quarantine", value, value.utf8.count, 0, 0), 0)
        XCTAssertTrue(try DaemonAgent.isQuarantined(url.path))
    }

    func testWriterReplacesQuarantinedFileOnlyWithValidPlist() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("muster-agent-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: dir) }
        let target = dir.appendingPathComponent("agent.plist")
        try Data("old".utf8).write(to: target)
        let attr = "0081;00000000;Muster;"
        XCTAssertEqual(setxattr(target.path, "com.apple.quarantine", attr, attr.utf8.count, 0, 0), 0)
        func write(_ plist: String) throws -> Int32 {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/bin/sh")
            process.arguments = ["-c", DaemonAgent.writeAgent, "muster-agent", plist, target.path]
            process.standardError = FileHandle.nullDevice
            try process.run()
            process.waitUntilExit()
            return process.terminationStatus
        }
        XCTAssertNotEqual(try write("bad plist"), 0)
        XCTAssertEqual(try Data(contentsOf: target), Data("old".utf8))
        XCTAssertTrue(try DaemonAgent.isQuarantined(target.path))
        let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>example.fixture</string></dict></plist>\n"
        XCTAssertEqual(try write(plist), 0)
        XCTAssertEqual(try Data(contentsOf: target), Data(plist.utf8))
        XCTAssertFalse(try DaemonAgent.isQuarantined(target.path))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: dir.path), ["agent.plist"])
    }

    func testRestartStopsEveryBundleProcessButTheAppTheCommandLineAndRoot() {
        let bundle = "/Applications/Muster.app"
        let processes: [(pid: pid_t, uid: uid_t, path: String)] = [
            (10, 501, bundle + "/Contents/MacOS/Muster"),
            (11, 501, bundle + "/Contents/MacOS/musterd"),
            (12, 501, bundle + "/Contents/Helpers/muster-panel"),
            (13, 501, bundle + "/Contents/Helpers/muster-browser-host"),
            (14, 501, bundle + "/Contents/Helpers/l4forwarder"),
            (15, 501, bundle + "/Contents/Helpers/muster"),
            (16, 0, bundle + "/Contents/Library/LaunchServices/muster-helper"),
            (17, 502, bundle + "/Contents/MacOS/musterd"),
            (18, 501, "/Applications/Muster.app.old/Contents/MacOS/musterd"),
            (19, 501, "/usr/bin/sleep"),
        ]
        XCTAssertEqual(DesktopRestart.targets(processes, own: 10, uid: 501, bundle: bundle),
                       ["11:musterd", "12:muster-panel", "13:muster-browser-host", "14:l4forwarder"])
    }

    /// The relauncher, with launchctl and open stood in: it waits for the
    /// app, stops each listed process (killing one that ignores SIGTERM),
    /// spares a PID that now runs something else, starts musterd and opens
    /// the app marked as restarted.
    func testRelauncherStopsEveryListedProcessThenReopens() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("muster-restart-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = dir.appendingPathComponent("log")
        for tool in ["launchctl", "open"] {
            let url = dir.appendingPathComponent(tool)
            try "#!/bin/sh\necho \(tool) \"$@\" >> \"\(log.path)\"\n".write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        }
        for helper in ["Muster", "muster-panel", "muster-browser-host"] {
            // A copy of a platform binary is killed at exec; a link runs
            // sleep under the helper's name.
            try FileManager.default.createSymbolicLink(atPath: dir.appendingPathComponent(helper).path, withDestinationPath: "/bin/sleep")
        }
        func running(_ pid: pid_t) -> Bool {
            var status: Int32 = 0
            return waitpid(pid, &status, WNOHANG) == 0
        }
        let app = try spawn(dir.appendingPathComponent("Muster").path, ["0.3"])
        let panel = try spawn(dir.appendingPathComponent("muster-panel").path, ["30"])
        // Ignores SIGTERM (an ignored signal survives exec).
        let stubborn = try spawn("/bin/sh", ["-c", "trap '' TERM; exec \"$0\" 30", dir.appendingPathComponent("muster-browser-host").path])
        let decoy = try spawn("/bin/sleep", ["30"])
        defer { for pid in [app, panel, stubborn, decoy] { kill(pid, SIGKILL); var s: Int32 = 0; waitpid(pid, &s, WNOHANG) } }
        Thread.sleep(forTimeInterval: 0.2)

        let relaunch = Process()
        relaunch.executableURL = URL(fileURLWithPath: "/bin/sh")
        relaunch.arguments = ["-c", DesktopRestart.script, "muster-relaunch", String(app),
                              "gui/501/dev.linsheng.musterd", "/Applications/Muster.app",
                              "\(panel):muster-panel", "\(stubborn):muster-browser-host", "\(decoy):muster-panel"]
        relaunch.environment = ["PATH": "/usr/bin:/bin",
                                "MUSTER_LAUNCHCTL": dir.appendingPathComponent("launchctl").path,
                                "MUSTER_OPEN": dir.appendingPathComponent("open").path,
                                "MUSTER_RELAUNCH_LOG": dir.appendingPathComponent("relaunch.log").path,
                                "MUSTER_STOP_TICKS": "10"]
        // The relauncher waits for the app to go; reap it as it exits.
        DispatchQueue.global().async { _ = self.signalled(app) }
        try relaunch.run()
        relaunch.waitUntilExit()
        XCTAssertEqual(relaunch.terminationStatus, 0)
        XCTAssertEqual(signalled(panel), SIGTERM)
        XCTAssertEqual(signalled(stubborn), SIGKILL)
        XCTAssertTrue(running(decoy), "a PID that runs another program is left alone")
        let lines = try String(contentsOf: log, encoding: .utf8).split(separator: "\n").map(String.init)
        XCTAssertEqual(lines, [
            "launchctl kill SIGTERM gui/501/dev.linsheng.musterd",
            "launchctl kickstart gui/501/dev.linsheng.musterd",
            "open -n /Applications/Muster.app --args --muster-restarted",
        ])
        let relaunchLog = try String(contentsOf: dir.appendingPathComponent("relaunch.log"), encoding: .utf8)
        XCTAssertTrue(relaunchLog.contains("wait app=\(app) service=gui/501/dev.linsheng.musterd"), relaunchLog)
        XCTAssertTrue(relaunchLog.contains("opening app"), relaunchLog)
    }

    /// An app that ignores the exit request is stopped by the relauncher
    /// instead of leaving the restart half-finished.
    func testRelauncherTerminatesAnAppThatDoesNotExit() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("muster-restart-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = dir.appendingPathComponent("log")
        for tool in ["launchctl", "open"] {
            let url = dir.appendingPathComponent(tool)
            try "#!/bin/sh\necho \(tool) \"$@\" >> \"\(log.path)\"\n".write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        }
        // A link runs sleep under the app's name; it ignores SIGTERM (an
        // ignored signal survives exec).
        try FileManager.default.createSymbolicLink(atPath: dir.appendingPathComponent("Muster").path, withDestinationPath: "/bin/sleep")
        let app = try spawn("/bin/sh", ["-c", "trap '' TERM; exec \"$0\" 30", dir.appendingPathComponent("Muster").path])
        defer { kill(app, SIGKILL); var s: Int32 = 0; waitpid(app, &s, WNOHANG) }
        Thread.sleep(forTimeInterval: 0.2)

        let relaunchLog = dir.appendingPathComponent("relaunch.log")
        let relaunch = Process()
        relaunch.executableURL = URL(fileURLWithPath: "/bin/sh")
        relaunch.arguments = ["-c", DesktopRestart.script, "muster-relaunch", String(app),
                              "gui/501/dev.linsheng.musterd", "/Applications/Muster.app"]
        relaunch.environment = ["PATH": "/usr/bin:/bin",
                                "MUSTER_LAUNCHCTL": dir.appendingPathComponent("launchctl").path,
                                "MUSTER_OPEN": dir.appendingPathComponent("open").path,
                                "MUSTER_APP_TICKS": "3",
                                "MUSTER_RELAUNCH_LOG": relaunchLog.path]
        try relaunch.run()
        relaunch.waitUntilExit()
        XCTAssertEqual(relaunch.terminationStatus, 0)
        XCTAssertEqual(signalled(app), SIGKILL)
        let logged = try String(contentsOf: relaunchLog, encoding: .utf8)
        XCTAssertTrue(logged.contains("app did not exit; terminating"), logged)
        XCTAssertTrue(logged.contains("opening app"), logged)
    }

    /// Children start with default signal handling: a test runner may
    /// ignore SIGTERM, and an ignored signal survives exec.
    private func spawn(_ path: String, _ arguments: [String]) throws -> pid_t {
        var attr: posix_spawnattr_t?
        posix_spawnattr_init(&attr)
        defer { posix_spawnattr_destroy(&attr) }
        var all = sigset_t()
        sigfillset(&all)
        var none = sigset_t()
        sigemptyset(&none)
        posix_spawnattr_setsigdefault(&attr, &all)
        posix_spawnattr_setsigmask(&attr, &none)
        posix_spawnattr_setflags(&attr, Int16(POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK))
        let argv = ([path] + arguments).map { strdup($0) } + [nil]
        defer { argv.forEach { free($0) } }
        var pid: pid_t = 0
        let status = posix_spawn(&pid, path, nil, &attr, argv, nil)
        guard status == 0 else { throw NSError(domain: NSPOSIXErrorDomain, code: Int(status)) }
        return pid
    }

    /// The signal that ended `pid`, once it has.
    private func signalled(_ pid: pid_t) -> Int32? {
        var status: Int32 = 0
        guard waitpid(pid, &status, 0) == pid else { return nil }
        return status & 0x7f
    }
}
#endif
