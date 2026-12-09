using Microsoft.Win32;
using System.Globalization;
using System.Security;

namespace Muster.Windows;

// The in-app language choice (ADR 0412): follow Windows, English or
// Simplified Chinese. It is kept for the current Windows user beside the Power
// menu's preference and applied before any window exists, so a change shows in
// the desktop's own text after Muster reopens. Rust text follows at once.
internal static class Language
{
    internal const string System = "system", English = "en", Chinese = "zh-Hans";
    const string PreferenceValue = "Language";
    // The Windows display language, recorded before a choice replaces it.
    static CultureInfo? windows;

    /// <summary>The saved choice the Language menu marks: the one applied at startup, or chosen since.</summary>
    internal static string Current { get; private set; } = System;

    internal static string Read(string key)
    {
        try
        {
            return Registry.GetValue(key, PreferenceValue, null) is string value && value is English or Chinese ? value : System;
        }
        catch (Exception ex) when (ex is IOException or SecurityException or UnauthorizedAccessException)
        {
            return System;
        }
    }

    internal static void Save(string key, string choice) =>
        Registry.SetValue(key, PreferenceValue, choice, RegistryValueKind.String);

    /// <summary>Applies a choice to this process. System keeps the Windows UI culture.</summary>
    internal static void Apply(string choice)
    {
        windows ??= CultureInfo.CurrentUICulture;
        Current = choice is English or Chinese ? choice : System;
        if (Current == System) return;
        var culture = Culture(Current);
        CultureInfo.DefaultThreadCurrentUICulture = culture;
        CultureInfo.CurrentUICulture = culture;
    }

    internal static CultureInfo Culture(string choice) =>
        choice is English or Chinese ? CultureInfo.GetCultureInfo(choice) : windows ?? CultureInfo.CurrentUICulture;

    /// <summary>The tag Rust shows text in for a choice: the language the catalog resolves for it.</summary>
    internal static string CoreLocale(string choice) => L.T("core_locale", Culture(choice));

    internal static void Choose(string choice) => Current = choice;
}
