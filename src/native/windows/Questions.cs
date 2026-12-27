using Muster.App;
using Muster.V1;

namespace Muster.Windows;

internal sealed class Questions : Form
{
    readonly List<Func<QuestionAnswer>> readers = new();
    public IEnumerable<QuestionAnswer> Answers => readers.Select(read => read());

    // The answer a wrap-up's button gives (ChatView.compact_wrap_up_ids): Rust lists only
    // interactions with one single-choice question.
    public static Intent Reply(PendingInteraction interaction, QuestionOption option) => new() { AgentRespond = new() {
        Interaction = interaction.Id,
        Answers = { new QuestionAnswer { QuestionId = interaction.Questions[0].Id, OptionIds = { option.Id } } }
    } };

    public Questions(PendingInteraction interaction)
    {
        Text = interaction.Prompt;
        Size = new Size(620, 540);
        StartPosition = FormStartPosition.CenterParent;
        var body = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown,
                                         WrapContents = false, AutoScroll = true, Padding = new Padding(12) };
        foreach (var question in interaction.Questions)
        {
            var group = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown };
            group.Controls.Add(new Label { Text = question.Prompt, AutoSize = true, MaximumSize = new Size(540, 0) });
            var selected = new List<Func<string?>>();
            foreach (var option in question.Options)
            {
                var label = option.Label + (option.Description.Length > 0 ? "  " + option.Description : "");
                if (question.MultiSelect)
                {
                    var check = new CheckBox { Text = label, AutoSize = true };
                    group.Controls.Add(check);
                    selected.Add(() => check.Checked ? option.Id : null);
                }
                else
                {
                    var radio = new RadioButton { Text = label, AutoSize = true };
                    group.Controls.Add(radio);
                    selected.Add(() => radio.Checked ? option.Id : null);
                }
            }
            var custom = question.AllowText ? new TextBox { Width = 500, PlaceholderText = L.T("questions_your_answer") } : null;
            if (custom != null)
                group.Controls.Add(custom);
            readers.Add(() => new QuestionAnswer { QuestionId = question.Id, Text = custom?.Text.Trim() ?? "",
                                                   OptionIds = { selected.Select(read => read()).OfType<string>() } });
            body.Controls.Add(group);
        }
        var submit = new Button { Text = L.T("questions_submit"), Dock = DockStyle.Bottom, Height = 34 };
        submit.Click += (_, _) =>
        {
            if (Answers.Any(a => a.Text.Length == 0 && a.OptionIds.Count == 0))
            {
                MessageBox.Show(this, L.T("questions_answer_each"));
                return;
            }
            DialogResult = DialogResult.OK;
        };
        Controls.Add(body);
        Controls.Add(submit);
    }
}
