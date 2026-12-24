using System.Reflection;
using Muster.App;
using Muster.V1;
using Muster.Windows;

internal static class NewSessionDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static T Field<T>(Form form, string name) where T : Control => (T)form.Controls.Find(name, true).Single();

    static void Raise(Control control, string method, EventArgs args) =>
        typeof(Control).GetMethod(method, BindingFlags.NonPublic | BindingFlags.Instance)!.Invoke(control, [args]);

    static NewSessionProvider Cli(string id, string label) => new() { Id = id, Label = label, Kind = "cli" };

    internal static NewSessionView Form() => new()
    {
        Devices = {
            new NewSessionDevice { DeviceId = "fixture-w", Name = "Test device", IsSelf = true,
                Providers = { Cli("codex-cli", "Codex CLI"), Cli("claude-cli", "Claude Code") } },
            new NewSessionDevice { DeviceId = "fixture-m", Name = "Test Mac",
                Providers = { Cli("claude-cli", "Claude Code"),
                              new NewSessionProvider { Id = "claude", Label = "Claude app", Kind = "app", NeedsPrompt = true } } }
        },
        DeviceId = "fixture-w", Provider = "codex-cli", CanBrowse = true,
        Places = {
            new NewSessionPlace { Kind = "recent", Name = "example", Path = @"C:\work\example", Detail = "Recent" },
            new NewSessionPlace { Kind = "project", Name = "sample", Path = @"C:\work\sample", Detail = "Codex project" }
        },
        Models = { "fixture-fast", "fixture-large" },
        Browser = new() { DeviceId = "fixture-w", Path = @"C:\work", Parent = @"C:\", Home = @"C:\Users\example",
            Entries = { new DirectoryEntry { Name = "example", Path = @"C:\work\example", Repository = true },
                        new DirectoryEntry { Name = "notes", Path = @"C:\work\notes" } } }
    };

    // Runs checks once the modal form is on screen, then returns its result.
    static DialogResult Modal(Form dialog, Action checks)
    {
        Exception? failure = null;
        dialog.Shown += (_, _) => dialog.BeginInvoke(new Action(() =>
        {
            try { checks(); }
            catch (Exception error) { failure = error; dialog.DialogResult = DialogResult.Abort; }
        }));
        var result = dialog.ShowDialog();
        if (failure != null) throw new InvalidOperationException(dialog.Text, failure);
        return result;
    }

    public static void Run(string? captures)
    {
        var sent = new List<Intent>();
        var form = Form();
        using (var dialog = new NewSessionDialog(form, null, sent.Add) { Opacity = 0 })
        {
            var device = Field<ComboBox>(dialog, "Device");
            var provider = Field<ComboBox>(dialog, "Provider");
            var directory = Field<TextBox>(dialog, "Directory");
            var places = Field<ListView>(dialog, "Places");
            var model = Field<TextBox>(dialog, "Model");
            var models = Field<Button>(dialog, "Models");
            var catboss = Field<CheckBox>(dialog, "CatBoss");
            var prompt = Field<TextBox>(dialog, "Prompt");
            var create = Field<Button>(dialog, "Create");
            var browse = Field<Button>(dialog, "Browse");
            var entries = Field<ListBox>(dialog, "Folders");
            var notice = Field<Label>(dialog, "FolderNotice");
            var result = Modal(dialog, () =>
            {
                Check(sent.Single().NewSessionSelect is { DeviceId: "", Provider: "" }, "opening starts on the Agents device");
                Check(device.Text == "Test device (this device)" && provider.Text == "Codex CLI", "Rust's device and provider");
                Check(!create.Enabled && places.Items.Count == 2 && browse.Visible && browse.Text == "Browse folders on Test device",
                      "folder required; places and browsing offered");
                places.Items[1].Selected = true;
                Check(directory.Text == @"C:\work\sample" && create.Enabled, "a place fills the folder");
                directory.Text = @"C:\work\other";
                Check(places.SelectedItems.Count == 0, "a typed folder clears the chosen place");
                directory.Text = @"C:\work\example";
                Check(places.Items[0].Selected, "a typed place is marked");
                Check(models.Visible && catboss.Visible && !prompt.Visible, "CLI: model choices and CatBoss, no first message");
                catboss.Checked = true;
                Check(!models.Visible && model.PlaceholderText == "CatBoss model ID" && !create.Enabled, "CatBoss needs its model ID");
                model.Text = " fixture-gateway ";
                Check(create.Enabled, "CatBoss with a model");

                provider.SelectedIndex = 1;
                Check(sent[^1].NewSessionSelect is { DeviceId: "fixture-w", Provider: "claude-cli" }, "provider choice goes to Rust");
                dialog.Display(form);
                Check(provider.Text == "Codex CLI", "the shown provider is Rust's");
                device.SelectedIndex = 1;
                Check(sent[^1].NewSessionSelect is { DeviceId: "fixture-m", Provider: "" }, "device choice goes to Rust");

                var mac = form.Clone();
                mac.DeviceId = "fixture-m";
                mac.Provider = "claude";
                mac.Places.Clear();
                mac.Models.Clear();
                mac.Browser = new() { DeviceId = "fixture-m" };
                dialog.Display(mac);
                Check(device.Text == "Test Mac" && provider.Text == "Claude app" && !catboss.Visible && !catboss.Checked,
                      "CatBoss resets when the provider is not a CLI");
                Check(prompt.Visible && !places.Visible && !models.Visible && !create.Enabled, "an app session needs its first message");
                Check(directory.Text == "" && model.Text == "", "the previous target's inputs were cleared");
                directory.Text = "/Users/example/project";
                prompt.Text = " ";
                Check(!create.Enabled, "blank first message");
                prompt.Text = "Synthetic first message";
                Check(create.Enabled, "complete app request");
                mac.Creating = true;
                dialog.Display(mac);
                Check(!create.Enabled, "one creation at a time");
                mac.Creating = false;
                dialog.Display(mac);

                int before = sent.Count;
                browse.PerformClick();
                Check(entries.Visible && !create.Visible && sent.Count == before + 1 &&
                      sent[^1].NewSessionBrowse is { DeviceId: "fixture-m", Path: "" }, "browsing starts at home");
                var listing = mac.Clone();
                listing.Browser.Loading = true;
                dialog.Display(listing);
                Check(notice.Text == "Loading folders…" && !Field<Button>(dialog, "UseFolder").Enabled, "loading");
                listing.Browser = new() { DeviceId = "fixture-m", Path = "/Users/example", Parent = "/Users", Home = "/Users/example",
                    Truncated = true, Entries = { new DirectoryEntry { Name = "project", Path = "/Users/example/project", Repository = true } } };
                dialog.Display(listing);
                var up = Field<Button>(dialog, "Up");
                Check(entries.Items.Count == 1 && entries.Items[0].ToString() == "project    git" && up.Text == "Up to Users" &&
                      !Field<Button>(dialog, "Home").Visible && notice.Text.StartsWith("Only the first 500 folders"),
                      "entries, repository badge, parent and truncation");
                entries.SelectedIndex = 0;
                Raise(entries, "OnDoubleClick", EventArgs.Empty);
                Check(sent[^1].NewSessionBrowse is { DeviceId: "fixture-m", Path: "/Users/example/project" }, "open a sub-folder");
                up.PerformClick();
                Check(sent[^1].NewSessionBrowse.Path == "/Users", "up to the parent");
                listing.Browser.Path = "/Users/example/project";
                listing.Browser.Parent = "/Users/example";
                listing.Browser.Entries.Clear();
                listing.Browser.Truncated = false;
                dialog.Display(listing);
                Check(notice.Text == "No sub-folders" && Field<Button>(dialog, "Home").Visible, "empty folder away from home");
                Field<Button>(dialog, "Home").PerformClick();
                Check(sent[^1].NewSessionBrowse.Path == "", "home");
                Field<Button>(dialog, "UseFolder").PerformClick();
                Check(!entries.Visible && create.Visible && directory.Text == "/Users/example/project", "use the browsed folder");

                model.Text = " fixture-model ";
                create.PerformClick();
                Check(dialog.DialogResult == DialogResult.OK, "create closes the form");
            });
            Check(result == DialogResult.OK, "create closes the form");
            var request = sent[^1].NewSessionCreate;
            Check(request is { DeviceId: "fixture-m", Provider: "claude", Directory: "/Users/example/project", Model: "fixture-model",
                  Prompt: "Synthetic first message", Catboss: false }, "the request names Rust's device and provider");
        }

        sent.Clear();
        using (var dialog = new NewSessionDialog(form, null, sent.Add) { Opacity = 0 })
        {
            var result = Modal(dialog, () =>
            {
                Field<TextBox>(dialog, "Directory").Text = @"  C:\work\example ";
                Field<CheckBox>(dialog, "CatBoss").Checked = true;
                Field<TextBox>(dialog, "Model").Text = "fixture-gateway";
                Field<TextBox>(dialog, "Directory").Focus();
                typeof(Form).GetMethod("ProcessDialogKey", BindingFlags.Instance | BindingFlags.NonPublic)!
                    .Invoke(dialog, [Keys.Enter]);
                Check(dialog.DialogResult == DialogResult.OK, "Return in the folder field creates");
            });
            Check(result == DialogResult.OK && sent[^1].NewSessionCreate is { DeviceId: "fixture-w", Provider: "codex-cli",
                  Directory: @"C:\work\example", Model: "fixture-gateway", Catboss: true }, "Return creates a CatBoss CLI session");
        }

        sent.Clear();
        var draft = new NativeCreate { DeviceId = "fixture-m", Provider = "claude", Directory = "/fixture",
                                       Prompt = "Synthetic first message", Model = "fixture-model" };
        using (var dialog = new NewSessionDialog(form, draft, sent.Add) { Opacity = 0 })
        {
            var result = Modal(dialog, () =>
            {
                Check(sent.Single().NewSessionSelect is { DeviceId: "fixture-m", Provider: "claude" }, "a refused request reselects its target");
                Check(Field<TextBox>(dialog, "Directory").Text == "/fixture" && Field<TextBox>(dialog, "Prompt").Text == draft.Prompt &&
                      Field<TextBox>(dialog, "Model").Text == "fixture-model", "restore the refused request");
                var gone = form.Clone();
                gone.Devices.Clear();
                dialog.Display(gone);
                Check(dialog.DialogResult == DialogResult.Cancel, "no device left closes the form");
            });
            Check(result == DialogResult.Cancel && sent.Count == 1, "no device left closes the form without creating");
        }

        using (var dialog = new NewSessionDialog(form, null, sent.Add) { Opacity = 0 })
        {
            var result = Modal(dialog, () =>
            {
                typeof(Form).GetMethod("ProcessDialogKey", BindingFlags.Instance | BindingFlags.NonPublic)!
                    .Invoke(dialog, [Keys.Escape]);
                Check(dialog.DialogResult == DialogResult.Cancel, "Escape cancels");
            });
            Check(result == DialogResult.Cancel, "Escape cancels");
        }
        Capture(captures);
        Console.WriteLine("Passed the new-session form: Rust's choices, places, models, CatBoss, first message, folder browser and draft.");
    }

    static void Capture(string? captures)
    {
        var form = Form();
        form.DeviceId = "fixture-m";
        form.Provider = "claude";
        using var dialog = new NewSessionDialog(form, null, _ => { });
        dialog.ShowInTaskbar = false;
        dialog.StartPosition = FormStartPosition.Manual;
        dialog.Location = new Point(-20000, -20000);
        var prompt = Field<TextBox>(dialog, "Prompt");
        var create = Field<Button>(dialog, "Create");
        void Shot(string name)
        {
            var fields = (TableLayoutPanel)prompt.Parent!;
            var cells = fields.Controls.Cast<Control>().Where(c => c.Visible).OrderBy(fields.GetRow).ToArray();
            Check(cells.Zip(cells.Skip(1)).All(pair => pair.First.Bottom <= pair.Second.Top), "fields and help must not overlap");
            Check(prompt.ClientSize.Height >= 3 * prompt.Font.Height, "first message needs three visible lines");
            if (captures == null) return;
            using var bitmap = new Bitmap(dialog.Width, dialog.Height);
            dialog.DrawToBitmap(bitmap, new Rectangle(Point.Empty, dialog.Size));
            bitmap.Save(Path.Combine(captures, name + ".png"), System.Drawing.Imaging.ImageFormat.Png);
        }
        var result = Modal(dialog, () =>
        {
            Check(!create.Enabled, "empty form");
            Shot("new-session-empty");
            Field<ListView>(dialog, "Places").Items[0].Selected = true;
            prompt.Text = "Synthetic screenshot fixture.";
            Check(create.Enabled, "filled form");
            Shot("new-session-filled");
            dialog.Size = dialog.MinimumSize;
            dialog.PerformLayout();
            var viewport = (ScrollableControl)prompt.Parent!.Parent!;
            Check(viewport.VerticalScroll.Visible && create.Visible, "compact form keeps scrolling and creation");
            create.PerformClick();
            Check(dialog.DialogResult == DialogResult.OK, "click creates");
        });
        Check(result == DialogResult.OK, "click creates");
        Console.WriteLine($"Captured new-session form at {dialog.DeviceDpi} DPI using {typeof(AgentsView).Assembly.Location}");
    }
}
