using Microsoft.Win32;
using Muster.App;
using System.Diagnostics;
using System.Security;
using UpdateAction = Muster.App.DesktopUpdateAction.Types.Action;

namespace Muster.Windows;

/// The shell's part of desktop updates (ADR 0088, 0417, 0418): the stored
/// Automatic updates choice and the daemon stop/restart around an install.
/// Shared Rust decides when to check, download and install, verifies the
/// signed feed and package, and starts Windows Installer; nothing here
/// chooses a package, path or time.
internal static class DesktopUpdates
{
    const string PreferenceValue = "AutomaticUpdates";

    /// On unless the person turned it off (ADR 0088).
    internal static bool Automatic
    {
        get
        {
            try { return Registry.GetValue(PowerMenu.PreferenceKey, PreferenceValue, null) is not 0; }
            catch (Exception ex) when (IsPreferenceError(ex)) { return true; }
        }
    }

    /// Stores the choice and returns the intent that tells Rust. A choice that
    /// cannot be saved still applies to this run.
    internal static Intent Choose(bool on)
    {
        try { Registry.SetValue(PowerMenu.PreferenceKey, PreferenceValue, on ? 1 : 0, RegistryValueKind.DWord); }
        catch (Exception ex) when (IsPreferenceError(ex)) { }
        return Action(on ? UpdateAction.AutoOn : UpdateAction.AutoOff);
    }

    internal static Intent Stored() => Action(Automatic ? UpdateAction.AutoOn : UpdateAction.AutoOff);

    internal static Intent Action(UpdateAction action) => new() { DesktopUpdateAction = new() { Action = action } };

    static bool IsPreferenceError(Exception ex) => ex is IOException or SecurityException or UnauthorizedAccessException;

    internal static string Describe(string status) => status switch
    {
        "checking" => "Checking for updates…",
        "available" => "A new version is available",
        "downloading" => "Downloading and verifying the update…",
        "ready" => "Update ready. Installing briefly interrupts remote connections",
        "waiting" => "Waiting for protection work to finish; the background service keeps running…",
        "deferred" => "Update ready. It installs and restarts Muster when the current work ends",
        "installing" => "Installing and restarting…",
        "current" => "Muster is up to date",
        "error" => "The update did not finish. You can try again",
        _ => "Signed updates from linsheng.dev",
    };

    internal const string AutomaticFootnote =
        "Checks for a signed update every hour, downloads it, and installs it and restarts Muster as soon as nothing is " +
        "in progress (a send, a terminal, Locked Use, a CLI turn or a remote desktop), also while the screen is locked.";

    /// Stops this user's daemon started from this installation, and what it
    /// started (vnet helper, terminal hosts), before files are replaced. The
    /// update lease has already drained console work and found nothing in
    /// progress; Windows Installer stops the services itself.
    internal static void StopDaemon(string daemonPath)
    {
        var daemons = Process.GetProcessesByName(Path.GetFileNameWithoutExtension(daemonPath))
            .Where(p => Owned(p, daemonPath)).ToList();
        foreach (var daemon in daemons)
        {
            using (daemon)
            {
                try { daemon.Kill(entireProcessTree: true); }
                catch (InvalidOperationException) when (daemon.HasExited) { continue; }
                if (!daemon.WaitForExit(15000))
                    throw new InvalidOperationException("The Muster background service did not stop.");
            }
        }
    }

    static bool Owned(Process process, string daemonPath)
    {
        try
        {
            using var self = Process.GetCurrentProcess();
            return process.SessionId == self.SessionId &&
                   string.Equals(process.MainModule?.FileName, daemonPath, StringComparison.OrdinalIgnoreCase);
        }
        // Another account's process: not ours to stop.
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException) { return false; }
    }

    internal static void StartDaemon(string daemonPath)
    {
        using var daemon = Process.Start(new ProcessStartInfo(daemonPath, "--log")
            { UseShellExecute = false, CreateNoWindow = true });
    }

    /// A machine adopted from the portable ZIP (ADR 0418) still has the
    /// per-user shortcut and Chrome host registration Apply-Update.cmd made,
    /// both pointing into a versioned directory. When this is the MSI's copy,
    /// drop them so the machine-wide ones apply. Anything else is left alone.
    internal static void AdoptMachineRegistration()
    {
        var programs = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        var managed = Path.Combine(programs, "Muster", "versions", "managed") + Path.DirectorySeparatorChar;
        if (!AppContext.BaseDirectory.Equals(managed, StringComparison.OrdinalIgnoreCase)) return;
        var versioned = new System.Text.RegularExpressions.Regex(
            "^" + System.Text.RegularExpressions.Regex.Escape(Path.Combine(programs, "Muster", "versions")) + @"\\[0-9]+\.[0-9]+\.[0-9]+\\",
            System.Text.RegularExpressions.RegexOptions.IgnoreCase);
        try
        {
            const string host = @"Software\Google\Chrome\NativeMessagingHosts\dev.linsheng.muster.browser";
            using var hive = RegistryKey.OpenBaseKey(RegistryHive.CurrentUser, RegistryView.Registry32);
            bool portable;
            using (var key = hive.OpenSubKey(host))
                portable = key?.GetValue("") is string manifest && versioned.IsMatch(manifest);
            if (portable) hive.DeleteSubKeyTree(host, throwOnMissingSubKey: false);
        }
        catch (Exception ex) when (IsPreferenceError(ex)) { }
        var shortcut = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                                    "Programs", "Muster", "Muster.lnk");
        try
        {
            if (File.Exists(shortcut) && versioned.IsMatch(ShortcutTarget(shortcut))) File.Delete(shortcut);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.Runtime.InteropServices.COMException) { }
    }

    static string ShortcutTarget(string path)
    {
        var type = Type.GetTypeFromProgID("WScript.Shell") ?? throw new IOException("WScript.Shell is unavailable");
        dynamic shell = Activator.CreateInstance(type)!;
        try { return (string)shell.CreateShortcut(path).TargetPath; }
        finally { System.Runtime.InteropServices.Marshal.FinalReleaseComObject(shell); }
    }
}
