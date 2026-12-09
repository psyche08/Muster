using System.Text;
using Muster.App;

namespace Muster.Windows;

internal sealed class SourcePreview : UserControl
{
    static readonly UTF8Encoding Utf8 = new(false, true);
    readonly Label heading = new() { Dock = DockStyle.Top, AutoSize = true, Padding = new Padding(4) };
    readonly Panel gutter = new() { Dock = DockStyle.Left, BackColor = SystemColors.Control };
    readonly NamedRichTextBox source = new(L.T("preview_contents")) { Dock = DockStyle.Fill, ReadOnly = true, WordWrap = false,
        BorderStyle = BorderStyle.None, DetectUrls = false, BackColor = SystemColors.Window,
        ScrollBars = RichTextBoxScrollBars.Both };
    readonly Font mono = new("Consolas", WorkspaceStyle.CodePoints);
    FileView? lastFile;
    GitView? lastGit;

    public SourcePreview()
    {
        source.Font = mono;
        Controls.Add(source);
        Controls.Add(gutter);
        Controls.Add(heading);
        source.VScroll += (_, _) => gutter.Invalidate();
        source.Resize += (_, _) => gutter.Invalidate();
        gutter.Paint += (_, e) =>
        {
            int start = source.GetLineFromCharIndex(source.GetCharIndexFromPosition(Point.Empty));
            for (int line = start; ; line++)
            {
                int index = source.GetFirstCharIndexFromLine(line);
                if (index < 0) break;
                int y = source.GetPositionFromCharIndex(index).Y;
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
        string caption = file.IsDiff ? L.T("preview_recorded_changes") : L.T("preview_current_file");
        if (file.Truncated) caption += " · " + L.T("preview_truncated");
        string text;
        bool content = false;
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
            if (!content) text = L.F("preview_binary", file.Content.Length);
        }
        Display(caption, text, content && file.IsDiff, content && !file.IsDiff);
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
        heading.Text = caption;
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
            int count = source.GetLineFromCharIndex(source.TextLength) + 1;
            gutter.Width = TextRenderer.MeasureText(count.ToString(), source.Font).Width + 8;
            gutter.Invalidate();
        }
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
