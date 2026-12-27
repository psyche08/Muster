using Microsoft.Win32;
using Muster.App;
using Muster.Windows;
using System.Buffers.Binary;
using System.Diagnostics;
using System.Runtime.InteropServices;

// The recorder and the composer's microphone with a synthetic device: no test opens a real one.
internal static class VoiceRecorderTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static void Until(Func<bool> done, string message)
    {
        var clock = Stopwatch.StartNew();
        while (!done())
        {
            Check(clock.Elapsed.TotalSeconds < 10, message);
            Application.DoEvents();
            Thread.Sleep(5);
        }
    }

    sealed class Device(ArraySegment<byte> room) : IMicrophone
    {
        public int Bytes = 32_000;
        public bool Ended { get; set; }
        public int Stops, Disposals;
        public int Stop()
        {
            Stops++;
            for (int i = 0; i < Math.Min(Bytes, room.Count); i++) room[i] = (byte)(i % 251);
            return Bytes;
        }
        public void Dispose() => Disposals++;
    }

    static void Recorder()
    {
        Device? device = null;
        byte[]? file = null;
        int clips = 0;
        using var recorder = new VoiceRecorder(room => device = new(room));
        void Start()
        {
            _ = recorder.Start(clip => { file = clip.ToArray(); clips++; });
            Check(recorder.Starting && !recorder.Recording, "opening the device is not recording");
            Until(() => recorder.Recording, "the recorder never started");
        }
        Start();
        recorder.Stop();
        Check(clips == 1 && !recorder.Recording && device is { Stops: 1, Disposals: 1 } && file!.Length == 44 + 32_000, "one clip");
        string Text(int at) => System.Text.Encoding.ASCII.GetString(file!, at, 4);
        int Number(int at) => BinaryPrimitives.ReadInt32LittleEndian(file.AsSpan(at));
        int Small(int at) => BinaryPrimitives.ReadInt16LittleEndian(file.AsSpan(at));
        Check(Text(0) == "RIFF" && Number(4) == 32_036 && Text(8) == "WAVE" && Text(12) == "fmt " && Number(16) == 16
            && Small(20) == 1 && Small(22) == 1 && Number(24) == 16_000 && Number(28) == 32_000 && Small(32) == 2 && Small(34) == 16
            && Text(36) == "data" && Number(40) == 32_000 && file![44 + 300] == 300 % 251, "16 kHz mono 16-bit PCM WAV");
        // A device that reports more than its buffer, or half a sample, does not change the file's bounds.
        Start();
        device!.Bytes = int.MaxValue;
        recorder.Stop();
        Check(file!.Length == 44 + 120 * 32_000, "at most 120 seconds");
        Start();
        device!.Bytes = 3_201;
        recorder.Stop();
        Check(file!.Length == VoiceRecorder.Shortest, "whole samples only");
        // The longest clip, or a device that went away, ends the recording by itself.
        Start();
        device!.Ended = true;
        Until(() => clips == 4, "a full clip did not end");
        Check(!recorder.Recording && device.Disposals == 1, "the ended device is released");
        Start();
        recorder.Cancel();
        recorder.Stop();
        Check(clips == 4 && device is { Disposals: 1 }, "a cancelled clip is not handed over");

        using var gate = new ManualResetEventSlim();
        using var slow = new VoiceRecorder(room => { gate.Wait(); return device = new(room); });
        var cancelled = slow.Start(_ => clips++);
        slow.Cancel();
        gate.Set();
        Until(() => cancelled.IsCompleted, "a cancelled start never ended");
        Check(!slow.Recording && !slow.Starting && device is { Disposals: 1 } && clips == 4, "a cancelled start never records");

        using var broken = new VoiceRecorder(_ => throw new InvalidOperationException("fixture failure"));
        var failed = broken.Start(_ => clips++);
        Until(() => failed.IsCompleted, "a failed start never ended");
        Check(failed.Exception?.InnerException is VoiceException { Privacy: false, Message: "The microphone could not start recording." }
            && !broken.Starting && !broken.Recording, "a failure is worded for the person");
        if (waveInGetNumDevs() == 0)
        {
            using var real = new VoiceRecorder();
            var none = real.Start(_ => clips++);
            Until(() => none.IsCompleted, "looking for a microphone never ended");
            Check(none.Exception?.InnerException is VoiceException, "a computer without a microphone says so");
        }
        Console.WriteLine("Passed voice clips: WAV header, bounds, release, cancellation and failures.");
    }

    [DllImport("winmm.dll")]
    static extern uint waveInGetNumDevs();

    static void Composer(string? captures)
    {
        using var form = new Form { ShowInTaskbar = false, StartPosition = FormStartPosition.Manual,
            Location = new Point(-20000, -20000), ClientSize = new Size(620, 260) };
        var input = new ChatInput { Dock = DockStyle.Top, Multiline = true, Height = 60 };
        Device? device = null;
        Exception? refusal = null;
        var sent = new List<VoiceTranscribe>();
        int submits = 0, setups = 0;
        var recorder = new VoiceRecorder(room => refusal == null ? device = new(room) : throw refusal);
        using var voice = new ComposerVoice(input, intent => sent.Add(intent.VoiceTranscribe), () => submits++, recorder);
        voice.Setup += () => setups++;
        var tools = new Panel { Dock = DockStyle.Top, Height = form.LogicalToDeviceUnits(32) };
        tools.Controls.Add(voice.Button);
        form.Controls.AddRange([tools, input, voice]);
        form.Show();
        var button = voice.Button;
        var notice = (Label)voice.Controls.Find("VoiceNotice", true).Single();
        var privacy = (Button)voice.Controls.Find("VoicePrivacy", true).Single();
        void Capture(string name)
        {
            if (captures == null) return;
            using var image = new Bitmap(form.Width, form.Height);
            form.DrawToBitmap(image, new Rectangle(Point.Empty, image.Size));
            image.Save(Path.Combine(captures, name), System.Drawing.Imaging.ImageFormat.Png);
        }
        var chat = new ChatView { DeviceId = "fixture-w", Session = new() { Id = "fixture-session" },
            Draft = new() { Key = "fixture-draft", Text = "typed", Revision = "r1" } };
        void Show(ChatView? view)
        {
            input.ShowDraft(view);
            voice.Display(view);
            Application.DoEvents();
        }
        void Project(ComposerVoiceView state)
        {
            chat = chat.Clone();
            chat.Voice = state;
            Show(chat);
        }
        void Record()
        {
            button.PerformClick();
            Until(() => recorder.Recording, "the composer did not record");
        }

        Show(chat);
        Check(!button.Visible && !voice.Visible, "no microphone unless Rust offers one");
        Project(new() { Setup = true });
        Check(button.Visible && button.AccessibleName == "Set up voice input", "setup entry");
        button.PerformClick();
        Check(setups == 1 && !recorder.Starting, "before setup the microphone opens the settings");
        Project(new() { Available = true });
        Check(button.Visible && button.Enabled && button.AccessibleName == "Voice input", "microphone");
        chat.Sending = true;
        Show(chat);
        Check(!button.Enabled, "no recording while a message is sent");
        chat.Sending = false;
        Show(chat);

        // Record, stop, transcribe: the words follow the draft once, as an edit.
        var before = input.WithDraft(new()).ComposerAction.Draft.Revision;
        Record();
        Check(button.AccessibleName == "Stop recording" && button.Text.Contains("0:0") && input.CanSend, "a running recording can be stopped or sent");
        Capture("voice-recording.png");
        button.Focus();
        button.PerformClick();
        Check(sent is [{ MediaType: "audio/wav", Audio.Length: 32_044, Id.Length: > 0 }] && !button.Enabled
            && button.AccessibleName == "Transcribing" && form.ActiveControl == input, "the clip goes to Rust and the editor takes the focus");
        Show(chat);
        Check(!voice.Visible, "a view from before the recording is not its answer");
        Project(new() { Available = true, Transcribing = true, TranscriptId = sent[0].Id });
        Check(!button.Enabled && input.Text == "typed", "waiting for the words");
        Project(new() { Available = true, TranscriptId = sent[0].Id, Text = "two\nlines" });
        Show(chat);
        Show(chat.Clone());
        Check(input.Text == "typed two\r\nlines" && button.Enabled && submits == 0
            && input.WithDraft(new()).ComposerAction.Draft.Revision != before, "the words are added once, as a new revision");

        // Send while recording waits for the words, then sends the draft.
        Record();
        Check(voice.SendWhenHeard() && sent.Count == 2 && submits == 0 && !voice.SendWhenHeard(), "Send ends the recording first");
        Project(new() { Available = true, Transcribing = true, TranscriptId = sent[1].Id });
        Project(new() { Available = true, TranscriptId = sent[1].Id, Text = "three" });
        Check(input.Text.EndsWith("lines three") && submits == 1, "the draft is sent with its words");
        Record();
        voice.SendWhenHeard();
        Project(new() { Available = true, TranscriptId = sent[2].Id, Error = "Fixture service refused" });
        Check(submits == 1 && voice.Visible && notice.Text == "Fixture service refused" && button.Enabled, "an error sends nothing");

        // Another tab of the conversation: a clip already sent goes on with its Send, a running one ends.
        Record();
        voice.SendWhenHeard();
        voice.Display(chat, shown: false);
        chat = chat.Clone();
        chat.Voice = new() { Available = true, TranscriptId = sent[^1].Id, Text = "four" };
        voice.Display(chat, shown: false);
        Check(submits == 2 && input.Text.EndsWith(" four"), "words for a Send given before the tab changed");
        Show(chat);
        Record();
        voice.Display(chat, shown: false);
        Check(!recorder.Recording && !recorder.Starting && submits == 2, "nobody sees a recording on another tab");
        (submits, _) = (1, sent.RemoveAll(clip => clip == sent[^1]));
        Show(chat);

        // Too short, and a clip Rust dropped.
        Record();
        device!.Bytes = 3_000;
        voice.SendWhenHeard();
        Check(sent.Count == 3 && notice.Text.StartsWith("The recording was too short.") && submits == 1, "a mis-tap is not transcribed");
        Record();
        Check(!voice.Visible, "a new recording clears the old notice");
        button.PerformClick();
        Project(new() { Available = true, Transcribing = true, TranscriptId = sent[3].Id });
        Project(new() { Available = true });
        Check(notice.Text == "The recording was discarded; try again." && button.Enabled, "a dropped recording says so");
        chat.SentDraftId = "fixture-receipt";
        Show(chat);
        Check(!voice.Visible, "a sent message clears the notice");

        // A recording ends with its composer, and its words never reach another conversation.
        Record();
        var other = chat.Clone();
        other.Session.Id = other.Draft.Key = "fixture-other";
        other.Draft.Text = "";
        Show(other);
        Check(!recorder.Recording && device is { Disposals: 1 } && sent.Count == 4 && !voice.Visible, "another conversation discards the recording");
        Show(chat);
        Record();
        button.PerformClick();
        Project(new() { Available = true, Transcribing = true, TranscriptId = sent[4].Id });
        other.Voice = new() { Available = true, TranscriptId = sent[4].Id, Text = "stray" };
        Show(other);
        Check(input.TextLength == 0, "words crossed into another conversation");
        Show(chat);
        Check(button.AccessibleName == "Transcribing", "a reopened conversation waits for its recording again");
        Show(null);
        chat.Draft.Text = "saved";
        chat.Draft.Revision = "r2";
        Project(new() { Available = true, TranscriptId = sent[4].Id, Text = "late" });
        Check(input.Text == "saved late", "words that arrived while the composer was hidden reach its draft");
        Record();
        Show(null);
        Check(!recorder.Recording && !button.Visible && sent.Count == 5, "a hidden composer does not record");
        Show(chat);
        Record();
        chat = chat.Clone();
        chat.ComposerDisabledReason = "Fixture read only";
        Show(chat);
        Check(!recorder.Recording && !button.Visible, "a read-only conversation does not record");
        chat.ComposerDisabledReason = "";
        Show(chat);
        Record();
        voice.SessionSwitched(SessionSwitchReason.SessionUnlock);
        Check(recorder.Recording, "unlocking is not locking");
        voice.SessionSwitched(SessionSwitchReason.SessionLock);
        Check(!recorder.Recording && sent.Count == 5 && notice.Text == "The recording was discarded; try again.", "a locked session does not record");

        // Pressing again gives up on a device that is still opening.
        button.PerformClick();
        button.PerformClick();
        Check(!recorder.Starting && !recorder.Recording && button.Enabled, "a second press cancels the start");

        refusal = new VoiceException(L.T("voice_microphone_denied"), privacy: true);
        button.PerformClick();
        Until(() => voice.Visible, "a refused microphone said nothing");
        Application.DoEvents();
        Check(privacy.Visible && notice.Text.Contains("Privacy & security") && button.Enabled && notice.Bottom <= privacy.Top
            && notice.Height >= notice.GetPreferredSize(new Size(notice.Width, 0)).Height
            && voice.ClientRectangle.Contains(privacy.Bounds), "Windows' microphone switch is named and offered");
        Capture("voice-notice.png");
        refusal = new VoiceException(L.T("voice_no_microphone"));
        button.PerformClick();
        Until(() => notice.Text.StartsWith("No microphone"), "a missing microphone said nothing");
        Check(!privacy.Visible, "the privacy page does not help a missing microphone");
        Console.WriteLine($"Passed the composer's microphone: setup, words once, send, errors, scope and lock at {form.DeviceDpi} DPI.");
    }

    public static void Run(string? captures)
    {
        // Inside a message loop, so continuations and timers return to this thread as they do in the app.
        using var loop = new Form { Opacity = 0, ShowInTaskbar = false };
        NewSessionDialogTests.Modal(loop, () =>
        {
            Recorder();
            Composer(captures);
            loop.Close();
        });
    }
}
