using System.Globalization;
using System.Resources;

namespace Muster.Windows;

// The desktop's own display strings (ADR 0412). Strings.resx holds English,
// the neutral fallback, and Strings.zh-Hans.resx Simplified Chinese. Text that
// Rust ViewModels supply is already localized and never passes through here.
// Public because tests/windows-composer compiles ChatInput.cs against this assembly.
public static class L
{
    static readonly ResourceManager Catalog = new("Muster.Strings", typeof(L).Assembly);

    /// <summary>The text of <paramref name="key"/> in the current UI culture, or the key when no catalog has it.</summary>
    public static string T(string key) => T(key, CultureInfo.CurrentUICulture);

    /// <summary>The text of <paramref name="key"/> in <paramref name="culture"/>, or the key when no catalog has it.</summary>
    public static string T(string key, CultureInfo culture) => Catalog.GetString(key, culture) ?? key;

    /// <summary>The text of <paramref name="key"/> with its <c>{0}</c>… placeholders filled in the current culture.</summary>
    public static string F(string key, params object?[] args) => string.Format(CultureInfo.CurrentCulture, T(key), args);
}
