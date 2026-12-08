using Muster.V1;

namespace Muster.Windows;

internal sealed class RemoteStreamSettingsDialog : Form
{
    sealed record Option(uint Value, string Label)
    {
        public override string ToString() => Label;
    }

    readonly DesktopStreamSettings original;
    readonly ComboBox edge, fps, bitrate, quality;
    readonly CheckBox cursor = new() { Text = "Show host cursor", AutoSize = true };

    internal RemoteStreamSettingsDialog(DesktopStreamSettings profile)
    {
        original = profile.Clone();
        Text = "Stream settings";
        FormBorderStyle = FormBorderStyle.FixedDialog;
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = ShowInTaskbar = false;
        AutoScaleMode = AutoScaleMode.Font;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        var table = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill,
            ColumnCount = 2, Padding = new Padding(12) };
        Controls.Add(table);

        edge = Picker("Longest edge", profile.LongEdge, [640, 1280, 1920, 2560], n => $"{n} px");
        fps = Picker("Frame rate limit", profile.Fps, [5, 10, 15, 30, 60], n => $"{n} fps");
        bitrate = Picker("Bitrate limit", profile.BitrateKbps, [0, 1000, 3000, 5000, 10000, 20000, 50000],
            n => n == 0 ? "Automatic" : $"{n / 1000} Mbps");
        quality = Picker("Stream quality", profile.JpegQuality, [45, 65, 85], n => $"{n}%");
        cursor.Checked = profile.ShowCursor;
        table.Controls.Add(cursor, 1, table.RowCount++);
        var save = new Button { Text = "Save", AutoSize = true, DialogResult = DialogResult.OK };
        var cancel = new Button { Text = "Cancel", AutoSize = true, DialogResult = DialogResult.Cancel };
        foreach (var button in new[] { save, cancel }) WorkspaceStyle.StyleButton(button);
        var buttons = new FlowLayoutPanel { AutoSize = true, Anchor = AnchorStyles.Right };
        buttons.Controls.AddRange([save, cancel]);
        table.Controls.Add(buttons, 0, table.RowCount++);
        table.SetColumnSpan(buttons, 2);
        AcceptButton = save;
        CancelButton = cancel;

        ComboBox Picker(string label, uint selected, uint[] values, Func<uint, string> format)
        {
            int row = table.RowCount++;
            var picker = new ComboBox { AccessibleName = label, DropDownStyle = ComboBoxStyle.DropDownList };
            foreach (var value in values) picker.Items.Add(new Option(value, format(value)));
            picker.SelectedIndex = Array.IndexOf(values, selected);
            table.Controls.Add(new Label { Text = label, AutoSize = true, Anchor = AnchorStyles.Left }, 0, row);
            table.Controls.Add(picker, 1, row);
            return picker;
        }
    }

    internal DesktopStreamSettings Settings
    {
        get
        {
            var result = original.Clone();
            result.LongEdge = ((Option)edge.SelectedItem!).Value;
            result.Fps = ((Option)fps.SelectedItem!).Value;
            result.BitrateKbps = ((Option)bitrate.SelectedItem!).Value;
            result.JpegQuality = ((Option)quality.SelectedItem!).Value;
            result.ShowCursor = cursor.Checked;
            return result;
        }
    }
}
