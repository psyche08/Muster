using Microsoft.Win32;
using Muster.Windows;
using System.Globalization;

// The language preference and the catalogs it selects (ADR 0412).
internal static class LanguageTests
{
    static void Check(bool value, string message)
    {
        if (!value) throw new InvalidOperationException(message);
    }

    public static void Run()
    {
        var subkey = @"Software\Muster\Tests\" + Guid.NewGuid().ToString("N");
        var key = @"HKEY_CURRENT_USER\" + subkey;
        try
        {
            Check(Language.Read(key) == Language.System, "A missing preference should follow Windows");
            foreach (var choice in new[] { Language.English, Language.Chinese, Language.System })
            {
                Language.Save(key, choice);
                Check(Language.Read(key) == choice, $"Lost the {choice} preference");
            }
            Language.Save(key, "fr");
            Check(Language.Read(key) == Language.System, "An unknown preference should follow Windows");
        }
        finally
        {
            Registry.CurrentUser.DeleteSubKeyTree(subkey, false);
        }

        Check(Language.CoreLocale(Language.English) == "en" && Language.CoreLocale(Language.Chinese) == "zh-Hans",
            "Each choice should give Rust the catalog's own language");
        Check(Language.CoreLocale(Language.System) == "en", "The English test culture should give Rust English");
        Check(L.T("common_cancel") == "Cancel", "English catalog");
        Check(L.T("common_cancel", CultureInfo.GetCultureInfo("zh-Hans")) == "取消", "The zh-Hans satellite did not load");
        Check(L.T("core_locale", CultureInfo.GetCultureInfo("zh-CN")) == "zh-Hans", "zh-CN should use Simplified Chinese");
        Check(L.T("core_locale", CultureInfo.GetCultureInfo("zh-TW")) == "en", "Traditional Chinese has no catalog yet");
        Check(L.T("no_such_key") == "no_such_key", "A missing key should show itself");
        Check(L.F("trace_turn", 3) == "Turn 3" && L.T("trace_turn", CultureInfo.GetCultureInfo("zh-Hans")) == "第 {0} 轮",
            "Composite formats");
    }
}
