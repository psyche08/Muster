using Google.Protobuf;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using Windows.Graphics.Imaging;

namespace Muster.Windows;

internal sealed partial class HistoryTranscript : NamedRichTextBox
{
    sealed record Picture(Size Size, string Hex);
    readonly Dictionary<ByteString, Picture?> cache = new();
    List<string> lines = [];
    int[] textOffsets = [];
    List<TranscriptBlock> blocks = [];
    List<TranscriptStyle> styles = [];
    HashSet<int> speakers = [];
    public List<BlockOffset> BlockOffsets { get; private set; } = [];
    // `holding`: the steps of a group the reader just opened are on their way or have come. It ends
    // when they have `left`: the view is no longer where the last update `held` it.
    bool latestPage, holding, left;
    (int Char, int Y) held;
    List<TranscriptLink> links = [];
    readonly List<TranscriptLink> nativeLinks = [];
    public event Action<string>? ActivateLink;

    // CHARFORMATW through dwEffects. RichEdit requires the full native structure size.
    [StructLayout(LayoutKind.Sequential, Size = 92)]
    struct CharFormat { public uint Size, Mask, Effects; }

    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint FormatSelection(nint hwnd, uint message, nint selection, ref CharFormat format);

    List<TranscriptPicture> images = [];
    HashSet<ByteString> wanted = [];
    (string Device, string Session)? scope;
    // A single neutral pixel reserves the layout of offscreen image occurrences.
    // Only pictures around the viewport enter the native rich text document as full DIBs.
    const string Placeholder = "28000000010000000100000001001800000000000400000000000000000000000000000000000000EEEEEE00";
    readonly Dictionary<ByteString, Size> sizes = new();
    readonly List<int> offsets = [];
    int firstPicture, endPicture;
    bool loading, updating, scheduled, jumpingToPictures;
    int layoutWidth;

