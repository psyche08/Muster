using Google.Protobuf;
using Microsoft.Win32;
using Muster.App;
using System.Diagnostics;

namespace Muster.Windows;

// The composer's microphone (ADR 0010, ADR 0020). Shared Rust says whether voice input is offered, must be set
// up first or is transcribing, and words every failure of the service; this holds the one clip being recorded
// and the recording whose words the open draft waits for. The panel is the notice under the composer.
internal sealed class ComposerVoice : TableLayoutPanel
{
    readonly ChatInput input;
    readonly Action<Intent> send;
    readonly Action submit;
    readonly VoiceRecorder recorder;
    readonly Label notice = new() { Name = "VoiceNotice", AutoSize = true, UseMnemonic = false,
        Anchor = AnchorStyles.Left | AnchorStyles.Right, Font = WorkspaceStyle.SecondaryFont, ForeColor = Alert,
        LiveSetting = System.Windows.Forms.Automation.AutomationLiveSetting.Polite };
    readonly Button privacy = new() { Name = "VoicePrivacy", Text = L.T("voice_open_privacy"), Visible = false };
    readonly Font glyph = new("Segoe MDL2 Assets", 12); // i18n: font name
    readonly ToolTip tips = new();

    (string Device, string Session, string Draft)? scope;
    ComposerVoiceView answer = new();
    // The recording whose words this composer waits for, and whether Rust has shown that it has it.
    string waiting = "";
    bool accepted;
    bool open, sendAfter, watching;
    string problem = "", sent = "";
    bool denied;

    static Color Alert => SystemInformation.HighContrast ? WorkspaceStyle.Ink : Color.FromArgb(180, 35, 24);

    /// The microphone, for the composer's tools.
    public Button Button { get; } = new WorkspaceButton { Name = "VoiceSetup", Dock = DockStyle.Right, AutoSize = false,
        Padding = Padding.Empty, BackColor = WorkspaceStyle.Canvas };
    /// The microphone was pressed before voice input is set up.
    public event Action? Setup;
    /// A recording started or ended, which changes what Send does.
    public event Action? Changed;

    public ComposerVoice(ChatInput input, Action<Intent> send, Action submit, VoiceRecorder? recorder = null)
    {
        (this.input, this.send, this.submit, this.recorder) = (input, send, submit, recorder ?? new());
        Name = "ComposerVoice";
        Dock = DockStyle.Bottom;
        Visible = false;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        ColumnCount = 1;
        ColumnStyles.Add(new(SizeType.Percent, 100));
        RowStyles.Add(new(SizeType.AutoSize));
        RowStyles.Add(new(SizeType.AutoSize));
        WorkspaceStyle.StyleButton(privacy);
        privacy.AutoSize = true;
        privacy.Font = WorkspaceStyle.SecondaryFont;
        privacy.Click += (_, _) => OpenPrivacy();
        Controls.Add(notice, 0, 0);
        Controls.Add(privacy, 0, 1);
        Button.Click += (_, _) => Press();
        this.recorder.Ticked += ShowState;
        ShowState();
    }

    void Press()
    {
        if (!open) return;
        if (recorder.Recording) recorder.Stop();
        else if (recorder.Starting) recorder.Cancel();
        else if (Transcribing) return;
        else if (answer.Available) Record();
        else if (answer.Setup) Setup?.Invoke();
        ShowState();
    }

    bool Transcribing => answer.Transcribing || waiting.Length > 0;

    async void Record()
    {
        if (!input.CanSubmit) return;
        (problem, denied, sendAfter) = ("", false, false);
        Watch(true);
        try { await recorder.Start(Transcribe); }
        catch (VoiceException e) { (problem, denied) = (e.Message, e.Privacy); }
        if (!IsDisposed) ShowState();
    }

    void Transcribe(ReadOnlyMemory<byte> clip)
    {
        if (clip.Length < VoiceRecorder.Shortest)
        {
            sendAfter = false;
            problem = L.T("voice_too_short");
        }
        else
        {
            (waiting, accepted) = (Guid.NewGuid().ToString(), false);
            send(new() { VoiceTranscribe = new() { Id = waiting, Audio = ByteString.CopyFrom(clip.Span),
                                                   MediaType = VoiceRecorder.MediaType } });
        }
        ShowState();
    }

    /// Send pressed while recording ends the clip and sends the draft once its words are in.
    public bool SendWhenHeard()
    {
        if (!recorder.Recording) return false;
        sendAfter = true;
        recorder.Stop();
        return true;
    }

    /// Discards a recording in progress without a word: its composer is going away.
    public void Cancel()
    {
        recorder.Cancel();
        sendAfter = false;
        ShowState();
    }

    // Nobody may see that a locked or disconnected session still records.
    internal void SessionSwitched(SessionSwitchReason reason)
    {
        if (reason is not (SessionSwitchReason.SessionLock or SessionSwitchReason.ConsoleDisconnect
                or SessionSwitchReason.RemoteDisconnect or SessionSwitchReason.SessionLogoff)
            || !(recorder.Recording || recorder.Starting)) return;
        problem = L.T("voice_discarded");
        Cancel();
    }

