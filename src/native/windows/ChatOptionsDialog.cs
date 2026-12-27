using Muster.App;
using Muster.V1;

namespace Muster.Windows;

internal sealed class ChatOptionsDialog : Form
{
    sealed record Choice(bool Model, AgentChatOption Option);
    readonly string device, session;
    readonly Action<Intent> send;
    readonly DataGridView choices = new() { Name = "Choices", AccessibleName = L.T("chat_options_choices"),
        Dock = DockStyle.Fill, ReadOnly = true, AllowUserToAddRows = false, AllowUserToDeleteRows = false,
        AllowUserToResizeRows = false, RowHeadersVisible = false, MultiSelect = false,
        AutoSizeColumnsMode = DataGridViewAutoSizeColumnsMode.Fill,
        AutoSizeRowsMode = DataGridViewAutoSizeRowsMode.AllCellsExceptHeaders,
        SelectionMode = DataGridViewSelectionMode.FullRowSelect };
    readonly Label report = new() { Name = "Report", Dock = DockStyle.Top, AutoSize = true };
    readonly Button apply = new() { Name = "ApplyChoice", Text = L.T("chat_options_apply"), AutoSize = true };
    readonly Button refresh = new() { Name = "RefreshChoices", Text = L.T("common_refresh"), AutoSize = true };
    ChatView? current;

    public ChatOptionsDialog(ChatView chat, Action<Intent> send)
    {
        this.send = send;
        device = chat.DeviceId;
        session = chat.Session.Id;
        Text = L.T("chat_model_and_effort");
        StartPosition = FormStartPosition.CenterParent;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        MinimumSize = new Size(360, 240);
        Padding = new Padding(12);
        choices.DefaultCellStyle.WrapMode = DataGridViewTriState.True;
        foreach (var (name, weight) in new[] { (L.T("chat_options_setting"), 16), (L.T("chat_options_option"), 28),
                     (L.T("chat_options_description"), 43), (L.T("chat_options_current"), 13) })
            choices.Columns.Add(new DataGridViewTextBoxColumn { HeaderText = name, FillWeight = weight,
                SortMode = DataGridViewColumnSortMode.NotSortable });
        var close = new Button { Text = L.T("common_done"), AutoSize = true, DialogResult = DialogResult.Cancel };
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, FlowDirection = FlowDirection.RightToLeft };
        buttons.Controls.AddRange([close, apply, refresh]);
        Controls.AddRange([choices, report, buttons]);
        CancelButton = close;
        choices.SelectionChanged += (_, _) => UpdateApply();
        choices.CellDoubleClick += (_, e) => { if (e.RowIndex >= 0) Apply(); };
        choices.KeyDown += (_, e) =>
        {
            if (e.KeyCode == Keys.Enter) { e.SuppressKeyPress = true; Apply(); }
        };
        apply.Click += (_, _) => Apply();
        refresh.Click += (_, _) => LoadChoices();
        Shown += (_, _) => LoadChoices();
        Resize += (_, _) => report.MaximumSize = new Size(Math.Max(1, ClientSize.Width - Padding.Horizontal), 0);
        Display(chat);
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        var area = System.Windows.Forms.Screen.FromControl(Owner ?? this).WorkingArea;
        var preferred = SizeFromClientSize(LogicalToDeviceUnits(new Size(600, 360)));
        Size = new Size(Math.Min(area.Width, preferred.Width), Math.Min(area.Height, preferred.Height));
        if (Owner != null) CenterToParent();
    }

    Choice? Selected => choices.SelectedRows.Count == 1 ? choices.SelectedRows[0].Tag as Choice : null;
    // A model fixed by its runtime can be read here but not changed; the note says why.
    void UpdateApply() => apply.Enabled = current is { ChatOptionsBusy: false, ModelEditable: true } && Selected is { Option.Selected: false };
    void LoadChoices()
    {
        if (current is { ChatOptionsBusy: false }) send(new() { ChatOptionsLoad = new() });
    }
    void Apply()
    {
        if (current is not { ChatOptionsBusy: false, ModelEditable: true } || Selected is not { Option.Selected: false } choice) return;
        send(new() { ChatSetOptions = choice.Model ? new() { Model = choice.Option.Name } : new() { Effort = choice.Option.Name } });
    }

    public void Display(ChatView? chat)
    {
        if (chat?.Session?.Id != session || chat.DeviceId != device || !chat.CanChooseModel)
        {
            current = null;
            DialogResult = DialogResult.Cancel;
            return;
        }
        var options = chat.ChatOptions;
        var old = current?.ChatOptions;
        current = chat;
        if (!Equals(options, old))
        {
            var previous = Selected;
            choices.Rows.Clear();
            void AddChoices(IEnumerable<AgentChatOption> items, bool model)
            {
                foreach (var option in items)
                {
                    var row = choices.Rows[choices.Rows.Add(model ? L.T("chat_options_model") : L.T("chat_options_reasoning"), option.Name,
                        option.Detail, option.Selected ? L.T("chat_options_selected") : "")];
                    row.Tag = new Choice(model, option);
                    if (previous?.Model == model && previous.Option.Name == option.Name)
                        choices.CurrentCell = row.Cells[1];
                }
            }
            if (options != null) { AddChoices(options.Models, true); AddChoices(options.Efforts, false); }
        }
        var messages = new List<string>();
        if (chat.ChatOptionsBusy) messages.Add(L.T("chat_options_reading"));
        if (chat.ChatOptionsError.Length > 0) messages.Add(chat.ChatOptionsError);
        if (options is { Effort.Length: > 0 }) messages.Add(L.F("chat_options_current_reasoning", options.Effort));
        if (options is { Note.Length: > 0 }) messages.Add(options.Note);
        report.Text = string.Join(Environment.NewLine, messages);
        refresh.Enabled = choices.Enabled = !chat.ChatOptionsBusy;
        UpdateApply();
    }
}
