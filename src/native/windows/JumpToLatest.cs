using System.Runtime.InteropServices;
using Muster.App;

namespace Muster.Windows;

internal sealed class JumpToLatest : Button
{
    [StructLayout(LayoutKind.Sequential)]
    struct ScrollInfo
    {
        public uint Size, Mask;
        public int Minimum, Maximum;
        public uint Page;
        public int Position, TrackPosition;
    }

    [DllImport("user32.dll")]
    static extern bool GetScrollInfo(nint window, int bar, ref ScrollInfo info);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongW")]
    static extern int WindowStyle(nint window, int index);

    TextBoxBase? reader;
    (string Device, string Session)? scope;
    bool hasNewer, loading, waitingForLatest;
    public event Action<Intent>? Intent;

    public JumpToLatest()
    {
        Text = L.T("chat_jump_to_latest");
        AutoSize = true;
        Visible = false;
    }

    public void Display(ChatView? chat, TextBoxBase? transcript)
    {
        (string, string)? next = chat?.Session is {} session ? (chat.DeviceId, session.Id) : null;
        if (next != scope) waitingForLatest = false;
        scope = next;
        reader = next == null ? null : transcript;
        hasNewer = chat?.HasNewer == true;
        loading = chat?.Loading == true;
        if (waitingForLatest && !hasNewer)
        {
            waitingForLatest = false;
            ScrollToEnd();
        }
        UpdateAvailability();
    }

    internal static bool CanScrollDown(TextBoxBase reader)
    {
        // RichEdit retains a previous range when it hides its vertical bar.
        // A short reply must still follow the tail as it grows past one page.
        const int style = -16, verticalScroll = 0x00200000;
        if ((WindowStyle(reader.Handle, style) & verticalScroll) == 0) return false;
        var info = new ScrollInfo { Size = (uint)Marshal.SizeOf<ScrollInfo>(), Mask = 7 };
        if (!GetScrollInfo(reader.Handle, 1, ref info) || info.Page == 0) return false;
        long remaining = (long)info.Maximum - info.Page + 1 - info.Position;
        // RichEdit can report one pixel left after SB_BOTTOM. Edit uses whole lines.
        return remaining > (reader is RichTextBox ? 1 : 0);
    }

    public void UpdateAvailability()
    {
        Visible = reader is { IsHandleCreated: true, Visible: true } && (hasNewer || CanScrollDown(reader));
        Enabled = !hasNewer || !loading;
    }

    protected override void OnClick(EventArgs e)
    {
        base.OnClick(e);
        if (reader == null || !Enabled) return;
        // Even a projection containing the last message can include extra earlier turns.
        // Rust can replace it with the shorter latest window after this click.
        waitingForLatest = true;
        reader.Focus();
        ScrollToEnd();
        Intent?.Invoke(new Intent { AgentLoadEarlier = new() { Latest = true } });
        UpdateAvailability();
    }

    /// <summary>What a click does, for a conversation on screen, without taking the focus.</summary>
    public void ToLatest()
    {
        ScrollToEnd();
        if (hasNewer && !loading)
        {
            waitingForLatest = true;
            Intent?.Invoke(new Intent { AgentLoadEarlier = new() { Latest = true } });
        }
        UpdateAvailability();
    }

    void ScrollToEnd()
    {
        if (reader is not { IsHandleCreated: true }) return;
        if (reader is HistoryTranscript history) history.JumpToEnd();
        else TranscriptViewport.End(reader);
    }
}