    void Switched(object sender, SessionSwitchEventArgs e) => SessionSwitched(e.Reason);

    // SystemEvents holds its subscribers for the life of the process: subscribe only while recording.
    void Watch(bool on)
    {
        if (on == watching) return;
        watching = on;
        if (on) SystemEvents.SessionSwitch += Switched;
        else SystemEvents.SessionSwitch -= Switched;
    }

    /// Shows the open composer's microphone; null, or a composer that takes no text, has none.
    /// Call it after the input shows the same draft: arriving words go into it. Not `shown`, on
    /// another tab of the conversation: nobody sees a recording there, so one that runs is thrown away.
    /// One already sent goes on, with the Send that ended it.
    public void Display(ChatView? chat, bool shown = true)
    {
        if (chat is not { ComposerDisabledReason.Length: 0 })
        {
            // The words of a recording already sent still belong to this draft when it is shown again.
            open = false;
            Cancel();
            return;
        }
        open = shown;
        if (!shown && (recorder.Recording || recorder.Starting)) Cancel();
        var next = (chat.DeviceId, chat.Session?.Id ?? "", chat.Draft?.Key ?? "");
        var voice = chat.Voice ?? new();
        if (scope != next)
        {
            recorder.Cancel();
            (scope, answer, problem, denied, sendAfter, sent) = (next, voice, "", false, false, chat.SentDraftId);
            // A recording of this conversation still being transcribed: its words go into this draft too.
            accepted = voice.Transcribing;
            waiting = accepted ? voice.TranscriptId : "";
        }
        else if (!answer.Equals(voice))
        {
            answer = voice;
            Read();
        }
        if (sent != chat.SentDraftId) (sent, problem, denied) = (chat.SentDraftId, "", false);
        ShowState();
    }

    void Read()
    {
        if (waiting.Length == 0) return;
        bool mine = answer.TranscriptId == waiting;
        accepted |= mine;
        // Until Rust shows this recording, a view still speaks of the one before it.
        if (mine ? answer.Transcribing : !accepted) return;
        bool thenSend = sendAfter;
        waiting = "";
        sendAfter = false;
        // Rust emptied the slot: no words will come, and nothing is sent on their behalf.
        if (!mine) problem = L.T("voice_discarded");
        else if (answer.Text.Length > 0)
        {
            input.AppendWords(answer.Text);
            if (thenSend) submit();
        }
    }

    void ShowState()
    {
        bool recording = recorder.Recording, busy = !recording && !recorder.Starting && Transcribing;
        if (!recording && !recorder.Starting) Watch(false);
        var (text, name, hint) = recording ? ($"■ {recorder.Elapsed:m\\:ss}", L.T("voice_stop"), L.T("voice_stop_hint"))
            : recorder.Starting ? ("…", L.T("voice_starting"), "")
            : busy ? ("…", L.T("voice_transcribing"), "")
            : ("\uE720", answer.Available || !answer.Setup ? L.T("voice_title") : L.T("voice_set_up"), ""); // i18n: microphone glyph
        bool usable = recording || recorder.Starting || !busy && (!answer.Available || input.CanSubmit);
        // A disabled button drops the keyboard focus; the words go to the end of the draft anyway.
        if (!usable && Button.Focused)
        {
            input.Select(input.TextLength, 0);
            input.Focus();
        }
        Button.Enabled = usable;
        Button.Font = text is ['\uE720'] ? glyph : WorkspaceStyle.SecondaryFont;
        Button.ForeColor = recording ? Alert : WorkspaceStyle.Ink;
        Button.Width = LogicalToDeviceUnits(recording ? 72 : 32);
        Button.Text = text;
        if (Button.AccessibleName != name)
        {
            Button.AccessibleName = name;
            tips.SetToolTip(Button, hint.Length > 0 ? hint : name);
        }
        Button.Visible = open && (recording || recorder.Starting || busy || answer.Available || answer.Setup);
        // Rust's error is about the last recording, not the one being made.
        string failure = recording || recorder.Starting || busy ? "" : answer.Error;
        notice.Text = string.Join(Environment.NewLine, new[] { problem, failure }.Where(s => s.Length > 0));
        privacy.Visible = denied;
        Visible = open && notice.Text.Length > 0;
        if (input.Dictating == recording) return;
        input.Dictating = recording;
        Changed?.Invoke();
    }

    void OpenPrivacy()
    {
        try { Process.Start(new ProcessStartInfo("ms-settings:privacy-microphone") { UseShellExecute = true }); }
        catch (System.ComponentModel.Win32Exception ex) { MessageBox.Show(FindForm(), ex.Message, L.T("voice_title")); }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            Watch(false);
            recorder.Dispose();
            tips.Dispose();
            glyph.Dispose();
        }
        base.Dispose(disposing);
    }
}
