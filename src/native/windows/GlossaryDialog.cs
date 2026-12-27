using Muster.App;
using TermAction = Muster.App.TranslationAction.Types.Action;

namespace Muster.Windows;

// One glossary term for the conversation's translations (ADR 0010): a phrase
// selected in a reply or in the draft, and the wording preferred for it.
// Shared Rust checks and stores the term, and says what became of it.
internal sealed class GlossaryDialog : Form
{
    readonly TextBox source = Field("GlossarySource", L.T("glossary_source")), target;
    readonly Button save = new() { Name = "GlossarySave", Text = L.T("glossary_save"), AutoSize = true };
    readonly bool reply;

    static TextBox Field(string name, string label) => new() { Name = name, AccessibleName = label, Dock = DockStyle.Fill };

    // `text` is the reply or the draft as it was when the dialog opened.
    public GlossaryDialog(string text, bool reply)
    {
        this.reply = reply;
        target = Field("GlossaryTarget", reply ? L.T("glossary_chinese") : L.T("glossary_english"));
        Text = L.T("translation_adjust_term");
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(480, 380);
        MinimumSize = new Size(360, 300);
        Padding = new Padding(14);
        var phrase = new TextBox { Name = "GlossaryText", AccessibleName = L.T("glossary_hint"), Dock = DockStyle.Fill,
            Multiline = true, ReadOnly = true, ScrollBars = ScrollBars.Vertical, HideSelection = false,
            Text = text.ReplaceLineEndings(Environment.NewLine) };
        void Pick()
        {
            // A term is one line, also when the selection spans a wrapped one.
            if (phrase.SelectionLength > 0) source.Text = phrase.SelectedText.ReplaceLineEndings(" ").Trim();
        }
        phrase.MouseUp += (_, _) => Pick();
        phrase.KeyUp += (_, _) => Pick();
        var table = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1 };
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        void Add(Control control, SizeType size = SizeType.AutoSize)
        {
            table.RowStyles.Add(new RowStyle(size, 100));
            table.Controls.Add(control, 0, table.RowCount++);
        }
        Label Caption(string value) => new() { Text = value, AutoSize = true, Margin = new Padding(3, 6, 3, 2) };
        table.RowCount = 0;
        Add(Caption(L.T("glossary_hint")));
        Add(phrase, SizeType.Percent);
        Add(Caption(source.AccessibleName!));
        Add(source);
        Add(Caption(target.AccessibleName!));
        Add(target);
        var cancel = new Button { Text = L.T("common_cancel"), AutoSize = true, DialogResult = DialogResult.Cancel };
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, FlowDirection = FlowDirection.RightToLeft };
        buttons.Controls.AddRange([save, cancel]);
        Controls.AddRange([table, buttons]);
        AcceptButton = save;
        CancelButton = cancel;
        void Update() => save.Enabled = !string.IsNullOrWhiteSpace(source.Text) && !string.IsNullOrWhiteSpace(target.Text);
        source.TextChanged += (_, _) => Update();
        target.TextChanged += (_, _) => Update();
        save.Click += (_, _) => DialogResult = DialogResult.OK;
        Update();
    }

    // A reply's term names its message; a draft's gives the English wording.
    public TranslationAction Term(string device, string session, string message)
    {
        var term = new TranslationAction { Action = TermAction.AddTerm, Device = device, Session = session,
                                           Source = source.Text.Trim() };
        if (reply) (term.MessageId, term.Chinese) = (message, target.Text.Trim());
        else term.English = target.Text.Trim();
        return term;
    }
}