    public HistoryTranscript() : base(L.T("chat_conversation_history"))
    {
        ReadOnly = true;
        DetectUrls = false;
        LinkClicked += (_, e) =>
        {
            var link = nativeLinks.Find(l => l.Start == e.LinkStart && l.Length == e.LinkLength);
            if (link != null) ActivateLink?.Invoke(link.Destination);
        };
        KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter) return;
            var link = nativeLinks.Find(l => SelectionStart >= l.Start && SelectionStart < l.Start + l.Length
                && SelectionStart + SelectionLength <= l.Start + l.Length);
            if (link != null) ActivateLink?.Invoke(link.Destination);
            else if (!NothingSelected || TargetAt(SelectionStart) is not {} target) return;
            else Activate(target);
            e.SuppressKeyPress = true;
        };
        BackColor = SystemColors.Window;
        BorderStyle = BorderStyle.None;
        SelectionChanged += (_, _) => ScheduleViewport();
        VScroll += (_, _) =>
        {
            ScheduleViewport();
            if (!updating && prompts.Count > 0) Invalidate();
        };
    }

    public void Display((string Device, string Session)? origin, List<string> text, List<TranscriptPicture> pictures,
        List<TranscriptBlock>? projected = null, bool latest = false, List<TranscriptLink>? projectedLinks = null, HashSet<int>? speakerLines = null,
        List<TranscriptStyle>? projectedStyles = null, List<TranscriptToggle>? projectedToggles = null, bool hold = false)
    {
        latestPage = latest;
        if (toggling || !hold) left = false;
        holding = hold && !left;
        projected ??= [];
        projectedLinks ??= [];
        speakerLines ??= [];
        projectedStyles ??= [];
        projectedToggles ??= [];
        bool same = origin == scope;
        bool samePictures = same && images.SequenceEqual(pictures);
        if (!samePictures) jumpingToPictures = false;
        if (samePictures && blocks.SequenceEqual(projected) && links.SequenceEqual(projectedLinks)
            && speakers.SetEquals(speakerLines) && styles.SequenceEqual(projectedStyles)
            && toggles.SequenceEqual(projectedToggles))
        {
            if (lines.SequenceEqual(text)) return;
            if (TryTick(text) || TryAppendReply(text)) { lines = text; return; }
        }
        scope = origin;
        blocks = projected;
        images = pictures;
        links = projectedLinks;
        speakers = speakerLines;
        styles = projectedStyles;
        toggles = projectedToggles;
        lines = text;
        if (!same || pictures.Count == 0) { sizes.Clear(); cache.Clear(); }
        else if (sizes.Count != 0)
        {
            var present = pictures.Select(p => p.Bytes).ToHashSet();
            foreach (var key in sizes.Keys.Where(k => !present.Contains(k)).ToArray()) sizes.Remove(key);
        }
        // Keep visible decoded pictures in the first paint when only text changed.
        if (!samePictures)
        {
            firstPicture = endPicture = 0;
            wanted.Clear();
        }
        RenderDocument(same);
        UpdateViewport();
    }

    // The elapsed clock changes once a second even when no message arrives.
    // Replace only digits inside a single, uniformly styled heading. Changed
    // lengths, paragraph breaks and new styles require the normal layout path.
    bool TryTick(List<string> next)
    {
        if (!IsHandleCreated || next.Count != lines.Count) return false;
        int line = -1;
        for (int i = 0; i < lines.Count; i++)
        {
            if (lines[i] == next[i]) continue;
            if (line >= 0 || next[i].Length != lines[i].Length) return false;
            line = i;
        }
        if (line < 0 || !styles.Contains(new(line, 0, lines[line].Length, TextStyle.WorkHeading)) ||
            lines[line].AsSpan().ContainsAny('\r', '\n') || links.Any(l => l.Line == line)) return false;
        int first = -1, last = 0;
        for (int i = 0; i < lines[line].Length; i++)
        {
            if (lines[line][i] == next[line][i]) continue;
            if (!char.IsAsciiDigit(lines[line][i]) || !char.IsAsciiDigit(next[line][i])) return false;
            if (first < 0) first = i;
            last = i;
        }
        int start = textOffsets[line] + first;
        string previous = lines[line][first..(last + 1)];
        string replacement = next[line][first..(last + 1)];
        bool matched = false;
        EditDocument(() =>
        {
            Select(start, previous.Length);
            matched = SelectedText == previous;
            if (matched) SelectedText = replacement;
        });
        return matched;
    }

    bool Holds()
    {
        if (toggling) return true;
        if (holding && TranscriptViewport.TopEdge(this) != held) (holding, left) = (false, true);
        return holding;
    }

    void EditDocument(Action edit)
    {
        var viewport = new TranscriptViewport(this, BlockOffsets, Holds());
        updating = true;
        try
        {
            using (new ReaderUpdate(this)) edit();
            viewport.Restore(this, BlockOffsets, latestPage);
            held = TranscriptViewport.TopEdge(this);
        }
        finally { updating = false; }
    }

    // Append only to an unstyled final run. Changes to Markdown, links, block
    // boundaries or earlier lines take the full formatting path above.
    bool TryAppendReply(List<string> next)
    {
        if (!IsHandleCreated || images.Count != 0 || next.Count != lines.Count) return false;
        int last = lines.FindLastIndex(s => s.Length > 0);
        if (last <= 0 || speakers.Contains(last) || !speakers.Contains(last - 1) || lines[last - 1].Length != 0 ||
            blocks.Any(b => b.Line > last) || next[last].Length <= lines[last].Length ||
            !next[last].StartsWith(lines[last], StringComparison.Ordinal)) return false;
        for (int i = 0; i < lines.Count; i++)
            if (i != last && next[i] != lines[i]) return false;
        string suffix = next[last][lines[last].Length..];
        if (suffix.AsSpan().ContainsAny('\r', '\n', '\0') || lines[last][^1] is '\r' or '\n' ||
            styles.Any(s => s.Line == last && s.Start + s.Length >= lines[last].Length) ||
            links.Any(l => l.Line == last && l.Start + l.Length >= lines[last].Length)) return false;

        int length = TextLength;
        EditDocument(() => AppendText(suffix));
        return TextLength == length + suffix.Length;
    }

    protected override void WndProc(ref Message m)
    {
        // A new scroll, key or mouse action supersedes a pending image jump.
        if (!updating && jumpingToPictures &&
            (m.Msg is 0x020A or 0x00B6 or 0x0100 or 0x0201 ||
             m.Msg == 0x0115 && (m.WParam & 0xffff) != 7))
            jumpingToPictures = false;
        if (m.Msg == 0x0020 && !updating && ShowHand(ref m)) return; // WM_SETCURSOR
        TrackPress(ref m);
        const int Paint = 0x000F, EraseBackground = 0x0014, Print = 0x0317, PrintClient = 0x0318;
        // RichEdit can request synchronous paint while enabling redraw or
        // selecting a link. Only expose the restored viewport to the user.
        if (updating && m.Msg is Paint or EraseBackground)
        {
            m.Result = m.Msg == EraseBackground ? 1 : 0;
            return;
        }
        if (m.Msg is Paint or EraseBackground or Print or PrintClient && prompts is { Count: > 0 }
            && !updating && ClientSize.Width > 0 && ClientSize.Height > 0 && VisiblePrompts() is { Count: > 0 } visible)
        {
            // The buffer covers the client. A separate erase would flash white first.
            if (m.Msg == EraseBackground) m.Result = 1;
            else if (m.Msg == Paint || m.WParam != 0) PaintPrompts(visible, m.WParam);
        }
        else base.WndProc(ref m);
        if (m.Msg == 0x0202) Release(m.LParam); // WM_LBUTTONUP, once the native selection is settled
        // RichEdit can scroll and paint plain glyphs directly while taking
        // focus or jumping to the tail. Composite the final viewport as well.
        if (m.Msg is 0x0007 or 0x0008 or 0x0115 or 0x00B7 && !updating && prompts is { Count: > 0 })
            Invalidate();
        // Painting, scrollbar, wheel, line scroll and scroll-to-caret can move
        // the visible document without changing the projected conversation.
        if (m.Msg is 0x000F or 0x0115 or 0x020A or 0x00B6 or 0x00B7) ScheduleViewport();
    }

    // RichEdit can bring the preserved selection back into view while it
    // replaces image placeholders. Keep the jump through that one decode,
    // even if the queued viewport update first sees the old selection.
    public void JumpToEnd()
    {
        jumpingToPictures = images.Count != 0;
        TranscriptViewport.End(this);
        if (jumpingToPictures) UpdateViewport();
    }

    void ScheduleViewport()
    {
        if (scheduled || updating || !IsHandleCreated || IsDisposed || images is not { Count: > 0 }) return;
        scheduled = true;
        BeginInvoke(new Action(() => { scheduled = false; UpdateViewport(); }));
    }

    void UpdateViewport()
    {
        if (updating || IsDisposed || offsets.Count == 0 || !IsHandleCreated) return;
        if (jumpingToPictures && JumpToLatest.CanScrollDown(this)) TranscriptViewport.End(this);
        int top = GetCharIndexFromPosition(new Point(6, 4));
        int bottom = GetCharIndexFromPosition(new Point(Math.Max(6, ClientSize.Width - 8), Math.Max(4, ClientSize.Height - 6)));
        int start = offsets.FindIndex(offset => offset >= top);
        if (start < 0) start = offsets.Count;
        int end = offsets.FindIndex(start, offset => offset > bottom);
        if (end < 0) end = offsets.Count;
        start = Math.Max(0, start - 1);
        end = Math.Min(offsets.Count, end + 1);
        if (start == firstPicture && end == endPicture)
        {
            if (!loading) jumpingToPictures = false;
            return;
        }
        firstPicture = start;
        endPicture = end;
        wanted = images.GetRange(start, end - start).Select(p => p.Bytes).ToHashSet();
        foreach (var key in cache.Keys.Where(k => !wanted.Contains(k)).ToArray()) cache.Remove(key);
        RenderDocument(true);
        StartLoading();
    }

    void StartLoading()
    {
        if (loading) return;
        var missing = wanted.Where(bytes => !cache.ContainsKey(bytes) &&
            (!sizes.TryGetValue(bytes, out var size) || !size.IsEmpty)).ToArray();
        if (missing.Length == 0) return;
        loading = true;
        _ = LoadPictures(missing);
    }

    async Task LoadPictures(ByteString[] batch)
    {
        var results = new Dictionary<ByteString, Picture?>();
        foreach (var bytes in batch)
        {
            if (bytes.Length < 2 || bytes[0] != 0xff || bytes[1] != 0xd8)
            {
                results.Add(bytes, null);
                continue;
            }
            Picture? picture = null;
            try
            {
                using var bitmap = await AttachmentPreview.Decode(bytes, 480, BitmapDecoder.JpegDecoderId).ConfigureAwait(false);
                using var buffer = new MemoryStream();
                bitmap.Save(buffer, ImageFormat.Bmp);
                // A DIB begins after the 14-byte BMP file header.
                picture = new(bitmap.Size, Convert.ToHexString(buffer.GetBuffer().AsSpan(14, (int)buffer.Length - 14)));
            }
            catch (Exception ex) when (ex is ArgumentException or IOException or COMException or NotSupportedException or InvalidOperationException or FormatException) { }
            results.Add(bytes, picture);
        }

        try
        {
            await InvokeAsync(() =>
            {
                loading = false;
                bool changed = false;
                foreach (var (bytes, picture) in results)
                {
                    if (!wanted.Contains(bytes)) continue;
                    cache[bytes] = picture;
                    sizes[bytes] = picture?.Size ?? Size.Empty;
                    changed = true;
                }
                if (changed) RenderDocument(true);
                UpdateViewport();
                StartLoading();
            });
        }
        catch (InvalidOperationException) when (IsDisposed || !IsHandleCreated) { }
    }

    int AvailableWidth => Math.Clamp((ClientSize.Width - SystemInformation.VerticalScrollBarWidth - 8) * 96 / DeviceDpi, 1, 320);

    protected override void OnResize(EventArgs e)
    {
        base.OnResize(e);
        if (!updating && IsHandleCreated && (images is { Count: > 0 } || prompts is { Count: > 0 }))
        {
            if ((images.Count > 0 && AvailableWidth != layoutWidth) ||
                (prompts.Count > 0 && Width != promptWidth)) RenderDocument(true);
            ScheduleViewport();
        }
    }

    void RenderDocument(bool preservePosition)
    {
        var viewport = preservePosition && IsHandleCreated ? new TranscriptViewport(this, BlockOffsets, Holds()) : null;
        offsets.Clear();
        drawn.Clear();
        prompts.Clear();
        promptWidth = Width;
        BlockOffsets = [];
        nativeLinks.Clear();
        if (images.Count == 0 && lines.Count == 0) { Clear(); return; }
        layoutWidth = AvailableWidth;
        var rtf = new StringBuilder(@"{\rtf1\ansi\deff0{\fonttbl{\f0\fnil Segoe UI;}{\f1\fmodern Consolas;}}")
            .Append(@"{\colortbl ;");
        foreach (var color in new[] { WorkspaceStyle.Sidebar, WorkspaceStyle.Muted, WorkspaceStyle.Attention })
            rtf.Append($@"\red{color.R}\green{color.G}\blue{color.B};");
        int fontSize = (int)Math.Round(Font.SizeInPoints * 2);
        rtf.Append(@"}\f0\fs").Append(fontSize).Append(' ');
        var runs = styles.ToLookup(span => span.Line);
        bool IsPrompt(int line) => runs[line].Any(s => s.Style.HasFlag(TextStyle.Prompt));
        int promptEnd = -1, promptStart = 0, indent = 0;
        bool first = true;
        int offset = 0;
        void Paragraph()
        {
            if (!first) { rtf.Append(@"\par "); offset++; }
            first = false;
        }
        textOffsets = new int[lines.Count + 1];
        int next = 0;
        for (int line = 0; line <= lines.Count; line++)
        {
            while (next < images.Count && images[next].Line == line)
            {
                Paragraph();
                int index = next++;
                rtf.Append(@"\pard\b0 ");
                var bytes = images[index].Bytes;
                offsets.Add(offset);
                var size = sizes.GetValueOrDefault(bytes, new Size(240, 120));
                if (size.IsEmpty)
                {
                    string unavailable = L.T("chat_image_preview_unavailable");
                    RichText.AppendLiteral(rtf, unavailable);
                    offset += unavailable.Length;
                    drawn.Add(Size.Empty);
                    continue;
                }
                var picture = index >= firstPicture && index < endPicture ? cache.GetValueOrDefault(bytes) : null;
                var pixels = picture?.Size ?? new Size(1, 1);
                double scale = Math.Min(1d, Math.Min((double)layoutWidth / size.Width, 260d / size.Height));
                var goal = new Size((int)Math.Max(1, Math.Round(size.Width * scale * 15)), (int)Math.Max(1, Math.Round(size.Height * scale * 15)));
                drawn.Add(goal);
                rtf.Append(@"{\pict\dibitmap0\picw").Append(pixels.Width).Append(@"\pich").Append(pixels.Height)
                    .Append(@"\picwgoal").Append(goal.Width).Append(@"\pichgoal").Append(goal.Height)
                    .Append(' ').Append(picture?.Hex ?? Placeholder).Append('}');
                offset++; // RichEdit counts an embedded object as one character.
            }
            textOffsets[line] = first ? 0 : offset + 1;
            if (line == lines.Count || lines[line].Length == 0) continue;
            int lineOffset = 0;
            var spans = runs[line].ToArray();
            bool prompt = IsPrompt(line);
            if (prompt && line > promptEnd)
            {
                promptStart = textOffsets[line];
                promptEnd = line;
                while (IsPrompt(promptEnd + 1)) promptEnd++;
                while (promptEnd > line && lines[promptEnd].Length == 0) promptEnd--;
                indent = PromptIndent(line, promptEnd);
            }
            bool Opens(TextStyle style) => lineOffset == 0 && spans.Any(s => s.Style.HasFlag(style));
            int nextSpan = 0;
            foreach (var part in lines[line].AsSpan().EnumerateLines())
            {
                Paragraph();
                if (prompt)
                {
                    rtf.Append(@"\pard\b0").Append(indent < 0 ? @"\qr" : @"\ql\li" + indent).Append(@"\ri240")
                        .Append(offset == promptStart ? @"\sb270" : Opens(TextStyle.Paragraph) ? @"\sb150" : @"\sb0")
                        .Append(line == promptEnd && lineOffset + part.Length == spans[0].Length
                            ? @"\sa270 " : @"\sa0 ");
                }
                else
                {
                    rtf.Append(speakers.Contains(line) ? @"\pard\li120\ri140\sb200\sa60\b " : @"\pard\li120\ri140\sa40\b0 ");
                    // A paragraph keeps its Chinese close.
                    if (lineOffset == 0 && speakers.Contains(line - 1) && lines[line - 1].Length == 0)
                        rtf.Append(runs[line + 1].Any(s => s.Style.HasFlag(TextStyle.Translation)) ? @"\sb150 " : @"\sb150\sa120 ");
                    if (Opens(TextStyle.Paragraph)) rtf.Append(@"\sb150 ");
                    if (Opens(TextStyle.Notice)) rtf.Append(@"\sb120\sa120 ");
                    if (spans.Any(s => s.Style.HasFlag(TextStyle.Translation)))
                        rtf.Append(@"\li300 ");
                    if (spans.Any(s => s.Style.HasFlag(TextStyle.WorkHeading)))
                        rtf.Append(@"\sb165\sa65 ");
                    if (spans.Any(s => s.Style.HasFlag(TextStyle.WorkDetail)))
                        rtf.Append(@"\li390\sa75 ");
                    if (speakers.Contains(line) && IsPrompt(line + 1) || Opens(TextStyle.Trailing))
                        rtf.Append(@"\qr\ri180 ");
                }
                int cursor = 0;
                while (nextSpan < spans.Length && spans[nextSpan].Start < lineOffset + part.Length)
                {
                    var span = spans[nextSpan];
                    int end = span.Start + span.Length;
                    if (end <= lineOffset) { nextSpan++; continue; }
                    int start = Math.Max(0, span.Start - lineOffset);
                    RichText.AppendLiteral(rtf, part[cursor..start]);
                    rtf.Append('{');
                    if (span.Style.HasFlag(TextStyle.Bold)) rtf.Append(@"\b ");
                    if (span.Style.HasFlag(TextStyle.Italic)) rtf.Append(@"\i ");
                    if (span.Style.HasFlag(TextStyle.Heading)) rtf.Append(@"\fs").Append(fontSize + 6).Append(' ');
                    if (span.Style.HasFlag(TextStyle.Code)) rtf.Append(@"\f1\fs").Append((int)(WorkspaceStyle.CodePoints * 2)).Append(@"\highlight1 ");
                    if (span.Style.HasFlag(TextStyle.Quote)) rtf.Append(@"\cf2 ");
                    if (span.Style.HasFlag(TextStyle.Notice)) rtf.Append(@"\cf2\fs").Append((int)(WorkspaceStyle.SecondaryFont.SizeInPoints * 2)).Append(' ');
                    if (span.Style.HasFlag(TextStyle.WorkHeading)) rtf.Append(@"\cf2\b\fs").Append((int)(WorkspaceStyle.MetadataFont.SizeInPoints * 2)).Append(' ');
                    if (span.Style.HasFlag(TextStyle.WorkDetail)) rtf.Append(@"\cf2\fs").Append((int)(WorkspaceStyle.SecondaryFont.SizeInPoints * 2)).Append(' ');
                    if (span.Style.HasFlag(TextStyle.Translation)) rtf.Append(@"\cf2 ");
                    if (span.Style.HasFlag(TextStyle.Attention)) rtf.Append(@"\cf3 ");
                    cursor = Math.Min(end - lineOffset, part.Length);
                    RichText.AppendLiteral(rtf, part[start..cursor]);
                    rtf.Append('}');
                    if (end > lineOffset + part.Length) break;
                    nextSpan++;
                }
                RichText.AppendLiteral(rtf, part[cursor..]);
                lineOffset += part.Length + 1;
                offset += part.Length;
            }
            if (prompt && line == promptEnd && offset > promptStart) prompts.Add((promptStart, offset - 1));
        }
        foreach (var block in blocks)
        {
            int start = block.Picture < images.Count && images[block.Picture].Line == block.Line
                ? offsets[block.Picture] : textOffsets[block.Line];
            BlockOffsets.Add(new(block.Id, Math.Min(start, offset)));
        }
        updating = true;
        try
        {
            using (new ReaderUpdate(this))
            {
                // RichEdit drops the final paragraph's margins without a terminating
                // paragraph mark. Remove the mark before exposing the document.
                int lastLine = lines.FindLastIndex(text => text.Length > 0);
                bool preserveMargins = lastLine >= 0 && (images.Count == 0 || images[^1].Line <= lastLine) &&
                    runs[lastLine].Any(s => (s.Style & (TextStyle.Prompt | TextStyle.WorkHeading | TextStyle.WorkDetail | TextStyle.Translation)) != 0);
                if (preserveMargins) rtf.Append(@"\par ");
                Rtf = rtf.Append('}').ToString();
                if (preserveMargins && TextLength == offset + 1)
                {
                    Select(offset, 1);
                    SelectedText = "";
                    Select(0, 0);
                }
                var format = new CharFormat { Size = 92, Mask = 0x20, Effects = 0x20 }; // CFM_LINK, CFE_LINK
                foreach (var link in links)
                {
                    int start = textOffsets[link.Line] + link.Start;
                    Select(start, link.Length);
                    if (!SelectedText.AsSpan().SequenceEqual(lines[link.Line].AsSpan(link.Start, link.Length))) continue;
                    FormatSelection(Handle, 0x0444, 1, ref format); // EM_SETCHARFORMAT, SCF_SELECTION
                    nativeLinks.Add(link with { Start = start });
                }
                if (links.Count > 0) Select(0, 0);
            }
            // RichEdit computes the new scroll range when redraw resumes.
            // Restore before the queued paint is processed.
            viewport?.Restore(this, BlockOffsets, latestPage);
            if (jumpingToPictures) TranscriptViewport.End(this);
            if (IsHandleCreated) held = TranscriptViewport.TopEdge(this);
        }
        finally { updating = false; }
        if (prompts.Count > 0) Invalidate();
    }
}
