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
    readonly CheckBox cursor = new() { Text = L.T("stream_show_cursor"), AutoSize = true };

    internal RemoteStreamSettingsDialog(DesktopStreamSettings profile)
    {
        original = profile.Clone();
        Text = L.T("stream_settings");
        FormBorderStyle = FormBorderStyle.FixedDialog;
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = ShowInTaskbar = false;
        AutoScaleMode = AutoScaleMode.Font;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        var table = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill,
            ColumnCount = 2, Padding = new Padding(12) };
        Controls.Add(table);

        edge = Picker(L.T("stream_longest_edge"), profile.LongEdge, [640, 1280, 1920, 2560], n => $"{n} px"); // i18n: unit symbol
        fps = Picker(L.T("stream_frame_rate"), profile.Fps, [5, 10, 15, 30, 60], n => $"{n} fps"); // i18n: unit symbol
        bitrate = Picker(L.T("stream_bitrate"), profile.BitrateKbps, [0, 1000, 3000, 5000, 10000, 20000, 50000],
            n => n == 0 ? L.T("stream_automatic") : $"{n / 1000} Mbps"); // i18n: unit symbol
        quality = Picker(L.T("stream_quality"), profile.JpegQuality, [45, 65, 85], n => $"{n}%");
        cursor.Checked = profile.ShowCursor;
        table.Controls.Add(cursor, 1, table.RowCount++);
        var save = new Button { Text = L.T("common_save"), AutoSize = true, DialogResult = DialogResult.OK };
        var cancel = new Button { Text = L.T("common_cancel"), AutoSize = true, DialogResult = DialogResult.Cancel };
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
