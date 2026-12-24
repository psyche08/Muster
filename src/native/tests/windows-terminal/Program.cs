using Google.Protobuf;
using Muster.App;
using Muster.Windows;

internal static class Program
{
    sealed class FixtureGrid : TerminalGrid
    {
        public bool Key(Keys key)
        {
            var msg = Message.Create(Handle, 0x0100, (nint)(key & Keys.KeyCode), 0);
            return ProcessCmdKey(ref msg, key);
        }
        public void MessageInput(int id, char ch = '\0')
        {
            var msg = Message.Create(Handle, id, (nint)ch, 0);
            WndProc(ref msg);
        }
        public void Drag(Point from, Point to)
        {
            OnMouseDown(new(MouseButtons.Left, 1, from.X, from.Y, 0));
            OnMouseMove(new(MouseButtons.Left, 0, to.X, to.Y, 0));
            OnMouseUp(new(MouseButtons.Left, 1, to.X, to.Y, 0));
        }
    }

    static void Check(bool condition, string reason)
    {
        if (!condition) throw new InvalidOperationException(reason);
    }
    static void Pump(int ms)
    {
        var watch = System.Diagnostics.Stopwatch.StartNew();
        while (watch.ElapsedMilliseconds < ms) { Application.DoEvents(); Thread.Sleep(5); }
    }
    [STAThread]
    static void Main(string[] args)
    {
        // Expectations are the English catalog's text, whatever this machine's display language.
        System.Globalization.CultureInfo.DefaultThreadCurrentUICulture = System.Globalization.CultureInfo.CurrentUICulture =
            System.Globalization.CultureInfo.GetCultureInfo("en-US");
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        using var form = new Form { ClientSize = new(640, 300), ShowInTaskbar = false };
        using var directory = new TerminalDirectory { Dock = DockStyle.Fill };
        form.Controls.Add(directory);
        form.Show();
        var launches = new List<Intent>();
        directory.Intent += launches.Add;
        var catalog = new TerminalsView { DeviceId = "alpha", CanCreate = true, Sources = {
            new Muster.V1.TerminalSource { Source = "windows-terminal", Label = "Windows Terminal" },
            new Muster.V1.TerminalSource { Source = "wsl/one", Label = "WSL · Test" },
            new Muster.V1.TerminalSource { Source = "wsl/two", Label = "WSL · Test" }
        } };
        directory.Display(catalog, null, false);
        using var choices = directory.SourceMenu();
        choices.Items[2].PerformClick();
        Check(launches.Single().TerminalCreate?.Source == "wsl/two", "Source selected by display name");
        directory.Display(catalog, null, true);
        choices.Items[0].PerformClick();
        var other = catalog.Clone();
        other.DeviceId = "bravo";
        directory.Display(other, null, false);
        choices.Items[0].PerformClick();
        Check(launches.Count == 1, "Busy or retargeted terminal menu launched a shell");
        directory.Display(null, null, false);
        using var grid = new FixtureGrid { Dock = DockStyle.Fill };
        var intents = new List<Intent>();
        grid.Intent += intents.Add;
        form.Controls.Add(grid);
        form.Show();
        var fixedView = new TerminalView { DeviceId = "fixture", Session = "native-window", Cols = 16, Rows = 8,
            CursorX = 7, CursorY = 2, CanPaste = true };
        var bg = ByteString.CopyFrom(new byte[] { 0, 4, 1, 0xff, 0xff, 0xff, 1, 0x15, 0x40, 0x75, 1 });
        fixedView.Lines.Add(new Muster.V1.TerminalLine { Index = 1, Text = "A🙂BC", Styles = bg });
        fixedView.Lines.Add(new Muster.V1.TerminalLine { Index = 2, Text = "> " });
        grid.Display(fixedView);
        grid.Focus();
        Pump(200);
        Check(intents.Count == 0, "Viewing a native terminal resized its host");
        Check(grid.AccessibilityObject.Value!.Contains("A🙂BC"), "Unicode frame not accessible");
        using var image = new Bitmap(grid.Width, grid.Height);
        grid.DrawToBitmap(image, grid.ClientRectangle);
        int blue = Color.FromArgb(0x15, 0x40, 0x75).ToArgb();
        int row = Enumerable.Range(0, image.Height).First(y => image.GetPixel(0, y).ToArgb() == blue);
        int width = Enumerable.Range(0, image.Width).TakeWhile(x => image.GetPixel(x, row).ToArgb() == blue).Count() / 4;
        Check(row > 0 && width > 0, "Missing indexed styled row");
        Check(image.GetPixel(7 * width, 2 * row).ToArgb() == Color.Silver.ToArgb(), "Projected cursor missing");
        var themed = fixedView.Clone();
        themed.Theme = new Muster.V1.TerminalTheme { Background = 0x010E1424, Foreground = 0x01FFEEDD, Cursor = 0x0112AB34,
            Palette = { 0x01192138, 0x01345277 } };
        using var painted = new Bitmap(grid.Width, grid.Height);
        grid.Display(themed);
        grid.DrawToBitmap(painted, grid.ClientRectangle);
        Check(grid.BackColor.ToArgb() == Color.FromArgb(14,20,36).ToArgb() &&
              grid.ForeColor.ToArgb() == Color.FromArgb(255,238,221).ToArgb() &&
              painted.GetPixel(7 * width, 2 * row).ToArgb() == Color.FromArgb(18,171,52).ToArgb(), "Source theme ignored");
        var hidden = themed.Clone();
        hidden.CursorHidden = true;
        grid.Display(hidden);
        grid.DrawToBitmap(painted, grid.ClientRectangle);
        Check(painted.GetPixel(7 * width, 2 * row).ToArgb() == grid.BackColor.ToArgb(), "Hidden cursor still visible");
        grid.Display(fixedView);
        grid.Drag(new(1 + width, row + 1), new(1 + 2 * width, row + 1));
        Check(grid.SelectedText() == "🙂B", "Selection split a Unicode scalar");
        if (args is ["--screenshots", var dir]) { Directory.CreateDirectory(dir); image.Save(Path.Combine(dir, "terminal-grid.png")); }
        else if (args.Length != 0) throw new ArgumentException("Usage: WindowsTerminal [--screenshots DIRECTORY]");

        foreach (char ch in "ab🙂") grid.MessageInput(0x0102, ch);
        grid.MessageInput(0x010d);
        grid.Key(Keys.Return);
        grid.MessageInput(0x0286, '中');
        grid.MessageInput(0x010e);
        grid.Key(Keys.Control | Keys.Alt | Keys.E);
        grid.MessageInput(0x0102, '€');
        grid.Key(Keys.Left);
        grid.Key(Keys.Return);
        grid.Key(Keys.Control | Keys.Shift | Keys.F5);
        grid.PasteText("one\r\ntwo");
        string[] actual = intents.Select(i => i.TerminalKey?.Key ?? i.TerminalText?.Text ?? i.TerminalPaste?.Text ?? "?").ToArray();
        Check(actual.SequenceEqual(new[] { "a", "b", "🙂", "中", "€", "left", "enter", "ctrl-shift-f5", "one\r\ntwo" }), "Input order or mapping: " + string.Join(", ", actual));
        Check(intents.Last().TerminalPaste != null, "Paste bypassed shared paste policy");

        grid.MessageInput(0x0102, '\ud83d');
        var pty = fixedView.Clone();
        pty.Session = "test-pty"; pty.Resizable = true;
        grid.Display(pty);
        intents.Clear();
        grid.MessageInput(0x0102, '\ude42');
        Pump(250);
        Check(grid.SelectedText() == "" && intents.Count == 1 && intents[0].TerminalResize is { Cols: >= 20, Rows: >= 5 },
              "Changed session retained previous input or failed to report its viewport");
        grid.Display(pty.Clone());
        Pump(160);
        Check(intents.Count == 1, "Unchanged viewport produced a second resize");

        var ended = pty.Clone(); ended.Ended = true; ended.CanPaste = false;
        grid.Display(ended); intents.Clear();
        grid.Key(Keys.Return); grid.MessageInput(0x0102, 'x'); grid.PasteText("text");
        form.Width += 40; Pump(180);
        Check(intents.Count == 0, "Ended terminal received input or resize");

        // Cell widths (ADR 0015): 中 takes two cells, a mark none; styles and
        // the cursor count characters.
        var cells = new TerminalView { DeviceId = "fixture", Session = "cell-widths", Cols = 16, Rows = 8, CursorX = 2, CursorY = 2 };
        var twoUnits = ByteString.CopyFrom(new byte[] { 0, 2, 1, 0xff, 0xff, 0xff, 1, 0x15, 0x40, 0x75, 1 });
        cells.Lines.Add(new Muster.V1.TerminalLine { Index = 1, Text = "中ab", Styles = twoUnits, CellWidths = ByteString.CopyFrom(2, 1, 1) });
        cells.Lines.Add(new Muster.V1.TerminalLine { Index = 2, Text = "éx", CellWidths = ByteString.CopyFrom(1, 0, 1) });
        grid.Display(cells);
        Pump(100);
        using var wide = new Bitmap(grid.Width, grid.Height);
        grid.DrawToBitmap(wide, grid.ClientRectangle);
        Check(wide.GetPixel(3 * width - 1, row).ToArgb() == blue && wide.GetPixel(3 * width + width / 2, row).ToArgb() != blue,
              "Style run not placed by cell: 中 and a should cover three cells");
        Check(wide.GetPixel(width, 2 * row).ToArgb() == Color.Silver.ToArgb() &&
              wide.GetPixel(2 * width, 2 * row).ToArgb() != Color.Silver.ToArgb(), "Cursor after a mark not in its base's next column");
        grid.Drag(new(1 + width, row + 1), new(1 + 2 * width, row + 1));
        Check(grid.SelectedText() == "中a", "Selecting the right half of a wide character: " + grid.SelectedText());
        grid.Drag(new(1, 2 * row + 1), new(1 + width, 2 * row + 1));
        Check(grid.SelectedText() == "éx", "A selected character lost its mark: " + grid.SelectedText());
        ButtonMenuTests.Run();
        ConversationTerminalTests.Run(args);
        RunHistoryTests.Run(args);
        Console.WriteLine($"Passed styled grid, cell widths, cursor, selection, Unicode input, paste and resize at {grid.DeviceDpi} DPI.");
    }
}
