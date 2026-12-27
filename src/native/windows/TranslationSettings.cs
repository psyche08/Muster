using System.Runtime.InteropServices;
using Muster.App;
using Excluded = Muster.App.TranslationPreferences.Types.ExcludedLanguage;

namespace Muster.Windows;

// The languages this viewer's conversations are translated between, and whether the original stays (ADR 0010).
// Rust keeps the choices and applies them; every change sends them all, with one field changed.
internal sealed class TranslationSettings : TableLayoutPanel
{
    // The wheel scrolls the page: over a closed list it would change the choice.
    sealed class Picker : ComboBox
    {
        const int Wheel = 0x020A;

        [DllImport("user32.dll", EntryPoint = "DefWindowProcW")]
        static extern nint PassOn(nint window, int message, nint first, nint second);

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == Wheel && !DroppedDown) m.Result = PassOn(m.HWnd, m.Msg, m.WParam, m.LParam);
            else base.WndProc(ref m);
        }
    }

    readonly TableLayoutPanel choices = new() { AutoSize = true, Dock = DockStyle.Fill, Margin = Padding.Empty, ColumnCount = 2 };
    readonly List<Action> pickers = new();
    TranslationPreferences preferences = new();
    bool rendering;

    public event Action<Intent>? Intent;

    public TranslationSettings()
    {
        Name = "TranslationSettings";
        AccessibleName = L.T("translation_settings");
        Dock = DockStyle.Top;
        AutoSize = true;
        Margin = Padding.Empty;
        Padding = new Padding(0, 0, 0, LogicalToDeviceUnits(8));
        ColumnCount = 1;
        ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        // The names wrap on a narrow page, rather than push the pickers out of it.
        choices.MaximumSize = new Size(LogicalToDeviceUnits(440), 0);
        choices.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 40));
        choices.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 60));
        Add("NeverTranslate", L.T("translation_exclude"), p => p.ExcludedLanguage, (p, language) => p.ExcludedLanguage = language,
            (Excluded.SameAsTarget, L.T("translation_exclude_target")), (Excluded.Chinese, L.T("translation_chinese")),
            (Excluded.English, L.T("translation_english")), (Excluded.Japanese, L.T("translation_japanese")),
            (Excluded.Korean, L.T("translation_korean")));
        Add("ReplyTarget", L.T("translation_reply_target"), p => p.ReplyToEnglish, (p, english) => p.ReplyToEnglish = english,
            (false, L.T("translation_simplified_chinese")), (true, L.T("translation_english")));
        Add("DraftTarget", L.T("translation_draft_target"), p => p.DraftToChinese, (p, chinese) => p.DraftToChinese = chinese,
            (false, L.T("translation_english")), (true, L.T("translation_simplified_chinese")));
        Add("ShowTranslations", L.T("translation_show"), p => p.TranslationOnly, (p, only) => p.TranslationOnly = only,
            (false, L.T("translation_show_both")), (true, L.T("translation_show_only")));
        Control[] rows = [new Label { Name = "TranslationHeading", Text = L.T("translation_settings"), AutoSize = true }, choices,
            new Label { Name = "TranslationNote", Text = L.T("translation_exclude_note") + Environment.NewLine + L.T("translation_gateway_note"),
                AutoSize = true, ForeColor = WorkspaceStyle.Muted, Dock = DockStyle.Fill }];
        for (int row = 0; row < rows.Length; row++)
        {
            RowStyles.Add(new RowStyle(SizeType.AutoSize));
            Controls.Add(rows[row], 0, row);
        }
    }

    void Add<T>(string name, string label, Func<TranslationPreferences, T> get, Action<TranslationPreferences, T> set,
        params (T Value, string Label)[] values)
    {
        var picker = new Picker { Name = name, AccessibleName = label, DropDownStyle = ComboBoxStyle.DropDownList,
            Anchor = AnchorStyles.Left | AnchorStyles.Right };
        foreach (var choice in values) picker.Items.Add(choice.Label);
        // A new target drops the translations made so far, so walking an open list with the arrow keys asks for
        // nothing until it closes.
        picker.SelectedIndexChanged += (_, _) => { if (!rendering && !picker.DroppedDown) Choose(); };
        picker.DropDownClosed += (_, _) => Choose();
        // An open list keeps the row the person is on.
        pickers.Add(() => { if (!picker.DroppedDown) picker.SelectedIndex = Array.FindIndex(values, choice => Equals(choice.Value, get(preferences))); });
        int row = choices.RowCount++;
        choices.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        choices.Controls.Add(new Label { Text = label, AutoSize = true, Anchor = AnchorStyles.Left | AnchorStyles.Right }, 0, row);
        choices.Controls.Add(picker, 1, row);

        void Choose()
        {
            if (picker.SelectedIndex < 0) return;
            var next = preferences.Clone();
            set(next, values[picker.SelectedIndex].Value);
            if (next.Equals(preferences)) return;
            preferences = next;
            Intent?.Invoke(new() { TranslationPreferences = next });
        }
    }

    public void Display(TranslationPreferences view)
    {
        preferences = view;
        rendering = true;
        try { foreach (var show in pickers) show(); }
        finally { rendering = false; }
    }
}
