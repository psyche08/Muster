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
    internal static DialogResult Modal(Form dialog, Action checks)
    {
        Exception? failure = null;
        dialog.Shown += (_, _) => dialog.BeginInvoke(new Action(() =>
        {
            try
            {
                checks();
                if (dialog.DialogResult == DialogResult.None) dialog.DialogResult = DialogResult.Cancel;
            }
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
        Targets();
        Moves();
        Capture(captures);
        Console.WriteLine("Passed the new-session form: Rust's choices, places, models, CatBoss, first message, folder browser and draft.");
    }

    // What Rust reports about the chosen target: its places, model levels and translation.
    static void Targets()
    {
        var sent = new List<Intent>();
        var form = Form();
        form.PlaceKind = "project";
        form.PlacesLoading = true;
        form.Places.Clear();
        form.Efforts.Add(["low", "high"]);
        form.ModelChoices.Add(new CreationModel { Name = "fixture-large", Efforts = { "high", "max" } });
        form.ModelChoices.Add(new CreationModel { Name = "fixture-fast" });
        form.AutoTranslation = new() { Available = true, Enabled = true };
        var draft = new NativeCreate { DeviceId = "fixture-w", Provider = "codex-cli", Directory = @"C:\work\example",
                                       Model = "fixture-large", Effort = "max", AutoTranslation = false };
        using (var dialog = new NewSessionDialog(form, draft, sent.Add) { Opacity = 0 })
        {
            var places = Field<ListView>(dialog, "Places");
            var notice = Field<Label>(dialog, "PlacesNotice");
            var refresh = Field<Button>(dialog, "RefreshPlaces");
            var search = Field<TextBox>(dialog, "SearchPlaces");
            var directory = Field<TextBox>(dialog, "Directory");
            var model = Field<TextBox>(dialog, "Model");
            var effort = Field<ComboBox>(dialog, "Effort");
            var translate = Field<CheckBox>(dialog, "AutoTranslate");
            var create = Field<Button>(dialog, "Create");
            string[] Levels() => effort.Items.Cast<object>().Select(item => item.ToString()!).ToArray();
            Modal(dialog, () =>
            {
                Check(effort.Visible && effort.Text == "max" && Levels().SequenceEqual(["Provider default", "high", "max"]),
                      "a refused request keeps its level among the model's own");
                Check(translate.Visible && translate.Enabled && !translate.Checked, "a refused request keeps its translation choice");
                Check(places.AccessibleName == "Codex projects" && notice.Text == "Loading locations…" && !refresh.Enabled && !places.Visible,
                      "locations are loading");

                var ready = form.Clone();
                ready.PlacesLoading = false;
                ready.PlacesError = "Synthetic failure";
                dialog.Display(ready);
                Check(notice.Visible && notice.Text == "Synthetic failure" && refresh.Enabled, "Rust's reason and a retry");
                ready.PlacesError = "";
                dialog.Display(ready);
                Check(notice.Text == "No saved locations for this provider" && !search.Visible, "an empty answer says so");
                for (int i = 0; i < 6; i++)
                    ready.Places.Add(new NewSessionPlace { Kind = "project", Name = "sample-" + i, Path = @"C:\work\sample-" + i });
                dialog.Display(ready);
                Check(search.Visible && places.Items.Count == 6 && !notice.Visible, "many locations can be searched");
                search.Text = "SAMPLE-4";
                Check(places.Items.Count == 1 && (string)places.Items[0].Tag! == @"C:\work\sample-4", "search by name or path");
                dialog.Display(ready.Clone());
                Check(places.Items.Count == 1, "a refresh keeps the search");
                search.Text = "nothing";
                Check(!places.Visible && notice.Text == "No matches" && search.Visible, "no match");
                search.Text = "";
                directory.Text = @"C:\work\sample-2";
                Check(places.SelectedItems.Count == 1, "a typed location is marked");
                int before = sent.Count;
                refresh.PerformClick();
                Check(sent.Count == before + 1 && sent[^1].NewSessionSelect is { DeviceId: "fixture-w", Provider: "codex-cli" } &&
                      directory.Text == "", "refresh asks for the same target and drops the old location");
                directory.Text = @"C:\work\typed";
                refresh.PerformClick();
                Check(directory.Text == @"C:\work\typed", "refresh keeps a typed folder");

                model.Text = "";
                Check(effort.Text == "Provider default" && Levels().SequenceEqual(["Provider default", "low", "high"]),
                      "another model drops the level and shows its own");
                effort.SelectedIndex = 1;
                dialog.Display(ready.Clone());
                Check(effort.Text == "low", "a refresh keeps the chosen level");
                model.Text = "fixture-fast";
                Check(!effort.Enabled && effort.Text == "Provider default", "a model without levels offers none");
                model.Text = "fixture-large";
                effort.SelectedIndex = 1;

                ready.AutoTranslation = new() { Busy = true };
                dialog.Display(ready);
                var help = Field<Label>(dialog, "AutoTranslateHelp");
                Check(!translate.Enabled && !create.Enabled && !help.Visible, "creation waits for the host's translation answer");
                ready.AutoTranslation = new() { Error = "Fixture offline" };
                dialog.Display(ready);
                Check(!translate.Enabled && create.Enabled && help.Visible && help.Text == "Fixture offline", "why the host was not asked");
                ready.AutoTranslation = new();
                dialog.Display(ready);
                Check(!translate.Enabled && !translate.Checked && create.Enabled && help.Text == L.T("translation_unavailable"), "no translator on the host");
                ready.AutoTranslation = new() { Available = true, Enabled = true };
                dialog.Display(ready);
                Check(!translate.Checked, "the person's choice outlives a lookup");
                Check(help.Visible && help.Text == "Choose draft and reply languages in Agent settings. Code and commands stay unchanged.",
                      "the languages are chosen elsewhere");

                var orca = ready.Clone();
                orca.SelectsOrcaAgent = true;
                orca.AutoTranslation = null;
                dialog.Display(orca);
                Check(model.AccessibleName == "Orca Agent" && model.PlaceholderText == "Orca Agent ID" && !translate.Visible,
                      "Orca names an agent in place of a model");
                dialog.Display(ready);
                create.PerformClick();
            });
            Check(sent[^1].NewSessionCreate is { Effort: "high", Model: "fixture-large", HasAutoTranslation: true, AutoTranslation: false },
                  "the level and the translation choice travel with the request");
        }

        sent.Clear();
        form = Form();
        using (var dialog = new NewSessionDialog(form, null, sent.Add) { Opacity = 0 })
        {
            Modal(dialog, () =>
            {
                Check(!Field<ComboBox>(dialog, "Effort").Visible && !Field<CheckBox>(dialog, "AutoTranslate").Visible,
                      "nothing is offered that Rust did not report");
                Field<TextBox>(dialog, "Directory").Text = @"C:\work\example";
                Field<Button>(dialog, "Create").PerformClick();
            });
            Check(sent[^1].NewSessionCreate is { Effort: "", HasAutoTranslation: false }, "an older host gets no new fields");
        }
    }

    // Rust moves the form itself when a device or provider goes away, and a
    // refused draft belongs only to the target it was written for.
    static void Moves()
    {
        var sent = new List<Intent>();
        var form = Form();
        var mac = form.Clone();
        mac.DeviceId = "fixture-m";
        mac.Provider = "claude";
        mac.PlacesLoading = true;
        mac.Efforts.Add(["Low", "High"]);
        using (var dialog = new NewSessionDialog(form, null, sent.Add) { Opacity = 0 })
            Modal(dialog, () =>
            {
                var prompt = Field<TextBox>(dialog, "Prompt");
                Field<TextBox>(dialog, "Directory").Text = @"C:\work\example";
                Field<TextBox>(dialog, "Model").Text = "fixture-gateway";
                Field<CheckBox>(dialog, "CatBoss").Checked = true;
                prompt.Text = "Synthetic first message";
                Field<Button>(dialog, "Browse").PerformClick();
                dialog.Display(mac);
                Check(Field<TextBox>(dialog, "Directory").Text == "" && Field<TextBox>(dialog, "Model").Text == "" &&
                      !Field<CheckBox>(dialog, "CatBoss").Checked && prompt.Text == "Synthetic first message",
                      "one device's folder and model never reach another, the message stays");
                Check(!Field<ListBox>(dialog, "Folders").Visible && !Field<Button>(dialog, "Create").Enabled, "the folder browser closes");
                Check(Field<Label>(dialog, "PromptHelp").Text.Contains("Test Mac"), "the help names the device");
            });

        var draft = new NativeCreate { DeviceId = "fixture-m", Provider = "claude", Directory = "/fixture",
                                       Prompt = "Synthetic first message", Model = "fixture-model", Effort = "Max" };
        using (var dialog = new NewSessionDialog(form, draft, sent.Add) { Opacity = 0 })
            Modal(dialog, () =>
            {
                var create = Field<Button>(dialog, "Create");
                var effort = Field<ComboBox>(dialog, "Effort");
                Check(!create.Enabled, "nothing is created before Rust selects the draft's target");
                dialog.Display(mac);
                Check(Field<TextBox>(dialog, "Directory").Text == "/fixture" && Field<TextBox>(dialog, "Model").Text == "fixture-model" &&
                      effort.Text == "Max" && create.Enabled, "the draft arrives at its target, its level kept while the app's are loading");
                var ready = mac.Clone();
                ready.PlacesLoading = false;
                dialog.Display(ready);
                Check(effort.Text == "Provider default", "a level the app does not offer is dropped");
            });

        sent.Clear();
        draft.DeviceId = "fixture-gone";
        using (var dialog = new NewSessionDialog(form, draft, sent.Add) { Opacity = 0 })
            Modal(dialog, () => Check(sent.Single().NewSessionSelect is { DeviceId: "", Provider: "" } &&
                Field<TextBox>(dialog, "Directory").Text == "" && Field<TextBox>(dialog, "Model").Text == "",
                "a draft for a device that is gone is not restored elsewhere"));

        draft.DeviceId = "fixture-m";
        using (var dialog = new NewSessionDialog(form, draft, sent.Add) { Opacity = 0 })
            Modal(dialog, () =>
            {
                var gone = form.Clone();
                gone.Devices.RemoveAt(1);
                dialog.Display(gone);
                Check(Field<TextBox>(dialog, "Directory").Text == "", "the draft's device went away before it was selected");
                Field<TextBox>(dialog, "Directory").Text = @"C:\work\example";
                Check(Field<Button>(dialog, "Create").Enabled, "the form works for the remaining device");
            });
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
