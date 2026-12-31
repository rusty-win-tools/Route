using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Pickers;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly TextBox inputs = new()
    {
        Header = "Web links or local drive paths", PlaceholderText = "One URL, file or folder per line",
        AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, MinHeight = 140, MaxHeight = 270,
        MaxLength = 820000, IsTextPredictionEnabled = false, IsSpellCheckEnabled = false
    };
    private readonly TextBox source = new() { Header = "Source label (optional)", PlaceholderText = "e.g. Mail", MaxLength = 160 };
    private readonly StackPanel result = new() { Spacing = 12 };
    private readonly StackPanel destinations = new() { Spacing = 14 };
    private readonly TextBox ruleSearch = new() { PlaceholderText = "Search names, conditions or destinations", MaxLength = 512 };
    private readonly TextBlock ruleSummary = Caption("Opening local rules…");
    private readonly ListView ruleList = new();
    private readonly DispatcherTimer ruleTimer = new() { Interval = TimeSpan.FromMilliseconds(200) };
    private JsonElement[] apps = [], scopes = [];
    private bool foundApps;
    private int inputVersion, rulesVersion, appVersion, itemIndex, activeActions;
    private ulong? selectedTrial;

    private static string Read(JsonElement data, string field) => data.GetProperty(field).ToString();
    private static TextBlock Copyable(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
    private static StackPanel Line(params FrameworkElement[] children)
    {
        var row = new StackPanel { Spacing = 8, Orientation = Orientation.Horizontal };
        foreach (var child in children) row.Children.Add(child);
        return row;
    }

    private static Grid RouteGrid(FrameworkElement first, FrameworkElement second, bool horizontal)
    {
        var grid = new Grid { ColumnSpacing = 14, RowSpacing = 10 };
        if (horizontal)
        {
            grid.ColumnDefinitions.Add(new() { Width = new GridLength(0.94, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new() { Width = new GridLength(1.06, GridUnitType.Star) });
            Grid.SetColumn(second, 1);
        }
        else
        {
            grid.RowDefinitions.Add(new() { Height = GridLength.Auto });
            grid.RowDefinitions.Add(new());
            Grid.SetRow(second, 1);
        }
        grid.Children.Add(first);
        grid.Children.Add(second);
        return grid;
    }

    private void BuildPages()
    {
        CanClosePreviewAsync = async () => activeActions == 0 && ((inputs.Text.Length == 0 && source.Text.Length == 0)
            || await ConfirmAsync("Discard the picker batch?", "These inputs and the source label will not be saved. Saved rules stay unchanged.", "Discard"));
        ReceivePathsAsync = ReviewRouteInputsAsync;
        var editor = new StackPanel
        {
            Spacing = 12,
            Children = {
                Heading("Test a batch"), inputs,
                Line(ActionButton("Add files…", () => AddPathAsync(false)), ActionButton("Add folder…", () => AddPathAsync(true))),
                ActionButton("Review caller arguments…", PasteArgumentsAsync),
                source,
                Copyable("Paste or drop up to 100 inputs. Source is a label you provide, not an app identity. Testing reads no documents, contacts no websites and opens nothing."),
                ActionButton("Test", () => TestAsync(0), true)
            }
        };
        var picker = RouteGrid(new ScrollViewer { Content = Card(editor) }, new ScrollViewer { Content = Card(result) }, true);
        picker.AllowDrop = true;
        picker.DragOver += (_, args) =>
        {
            if (args.DataView.Contains(StandardDataFormats.StorageItems) || args.DataView.Contains(StandardDataFormats.WebLink))
            {
                args.AcceptedOperation = DataPackageOperation.Copy;
                args.Handled = true;
            }
        };
        picker.Drop += async (_, args) =>
        {
            bool files = args.DataView.Contains(StandardDataFormats.StorageItems);
            if (!files && !args.DataView.Contains(StandardDataFormats.WebLink)) return;
            args.Handled = true;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    if (files)
                    {
                        var items = await args.DataView.GetStorageItemsAsync();
                        await ReviewRouteInputsAsync(items.Select(item => item.Path).ToArray());
                    }
                    else
                    {
                        var link = await args.DataView.GetWebLinkAsync();
                        if (await ConfirmAsync("Add this link to the picker?", link.OriginalString, "Add"))
                            await ReviewRouteArgumentsAsync([link.OriginalString]);
                    }
                });
            }
            finally { deferral.Complete(); }
        };
        AddPage("Picker", "\uE8AB", picker, () => CatalogAsync(false), ActionButton("Clear inputs", async () =>
        {
            if ((inputs.Text.Length != 0 || source.Text.Length != 0) && !await ConfirmAsync("Clear the batch?", "Remove the current inputs and source label from the picker?", "Clear")) return;
            inputs.Text = source.Text = "";
            await CallAsync(new { op = "clear" });
            ResetResult();
        }));
        AutomationProperties.SetName(ruleSearch, "Filter routing rules");
        AutomationProperties.SetName(ruleList, "Saved routing rules");
        AddPage("Rules", "\uE8FD", RouteGrid(new StackPanel
        {
            Spacing = 10, Children = { ruleSearch, ruleSummary }
        }, ruleList, false), () => LoadRulesAsync(false), Line(
            ActionButton("Reload rules", () => LoadRulesAsync(true)), ActionButton("New rule", NewRuleAsync, true)));
        AddPage("Destinations", "\uECAA", new ScrollViewer { Content = destinations }, () => ShowAppsAsync(false),
            ActionButton("Find apps & profiles", () => ShowAppsAsync(true), true));
        inputs.TextChanged += (_, _) => ResetResult();
        source.TextChanged += (_, _) => ResetResult();
        ruleSearch.TextChanged += (_, _) => { ruleTimer.Stop(); ruleTimer.Start(); };
        ruleTimer.Tick += async (_, _) => { ruleTimer.Stop(); await GuardAsync(() => LoadRulesAsync(false)); };
        AddAccelerator(VirtualKey.L, VirtualKeyModifiers.Control, () => { GoTo(0); inputs.Focus(FocusState.Keyboard); });
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () => { GoTo(0); await GuardAsync(() => AddPathAsync(false)); });
        AddAccelerator(VirtualKey.Enter, VirtualKeyModifiers.Control, async () =>
        {
            if (hostIndex == 0) await GuardAsync(() => TestAsync(0));
        });
        AddAccelerator(VirtualKey.N, VirtualKeyModifiers.Control, async () => await GuardAsync(NewRuleAsync));
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () => { GoTo(1); ruleSearch.Focus(FocusState.Keyboard); });
        ResetResult();
    }

    private async Task CatalogAsync(bool find)
    {
        if (!find && apps.Length > 0) return;
        var data = await RouteActionAsync(new { op = find ? "find" : "catalog", requested = find });
        apps = data.GetProperty("apps").EnumerateArray().ToArray();
        scopes = data.GetProperty("scopes").EnumerateArray().ToArray();
        foundApps = data.GetProperty("found").GetBoolean();
    }

    private async Task<JsonElement> RouteActionAsync(object command)
    {
        activeActions++;
        try { return await CallAsync(command); }
        finally { activeActions--; }
    }

    private async Task AddPathAsync(bool folder)
    {
        if (folder)
        {
            if (await OpenFolderAsync() is string path) await ReviewRouteInputsAsync([path]);
            return;
        }
        var picker = new FileOpenPicker();
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
        picker.FileTypeFilter.Add("*");
        var files = await picker.PickMultipleFilesAsync();
        if (files.Count > 0) await ReviewRouteInputsAsync(files.Select(f => f.Path).ToArray());
    }

    private async Task ReviewRouteInputsAsync(string[] paths)
    {
        string existing = inputs.Text;
        var batch = await RouteActionAsync(new { op = "incoming", paths, existing });
        if (existing != inputs.Text || hostDialog) throw new PreviewException("The input changed. Nothing was added; try again.");
        if (hostIndex != 0) GoTo(0);
        inputs.Text = batch.ToString();
        inputs.SelectionStart = inputs.Text.Length;
        Notify($"Added {paths.Length} local paths. Choose Test to check the batch.");
    }

    private async Task PasteArgumentsAsync()
    {
        if (hostDialog || hostCheckingClose || hostClosing) return;
        var entry = new TextBox
        {
            Header = "One argument per line", AcceptsReturn = true, MinHeight = 180, MaxHeight = 275, MaxLength = 820000,
            IsSpellCheckEnabled = false, IsTextPredictionEnabled = false, TextWrapping = TextWrapping.Wrap
        };
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Review caller arguments",
            Content = new StackPanel { Spacing = 12, Children = { entry,
                Copyable("Optional: --source=Mail, or --source and a label on the next line. Use -- to end options. Enter full HTTP(S) URLs or local paths. No command line is executed.") } },
            PrimaryButtonText = "Add to picker", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        hostDialog = true;
        try { if (await dialog.ShowAsync() != ContentDialogResult.Primary) return; }
        finally { hostDialog = false; }
        await ReviewRouteArgumentsAsync(entry.Text.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries));
    }

    private async Task ReviewRouteArgumentsAsync(string[] args)
    {
        string existing = inputs.Text, label = source.Text;
        var batch = await RouteActionAsync(new { op = "arguments", requested = true, args, existing, label });
        if (existing != inputs.Text || label != source.Text || hostDialog)
            throw new PreviewException("The picker changed. Nothing was added; review the inputs again.");
        if (hostIndex != 0) GoTo(0);
        source.Text = Read(batch, "source");
        inputs.Text = Read(batch, "input");
        inputs.SelectionStart = inputs.Text.Length;
        Notify($"Added {batch.GetProperty("count")} input(s). Review the label and choose Test. Nothing was opened.");
    }

    private void ResetResult()
    {
        inputVersion++;
        selectedTrial = null;
        itemIndex = 0;
        result.Children.Clear();
        result.Children.Add(Heading("Where should it open?"));
        result.Children.Add(Copyable("Test to see which rules match. Choose or override the destination, then review the exact program and arguments before opening once."));
    }

    private async Task TestAsync(int index)
    {
        int version = ++inputVersion;
        selectedTrial = null;
        result.Children.Clear();
        result.Children.Add(Caption("Evaluating rules locally…"));
        await CatalogAsync(false);
        if (version != inputVersion) return;
        JsonElement test;
        try { test = await CallAsync(new { op = "test", input = inputs.Text, source = source.Text, index }); }
        catch (PreviewException)
        {
            if (version == inputVersion) ResetResult();
            throw;
        }
        if (version != inputVersion) return;
        itemIndex = index;
        int count = test.GetProperty("count").GetInt32();
        result.Children.Clear();
        if (count > 1)
        {
            var previous = ActionButton("Previous", () => TestAsync(index - 1));
            var next = ActionButton("Next", () => TestAsync(index + 1));
            previous.IsEnabled = index > 0;
            next.IsEnabled = index + 1 < count;
            var progress = Caption($"{index + 1} of {count}");
            progress.VerticalAlignment = VerticalAlignment.Center;
            result.Children.Add(Row(previous, progress, next));
        }
        if (test.TryGetProperty("invalid", out var error))
        {
            result.Children.Add(Heading($"Check input {index + 1}"));
            result.Children.Add(Copyable(error.ToString()));
            return;
        }
        ulong selection = test.GetProperty("selection").GetUInt64();
        selectedTrial = selection;
        var picks = test.GetProperty("picks").EnumerateArray().ToArray();
        result.Children.Add(Heading(picks.Length switch { 0 => "No matching rule", 1 => "Highest priority", _ => "Tie · choose a destination" }));
        result.Children.Add(Copyable(Read(test, "target")));
        if (picks.Length == 0) result.Children.Add(Copyable("Choose an app for this input. No default is changed."));
        var accepted = test.GetProperty("accepted").EnumerateArray().Select(value => value.ToString()).ToHashSet();
        var picker = new DestinationEditor(apps.Where(a => accepted.Contains(Read(a, "app"))).ToArray());
        if (picks.Length > 1)
        {
            var tied = new ComboBox { Header = "Tied rules", PlaceholderText = "Choose a match or override below", HorizontalAlignment = HorizontalAlignment.Stretch };
            foreach (var pick in picks)
            {
                string title = Read(apps.First(a => Read(a, "app") == Read(pick, "app")), "title");
                string profile = Read(pick, "profile");
                tied.Items.Add(profile.Length == 0 ? title : $"{title} · {profile}");
            }
            tied.SelectionChanged += (_, _) => { if (tied.SelectedIndex >= 0) picker.Select(picks[tied.SelectedIndex]); };
            result.Children.Add(tied);
        }
        else picker.Select(test.GetProperty("choice"));
        result.Children.Add(picker.Panel);
        result.Children.Add(Line(ActionButton("Review open…", () => ReviewAsync(selection, picker.Value()), true),
            ActionButton("Rule from this…", async () =>
            {
                var draft = await CallAsync(new { op = "draft", selection, destination = picker.Value() });
                if (selection == selectedTrial) await EditRuleAsync(draft, false);
            })));
        var outcomes = test.GetProperty("outcomes").EnumerateArray().ToArray();
        if (outcomes.Length == 0) return;
        result.Children.Add(Heading("Why this route?"));
        result.Children.Add(Copyable("Highest priority wins. Ties between different destinations need your choice. Select a rule to edit it."));
        foreach (var outcome in outcomes)
        {
            var rule = outcome.GetProperty("rule");
            var action = ActionButton(Read(rule, "name"), () => EditRuleAsync(rule, true));
            action.HorizontalAlignment = HorizontalAlignment.Stretch;
            action.HorizontalContentAlignment = HorizontalAlignment.Stretch;
            var line = new StackPanel { Spacing = 4 };
            line.Children.Add(Label($"{Read(outcome, "status")}  ·  {Read(rule, "priority")}  ·  {Read(rule, "name")}"));
            line.Children.Add(Caption(Read(outcome, "destination")));
            line.Children.Add(new TextBlock { Text = Read(outcome, "reason"), TextWrapping = TextWrapping.Wrap });
            action.Content = line;
            result.Children.Add(action);
        }
    }

    private async Task ReviewAsync(ulong selection, object destination)
    {
        var plan = await RouteActionAsync(new { op = "review", selection, destination });
        if (selection != selectedTrial) return;
        var args = plan.GetProperty("args").EnumerateArray().Select((arg, index) => $"Argument {index + 1}\n{arg}");
        string preview = $"Program\n{Read(plan, "program")}\n\n{string.Join("\n\n", args)}\n\nOnly open trusted inputs. The selected app may contact a website.";
        if (!await ConfirmAsync($"Open in {Read(plan, "destination")}?", preview, "Open once") || selectedTrial != selection)
        {
            await CallAsync(new { op = "cancel" });
            return;
        }
        await RouteActionAsync(new { op = "open", selection, ticket = plan.GetProperty("ticket"), confirmed = true });
        Notify("The application started. This batch has not advanced.", InfoBarSeverity.Success);
    }

    private async Task LoadRulesAsync(bool reload)
    {
        int version = ++rulesVersion;
        if (reload) ResetResult();
        var data = await CallAsync(new { op = reload ? "reload" : "rules", query = ruleSearch.Text });
        if (version != rulesVersion) return;
        ruleList.Items.Clear();
        foreach (var item in data.GetProperty("items").EnumerateArray())
        {
            var rule = item.GetProperty("rule");
            bool enabled = rule.GetProperty("enabled").GetBoolean();
            var caption = new StackPanel { Spacing = 5, Margin = new Thickness(0, 9, 0, 9) };
            caption.Children.Add(Label($"{Read(rule, "priority")}   ·   {Read(rule, "name")}"));
            caption.Children.Add(Caption(Read(item, "conditions")));
            caption.Children.Add(Caption($"→  {Read(item, "destination")}"));
            var buttons = Line(ActionButton("Edit", () => EditRuleAsync(rule, true)),
                ActionButton(enabled ? "Disable" : "Enable", () => ChangeRuleAsync("toggle", rule)),
                ActionButton("Remove", () => ChangeRuleAsync("remove", rule)));
            ruleList.Items.Add(new ListViewItem
            {
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Content = Row(new FontIcon { Glyph = enabled ? "\uE73E" : "\uE738" }, caption, buttons)
            });
        }
        ruleSummary.Text = ruleList.Items.Count == 0 ? "No matching rules. Create a rule or use Rule from this in the picker."
            : $"{ruleList.Items.Count} of {Read(data, "count")} rules  ·  highest priority first";
    }

    private async Task ChangeRuleAsync(string op, JsonElement previous)
    {
        if (op == "remove" && !await ConfirmAsync("Remove rule?", $"Remove {Read(previous, "name")} from this preview? No application defaults will change.", "Remove")) return;
        await RouteActionAsync(new { op, previous });
        ResetResult();
        await LoadRulesAsync(false);
    }

    private async Task ShowAppsAsync(bool find)
    {
        if (find && !await ConfirmAsync("Find supported destinations?", "Check standard program locations and look for initialized browser profile folders. No preferences will be read or programs launched.", "Check once")) return;
        int version = ++appVersion;
        destinations.Children.Clear();
        destinations.Children.Add(Card(Copyable("Find checks standard installation folders and initialized profile directories without reading browser preferences. Use the profile folder name, not its display name. No checks run until you choose Find or Review open.")));
        if (find) destinations.Children.Add(Caption("Checking supported locations…"));
        await CatalogAsync(find);
        if (version != appVersion) return;
        if (find) destinations.Children.RemoveAt(1);
        foreach (var app in apps)
        {
            var card = new StackPanel { Spacing = 7 };
            card.Children.Add(Heading(Read(app, "title")));
            card.Children.Add(Caption(Read(app, "accepts")));
            if (foundApps)
            {
                string program = Read(app, "program");
                card.Children.Add(Copyable(program.Length == 0 ? "Not found in supported locations" : program));
                if (app.GetProperty("browser").GetBoolean() && program.Length > 0)
                {
                    string profiles = string.Join("  ·  ", app.GetProperty("profiles").EnumerateArray().Select(s => s.ToString()));
                    card.Children.Add(Copyable(profiles.Length == 0 ? "No initialized profiles found." : $"Profiles: {profiles}"));
                }
            }
            else card.Children.Add(Caption("Not checked"));
            destinations.Children.Add(Card(card));
        }
    }

    partial void OnPreviewClosed() => ruleTimer.Stop();
}
