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
        PlaceholderText = "One URL, file or folder per line",
        AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, MinHeight = 140, MaxHeight = 360,
        MaxLength = 820000, IsTextPredictionEnabled = false, IsSpellCheckEnabled = false
    };
    private readonly TextBox source = new() { Header = "Source label (optional)", PlaceholderText = "e.g. Mail", MaxLength = 160 };
    private readonly List<Range> inputLines = [];
    private readonly TextBlock inputCount = RustyUi.Cell("0 / 100", true, true);
    private readonly Border resultHost = new() { VerticalAlignment = VerticalAlignment.Top };
    private readonly Border waiting = RustyUi.Empty("\uE8AB", "Where should it open?",
        "Test the batch to see matching rules. Choose a destination, then review the exact program and arguments before opening once.");
    private readonly Border explanation = new();
    private readonly StackPanel destinations = new() { Spacing = 12 };
    private readonly TextBox ruleSearch = new() { PlaceholderText = "Search names, conditions or destinations", MaxLength = 512 };
    private readonly TextBlock ruleSummary = Hint("Opening local rules…");
    private readonly ListView ruleList = new();
    private readonly Border rulesBody = new();
    private readonly DispatcherTimer ruleTimer = new() { Interval = TimeSpan.FromMilliseconds(200) };
    private JsonElement[] apps = [], scopes = [];
    private bool foundApps;
    private int inputVersion, rulesVersion, appVersion, itemIndex, activeActions;
    private ulong? selectedTrial;

    private static string Read(JsonElement data, string field) => data.GetProperty(field).ToString();
    private static TextBlock Copyable(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
    private static TextBlock Hint(string text)
    {
        var hint = Caption(text);
        hint.TextWrapping = TextWrapping.Wrap;
        return hint;
    }

    private static Grid Beside(FrameworkElement content, FrameworkElement action)
    {
        var grid = new Grid { ColumnSpacing = 8 };
        grid.ColumnDefinitions.Add(new());
        grid.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        grid.Children.Add(content);
        Grid.SetColumn(action, 1);
        grid.Children.Add(action);
        return grid;
    }

    private ScrollViewer BatchPicker()
    {
        AutomationProperties.SetName(inputs, "Web links or local drive paths");
        var test = ActionButton("Test", () => TestAsync(0), true);
        ToolTipService.SetToolTip(test, "Test rules without opening anything (Ctrl+Enter)");
        var editor = new StackPanel
        {
            Spacing = 10,
            Children = {
                Beside(Heading("Web links or local paths"), inputCount), inputs,
                RustyUi.Toolbar(ActionButton("Add files…", () => AddPathAsync(false)),
                    ActionButton("Add folder…", () => AddPathAsync(true)),
                    ActionButton("Review caller arguments…", PasteArgumentsAsync)),
                source, Hint("The source is a label you supply for the whole batch, not a verified app identity."),
                test, Hint("Paste or drop up to 100 inputs. Testing reads no documents, contacts no websites and opens nothing.")
            }
        };
        var inputCard = Card(editor);
        inputCard.VerticalAlignment = VerticalAlignment.Top;
        var page = new ScrollViewer
        {
            Content = new StackPanel
            {
                Spacing = 12, Children = { RustyUi.Pair(inputCard, resultHost, 700, .89), explanation }
            }
        };
        page.SizeChanged += (_, args) => inputs.MinHeight = Math.Clamp(args.NewSize.Height * .32, 140, 300);
        return page;
    }

    private Grid RulesPage()
    {
        ruleList.Header = SavedRuleLine(null);
        rulesBody.Child = ruleList;
        var tools = RustyUi.Pair(ruleSearch, ruleSummary, 590, 1.55);
        ruleSummary.VerticalAlignment = VerticalAlignment.Center;
        var page = new Grid { RowSpacing = 12 };
        page.RowDefinitions.Add(new() { Height = GridLength.Auto });
        page.RowDefinitions.Add(new());
        page.Children.Add(tools);
        Grid.SetRow(rulesBody, 1);
        page.Children.Add(rulesBody);
        return page;
    }

    private void BuildPages()
    {
        CanClosePreviewAsync = async () => activeActions == 0 && ((inputs.Text.Length == 0 && source.Text.Length == 0)
            || await ConfirmAsync("Discard the picker batch?", "These inputs and the source label will not be saved. Saved rules stay unchanged.", "Discard"));
        ReceivePathsAsync = ReviewRouteInputsAsync;
        var picker = BatchPicker();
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
        AddPage("Rules", "\uE8FD", RulesPage(), () => LoadRulesAsync(false), RustyUi.Toolbar(
            ActionButton("Reload rules", () => LoadRulesAsync(true)), ActionButton("New rule", NewRuleAsync, true)));
        AddPage("Destinations", "\uECAA", new ScrollViewer { Content = destinations }, () => ShowAppsAsync(false),
            ActionButton("Find apps & profiles", () => ShowAppsAsync(true), true));
        inputs.TextChanged += (_, _) => UpdateBatch();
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

    private void UpdateBatch()
    {
        var text = inputs.Text.AsSpan();
        inputLines.Clear();
        foreach (var line in text.SplitAny("\r\n"))
        {
            if (text[line].Trim().IsEmpty) continue;
            inputLines.Add(line);
            if (inputLines.Count > 100) break;
        }
        inputCount.Text = inputLines.Count > 100 ? "Over 100" : $"{inputLines.Count} / 100";
        ResetResult();
    }

    private void ResetResult()
    {
        inputVersion++;
        selectedTrial = null;
        itemIndex = 0;
        if (resultHost.Child != waiting) resultHost.Child = waiting;
        explanation.Child = null;
        explanation.Visibility = Visibility.Collapsed;
    }

    private Grid BatchNavigator(int index, int count)
    {
        var previous = IconButton("\uE76B", "Previous input");
        var next = IconButton("\uE76C", "Next input");
        previous.IsEnabled = index > 0;
        next.IsEnabled = index + 1 < count;
        previous.Click += async (_, _) => await GuardAsync(() => TestAsync(index - 1));
        next.Click += async (_, _) => await GuardAsync(() => TestAsync(index + 1));
        var item = new ComboBox
        {
            ItemsSource = Enumerable.Range(1, count).Select(n => $"Input {n} of {count}").ToArray(),
            SelectedIndex = index, HorizontalAlignment = HorizontalAlignment.Stretch
        };
        AutomationProperties.SetName(item, "Choose an input to test");
        item.SelectionChanged += async (_, _) =>
        {
            if (item.SelectedIndex >= 0 && item.SelectedIndex != index) await GuardAsync(() => TestAsync(item.SelectedIndex));
        };
        return Row(previous, item, next);
    }

    private async Task TestAsync(int index)
    {
        int version = ++inputVersion;
        selectedTrial = null;
        explanation.Visibility = Visibility.Collapsed;
        explanation.Child = null;
        resultHost.Child = Hint("Evaluating rules locally…");
        JsonElement test;
        try
        {
            await CatalogAsync(false);
            if (version != inputVersion) return;
            test = await CallAsync(new { op = "test", input = inputs.Text, source = source.Text, index });
        }
        catch (PreviewException)
        {
            if (version == inputVersion) ResetResult();
            throw;
        }
        if (version != inputVersion) return;
        itemIndex = index;
        int count = test.GetProperty("count").GetInt32();
        var result = new StackPanel { Spacing = 10 };
        resultHost.Child = Card(result);
        if (count > 1) result.Children.Add(BatchNavigator(index, count));
        if (test.TryGetProperty("invalid", out var error))
        {
            result.Children.Add(Heading($"Check input {index + 1}"));
            result.Children.Add(Copyable(error.ToString()));
            if (index < inputLines.Count)
            {
                result.Children.Add(ActionButton("Select invalid input", () =>
                {
                    var (start, length) = inputLines[index].GetOffsetAndLength(inputs.Text.Length);
                    inputs.Focus(FocusState.Keyboard);
                    inputs.Select(start, length);
                    return Task.CompletedTask;
                }));
            }
            result.StartBringIntoView();
            return;
        }
        ulong selection = test.GetProperty("selection").GetUInt64();
        selectedTrial = selection;
        var picks = test.GetProperty("picks").EnumerateArray().ToArray();
        var status = Heading(picks.Length switch { 0 => "No matching rule", 1 => "Highest-priority match", _ => "Tie · choose a destination" });
        status.TextWrapping = TextWrapping.Wrap;
        result.Children.Add(status);
        result.Children.Add(RustyUi.Inset(new ScrollViewer { MaxHeight = 145, Content = Copyable(Read(test, "target")) }));
        if (picks.Length == 0) result.Children.Add(Hint("Choose an app for this input. No default is changed."));
        var accepted = test.GetProperty("accepted").EnumerateArray().Select(value => value.ToString()).ToHashSet();
        var picker = new DestinationEditor(apps.Where(a => accepted.Contains(Read(a, "app"))).ToArray());
        if (picks.Length > 1)
        {
            var tied = new ComboBox { Header = "Tied destinations", PlaceholderText = "Choose a match or override below", HorizontalAlignment = HorizontalAlignment.Stretch };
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
        result.Children.Add(RustyUi.Toolbar(ActionButton("Review open…", () => ReviewAsync(selection, picker.Value()), true),
            ActionButton("Rule from this…", async () =>
            {
                var draft = await CallAsync(new { op = "draft", selection, destination = picker.Value() });
                if (selection == selectedTrial) await EditRuleAsync(draft, false);
            })));
        var outcomes = test.GetProperty("outcomes").EnumerateArray().ToArray();
        if (outcomes.Length > 0)
        {
            explanation.Child = ExplainRoute(outcomes);
            explanation.Visibility = Visibility.Visible;
        }
        result.StartBringIntoView();
    }

    private Border ExplainRoute(JsonElement[] outcomes)
    {
        static Grid Line(FrameworkElement rule, FrameworkElement destination, FrameworkElement status, FrameworkElement priority) =>
            RustyUi.Cells((rule, 2.8), (destination, 1.65), (status, .85), (priority, .72));

        var header = RustyUi.Inset(Line(RustyUi.Cell("Rule and reason", muted: true), RustyUi.Cell("Destination", muted: true),
            RustyUi.Cell("Result", muted: true), RustyUi.Cell("Priority", true, true)));
        header.Padding = new Thickness(12, 8, 14, 8);
        var list = new ListView
        {
            Header = header, MaxHeight = 365, SelectionMode = ListViewSelectionMode.None, IsItemClickEnabled = true
        };
        AutomationProperties.SetName(list, "Rule evaluation. Activate a rule to edit it.");
        foreach (var outcome in outcomes)
        {
            var rule = outcome.GetProperty("rule");
            string status = Read(outcome, "status"), priority = Read(rule, "priority");
            string reason = Read(outcome, "reason"), destination = Read(outcome, "destination");
            var row = new ListViewItem
            {
                Tag = rule, Style = StyleFor("ResultItem"),
                Content = Line(RuleLabel(rule, reason), RustyUi.Cell(destination), RustyUi.Badge(status), RustyUi.Cell(priority, true))
            };
            AutomationProperties.SetName(row, $"{Read(rule, "name")}, {status}, priority {priority}, {destination}. {reason}");
            list.Items.Add(row);
        }
        list.ItemClick += async (_, args) =>
        {
            if (args.ClickedItem is ListViewItem { Tag: JsonElement rule }) await GuardAsync(() => EditRuleAsync(rule, true));
        };
        return Card(new StackPanel
        {
            Spacing = 8, Children = {
                Heading("Why this route?"),
                Hint("Highest priority wins. Ties between different destinations need your choice. Select a rule to edit it."), list
            }
        });
    }

    private async Task ReviewAsync(ulong selection, object destination)
    {
        var plan = await RouteActionAsync(new { op = "review", selection, destination });
        if (selection != selectedTrial) return;
        if (!await ConfirmOpenAsync(plan) || selectedTrial != selection)
        {
            await CallAsync(new { op = "cancel" });
            return;
        }
        await RouteActionAsync(new { op = "open", selection, ticket = plan.GetProperty("ticket"), confirmed = true });
        Notify("The application started. This batch has not advanced.", InfoBarSeverity.Success);
    }

    private async Task<bool> ConfirmOpenAsync(JsonElement plan)
    {
        if (hostDialog || hostClosing) return false;
        var fields = new StackPanel { Spacing = 8 };
        void Field(string label, string value)
        {
            fields.Children.Add(Caption(label));
            fields.Children.Add(RustyUi.Inset(Copyable(value)));
        }
        Field("Program", Read(plan, "program"));
        int index = 0;
        foreach (var arg in plan.GetProperty("args").EnumerateArray()) Field($"Argument {++index}", arg.ToString());
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = $"Open in {Read(plan, "destination")}?",
            PrimaryButtonText = "Open once", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close,
            Content = new StackPanel
            {
                Spacing = 12, Children = {
                    Copyable("Only open trusted inputs. The selected app may contact a website."),
                    new ScrollViewer { MaxHeight = Math.Max(170, Root.ActualHeight - 305), Content = fields }
                }
            }
        };
        hostDialog = true;
        try { return await dialog.ShowAsync() == ContentDialogResult.Primary; }
        finally { hostDialog = false; }
    }

    private static StackPanel RuleLabel(JsonElement rule, string detail)
    {
        var name = RustyUi.Cell(Read(rule, "name"));
        name.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
        var conditions = RustyUi.Cell(detail, muted: true);
        conditions.TextWrapping = TextWrapping.Wrap;
        conditions.MaxLines = 3;
        return new StackPanel { Spacing = 3, Children = { name, conditions }, VerticalAlignment = VerticalAlignment.Center };
    }

    private FrameworkElement SavedRuleLine(JsonElement? item)
    {
        static Grid Line(FrameworkElement label, FrameworkElement destination, FrameworkElement priority, FrameworkElement buttons)
        {
            var row = RustyUi.Cells((label, 2.25), (destination, 1.45), (priority, .6));
            row.ColumnDefinitions.Add(new() { Width = new GridLength(174) });
            Grid.SetColumn(buttons, 3);
            row.Children.Add(buttons);
            return row;
        }

        if (item is not JsonElement record)
        {
            var header = RustyUi.Inset(Line(RustyUi.Cell("Rule and conditions", muted: true),
                RustyUi.Cell("Destination", muted: true), RustyUi.Cell("Priority", true, true),
                RustyUi.Cell("Actions", muted: true)));
            header.Padding = new Thickness(12, 8, 14, 8);
            return header;
        }
        var rule = record.GetProperty("rule");
        string name = Read(rule, "name"), priority = Read(rule, "priority"), conditions = Read(record, "conditions");
        bool enabled = rule.GetProperty("enabled").GetBoolean();
        var edit = IconButton("\uE70F", $"Edit {name}");
        edit.Click += async (_, _) => await GuardAsync(() => EditRuleAsync(rule, true));
        var toggle = ActionButton(enabled ? "Disable" : "Enable", () => ChangeRuleAsync("toggle", rule));
        toggle.Width = 82;
        AutomationProperties.SetName(toggle, $"{toggle.Content} {name}");
        var remove = IconButton("\uE74D", $"Remove {name}");
        remove.Click += async (_, _) => await GuardAsync(() => ChangeRuleAsync("remove", rule));
        var buttons = RustyUi.Toolbar(edit, toggle, remove);
        buttons.VerticalAlignment = VerticalAlignment.Center;
        var destination = RustyUi.Cell(Read(record, "destination"));
        destination.TextWrapping = TextWrapping.Wrap;
        string status = enabled ? "Enabled" : "Disabled";
        var target = new StackPanel
        {
            Spacing = 3, VerticalAlignment = VerticalAlignment.Center, Children = { destination, Caption(status) }
        };
        var row = new ListViewItem
        {
            Style = StyleFor("ResultItem"),
            Content = Line(RuleLabel(rule, conditions), target, RustyUi.Cell(priority, true), buttons)
        };
        AutomationProperties.SetName(row, $"{name}, {status}, priority {priority}, {conditions}, {destination.Text}");
        return row;
    }

    private async Task LoadRulesAsync(bool reload)
    {
        int version = ++rulesVersion;
        if (reload) ResetResult();
        var data = await CallAsync(new { op = reload ? "reload" : "rules", query = ruleSearch.Text });
        if (version != rulesVersion) return;
        ruleList.Items.Clear();
        foreach (var item in data.GetProperty("items").EnumerateArray()) ruleList.Items.Add(SavedRuleLine(item));
        int total = data.GetProperty("count").GetInt32();
        ruleSummary.Text = $"{ruleList.Items.Count:N0} of {total:N0} rules  ·  highest priority first";
        if (ruleList.Items.Count == 0)
        {
            var empty = new StackPanel { Spacing = 10 };
            empty.Children.Add(total == 0
                ? RustyUi.Empty("\uE8FD", "No saved rules", "Create a rule here, or test an input in Picker and choose Rule from this.")
                : RustyUi.Empty("\uE721", "No matching rules", "Try a name, condition or destination, or clear the search."));
            if (total > 0) empty.Children.Add(ActionButton("Clear search", () =>
            {
                ruleSearch.Text = "";
                ruleSearch.Focus(FocusState.Keyboard);
                return Task.CompletedTask;
            }));
            rulesBody.Child = new ScrollViewer { Content = empty };
        }
        else if (rulesBody.Child != ruleList) rulesBody.Child = ruleList;
    }

    private async Task ChangeRuleAsync(string op, JsonElement previous)
    {
        if (op == "remove" && !await ConfirmAsync("Remove rule?", $"Remove {Read(previous, "name")} from your saved rules? No application defaults will change.", "Remove")) return;
        await RouteActionAsync(new { op, previous });
        ResetResult();
        await LoadRulesAsync(false);
    }

    private async Task ShowAppsAsync(bool find)
    {
        if (find && !await ConfirmAsync("Find supported destinations?", "Check standard program locations and look for initialized browser profile folders. No preferences will be read or programs launched.", "Check once")) return;
        int version = ++appVersion;
        destinations.Children.Clear();
        var state = Heading(find ? "Checking supported locations…" : "Supported applications");
        destinations.Children.Add(state);
        destinations.Children.Add(Hint("Find checks standard install locations and initialized browser profiles without reading preferences. Use the profile folder name, not its display name. Installation checks only run when you choose Find or Review open."));
        await CatalogAsync(find);
        if (version != appVersion) return;
        state.Text = foundApps ? $"{apps.Count(app => Read(app, "program").Length > 0)} of {apps.Length} applications found"
            : "Supported applications · not checked";
        var cards = new List<FrameworkElement>();
        foreach (var app in apps)
        {
            var card = new StackPanel { Spacing = 8 };
            var title = Heading(Read(app, "title"));
            title.TextWrapping = TextWrapping.Wrap;
            card.Children.Add(title);
            card.Children.Add(Hint(Read(app, "accepts")));
            if (foundApps)
            {
                string program = Read(app, "program");
                card.Children.Add(program.Length == 0 ? RustyUi.Badge("Not found in standard locations") : RustyUi.Inset(Copyable(program)));
                if (app.GetProperty("browser").GetBoolean() && program.Length > 0)
                {
                    string profiles = string.Join("  ·  ", app.GetProperty("profiles").EnumerateArray().Select(s => s.ToString()));
                    card.Children.Add(Caption("Profile folders"));
                    card.Children.Add(Copyable(profiles.Length == 0 ? "No initialized profiles found." : profiles));
                }
            }
            cards.Add(Card(card));
        }
        destinations.Children.Add(RustyUi.Tiles(cards, 260, 3));
    }

    partial void OnPreviewClosed() => ruleTimer.Stop();
}
