using Muster.App;
using Muster.Windows;
using System.Reflection;
using TermAction = Muster.App.TranslationAction.Types.Action;

internal static class GlossaryDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static T Field<T>(Form form, string name) where T : Control => (T)form.Controls.Find(name, true).Single();

    // The keyboard and the pointer end a selection the same way.
    static void Select(TextBox text, string phrase)
    {
        text.Select(text.Text.IndexOf(phrase, StringComparison.Ordinal), phrase.Length);
        typeof(Control).GetMethod("OnMouseUp", BindingFlags.Instance | BindingFlags.NonPublic)!
            .Invoke(text, [new MouseEventArgs(MouseButtons.Left, 1, 0, 0, 0)]);
    }

    public static void Run()
    {
        using (var dialog = new GlossaryDialog("Synthetic reply\nabout a sample daemon.", reply: true) { Opacity = 0 })
        {
            var result = NewSessionDialogTests.Modal(dialog, () =>
            {
                var text = Field<TextBox>(dialog, "GlossaryText");
                var source = Field<TextBox>(dialog, "GlossarySource");
                var target = Field<TextBox>(dialog, "GlossaryTarget");
                var save = Field<Button>(dialog, "GlossarySave");
                Check(text.ReadOnly && text.Lines.Length == 2 && !save.Enabled, "the reply is shown for selection only");
                Select(text, "sample daemon");
                Check(source.Text == "sample daemon", "a selection becomes the source phrase");
                text.SelectionLength = 0;
                Select(text, "");
                Check(source.Text == "sample daemon" && !save.Enabled, "clearing the selection keeps it; the wording is needed");
                Check(target.AccessibleName == "Preferred translation", "a reply's term names no language");
                target.Text = " 示例 daemon ";
                Check(save.Enabled, "both halves");
                source.Text = " ";
                Check(!save.Enabled, "a blank source is not a term");
                Select(text, "reply\r\nabout");
                Check(source.Text == "reply about", "a term is one line");
                save.PerformClick();
            });
            Check(result == DialogResult.OK && dialog.Term("fixture-w", "fixture-session", "fixture-message") is
                  { Action: TermAction.AddTerm, Device: "fixture-w", Session: "fixture-session", MessageId: "fixture-message",
                    Source: "reply about", Chinese: "示例 daemon", English: "" }, "a reply's term names its message");
        }
        using (var dialog = new GlossaryDialog("合成草稿", reply: false) { Opacity = 0 })
        {
            var result = NewSessionDialogTests.Modal(dialog, () =>
            {
                Check(Field<TextBox>(dialog, "GlossaryTarget").AccessibleName == "Preferred translation", "a draft's term names no language");
                Field<TextBox>(dialog, "GlossarySource").Text = "草稿";
                Field<TextBox>(dialog, "GlossaryTarget").Text = "draft";
                dialog.CancelButton!.PerformClick();
            });
            Check(result == DialogResult.Cancel, "cancel adds nothing");
            Check(dialog.Term("fixture-w", "fixture-session", "") is { MessageId: "", Source: "草稿", English: "draft", Chinese: "" },
                  "a draft's term has no message");
        }
        Console.WriteLine("Passed the glossary term dialog for replies and drafts.");
    }
}
