using System.Diagnostics;
using System.Runtime.InteropServices;
using Muster.App;

namespace Muster.Windows;

internal sealed class BrowserPanel : UserControl
{
    const string ExtensionsAddress = "chrome://extensions/";
    readonly Label connection = new() { AutoSize = true, Name = "BrowserConnection" };
    readonly Label guidance = new() { AutoSize = true };
    readonly TextBox pathBox = new() { Name = "BrowserExtensionFolder", AccessibleName = L.T("browser_extension_folder"), ReadOnly = true, Dock = DockStyle.Fill };
    readonly TextBox request = new() { Name = "BrowserRequest", AccessibleName = L.T("browser_request"),
        Multiline = true, ScrollBars = ScrollBars.Vertical, Dock = DockStyle.Fill };
    readonly TextBox result = new() { Name = "BrowserResult", AccessibleName = L.T("browser_result"), ReadOnly = true,
        Multiline = true, ScrollBars = ScrollBars.Vertical, Dock = DockStyle.Fill };
    readonly Button folder, extensions, run;
    readonly FlowLayoutPanel setup = Buttons(), operations = Buttons();
    readonly Action<ProcessStartInfo> start;
    BrowserView? current;
    public event Action<Intent>? Intent;

    static FlowLayoutPanel Buttons() => new() { AutoSize = true, Dock = DockStyle.Fill, WrapContents = true };
    static Button Add(FlowLayoutPanel row, string text, Action click)
    {
        var button = new Button { Text = text, AutoSize = true, UseMnemonic = false };
        button.Click += (_, _) => click();
        row.Controls.Add(button);
        return button;
    }

    public BrowserPanel() : this(info => { using var process = Process.Start(info); }, Clipboard.SetText) { }

    internal BrowserPanel(Action<ProcessStartInfo> start, Action<string> copyText)
    {
        this.start = start;
        var layout = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 9, AutoScroll = true };
        layout.ColumnStyles.Add(new(SizeType.Percent, 100));
        for (int i = 0; i < layout.RowCount; i++)
            layout.RowStyles.Add(i is 5 or 8 ? new(SizeType.Percent, i == 5 ? 40 : 60) : new(SizeType.AutoSize));
        Controls.Add(layout);
        layout.Controls.Add(connection, 0, 0);
        layout.Controls.Add(guidance, 0, 1);
        layout.Controls.Add(pathBox, 0, 2);
        layout.Controls.Add(setup, 0, 3);
        layout.Controls.Add(new Label { Text = L.T("browser_request"), AutoSize = true }, 0, 4);
        layout.Controls.Add(request, 0, 5);
        layout.Controls.Add(operations, 0, 6);
        layout.Controls.Add(new Label { Text = L.T("browser_result_heading"), AutoSize = true }, 0, 7);
        layout.Controls.Add(result, 0, 8);
        layout.SizeChanged += (_, _) =>
        {
            int width = Math.Max(1, layout.ClientSize.Width - guidance.Margin.Horizontal - SystemInformation.VerticalScrollBarWidth);
            guidance.MaximumSize = connection.MaximumSize = new Size(width, 0);
        };
        folder = Add(setup, L.T("browser_show_extension_folder"), ShowFolder);
        extensions = Add(setup, L.T("browser_copy_extensions_address"), () => CopyAddress(copyText));
        Add(setup, L.T("browser_check_connection"), () => Intent?.Invoke(new() { BrowserSetup = new() }));
        Add(operations, L.T("browser_list_tabs"), () => request.Text = "{\"op\":\"tabs\"}");
        Add(operations, L.T("browser_connection_test"), () => request.Text = "{\"op\":\"ping\"}");
        run = Add(operations, L.T("browser_run"), () => Intent?.Invoke(new() { BrowserRun = new() { Json = request.Text } }));
    }

    public void Display(BrowserView? next)
    {
        Visible = next != null;
        if (next == null) { current = null; return; }
        if (current == null || current.Device != next.Device || current.Draft != next.Draft)
            request.Text = next.Draft;
        if (current == null || current.Device != next.Device || current.Local != next.Local) extensions.Text = L.T("browser_copy_extensions_address");
        current = next;
        string target = next.Local ? L.T("browser_local_chrome") : L.T("browser_remote_chrome");
        connection.Text = next.Busy ? target + " · " + L.T("browser_waiting") :
            next.Status == null ? target + " · " + L.T("browser_connection_not_reported") :
            $"{target} · {(next.Status.Connected ? L.T("common_connected") : L.T("browser_setup_needed"))}\r\n{next.Status.Message}";
        guidance.Text = next.Local
            ? (next.Status?.Installed == false ? L.T("browser_register_host") + " " : "") +
              L.F("browser_load_unpacked", ExtensionsAddress, "AgentHaloBrowser")
            : L.T("browser_remote_setup");
        guidance.Visible = next.Status?.Connected != true;
        string path = next.Local ? next.Status?.ExtensionPath ?? "" : "";
        if (pathBox.Text != path) pathBox.Text = path;
        pathBox.Visible = path.Length > 0;
        folder.Visible = extensions.Visible = next.Local;
        folder.Enabled = !string.IsNullOrEmpty(next.Status?.ExtensionPath);
        setup.Enabled = operations.Enabled = request.Enabled = !next.Busy;
        run.Text = next.Local ? L.T("browser_run") : L.T("browser_run_authenticate");
        if (result.Text != next.Result) result.Text = next.Result;
    }

    void ShowFolder()
    {
        if (current is not { Local: true, Status.ExtensionPath: { Length: > 0 } path }) return;
        if (!Path.IsPathFullyQualified(path) || !Directory.Exists(path))
        {
            MessageBox.Show(this, L.T("browser_folder_unavailable"), L.T("browser_extension_title"));
            return;
        }
        Launch(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe"), path);
    }

    void CopyAddress(Action<string> copyText)
    {
        if (current?.Local != true) return;
        try
        {
            copyText(ExtensionsAddress);
            extensions.Text = L.T("browser_address_copied");
        }
        catch (ExternalException)
        {
            extensions.Text = L.T("common_clipboard_busy");
        }
    }

    void Launch(string executable, string argument)
    {
        try
        {
            start(new ProcessStartInfo(executable) { UseShellExecute = false, ArgumentList = { argument } });
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or IOException or UnauthorizedAccessException)
        {
            MessageBox.Show(this, ex.Message, L.T("browser_extension_title"));
        }
    }
}
