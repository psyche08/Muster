namespace Muster.Windows;

internal static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        // Before any text is produced: the presence worker's errors are shown too.
        Language.Apply(Language.Read(PowerMenu.PreferenceKey));
        if (args is ["--presence-operation"]) return PresencePrompt.RunWorker();
        // Before any window or runtime (DESKTOP_UPDATES.md): installer hooks
        // may finish an update and exit.
        Core.DesktopUpdateStartup();
        // Velopack reopens an updated app with this marker; it is an ordinary launch.
        if (args is ["--muster-updated"]) args = [];
        ApplicationConfiguration.Initialize();
        Application.SetDefaultFont(WorkspaceStyle.BodyFont);
        bool attach = args is ["--connect-installed"];
        string? fixture = null;
#if MUSTER_ISOLATED_DEVELOPMENT
        fixture = args is ["--connect-isolated", var socket] ? socket : null;
        if (fixture != null)
        {
            // The development daemon prints a new directory under the user's temporary directory.
            string temp = Path.TrimEndingDirectorySeparator(Path.GetTempPath()) + Path.DirectorySeparatorChar;
            if (!Path.IsPathFullyQualified(fixture) || !Path.GetFullPath(fixture).StartsWith(temp, StringComparison.OrdinalIgnoreCase)
                || Path.GetFileName(fixture) != "musterd.sock") return 1;
            string directory = Path.GetDirectoryName(Path.GetFullPath(fixture))!;
            if (!Directory.Exists(directory)) return 1;
            Environment.SetEnvironmentVariable("MUSTER_DIR", Path.Combine(directory, "client"));
        }
#endif
        if (args.Length != 0 && !attach && fixture == null)
        {
            MessageBox.Show(L.F("app_usage", "Muster.exe [--connect-installed]"), "Muster"); // i18n: product name as the title
            return 1;
        }
        if (!attach && fixture == null)
            DesktopUpdates.AdoptMachineRegistration();
        var installed = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Muster", "Muster.exe");
        try
        {
            bool opened = DesktopInstance.Run("Muster.Windows.Desktop.v1",
                () =>
                {
                    var desktop = new Desktop(attach, fixture);
                    if (!attach && fixture == null)
                        desktop.InstallPowerMenu();
                    return desktop;
                }, installed, activateExisting: fixture == null);
            return !opened && fixture != null ? 2 : 0;
        }
        catch (TimeoutException)
        {
            if (fixture != null) return 2;
            MessageBox.Show(L.T("app_already_starting"), "Muster"); // i18n: product name as the title
            return 1;
        }
    }
}
