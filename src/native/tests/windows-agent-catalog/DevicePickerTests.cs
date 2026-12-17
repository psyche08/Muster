using System.Reflection;
using Muster.App;
using Muster.Windows;

internal static class DevicePickerTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static DeviceChoice Device(string id, string name, bool online, string detail, bool self = false) =>
        new() { DeviceId = id, Name = name, Kind = "desktop", Online = online, IsSelf = self, Detail = detail };

    static void Raise(Control control, string method, EventArgs args) =>
        typeof(Control).GetMethod(method, BindingFlags.NonPublic | BindingFlags.Instance)!.Invoke(control, [args]);

    public static void Run()
    {
        var picker = new DevicePickerView { Online = 2, Devices = {
            Device("fixture-w", "Test device", true, "This device", true),
            Device("fixture-m", "Test device", true, "Online · 1.5.0"),
            Device("fixture-s", "Build server", false, "Offline") } };
        Check(DeviceMenu.Label(picker, "") == "Device: All devices" && DeviceMenu.Label(picker, "fixture-s") == "Device: Build server",
              "button names the selection without a count");
        string? selected = null;
        using (var menu = DeviceMenu.Create(picker, "fixture-m", id => selected = id))
        {
            var items = menu.Items.Cast<ToolStripItem>().ToArray();
            Check(items.Length == 6 && items[1] is ToolStripSeparator && items[4] is ToolStripSeparator,
                  "all devices, then the online devices, then the offline ones");
            var self = (ToolStripMenuItem)items[2];
            var host = (ToolStripMenuItem)items[3];
            Check(host.Checked && !self.Checked, "device filter keeps the exact selected host even with duplicate labels");
            Check(host.ShortcutKeyDisplayString == "Online · 1.5.0" && self.ShortcutKeyDisplayString == "This device",
                  "each device shows Rust's detail");
            Check(self.Image != null && ((ToolStripMenuItem)items[0]).Image == null, "presence marker on devices only");
            items[5].PerformClick();
            Check(selected == "fixture-s", "device selection returns its opaque ID");
            items[0].PerformClick();
            Check(selected == "*", "all-devices filter");
        }
        using (var menu = DeviceMenu.Create(picker, "", _ => { }))
            Check(((ToolStripMenuItem)menu.Items[0]).Checked, "no selection means all devices");

        var many = new DevicePickerView { Online = 4, Overflow = true };
        foreach (var (id, name, online) in new[] { ("fixture-a", "Alpha workstation", true), ("fixture-b", "Beta laptop", true),
                     ("fixture-g", "Gamma server", true), ("fixture-d", "Delta desktop", true),
                     ("fixture-e", "Epsilon server", false), ("fixture-z", "Zeta laptop", false) })
            many.Devices.Add(Device(id, name, online, online ? "Online · 1.5.0" : "Offline"));
        Check(DeviceMenu.Label(many, "fixture-b") == "Device: Beta laptop · 4/6 online", "overflow button counts online devices");
        using (var strip = new DeviceTabs { Width = 1600 })
        {
            strip.Chosen += id => selected = id;
            strip.Display(picker, "fixture-m");
            var chips = strip.Controls.OfType<Button>().Where(b => b.Visible).ToArray();
            Check(chips.Select(b => b.Tag).SequenceEqual(["*", "fixture-w", "fixture-m", "fixture-s"]),
                "device strip follows the projected order");
            chips[2].PerformClick();
            Check(selected == "fixture-m" && chips[1].BackColor != chips[2].BackColor,
                "same-name chips preserve device identity and selection");
            strip.Width = 160;
            var choose = strip.Controls.Find("DevicePicker", true).Single();
            Check(choose.Visible && choose.Width == strip.ClientSize.Width && chips.All(b => !b.Visible),
                "compact strip offers the complete menu");
            strip.Width = 1600;
            strip.Display(many, "fixture-b");
            Check(choose.Visible && choose.Text.Contains("4/6 online") &&
                strip.Controls.OfType<Button>().Count(b => b.Visible) == 3, "all, current and searchable overflow");
        }
        using (var dialog = new DevicePickerDialog(many, "fixture-e") { Opacity = 0 })
        {
            var query = (TextBox)dialog.Controls.Find("DeviceSearch", true).Single();
            var list = (ListBox)dialog.Controls.Find("DeviceChoices", true).Single();
            string[] Names() => dialog.Rows.Select(r => r.Name).ToArray();
            Check(Names().SequenceEqual(["All devices", "Online · 4", "Alpha workstation", "Beta laptop", "Gamma server",
                      "Delta desktop", "Offline · 2", "Epsilon server", "Zeta laptop"]), "grouped by presence in Rust's order");
            Check(list.SelectedItem is DevicePickerDialog.Row { Id: "fixture-e" }, "the current device starts selected");
            Check(dialog.Rows.Count(r => r.Choosable) == 7, "group headings cannot be chosen");
            query.Text = "SERVER";
            Check(Names().SequenceEqual(["Online · 1", "Gamma server", "Offline · 1", "Epsilon server"]),
                  "case-insensitive name search leaves out all devices");
            query.Text = "offline";
            Check(Names().SequenceEqual(["Offline · 2", "Epsilon server", "Zeta laptop"]), "search by detail");
            query.Text = "nothing";
            Check(Names().SequenceEqual(["No device matches “nothing”"]) && !dialog.Rows[0].Choosable, "no match");
            query.Text = "zeta";
            Exception? failure = null;
            dialog.Shown += (_, _) => dialog.BeginInvoke(new Action(() =>
            {
                try
                {
                    Raise(query, "OnKeyDown", new KeyEventArgs(Keys.Enter));
                    Check(dialog.DialogResult == DialogResult.OK, "Return chooses");
                }
                catch (Exception error) { failure = error; dialog.DialogResult = DialogResult.Abort; }
            }));
            var result = dialog.ShowDialog();
            if (failure != null) throw new InvalidOperationException("Device list", failure);
            Check(result == DialogResult.OK && dialog.Chosen == "fixture-z", "Return chooses the first match and closes");
        }
        using (var dialog = new DevicePickerDialog(many, "") { Opacity = 0 })
        {
            Check(((ListBox)dialog.Controls.Find("DeviceChoices", true).Single()).SelectedItem is DevicePickerDialog.Row { Id: "*" },
                  "all devices starts selected");
            dialog.Shown += (_, _) => dialog.BeginInvoke(new Action(() =>
            {
                typeof(Form).GetMethod("ProcessDialogKey", BindingFlags.Instance | BindingFlags.NonPublic)!
                    .Invoke(dialog, [Keys.Escape]);
                if (dialog.DialogResult != DialogResult.Cancel) dialog.DialogResult = DialogResult.Abort;
            }));
            Check(dialog.ShowDialog() == DialogResult.Cancel && dialog.Chosen == null, "Escape closes without a choice");
        }
        Console.WriteLine("Passed device menu order, presence, exact selection, and the searchable overflow list.");
    }
}
