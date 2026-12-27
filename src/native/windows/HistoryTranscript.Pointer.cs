using System.Runtime.InteropServices;

namespace Muster.Windows;

// Headings, step previews and pictures answer a plain click, and Enter at the caret. RichEdit's own
// links would draw them blue and underlined, and selecting text across them has to keep working.
internal sealed partial class HistoryTranscript
{
    List<TranscriptToggle> toggles = [];
    // The size each picture is laid out at, in twips and beside its offset. Empty: only its caption is shown.
    readonly List<Size> drawn = [];
    Point? pressed;
    // What the press was on. RichEdit scrolls a cut line into view on the press, and a new reply may
    // follow before the release: neither changes what was clicked.
    object? aimed;
    // The heading under the pointer stays put. Following the tail would carry it off the screen.
    bool toggling;
    public event Action<TranscriptToggle>? Toggle;
    public event Action<TranscriptPicture>? ActivateImage;

    // RichTextBox's own versions copy the whole document on every call.
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint PositionFromChar(nint hwnd, uint message, ref Point position, nint index);
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint CharFromPosition(nint hwnd, uint message, nint unused, ref Point position);

    Point PositionOf(int index)
    {
        var position = Point.Empty;
        PositionFromChar(Handle, 0x00D6, ref position, index); // EM_POSFROMCHAR
        return position;
    }

    int NearestChar(Point point) => (int)CharFromPosition(Handle, 0x00D7, 0, ref point); // EM_CHARFROMPOS

    /// <summary>The blocks with a line on screen, from the top.</summary>
    public IEnumerable<string> BlocksInView()
    {
        if (!IsHandleCreated || BlockOffsets.Count == 0) yield break;
        int top = NearestChar(new Point(6, 4));
        int bottom = NearestChar(new Point(Math.Max(6, ClientSize.Width - 8), Math.Max(4, ClientSize.Height - 6)));
        for (int i = 0; i < BlockOffsets.Count && BlockOffsets[i].Start <= bottom; i++)
            if (i + 1 == BlockOffsets.Count || BlockOffsets[i + 1].Start > top) yield return BlockOffsets[i].Id;
    }

    int EndOf(int line) => textOffsets[line] + lines[line].ReplaceLineEndings("\n").Length;

    bool IsPicture(int index) => offsets.BinarySearch(index) is >= 0 and var picture && !drawn[picture].IsEmpty;

    // Clicking a picture can select it, which is not a selection the reader made.
    internal bool NothingSelected => SelectionLength == 0 || SelectionLength == 1 && IsPicture(SelectionStart);

    // What a character belongs to: a picture, a line that opens or closes something, or nothing.
    object? TargetAt(int index) => IsPicture(index) ? images[offsets.BinarySearch(index)]
        : toggles.Find(t => index >= textOffsets[t.Line] && index <= EndOf(t.Line));

    object? TargetAt(Point point)
    {
        if (offsets.Count == 0 && toggles.Count == 0 || !ClientRectangle.Contains(point)) return null;
        // RichEdit answers with the nearest character, also for a point beside or below the text.
        int index = NearestChar(point);
        foreach (int start in new[] { index, index - 1 })
        {
            if (!IsPicture(start)) continue;
            var goal = drawn[offsets.BinarySearch(start)];
            var bounds = new Rectangle(PositionOf(start), new Size(goal.Width * DeviceDpi / 1440, goal.Height * DeviceDpi / 1440));
            return bounds.Contains(point) ? TargetAt(start) : null;
        }
        if (TargetAt(index) is not TranscriptToggle toggle) return null;
        int end = EndOf(toggle.Line);
        int bottom = end < TextLength ? PositionOf(end + 1).Y : PositionOf(end).Y + 2 * Font.Height;
        return point.Y >= PositionOf(textOffsets[toggle.Line]).Y && point.Y < bottom ? toggle : null;
    }

    static Point PointIn(nint lParam) => new((short)(lParam & 0xffff), (short)((lParam >> 16) & 0xffff));

    // A click that only clears a selection, extends one or is part of a drag or double click opens nothing.
    void TrackPress(ref Message m)
    {
        const int ButtonDown = 0x0201, DoubleClick = 0x0203, ShiftOrControl = 0x0004 | 0x0008;
        if (m.Msg == ButtonDown) pressed = (m.WParam & ShiftOrControl) == 0 && NothingSelected ? PointIn(m.LParam) : null;
        else if (m.Msg == DoubleClick) pressed = null;
        else return;
        aimed = pressed is {} at ? TargetAt(at) : null;
    }

    void Release(nint lParam)
    {
        var (down, up, target) = (pressed, PointIn(lParam), aimed);
        pressed = null;
        aimed = null;
        if (down is not {} start || !NothingSelected || Math.Abs(up.X - start.X) > SystemInformation.DragSize.Width ||
            Math.Abs(up.Y - start.Y) > SystemInformation.DragSize.Height) return;
        if (target != null) Activate(target);
    }

    void Activate(object target)
    {
        if (target is TranscriptPicture picture) { ActivateImage?.Invoke(picture); return; }
        toggling = true;
        try { Toggle?.Invoke((TranscriptToggle)target); }
        finally { toggling = false; }
    }

    bool ShowHand(ref Message m)
    {
        const int Client = 1;
        if (m.WParam != Handle || (m.LParam & 0xffff) != Client || MouseButtons != MouseButtons.None ||
            TargetAt(PointToClient(Cursor.Position)) == null) return false;
        Cursor.Current = Cursors.Hand;
        m.Result = 1;
        return true;
    }
}
