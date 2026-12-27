using System.Text;
using Muster.App;

namespace Muster.Windows;

internal sealed class SourcePreview : UserControl
{
    static readonly UTF8Encoding Utf8 = new(false, true);
    readonly Label heading = new() { Dock = DockStyle.Top, AutoSize = true, Padding = new Padding(4) };
    readonly Panel gutter = new() { Dock = DockStyle.Left, BackColor = SystemColors.Control };
    readonly NamedRichTextBox source = new(L.T("preview_contents")) { Dock = DockStyle.Fill, ReadOnly = true, WordWrap = false,
        BorderStyle = BorderStyle.None, DetectUrls = false, BackColor = SystemColors.Window, HideSelection = false,
        ScrollBars = RichTextBoxScrollBars.Both };
    readonly Font mono = new("Consolas", WorkspaceStyle.CodePoints);
    readonly ImageView image = new() { Name = "PreviewImage", Dock = DockStyle.Fill, Visible = false };
    readonly PreviewTools tools;
    // Where each line of the text starts. A wrapped line takes several rows of the reader.
    int[] starts = [0];
    FileView? lastFile;
    GitView? lastGit;
    bool picture;
    (string Text, bool Diff) copied;
    public event Action<string, bool>? Copy;

    public SourcePreview()
    {
        source.Font = mono;
        tools = new(source) { Visible = false };
        tools.Copy += () => Copy?.Invoke(copied.Text, copied.Diff);
        tools.Wrapped += gutter.Invalidate;
        Controls.Add(source);
        Controls.Add(image);
        Controls.Add(gutter);
        Controls.Add(tools);
        Controls.Add(heading);
        source.VScroll += (_, _) => gutter.Invalidate();
        source.Resize += (_, _) => gutter.Invalidate();
        gutter.Paint += (_, e) =>
        {
            int first = Array.BinarySearch(starts, source.GetCharIndexFromPosition(Point.Empty));
            for (int line = first < 0 ? ~first - 1 : first; line < starts.Length; line++)
            {
                int y = source.GetPositionFromCharIndex(starts[line]).Y;
                if (y >= source.Height) break;
                TextRenderer.DrawText(e.Graphics, (line + 1).ToString(), source.Font,
                    new Rectangle(0, y, gutter.Width - 2, source.Font.Height + 4), SystemColors.GrayText,
                    TextFormatFlags.Right | TextFormatFlags.NoPadding | TextFormatFlags.NoPrefix);
            }
        };
    }

    protected override void Dispose(bool disposing)
    {
        base.Dispose(disposing);
        if (disposing) mono.Dispose();
    }

    public void ShowFile(FileView file)
    {
        if (file.Equals(lastFile)) return;
        lastFile = file;
        lastGit = null;
        // A picture from the transcript is no file; truncated, it is the thumbnail its host still had.
        string caption = file.TranscriptImage ? "" : file.IsDiff ? L.T("preview_recorded_changes") : L.T("preview_current_file");
        if (file.Truncated) caption = string.Join(" · ", new[] { caption, L.T("preview_truncated") }.Where(s => s.Length > 0));
        string text;
        bool content = false, maybePicture = false;
        if (file.Loading) text = L.T("preview_loading_file");
        else if (file.Error.Length != 0) text = file.Error;
        else if (file.Content.IsEmpty) text = file.IsDiff ? L.T("preview_no_changes") : L.T("preview_empty_file");
        else
        {
            try
            {
                text = Utf8.GetString(file.Content.Span);
                content = !text.Contains('\0');
            }
            catch (DecoderFallbackException) { text = ""; }
            maybePicture = file.TranscriptImage || !content && !file.IsDiff && !file.Truncated;
            if (file.TranscriptImage) (text, content) = (L.T("chat_image_preview_unavailable"), false);
            else if (!content) text = L.F("preview_binary", file.Content.Length);
        }
        Display(caption, maybePicture ? L.T("preview_loading_file") : text, content && file.IsDiff, content && !file.IsDiff);
        if (maybePicture) ShowPicture(file.Content, text);
    }

    // Only a decoder can tell a picture from other binary content.
    async void ShowPicture(Google.Protobuf.ByteString content, string otherwise)
    {
        picture = true;
        if (await image.Display(content) is not {} shown) return;
        if (!shown) source.Text = otherwise;
        else (image.Visible, source.Visible) = (true, false);
    }

    /// <summary>Lets go of a large bitmap once the reader has left it.</summary>
    public void Release()
    {
        if (!picture) return;
        lastFile = null;
        ClearPicture();
    }

    void ClearPicture()
    {
        picture = false;
        image.Clear();
        (source.Visible, image.Visible) = (true, false);
    }

    /// <summary>Puts the caret into the find box, when there is text to search.</summary>
    public bool Find()
    {
        if (!Visible || !tools.Visible) return false;
        tools.Find();
        return true;
    }

    protected override bool ProcessCmdKey(ref Message message, Keys keyData)
    {
        if (tools.Visible && keyData is Keys.F3 or (Keys.Shift | Keys.F3))
        {
            tools.Step(keyData == Keys.F3 ? 1 : -1);
            return true;
        }
        return base.ProcessCmdKey(ref message, keyData);
    }

    public void ShowCommit(GitView git)
    {
        if (git.Equals(lastGit)) return;
        lastGit = git;
        lastFile = null;
        string text = git.Loading ? L.T("preview_loading_commit") : git.Diff.Length == 0 ? L.T("preview_no_diff") : git.Diff;
        Display(L.F("preview_commit", git.DiffCommit), text, !git.Loading && git.Diff.Length != 0, false);
    }

    void Display(string caption, string text, bool diff, bool numbered)
    {
        if (picture) ClearPicture();
        heading.Text = caption;
        heading.Visible = caption.Length > 0;
        copied = (text, diff);
        text = text.ReplaceLineEndings("\n");
        if (diff && !SystemInformation.HighContrast) source.Rtf = DiffRtf(text);
        else
        {
            source.Clear();
            source.SelectionColor = SystemColors.WindowText;
            source.SelectionFont = mono;
            source.Text = text;
        }
        gutter.Visible = numbered;
        if (numbered)
        {
            starts = text.Select((c, i) => (c, i)).Where(e => e.c == '\n').Select(e => e.i + 1).Prepend(0).ToArray();
            gutter.Width = TextRenderer.MeasureText(starts.Length.ToString(), source.Font).Width + 8;
            gutter.Invalidate();
        }
        bool searchable = diff || numbered;
        tools.Visible = searchable;
        tools.Display(searchable ? text : "");
        source.Select(0, 0);
        source.ScrollToCaret();
    }

    static string DiffRtf(string text)
    {
        var rtf = new StringBuilder(@"{\rtf1\ansi\deff0{\fonttbl{\f0\fmodern Consolas;}}{\colortbl;\red0\green110\blue53;\red170\green35\blue35;\red30\green80\blue160;}\f0\fs20 ");
        var lines = text.AsSpan().EnumerateLines();
        bool first = true;
        foreach (var line in lines)
        {
            if (!first) rtf.Append(@"\par ");
            first = false;
            int color = line.StartsWith("@@") ? 3 : line.StartsWith("+") && !line.StartsWith("+++") ? 1
                : line.StartsWith("-") && !line.StartsWith("---") ? 2 : 0;
            rtf.Append(@"\cf").Append(color).Append(' ');
            RichText.AppendLiteral(rtf, line);
        }
        return rtf.Append('}').ToString();
    }
}
