using Muster.App;
using Muster.V1;
using Muster.Windows;

// The composer's tools, translation bar and wrap-up replies in the real window.
internal static class ComposerLayoutTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static Rectangle OnScreen(Control control) => control.RectangleToScreen(control.ClientRectangle);

    public static void Run(Desktop form, ViewModel initial, Action<string> capture)
    {
        T Find<T>(string name) where T : Control => (T)form.Controls.Find(name, true).Single();
        var restore = form.ClientSize;
        var column = Find<Panel>("ReadingColumn");
        var surface = column.Controls.OfType<ComposerSurface>().Single();
        var editor = surface.Controls.OfType<ChatInput>().Single();
        var bar = Find<TranslationBar>("TranslationBar");
        var (auto, adjust, hint) = (Find<CheckBox>("AutoTranslate"), Find<Button>("AdjustDraftTerm"), Find<Label>("TranslationHint"));
        var (model, modelLabel) = (Find<Button>("ChatModel"), Find<Label>("ModelLabel"));
        var (voice, handoff, send) = (Find<Button>("VoiceSetup"), Find<Button>("HandoffMenu"), Find<Button>("SendDraft"));
        var reader = column.Controls.OfType<Panel>().SelectMany(panel => panel.Controls.OfType<HistoryTranscript>()).Single();
        var actions = column.Controls.OfType<FlowLayoutPanel>().Single();
        string[] Actions() => actions.Controls.OfType<Button>().Select(b => b.Text).ToArray();
        var vm = initial.Clone();
        var chat = vm.Chat;
        chat.Draft.Key = "fixture-composer";
        chat.Voice = null;
        void Render()
        {
            form.Render(vm);
            Application.DoEvents();
        }

        foreach (int width in new[] { 760, 1160 })
        {
            form.ClientSize = form.LogicalToDeviceUnits(new Size(width, 650));
            chat.AutoTranslation = null;
            chat.TranslationEnabled = chat.CanChooseModel = chat.ModelEditable = false;
            Render();
            Check(!bar.Visible && !handoff.Visible && !voice.Visible && !model.Visible && modelLabel.Visible, "tools without a projection");
            chat.AutoTranslation = new() { Available = true, Enabled = true };
            chat.TranslationEnabled = true;
            chat.HandoffPeer = "fixture-phone";
            chat.Voice = new() { Available = true, Error = "Fixture service refused the recording" };
            chat.CanChooseModel = chat.ModelEditable = true;
            Render();
            Check(bar.Visible && auto.Checked && adjust.Visible && adjust.Enabled && !hint.Visible, "translation above the composer");
            Check(OnScreen(bar).Bottom <= OnScreen(surface).Top && OnScreen(adjust).Right <= OnScreen(column).Right
                && OnScreen(reader).Bottom <= OnScreen(bar).Top, "the bar overlaps or is clipped");
            Check(model.Visible && !modelLabel.Visible && model.Text.EndsWith('▾'), "an editable model");
            var tools = new Control[] { Find<Button>("AddAttachment"), handoff, model, voice, send };
            Check(tools.All(t => t.Visible) && tools.Zip(tools.Skip(1)).All(p => p.First.Right <= p.Second.Left), "composer tools: " + string.Join("; ", tools.Select(t => $"{t.Name} {t.Visible} {t.Bounds} #{t.Parent!.Controls.GetChildIndex(t)}")));
            var notice = Find<Label>("VoiceNotice");
            Check(notice.Visible && OnScreen(notice).Top >= OnScreen(surface).Bottom && OnScreen(notice).Bottom <= OnScreen(form).Bottom,
                "a transcription error belongs under the composer");
            capture($"composer-tools-{width}.png");
            chat.Sending = chat.Translating = true;
            int height = reader.Height;
            Render();
            Check(Find<Label>("TranslationProgress").Visible && !adjust.Enabled && !send.Enabled && !voice.Enabled && !handoff.Enabled
                && reader.Height == height, "translating before sending");
            capture($"composer-translating-{width}.png");
            chat.Sending = chat.Translating = false;
            chat.Voice = new() { Transcribing = true, TranscriptId = "fixture-recording" };
            Render();
            Check(voice.Visible && !voice.Enabled && voice.AccessibleName == "Transcribing" && !notice.Visible, "transcribing");
            chat.Voice = null;
            chat.HandoffPeer = "";
        }

        // A fixed model is shown with its reason and offers no menu.
        chat.ModelEditable = false;
        chat.ChatOptions = new() { Note = "Fixture runtime fixes the model" };
        Render();
        Check(!model.Visible && modelLabel.Visible && modelLabel.Text.Contains("Sample model")
            && modelLabel.AccessibleDescription == chat.ChatOptions.Note, "a fixed model");
        chat.CanChooseModel = false;
        chat.ChatOptions = null;

        // A handoff holds the editor until its draft arrives.
        chat.HandoffPeer = "fixture-phone";
        chat.HandoffBusy = true;
        Render();
        Check(editor.ReadOnly && !send.Enabled && !handoff.Enabled && editor.BackColor == WorkspaceStyle.Canvas, "a running handoff");
        chat.HandoffBusy = false;
        chat.HandoffPeer = "";

        // What is typed while the draft is translated would neither be sent nor leave the editor clean.
        chat.Translating = chat.Sending = true;
        Render();
        Check(editor.ReadOnly && !send.Enabled, "a draft being translated can be edited");
        chat.Translating = false;
        Render();
        Check(!editor.ReadOnly, "the next message can be typed while one is sent");
        chat.Sending = false;

        // The switch stays with a conversation that cannot be written to.
        chat.ComposerDisabledReason = "Fixture read only";
        chat.AutoTranslation = new();
        Render();
        Check(!surface.Visible && bar.Visible && !auto.Enabled && hint.Visible && !adjust.Visible, "read-only conversation");
        capture("composer-read-only.png");
        chat.ComposerDisabledReason = "";
        chat.AutoTranslation = null;
        chat.TranslationEnabled = false;

        // Wrap-up replies are direct buttons only for the interactions Rust lists.
        var wrap = new PendingInteraction { Id = "fixture-wrap", Kind = "question", Prompt = "Checks passed.", Optional = true,
            Questions = { new InteractionQuestion { Id = "fixture-ask", Prompt = "Merge it now?", Options = {
                new QuestionOption { Id = "yes", Label = "Merge Q&A", Description = "Fixture description" }, new QuestionOption { Id = "later", Label = "Later" } } } } };
        chat.Interactions.Add(wrap);
        chat.CompactWrapUpIds.Add(wrap.Id);
        Render();
        Check(Actions().SequenceEqual(["Merge Q&A", "Later"]) && reader.Text.Contains("Checks passed.") && reader.Text.Contains("Merge it now?"),
            "wrap-up replies: " + string.Join(", ", Actions()));
        var answer = actions.Controls.OfType<Button>().Single(b => b.Text == "Merge Q&A");
        Check(!answer.UseMnemonic && answer.AccessibilityObject.Name == "Merge Q&A" && answer.AccessibleDescription == "Fixture description" &&
            actions.Controls.OfType<Button>().Single(b => b.Text == "Later").AccessibleDescription is null or "", "an answer keeps its '&' and its description");
        capture("composer-wrap-up.png");
        wrap.Questions[0].AllowText = true;
        Render();
        Check(Actions().SequenceEqual(["Merge Q&A", "Later", "Answer questions"]), "a typed answer stays possible");
        chat.RespondingInteraction = wrap.Id;
        Render();
        Check(Actions().Length == 0, "one answer at a time");
        chat.RespondingInteraction = "";
        chat.CompactWrapUpIds.Clear();
        Render();
        Check(actions.Controls.OfType<Button>().Single(b => b.Text == "Answer questions").AccessibleDescription is null or "", "a reused button drops the description");
        Check(Actions().SequenceEqual(["Answer questions"]) && !reader.Text.Contains("Merge it now?"), "an ordinary question");
        Check(Questions.Reply(wrap, wrap.Questions[0].Options[1]).AgentRespond is { Interaction: "fixture-wrap", Option: "", Answers: [
            { QuestionId: "fixture-ask", Text: "", OptionIds: ["later"] }] }, "the reply names the question and its option");
        form.ClientSize = restore;
        Console.WriteLine("Passed the composer's translation bar, tools, fixed model, handoff and wrap-up replies.");
    }
}
