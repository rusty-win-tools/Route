using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed class DestinationEditor
    {
        private readonly JsonElement[] supported;
        private readonly ComboBox app = new()
        {
            Header = "Open in", PlaceholderText = "Choose an application", HorizontalAlignment = HorizontalAlignment.Stretch
        };
        private readonly TextBox profile = new() { Header = "Profile folder", PlaceholderText = "Default or Profile 1", MaxLength = 24 };
        private readonly ComboBox discovered = new() { Header = "Found profiles", PlaceholderText = "Choose…", Width = 145 };
        private readonly Grid profileRow;
        private readonly TextBlock hint = Hint("");
        internal StackPanel Panel { get; } = new() { Spacing = 8 };

        internal DestinationEditor(JsonElement[] supported)
        {
            this.supported = supported;
            Panel.Children.Add(app);
            profileRow = Beside(profile, discovered);
            Panel.Children.Add(profileRow);
            Panel.Children.Add(hint);
            app.ItemsSource = supported.Select(a => Read(a, "title")).ToArray();
            app.SelectionChanged += (_, _) => Update();
            discovered.SelectionChanged += (_, _) =>
            {
                if (discovered.SelectedItem is string found) profile.Text = found;
            };
            profile.TextChanged += (_, _) =>
            {
                if (discovered.SelectedItem is string found && found != profile.Text) discovered.SelectedIndex = -1;
            };
            Update();
        }

        private void Update()
        {
            int index = app.SelectedIndex;
            bool browser = index >= 0 && supported[index].GetProperty("browser").GetBoolean();
            profileRow.Visibility = ShowIf(browser);
            profile.Text = browser ? "Default" : "";
            discovered.Visibility = Visibility.Collapsed;
            hint.Visibility = ShowIf(index >= 0);
            hint.Text = "";
            if (index < 0) return;
            var entry = supported[index];
            if (browser && entry.GetProperty("profiles") is { ValueKind: JsonValueKind.Array } list && list.GetArrayLength() > 0)
            {
                discovered.ItemsSource = list.EnumerateArray().Select(value => value.ToString()).ToArray();
                discovered.SelectedIndex = -1;
                discovered.Visibility = Visibility.Visible;
            }
            hint.Text = Read(entry, "accepts");
            if (browser) hint.Text += ". Use a folder ID, not a display name.";
        }

        internal void Select(JsonElement destination) =>
            Select(Read(destination, "app"), Read(destination, "profile"));

        internal void Select(string key, string folder)
        {
            app.SelectedIndex = Array.FindIndex(supported, value => Read(value, "app") == key);
            if (app.SelectedIndex >= 0 && supported[app.SelectedIndex].GetProperty("browser").GetBoolean())
                profile.Text = folder;
        }

        internal object Value()
        {
            if (app.SelectedIndex < 0) throw new PreviewException("Choose a destination first.");
            var selected = supported[app.SelectedIndex];
            return new { app = Read(selected, "app"), profile = selected.GetProperty("browser").GetBoolean() ? profile.Text.Trim() : "" };
        }
    }

    private async Task NewRuleAsync()
    {
        var draft = await CallAsync(new { op = "new" });
        await EditRuleAsync(draft, false);
    }

    private async Task EditRuleAsync(JsonElement rule, bool editing)
    {
        await CatalogAsync(false);
        if (hostDialog || hostClosing) return;
        var name = new TextBox { Header = "Rule name", Text = Read(rule, "name"), MaxLength = 160 };
        var priority = new TextBox
        {
            Header = "Priority (0–999)", Text = Read(rule, "priority"), MaxLength = 3, Width = 126,
            TextAlignment = TextAlignment.Right
        };
        var enabled = new CheckBox
        {
            Content = "Enabled", IsChecked = rule.GetProperty("enabled").GetBoolean(),
            MinWidth = 0, VerticalAlignment = VerticalAlignment.Bottom
        };
        var sourceLabel = new TextBox { Header = "Exact source label", PlaceholderText = "Any source", Text = Read(rule, "source"), MaxLength = 160 };
        var scope = new ComboBox
        {
            Header = "Match", ItemsSource = scopes.Select(value => Read(value, "title")).ToArray(),
            SelectedIndex = Array.FindIndex(scopes, s => Read(s, "scope") == Read(rule, "scope")),
            HorizontalAlignment = HorizontalAlignment.Stretch
        };
        var pattern = new TextBox { Text = Read(rule, "pattern"), MaxLength = 8192, IsSpellCheckEnabled = false, IsTextPredictionEnabled = false };
        var extensions = new TextBox { Header = "File types (comma separated)", PlaceholderText = "txt, md, rs · leave blank for any", Text = Read(rule, "extensions") };
        var browse = ActionButton("Browse…", async () =>
        {
            if (await OpenFolderAsync() is string path) pattern.Text = path;
        });
        AutomationProperties.SetName(browse, "Browse for the project folder");
        browse.VerticalAlignment = VerticalAlignment.Bottom;
        var patternRow = Beside(pattern, browse);
        var localHint = Hint("Includes the project folder and its descendants.");
        var destinationPanel = new StackPanel();
        var address = new DestinationEditor(apps);
        string ScopeName() => Read(scopes[scope.SelectedIndex], "scope");
        string lastScope = ScopeName();
        void ChangeScope(bool first)
        {
            string selected = ScopeName();
            bool local = selected == "Local";
            if (!first && !((lastScope is "Host" or "Site" && selected is "Host" or "Site") ||
                            (lastScope is "Url" or "Prefix" && selected is "Url" or "Prefix"))) pattern.Text = "";
            patternRow.Visibility = ShowIf(selected != "Web");
            pattern.Header = selected switch
            {
                "Host" or "Site" => "Domain without scheme or port",
                "Local" => "Project folder (optional)",
                "Prefix" => "URL path without query or fragment",
                _ => "Full URL including query and fragment"
            };
            browse.Visibility = extensions.Visibility = localHint.Visibility = ShowIf(local);
            if (first || local != (lastScope == "Local"))
            {
                address = new DestinationEditor(apps.Where(a => local || a.GetProperty("browser").GetBoolean()).ToArray());
                if (first) address.Select(rule.GetProperty("destination"));
                else address.Select(local ? "Notepad" : "Edge", local ? "" : "Default");
                destinationPanel.Children.Clear();
                destinationPanel.Children.Add(address.Panel);
            }
            lastScope = selected;
        }
        ChangeScope(true);
        scope.SelectionChanged += (_, _) => ChangeScope(false);
        var error = new InfoBar { Severity = InfoBarSeverity.Error, IsOpen = false, IsClosable = false };
        var fields = new StackPanel
        {
            Spacing = 10,
            Children = {
                Beside(name, priority), Beside(scope, enabled), patternRow, localHint, extensions, sourceLabel,
                Hint("All conditions must match. Higher priority wins."),
                RustyUi.Inset(destinationPanel),
                Hint("Rules save locations and URL parameters in plain text. Avoid secrets."), error
            }
        };
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = editing ? "Edit rule" : "New rule",
            Content = new ScrollViewer { MaxHeight = Math.Max(210, Root.ActualHeight - 230), Content = fields },
            PrimaryButtonText = "Save rule", CloseButtonText = "Cancel"
        };
        bool saved = false, saving = false;
        async Task SaveAsync()
        {
            if (saving || saved) return;
            saving = true;
            dialog.IsPrimaryButtonEnabled = false;
            try
            {
                if (!ushort.TryParse(priority.Text, out var number) || number > 999) throw new PreviewException("Enter a priority from 0 to 999.");
                var updated = new
                {
                    name = name.Text, enabled = enabled.IsChecked == true, priority = number, scope = ScopeName(),
                    pattern = pattern.Text, extensions = extensions.Text, source = sourceLabel.Text, destination = address.Value()
                };
                await CallAsync(new { op = "save", previous = editing ? rule : (JsonElement?)null, rule = updated });
                saved = true;
            }
            catch (PreviewException ex)
            {
                error.Message = ex.Message;
                error.IsOpen = true;
                error.StartBringIntoView();
            }
            finally { dialog.IsPrimaryButtonEnabled = true; saving = false; }
        }
        dialog.Closing += (_, args) => args.Cancel = saving;
        var saveKey = new KeyboardAccelerator { Key = VirtualKey.S, Modifiers = VirtualKeyModifiers.Control };
        saveKey.Invoked += async (_, args) =>
        {
            args.Handled = true;
            await GuardAsync(SaveAsync);
            if (saved) dialog.Hide();
        };
        dialog.KeyboardAccelerators.Add(saveKey);
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            try { await GuardAsync(SaveAsync); args.Cancel = !saved; }
            finally { deferral.Complete(); }
        };
        hostDialog = true;
        try { await dialog.ShowAsync(); }
        finally { hostDialog = false; }
        if (!saved) return;
        int previousIndex = itemIndex;
        bool retest = hostIndex == 0 && selectedTrial != null;
        ResetResult();
        if (hostIndex == 1) await LoadRulesAsync(false);
        else if (retest) await TestAsync(previousIndex);
        Notify("Rule saved locally.", InfoBarSeverity.Success);
    }
}
