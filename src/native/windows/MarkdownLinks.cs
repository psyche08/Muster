using System.Runtime.CompilerServices;
using System.Text;
using Markdig;
using Markdig.Parsers;
using Markdig.Syntax;
using Markdig.Syntax.Inlines;
using Markdig.Extensions.Tables;
using ComparisonRow = Muster.App.MessagePart.Types.ComparisonRow;

namespace Muster.Windows;

internal sealed record TranscriptLink(int Line, int Start, int Length, string Destination);
[Flags]
internal enum TextStyle
{
    Normal = 0, Bold = 1, Italic = 2, Code = 4, Heading = 8, Quote = 16, Prompt = 32, Notice = 64,
    WorkHeading = 128, WorkDetail = 256,
    // Attention: a failed or unconfirmed line. Translation: the Chinese under a reply's paragraph.
    // Paragraph: opens the next part of a message that Rust split, which has no blank line before it.
    // Trailing: the state of the prompt below it, on the prompt's side.
    Attention = 512, Translation = 1024, Paragraph = 2048, Trailing = 4096
}
internal sealed record TranscriptStyle(int Line, int Start, int Length, TextStyle Style);

internal static class MarkdownLinks
{
    sealed record Parsed(string Text, List<TranscriptLink> Links, List<TranscriptStyle> Styles);
    // The same text is another document as a translation or as a table's cell.
    static readonly ConditionalWeakTable<string, Parsed> cache = new(), translations = new(), cells = new();
    static readonly MarkdownPipeline pipeline = new MarkdownPipelineBuilder().UsePipeTables().Build(), cellPipeline = CellPipeline();
    const string CellGap = "   │   ";

    // A cell is a line of its own: what starts like a heading or a list is text.
    static MarkdownPipeline CellPipeline()
    {
        var builder = new MarkdownPipelineBuilder();
        builder.BlockParsers.Clear();
        builder.BlockParsers.Add(new ParagraphBlockParser());
        // What has no words of its own, such as a tag, is copied from its place. Tables ask for this by themselves.
        return builder.UsePreciseSourceLocation().Build();
    }

    public static string Display(string text, string prefix, int line, List<TranscriptLink> links, List<TranscriptStyle>? styles = null)
    {
        var parsed = cache.GetValue(text, key => Parse(key, pipeline));
        foreach (var link in parsed.Links) links.Add(link with { Line = line, Start = prefix.Length + link.Start });
        if (styles != null)
            foreach (var span in parsed.Styles) styles.Add(span with { Line = line, Start = prefix.Length + span.Start });
        return prefix + parsed.Text;
    }

    /// <summary>A translation only looks like the Markdown above it: its links are words (ADR 0010). Every run carries
    /// `style`, because spans may not overlap.</summary>
    public static string Translation(string text, int line, List<TranscriptStyle>? styles, TextStyle style)
    {
        var parsed = translations.GetValue(text, key => Parse(key, pipeline, translated: true));
        if (styles != null)
            foreach (var span in parsed.Styles) styles.Add(span with { Line = line, Style = span.Style | style });
        return parsed.Text;
    }

    /// <summary>A translated table, drawn like its source. The first row is its heading.</summary>
    public static string Table(IReadOnlyList<ComparisonRow> rows, int line, List<TranscriptStyle>? styles, TextStyle style)
    {
        var output = new StringBuilder();
        for (int i = 0; i < rows.Count; i++)
        {
            if (i > 0) output.Append('\n');
            for (int j = 0; j < rows[i].Cells.Count; j++)
            {
                if (j > 0)
                {
                    styles?.Add(new(line, output.Length, CellGap.Length, style));
                    output.Append(CellGap);
                }
                var cell = cells.GetValue(rows[i].Cells[j], key => Parse(key, cellPipeline, translated: true));
                if (styles != null)
                    foreach (var span in cell.Styles)
                        styles.Add(span with { Line = line, Start = output.Length + span.Start,
                            Style = span.Style | style | (i == 0 ? TextStyle.Bold : TextStyle.Normal) });
                output.Append(cell.Text);
            }
        }
        return output.ToString();
    }

