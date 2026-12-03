using Muster.Windows;

internal static class PresencePromptTests
{
    public static void Run()
    {
        using var owner = new Form();
        owner.Show();
        const string reason = "Confirm a synthetic protected operation";
        if (PresencePrompt.Confirm(owner, reason, TimeSpan.FromMilliseconds(100), CancellationToken.None))
            throw new Exception("An unattended presence request was accepted.");

        foreach (bool accept in new[] { false, true })
        {
            using var click = new System.Windows.Forms.Timer { Interval = 50 };
            bool sawReason = false;
            click.Tick += (_, _) => {
                if (owner.OwnedForms.SingleOrDefault() is not {} prompt) return;
                click.Stop();
                sawReason = prompt.Controls.OfType<Label>().Any(label => label.Text.Contains(reason))
                    && prompt.AcceptButton == prompt.CancelButton;
                var button = prompt.Controls.OfType<FlowLayoutPanel>().Single().Controls.OfType<Button>()
                    .Single(b => b.DialogResult == (accept ? DialogResult.OK : DialogResult.Cancel));
                button.PerformClick();
            };
            click.Start();
            if (PresencePrompt.Confirm(owner, reason, TimeSpan.FromSeconds(3), CancellationToken.None) != accept || !sawReason)
                throw new Exception("The consent dialog lost its reason, cancel default, or explicit choice.");
        }
    }
}
