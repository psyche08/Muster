using Muster.App;
using TermAction = Muster.App.TranslationAction.Types.Action;

namespace Muster.Windows;

// Automatic translation of the open conversation (ADR 0010), above the composer: the switch, why it cannot be
// used and another try, a term of the draft, and the wait before a translated draft is sent. Shared Rust owns the choice.
internal sealed class TranslationBar : TableLayoutPanel
{
    readonly CheckBox auto = new() { Name = "AutoTranslate", Text = L.T("translation_auto"), AutoCheck = false,
        AutoSize = true, Anchor = AnchorStyles.Left, Font = WorkspaceStyle.SecondaryFont };
    readonly Button adjust = new() { Name = "AdjustDraftTerm", Text = L.T("translation_adjust_term"), Anchor = AnchorStyles.Left },
        reconnect = new() { Name = "TranslationReconnect", Text = L.T("translation_reconnect"), Anchor = AnchorStyles.Left };
    readonly Label progress = Note("TranslationProgress"), hint = Note("TranslationHint");
    ChatView? chat;
    bool hasText;
    public event Action<Intent>? Intent;
    /// A term of the draft was asked for.
    public event Action? Adjust;

    static Label Note(string name) => new() { Name = name, UseMnemonic = false, Anchor = AnchorStyles.Left | AnchorStyles.Right,
        Font = WorkspaceStyle.SecondaryFont, ForeColor = WorkspaceStyle.Muted, TextAlign = ContentAlignment.MiddleLeft };

    public TranslationBar()
    {
        Name = "TranslationBar";
        AccessibleName = L.T("translation_auto");
        Dock = DockStyle.Bottom;
        Visible = false;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        ColumnCount = 3;
        ColumnStyles.Add(new(SizeType.AutoSize));
        ColumnStyles.Add(new(SizeType.AutoSize));
        ColumnStyles.Add(new(SizeType.Percent, 100));
        // One fixed line: typing a draft or sending it must not move the conversation above.
        RowStyles.Add(new(SizeType.Absolute, LogicalToDeviceUnits(32)));
        RowStyles.Add(new(SizeType.AutoSize));
        RowStyles.Add(new(SizeType.AutoSize));
        foreach (var button in new[] { adjust, reconnect })
        {
            WorkspaceStyle.StyleButton(button);
            button.AutoSize = true;
            button.Font = WorkspaceStyle.SecondaryFont;
        }
        progress.AutoEllipsis = true;
        progress.Dock = DockStyle.Fill;
        progress.Text = L.T("translation_translating");
        progress.LiveSetting = System.Windows.Forms.Automation.AutomationLiveSetting.Polite;
        hint.AutoSize = true;
        Controls.Add(auto, 0, 0);
        Controls.Add(adjust, 1, 0);
        Controls.Add(progress, 2, 0);
        Controls.Add(hint, 0, 1);
        Controls.Add(reconnect, 0, 2);
        SetColumnSpan(hint, 3);
        SetColumnSpan(reconnect, 3);
        auto.Click += (_, _) =>
        {
            if (chat is { Session: not null, AutoTranslation: { Available: true, Busy: false } } open)
                Intent?.Invoke(new() { TranslationAction = new() { Action = TermAction.SetEnabled, Device = open.DeviceId,
                                                                   Session = open.Session.Id, Enabled = !auto.Checked } });
        };
        reconnect.Click += (_, _) =>
        {
            if (chat is { Session: not null, AutoTranslation: { Available: false, Busy: false } } open)
                Intent?.Invoke(new() { TranslationAction = new() { Action = TermAction.Reconnect, Device = open.DeviceId,
                                                                   Session = open.Session.Id } });
        };
        adjust.Click += (_, _) => Adjust?.Invoke();
    }

    /// The draft gained its first text or lost its last.
    public void Drafting(bool text)
    {
        if (hasText == text) return;
        hasText = text;
        ShowState();
    }

    public void Display(ChatView? open)
    {
        chat = open;
        ShowState();
    }

    void ShowState()
    {
        var choice = chat?.AutoTranslation;
        auto.Visible = choice != null;
        auto.Checked = choice?.Enabled == true;
        auto.Enabled = choice is { Available: true, Busy: false };
        // Also without an error: the host may have been set up since it was asked.
        bool unavailable = choice is { Available: false, Busy: false };
        hint.Visible = unavailable;
        // Hiding the focused button would hand the keyboard to the composer, where Enter sends the draft.
        bool again = unavailable || choice is { Busy: true } && reconnect.Focused;
        if (!again && reconnect.Focused) auto.Focus();
        reconnect.Visible = again;
        hint.Text = choice is { Error.Length: > 0 } ? choice.Error : L.T("translation_unavailable");
        adjust.Visible = hasText && chat is { TranslationEnabled: true, ComposerDisabledReason.Length: 0 };
        adjust.Enabled = chat is { Sending: false, Completing: false, HandoffBusy: false };
        progress.Visible = chat?.Translating == true;
        Visible = choice != null || chat is { TranslationEnabled: true } or { Translating: true };
    }
}
