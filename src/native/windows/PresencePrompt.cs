using System.Diagnostics;
using System.Text.Json;

namespace Muster.Windows;

// The provider owns its secure UI. Run its blocking call in a process scoped to
// this one request so a timed-out result cannot be delivered to the core.
internal static class PresencePrompt
{
    internal static readonly TimeSpan Limit = TimeSpan.FromSeconds(30);
    internal sealed record Request(long Window, string Reason, byte[]? Challenge);
    static bool pending; // Entry points run on the desktop UI thread.

    internal static async Task<byte[]> RequestAsync(Form owner, string reason, byte[]? challenge)
    {
        if (pending) throw new OperationCanceledException("Another presence request is already open.");
        pending = true;
        using var expiry = new CancellationTokenSource(Limit);
        var elapsed = Stopwatch.StartNew();
        void OwnerClosed(object? sender, FormClosedEventArgs e) => expiry.Cancel();
        owner.FormClosed += OwnerClosed;
        try
        {
            if (!Confirm(owner, reason, Limit - elapsed.Elapsed, expiry.Token))
                throw new OperationCanceledException("Presence request cancelled.");
            expiry.Token.ThrowIfCancellationRequested();

            var start = new ProcessStartInfo(Environment.ProcessPath!) {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
                RedirectStandardOutput = true, RedirectStandardError = true
            };
            start.ArgumentList.Add("--presence-operation");
            using var worker = Process.Start(start) ?? throw new InvalidOperationException("Could not start Windows key confirmation.");
            try
            {
                var output = worker.StandardOutput.ReadToEndAsync();
                var error = worker.StandardError.ReadToEndAsync();
                await worker.StandardInput.WriteLineAsync(JsonSerializer.Serialize(new Request(owner.Handle.ToInt64(), reason, challenge)));
                worker.StandardInput.Close();
                await worker.WaitForExitAsync(expiry.Token);
                expiry.Token.ThrowIfCancellationRequested();
                if (elapsed.Elapsed >= Limit) throw new OperationCanceledException();
                if (worker.ExitCode != 0) throw new InvalidOperationException((await error).Trim());
                return Convert.FromBase64String((await output).Trim());
            }
            finally
            {
                if (!worker.HasExited) {
                    try { worker.Kill(); } catch (InvalidOperationException) when (worker.HasExited) { }
                    await worker.WaitForExitAsync();
                }
            }
        }
        catch (OperationCanceledException) when (expiry.IsCancellationRequested || elapsed.Elapsed >= Limit)
        {
            throw new OperationCanceledException("Presence request expired or its owner closed.");
        }
        finally { owner.FormClosed -= OwnerClosed; pending = false; }
    }

    internal static bool Confirm(Form owner, string reason, TimeSpan timeout, CancellationToken cancellation)
    {
        var elapsed = Stopwatch.StartNew();
        using var prompt = new Form { Text = "Muster presence", StartPosition = FormStartPosition.Manual,
            FormBorderStyle = FormBorderStyle.FixedDialog, ShowInTaskbar = false, MaximizeBox = false,
            MinimizeBox = false, ClientSize = new Size(390, 175), AutoScaleMode = AutoScaleMode.Dpi };
        var body = new Label { Text = reason + "\n\nWindows Security will verify the protection for this device’s Muster key.",
            Dock = DockStyle.Fill, Padding = new Padding(12), UseMnemonic = false, AutoEllipsis = true };
        var remain = new Label { Dock = DockStyle.Bottom, Height = 24, Padding = new Padding(12, 0, 0, 0) };
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, Height = 42, FlowDirection = FlowDirection.RightToLeft };
        var cancel = new Button { Text = "Cancel", DialogResult = DialogResult.Cancel, AutoSize = true };
        buttons.Controls.Add(cancel);
        buttons.Controls.Add(new Button { Text = "Continue", DialogResult = DialogResult.OK, AutoSize = true });
        prompt.Controls.Add(body); prompt.Controls.Add(remain); prompt.Controls.Add(buttons);
        prompt.CancelButton = cancel; prompt.AcceptButton = cancel; prompt.ActiveControl = cancel;
        using var timer = new System.Windows.Forms.Timer { Interval = 200 };
        void Tick()
        {
            var left = timeout - elapsed.Elapsed;
            remain.Text = $"Cancels in {Math.Max(0, (int)Math.Ceiling(left.TotalSeconds))} seconds";
            if (left <= TimeSpan.Zero || cancellation.IsCancellationRequested) prompt.DialogResult = DialogResult.Cancel;
        }
        prompt.Load += (_, _) => {
            var area = Screen.FromControl(owner).WorkingArea;
            prompt.Location = new Point(Math.Max(area.Left, area.Right - prompt.Width - 12), area.Top + 12);
            Tick(); timer.Start();
        };
        timer.Tick += (_, _) => Tick();
        var choice = prompt.ShowDialog(owner);
        timer.Stop();
        return choice == DialogResult.OK && elapsed.Elapsed < timeout && !cancellation.IsCancellationRequested;
    }

    internal static int RunWorker()
    {
        using var deadline = new System.Threading.Timer(_ => Environment.Exit(2), null, Limit, Timeout.InfiniteTimeSpan);
        try
        {
            if (!Console.IsInputRedirected || !Console.IsOutputRedirected) return 1;
            var request = JsonSerializer.Deserialize<Request>(Console.ReadLine() ?? "") ?? throw new InvalidDataException();
            var hwnd = new IntPtr(request.Window);
            byte[] result = request.Challenge is {} challenge ? Presence.Sign(hwnd, request.Reason, challenge)
                : Presence.RegistrationCandidate(hwnd);
            Console.WriteLine(Convert.ToBase64String(result));
            return 0;
        }
        catch (Exception ex) { Console.Error.WriteLine(ex.Message); return 1; }
    }
}