    static Parsed Parse(string text, MarkdownPipeline rules, bool translated = false)
    {
        string source = text.ReplaceLineEndings("\n");
        var output = new StringBuilder();
        List<TranscriptLink> links = [];
        List<TranscriptStyle> styles = [];
        void Write(string value, TextStyle style)
        {
            if ((translated || style != TextStyle.Normal) && value.Length > 0)
                styles.Add(new(0, output.Length, value.Length, style));
            output.Append(value);
        }
        void Inline(Inline item, TextStyle style)
        {
            switch (item)
            {
                case LiteralInline literal: Write(literal.Content.ToString(), style); break;
                case CodeInline code: Write(code.Content, style | TextStyle.Code); break;
                case LineBreakInline: output.Append('\n'); break;
                case HtmlEntityInline entity: Write(entity.Transcoded.ToString(), style); break;
                case AutolinkInline auto:
                    AddLink(auto.IsEmail ? "mailto:" + auto.Url : auto.Url, () => Write(auto.Url, style));
                    break;
                case LinkInline link when !string.IsNullOrWhiteSpace(link.Url):
                    AddLink(link.Url, () => { foreach (var child in link) Inline(child, style); });
                    break;
                // A bracket that opened no link.
                case LinkDelimiterInline open:
                    Write(open.ToLiteral(), style);
                    foreach (var child in open) Inline(child, style);
                    break;
                case ContainerInline container:
                    if (container is EmphasisInline emphasis)
                        style |= emphasis.DelimiterCount == 1 ? TextStyle.Italic : TextStyle.Bold;
                    foreach (var child in container) Inline(child, style);
                    break;
                default: Write(source.Substring(item.Span.Start, item.Span.Length), style); break;
            }
        }
        void AddLink(string target, Action label)
        {
            if (links.Count > 0 && links[^1].Start + links[^1].Length == output.Length) output.Append(' ');
            int start = output.Length;
            label();
            if (output.Length == start) Write(target, TextStyle.Normal);
            if (!translated) links.Add(new(0, start, output.Length - start, target));
        }
        void Blocks(ContainerBlock container, TextStyle style, int depth, string separator)
        {
            bool first = true;
            foreach (var block in container)
            {
                if (block is LinkReferenceDefinitionGroup) continue;
                if (!first) Write(separator, TextStyle.Normal);
                first = false;
                switch (block)
                {
                    case HeadingBlock heading when heading.Inline != null:
                        Inline(heading.Inline, style | TextStyle.Heading | TextStyle.Bold);
                        break;
                    case CodeBlock code:
                        Write(code.Lines.ToString().TrimEnd('\n'), style | TextStyle.Code);
                        break;
                    case LeafBlock leaf when leaf.Inline != null: Inline(leaf.Inline, style); break;
                    case ListBlock list:
                        int.TryParse(list.OrderedStart, out int number);
                        for (int i = 0; i < list.Count; ++i)
                        {
                            if (i > 0) output.Append('\n');
                            Write(new string(' ', depth * 2) + (list.IsOrdered ? $"{number + i}. " : "• "), TextStyle.Normal);
                            Blocks((ListItemBlock)list[i], style, depth + 1, "\n");
                        }
                        break;
                    case QuoteBlock quote:
                        Write("│ ", TextStyle.Quote);
                        Blocks(quote, style | TextStyle.Quote, depth, "\n");
                        break;
                    case Table table:
                        foreach (var row in table.OfType<TableRow>())
                        {
                            if (row != table[0]) output.Append('\n');
                            Blocks(row, row.IsHeader ? style | TextStyle.Bold : style, depth, CellGap);
                        }
                        break;
                    case ContainerBlock nested: Blocks(nested, style, depth, "\n"); break;
                    default: Write(source.Substring(block.Span.Start, block.Span.Length), style); break;
                }
            }
        }
        Blocks(Markdown.Parse(source, rules), TextStyle.Normal, 0, "\n\n");
        // A link's definition alone draws nothing. A translation has no other place to show it.
        if (translated && output.Length == 0) Write(source, TextStyle.Normal);
        return new(output.ToString(), links, styles);
    }
}
