using System.Globalization;
using System.Text;

namespace Muster.Windows;

internal static class RichText
{
    // One character for one: the readers find lines, links and pictures by their offset in the source text.
    public static void AppendLiteral(StringBuilder rtf, ReadOnlySpan<char> line)
    {
        foreach (char source in line)
        {
            // RichEdit refuses a document with a NUL and silently drops U+FFF9 and above, among them the
            // replacement character that output in another encoding is full of.
            char c = source switch { '\0' => '\u2400', >= '\uFFF9' => '\u25A1', _ => source };
            if (c == '\t') rtf.Append(@"\tab ");
            else if (c is '\\' or '{' or '}') rtf.Append('\\').Append(c);
            else if (c is >= ' ' and <= '~') rtf.Append(c);
            else rtf.Append(@"\u").Append(unchecked((short)c).ToString(CultureInfo.InvariantCulture)).Append('?');
        }
    }
}
