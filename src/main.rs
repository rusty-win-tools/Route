#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod input;
mod launch;
mod rules;

use anyhow::Result;
use input::Target;
use launch::{App, Destination, Installation, Plan};
use pulse_ui::{
    self as ui, Latest, Palette, Shell, eframe,
    egui::{self, Context, Key, Modifiers, RichText, TextEdit, Ui},
};
use rules::{Decision, Rule, Scope};
use std::{path::PathBuf, sync::Arc};

fn main() {
    let args = input::arguments(std::env::args_os().skip(1));
    ui::run("Route", move |cc, shell| {
        Route::new(&cc.egui_ctx, shell, args)
    });
}

struct Trial {
    target: Target,
    decision: Decision,
    choice: Option<Destination>,
    manual: bool,
}

impl Trial {
    fn fallback(target: &Target) -> Destination {
        Destination::for_app(match target {
            Target::Web(_) => App::Edge,
            Target::Local(_) => App::Notepad,
        })
    }

    fn new(target: Target, rules: &[Rule], source: &str) -> Self {
        let decision = Decision::test(rules, &target, source);
        let manual = decision.picks.is_empty();
        let choice = match decision.picks.as_slice() {
            [] => Some(Self::fallback(&target)),
            [one] => Some(one.clone()),
            _ => None,
        };
        Self {
            target,
            decision,
            choice,
            manual,
        }
    }
}

#[derive(Default)]
struct Picker {
    text: String,
    source: String,
    batch: Vec<String>,
    index: usize,
    trial: Option<Trial>,
    problem: String,
}

impl Picker {
    fn reset(&mut self) {
        self.batch.clear();
        self.trial = None;
        self.problem.clear();
        self.index = 0;
    }

    fn test(&mut self, rules: &[Rule]) {
        self.reset();
        self.batch = self
            .text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(input::MAX_ITEMS + 1)
            .map(str::to_owned)
            .collect();
        if self.batch.len() > input::MAX_ITEMS {
            self.batch.clear();
            self.problem = format!("Test at most {} lines at a time.", input::MAX_ITEMS);
        } else if self.batch.is_empty() {
            self.problem = "Enter a web URL or local drive path first.".into();
        } else {
            self.select(0, rules);
        }
    }

    fn select(&mut self, index: usize, rules: &[Rule]) {
        let Some(value) = self.batch.get(index) else {
            return;
        };
        self.index = index;
        self.trial = None;
        self.problem.clear();
        match input::source_label(&self.source).and_then(|source| {
            Target::parse(value).map(|target| Trial::new(target, rules, &source))
        }) {
            Ok(trial) => self.trial = Some(trial),
            Err(e) => self.problem = format!("Line {}: {e:#}", index + 1),
        }
    }
}

enum Dialog {
    Edit(Option<usize>, Rule),
    Remove(usize),
    Review(Plan),
}

enum Done {
    Loaded(Result<Vec<Rule>>),
    Saved(Result<Vec<Rule>>),
    Found(Vec<Installation>),
    Checked(Result<Plan>),
    Opened(Result<()>),
}

struct Route {
    shell: Shell,
    page: usize,
    picker: Picker,
    rules: Vec<Rule>,
    filter: String,
    catalog: Option<Vec<Installation>>,
    read_only: String,
    dialog: Option<Dialog>,
    problem: String,
    busy: Option<&'static str>,
    result: Arc<Latest<Done>>,
}

impl Route {
    fn new(ctx: &Context, shell: Shell, args: Result<(String, String)>) -> Self {
        let mut picker = Picker::default();
        match args {
            Ok((text, source)) => {
                picker.text = text;
                picker.source = source;
            }
            Err(e) => picker.problem = format!("Command line: {e:#}"),
        }
        let mut app = Self {
            shell,
            page: 0,
            picker,
            rules: Vec::new(),
            filter: String::new(),
            catalog: None,
            read_only: String::new(),
            dialog: None,
            problem: String::new(),
            busy: None,
            result: Latest::new(ctx),
        };
        app.reload();
        if app.busy.is_none() {
            app.read_only = "Could not load rules. Restart to retry.".into();
        }
        app
    }

    fn start(&mut self, label: &'static str, task: impl FnOnce() -> Done + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.problem.clear();
        let result = self.result.clone();
        match std::thread::Builder::new().spawn(move || result.post(task())) {
            Ok(_) => self.busy = Some(label),
            Err(e) => self.problem = format!("Could not start task: {e}"),
        }
    }

    fn reload(&mut self) {
        let path = self.shell.dir.join("rules.json");
        self.start("Loading rules…", move || Done::Loaded(rules::load(&path)));
    }

    fn receive(&mut self) {
        let Some(done) = self.result.take() else {
            return;
        };
        self.busy = None;
        match done {
            Done::Loaded(result) => {
                match result {
                    Ok(list) => {
                        self.rules = list;
                        self.read_only.clear();
                    }
                    Err(e) => {
                        self.rules.clear();
                        self.read_only = format!(
                            "Rules locked: {e:#} Fix or move {} and reload. Nothing will be overwritten.",
                            self.shell.dir.join("rules.json").display()
                        )
                    }
                }
                if !self.picker.batch.is_empty() {
                    self.picker.select(self.picker.index, &self.rules);
                } else if !self.picker.text.is_empty() {
                    self.picker.test(&self.rules);
                }
            }
            Done::Saved(Ok(list)) => {
                self.rules = list;
                self.picker.select(self.picker.index, &self.rules);
                self.dialog = None;
                self.shell.notice("Rules saved. Active test recalculated.");
            }
            Done::Found(list) => self.catalog = Some(list),
            Done::Checked(Ok(plan)) => self.dialog = Some(Dialog::Review(plan)),
            Done::Opened(Ok(())) => {
                self.dialog = None;
                self.shell.notice("Request sent to the app.");
            }
            Done::Saved(Err(e)) | Done::Checked(Err(e)) | Done::Opened(Err(e)) => {
                self.problem = format!("{e:#}");
            }
        }
    }

    fn save(&mut self, list: Vec<Rule>) {
        if !self.read_only.is_empty() {
            return;
        }
        let path = self.shell.dir.join("rules.json");
        let expected = self.rules.clone();
        self.start("Saving rules…", move || {
            Done::Saved(rules::save(&path, &expected, list))
        });
    }

    fn find(&mut self) {
        self.start("Checking known install and profile folders…", || {
            Done::Found(launch::discover())
        });
    }

    fn new_rule(&mut self) {
        if !self.read_only.is_empty() {
            return;
        }
        self.problem.clear();
        let mut draft = Rule::default();
        if self.page == 0
            && let Some(trial) = &self.picker.trial
        {
            let destination = trial
                .choice
                .clone()
                .unwrap_or_else(|| Trial::fallback(&trial.target));
            draft = Rule::from_target(&trial.target, &self.picker.source, destination);
        }
        self.dialog = Some(Dialog::Edit(None, draft));
    }

    fn use_paths(&mut self, paths: Vec<PathBuf>) {
        let text = paths
            .into_iter()
            .map(|p| {
                p.into_os_string()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Path isn't Unicode."))
            })
            .collect::<Result<Vec<_>>>();
        match text {
            Ok(paths) if !paths.is_empty() => {
                self.page = 0;
                self.problem.clear();
                self.picker.text = paths.join("\n");
                self.picker.test(&self.rules);
            }
            Err(e) => self.problem = e.to_string(),
            _ => {}
        }
    }

    fn choose_files(&mut self) {
        if let Some(paths) = rfd::FileDialog::new().pick_files() {
            self.use_paths(paths);
        }
    }

    fn picker_page(&mut self, ui: &mut Ui, focus: bool, mut test: bool) {
        let t = self.shell.t;
        ui::header(ui, "Test picker", |ui| {
            if ui.button("Clear").clicked() {
                self.picker = Picker::default();
                self.problem.clear();
            }
            if ui.button("Reload rules").clicked() {
                self.reload();
            }
            ui::badge(ui, t, "Review only");
        });
        let mut browse = false;
        let mut folder = false;
        ui::panel(ui, t, |ui| {
            ui.label(ui::section("Where should this open?"));
            ui.label(ui::small(
                t,
                "Drop files or folders, or paste one HTTP(S) URL or drive path per line.",
            ));
            let edit = egui::ScrollArea::vertical()
                .id_salt("targets")
                .max_height(80.)
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut self.picker.text)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text(r"https://example.org/path   or   C:\Projects\notes.txt"),
                    )
                })
                .inner;
            if focus {
                edit.request_focus();
            }
            let mut changed = edit.changed();
            ui.horizontal_wrapped(|ui| {
                ui.label("Source");
                changed |= ui
                    .add(
                        TextEdit::singleline(&mut self.picker.source)
                            .desired_width(165.)
                            .hint_text("Optional app label"),
                    )
                    .changed();
                if ui.button("Paste").clicked() {
                    edit.request_focus();
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
                browse = ui.button("Files…").clicked();
                folder = ui.button("Folder…").clicked();
                test |= ui::primary(ui, t, "Test")
                    .on_hover_text("Ctrl+Enter · no apps opened")
                    .clicked();
            });
            if changed {
                self.picker.reset();
                self.problem.clear();
            }
            if test {
                self.problem.clear();
                self.picker.test(&self.rules);
            }
            if self.picker.batch.len() > 1 {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let pos = self.picker.index;
                    let len = self.picker.batch.len();
                    if ui
                        .add_enabled(pos > 0, egui::Button::new("Previous"))
                        .clicked()
                    {
                        self.picker.select(pos - 1, &self.rules);
                    }
                    ui::badge(ui, t, &format!("{} of {len}", pos + 1));
                    if ui
                        .add_enabled(pos + 1 < len, egui::Button::new("Next"))
                        .clicked()
                    {
                        self.picker.select(pos + 1, &self.rules);
                    }
                    ui.label(ui::small(t, "Each input is reviewed separately."));
                });
            }
            if !self.picker.problem.is_empty() {
                ui.colored_label(t.danger, &self.picker.problem);
            }
        });
        if browse {
            self.choose_files();
        }
        if folder && let Some(path) = rfd::FileDialog::new().pick_folder() {
            self.use_paths(vec![path]);
        }
        if self.picker.trial.is_some() {
            self.result_card(ui);
        } else {
            ui::panel(ui, t, |ui| {
                ui.label(ui::section("Your rules, not a default handler"));
                ui.label("A test explains every match. Pick a destination just once, or save a rule for next time.");
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(self.read_only.is_empty(), egui::Button::new("New rule"))
                        .clicked()
                    {
                        self.new_rule();
                    }
                    if ui.button("Check destinations").clicked() {
                        self.page = 2;
                    }
                });
                ui.label(ui::small(t, "The source is supplied by you or --source. Windows doesn't tell Route which app originally held the link."));
            });
        }
    }

    fn result_card(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let Some(trial) = &mut self.picker.trial else {
            return;
        };
        let mut create = false;
        let mut check = None;
        let mut find = false;
        ui::panel(ui, t, |ui| {
            let picks = &trial.decision.picks;
            ui.horizontal_wrapped(|ui| {
                let (caption, color) = match picks.len() {
                    0 => ("No matching rules", t.sub),
                    1 => ("Highest priority match", t.accent),
                    _ => ("Priority tie · choose one", t.warning),
                };
                ui.label(ui::section(caption).color(color));
                if !self.picker.source.trim().is_empty() {
                    ui.label(ui::small(t, format!("From {}", self.picker.source.trim())));
                }
            });
            ui.add(egui::Label::new(RichText::new(trial.target.value()).monospace()).wrap());
            if picks.is_empty() {
                ui.label(ui::small(
                    t,
                    "Pick an app for this input. No default will be changed.",
                ));
            } else {
                ui.horizontal_wrapped(|ui| {
                    for pick in picks {
                        if ui
                            .selectable_label(
                                !trial.manual && trial.choice.as_ref() == Some(pick),
                                pick.label(),
                            )
                            .clicked()
                        {
                            trial.choice = Some(pick.clone());
                            trial.manual = false;
                        }
                    }
                    if ui.selectable_label(trial.manual, "Other…").clicked() && !trial.manual {
                        trial.manual = true;
                        trial.choice = Some(Trial::fallback(&trial.target));
                    }
                });
            }
            if trial.manual
                && let Some(choice) = trial.choice.as_mut()
            {
                let target = &trial.target;
                find = destination_editor(ui, t, choice, self.catalog.as_deref(), |app| {
                    app.accepts_target(target)
                });
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(trial.choice.is_some(), |ui| {
                    if ui::primary(ui, t, "Review open…").clicked()
                        && let Some(choice) = trial.choice.clone()
                    {
                        check = Some((trial.target.clone(), choice));
                    }
                });
                create = ui
                    .add_enabled(
                        self.read_only.is_empty(),
                        egui::Button::new("Rule from this…"),
                    )
                    .clicked();
                if picks.len() > 1 {
                    ui.label(ui::small(t, "Or adjust rule priorities below."));
                }
            });
        });
        let mut edit = None;
        if !trial.decision.outcomes.is_empty() {
            ui.label(ui::section("Why this route?"));
            ui.label(ui::small(t, "Highest number wins. Equal priority with different destinations requires a choice."));
            let top = trial.decision.outcomes[0].index;
            for outcome in &trial.decision.outcomes {
                let rule = &self.rules[outcome.index];
                let label = if !outcome.matched {
                    "Skipped"
                } else if rule.priority == self.rules[top].priority {
                    "Top"
                } else {
                    "Lower"
                };
                let title = format!(
                    "{label}  ·  {}  ·  {}  →  {}",
                    rule.priority,
                    rule.name,
                    rule.destination.label()
                );
                if ui::item(ui, t, &title, &outcome.reason, outcome.matched)
                    .on_hover_text(format!("{title}\n{}\nClick to edit", outcome.reason))
                    .clicked()
                {
                    edit = Some(outcome.index);
                }
            }
        }
        if find {
            self.find();
        }
        if create {
            self.new_rule();
        }
        if let Some(index) = edit {
            self.problem.clear();
            self.dialog = Some(Dialog::Edit(Some(index), self.rules[index].clone()));
        }
        if let Some((target, destination)) = check {
            self.start("Checking input and destination…", move || {
                Done::Checked(Plan::prepare(target, destination))
            });
        }
    }

    fn rules_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui::header(ui, "Rules", |ui| {
            ui.add_enabled_ui(self.read_only.is_empty(), |ui| {
                if ui::primary(ui, t, "New rule").clicked() {
                    self.new_rule();
                }
            });
            if ui.button("Reload rules").clicked() {
                self.reload();
            }
        });
        ui.label(ui::small(
            t,
            "All conditions on a rule must match. Larger priorities win; ties go to the picker.",
        ));
        if self.rules.is_empty() {
            ui::empty(
                ui,
                t,
                "\u{e8fd}",
                "No rules yet",
                "Start with a domain or project folder, then test it in the picker.",
            );
            return;
        }
        ui::filter_bar(
            ui,
            t,
            &mut self.filter,
            "Filter by name, condition or destination",
            &format!("{} total", self.rules.len()),
        );
        let mut filter = ui::TextFilter::new(&self.filter);
        let mut indices: Vec<_> = (0..self.rules.len()).collect();
        indices.sort_by_key(|&i| std::cmp::Reverse(self.rules[i].priority));
        let mut toggle = None;
        let mut any = false;
        for index in indices {
            let rule = &self.rules[index];
            let summary = rule.conditions();
            if !filter.matches(&rule.name)
                && !filter.matches(&summary)
                && !filter.matches(&rule.destination.label())
            {
                continue;
            }
            any = true;
            ui.push_id(index, |ui| {
                ui::panel(ui, t, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui::badge(ui, t, &format!("P{}", rule.priority));
                        ui.label(ui::section(&rule.name).color(if rule.enabled {
                            t.ink
                        } else {
                            t.sub
                        }));
                    });
                    ui.add(egui::Label::new(&summary).wrap());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("→ {}", rule.destination.label()))
                                .color(t.accent),
                        );
                        let mut enabled = rule.enabled;
                        if ui.checkbox(&mut enabled, "Enabled").changed() {
                            toggle = Some(index);
                        }
                        if ui.button("Edit").clicked() {
                            self.problem.clear();
                            self.dialog = Some(Dialog::Edit(Some(index), rule.clone()));
                        }
                        if ui.button("Remove…").clicked() {
                            self.problem.clear();
                            self.dialog = Some(Dialog::Remove(index));
                        }
                    });
                })
            });
        }
        if !any {
            ui.label("No rules match that filter.");
        }
        if let Some(index) = toggle {
            let mut list = self.rules.clone();
            list[index].enabled = !list[index].enabled;
            self.save(list);
        }
    }

    fn destinations_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui::header(ui, "Destinations", |ui| {
            if ui::primary(ui, t, "Find apps & profiles").clicked() {
                self.find();
            }
        });
        ui.label("Find checks standard Windows installs and initialized browser profile directories. No account names, history or preferences are read.");
        for app in App::ALL {
            let entry = self
                .catalog
                .as_ref()
                .and_then(|list| list.iter().find(|entry| entry.app == app));
            ui::panel(ui, t, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(ui::section(app.title()));
                    ui.label(ui::small(t, app.accepts()));
                });
                if let Some(entry) = entry {
                    if let Some(path) = &entry.program {
                        ui.add(
                            egui::Label::new(RichText::new(path.display().to_string()).monospace())
                                .wrap(),
                        );
                        if app.browser() {
                            if entry.profiles.is_empty() {
                                ui.colored_label(t.warning, "No standard profiles found. Open a profile in the browser and retry.");
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    for profile in &entry.profiles {
                                        ui::badge(ui, t, profile);
                                    }
                                });
                            }
                        }
                    } else {
                        ui.colored_label(t.warning, "Not found at a supported location.");
                    }
                } else {
                    ui.label(ui::small(t, "Not checked"));
                }
            });
        }
        ui.label(ui::small(t, "Only stable, conventionally installed apps are supported. No custom executables, flags or command templates. To identify a profile, check Profile path on the browser's version page."));
    }

    fn dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let mut close = false;
        let mut update = None;
        let mut open = None;
        let mut find = false;
        let modal = egui::Modal::new("route-dialog".into()).frame(ui::card(t)).show(ctx, |ui| {
            ui.set_width(570.);
            let title = match &dialog {
                Dialog::Edit(None, _) => "New rule",
                Dialog::Edit(Some(_), _) => "Edit rule",
                Dialog::Remove(_) => "Remove rule?",
                Dialog::Review(_) => "Review this open request",
            };
            ui.label(ui::section(title));
            egui::ScrollArea::vertical().id_salt(title).max_height((ctx.content_rect().height() - 210.).max(170.)).show(ui, |ui| {
                match &mut dialog {
                    Dialog::Edit(_, draft) => {
                        find = rule_editor(ui, t, draft, self.catalog.as_deref(), &mut self.problem);
                    }
                    Dialog::Remove(index) => {
                        ui.label(format!("“{}” will no longer participate in routing. This cannot be undone.", self.rules[*index].name));
                    }
                    Dialog::Review(plan) => {
                        ui.label(RichText::new(plan.destination.label()).color(t.accent));
                        ui.label(ui::small(t, "Executable"));
                        ui.add(egui::Label::new(RichText::new(plan.program.display().to_string()).monospace()).wrap());
                        for (i, arg) in plan.args.iter().enumerate() {
                            ui.label(ui::small(t, format!("Argument {}", i + 1)));
                            ui.add(egui::Label::new(RichText::new(arg).monospace()).wrap());
                        }
                        ui.label("Only open trusted content. The receiving app controls how it opens, including profile selection and workspace trust.");
                    }
                }
            });
            if !self.problem.is_empty() { ui.colored_label(t.danger, &self.problem); }
            ui.horizontal_wrapped(|ui| {
                match &dialog {
                    Dialog::Edit(index, draft) => {
                        if ui::primary(ui, t, "Save rule").clicked() || shortcut(ctx, Key::S) {
                            let mut list = self.rules.clone();
                            if let Some(index) = index { list[*index] = draft.clone(); }
                            else { list.push(draft.clone()); }
                            update = Some(list);
                        }
                    }
                    Dialog::Remove(index) => {
                        if ui.button(RichText::new("Remove").color(t.danger)).clicked() {
                            let mut list = self.rules.clone();
                            list.remove(*index);
                            update = Some(list);
                        }
                    }
                    Dialog::Review(plan) => {
                        if ui::primary(ui, t, "Open once").clicked() { open = Some(plan.clone()); }
                    }
                }
                close = ui.button("Cancel").clicked();
            });
        });
        if close || (ctx.input(|i| i.key_pressed(Key::Escape)) && modal.should_close()) {
            self.problem.clear();
            return;
        }
        self.dialog = Some(dialog);
        if find {
            self.find();
        }
        if let Some(list) = update {
            self.save(list);
        }
        if let Some(plan) = open {
            self.start("Sending to app…", move || Done::Opened(plan.open()));
        }
    }
}

fn shortcut(ctx: &Context, key: Key) -> bool {
    ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key))
}

impl eframe::App for Route {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.receive();
        let idle = self.dialog.is_none() && self.busy.is_none();
        let mut focus = false;
        let mut test = false;
        if idle {
            let paths = ui::dropped(ctx);
            if !paths.is_empty() {
                self.use_paths(paths);
            }
            focus = shortcut(ctx, Key::L);
            if focus {
                self.page = 0;
            }
            if shortcut(ctx, Key::O) {
                self.choose_files();
            }
            if shortcut(ctx, Key::N) {
                self.new_rule();
            }
            if self.page == 0 {
                test = shortcut(ctx, Key::Enter);
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e8ad}", "Picker"),
                ("\u{e8fd}", "Rules"),
                ("\u{e774}", "Destinations"),
            ],
            "Ctrl+L   Input\nCtrl+Enter   Test\nCtrl+N   New rule",
        );
        let t = self.shell.t;
        ui::body(t).show(ctx, |ui| {
            if !idle {
                ui.disable();
            }
            egui::ScrollArea::vertical()
                .id_salt(("page", self.page))
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    if !self.read_only.is_empty() {
                        ui.colored_label(t.warning, &self.read_only);
                    }
                    if !self.problem.is_empty() && self.dialog.is_none() {
                        ui::panel(ui, t, |ui| {
                            ui.colored_label(t.danger, &self.problem);
                            if ui.small_button("Dismiss").clicked() {
                                self.problem.clear();
                            }
                        });
                    }
                    match self.page {
                        0 => self.picker_page(ui, focus, test),
                        1 => self.rules_page(ui),
                        _ => self.destinations_page(ui),
                    }
                });
        });
        if let Some(label) = self.busy {
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            egui::Modal::new("busy".into())
                .frame(ui::card(t))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(label);
                    });
                });
        } else {
            self.dialog(ctx);
        }
        self.shell.finish(ctx);
    }
}

fn destination_editor(
    ui: &mut Ui,
    t: Palette,
    choice: &mut Destination,
    catalog: Option<&[Installation]>,
    allowed: impl Fn(App) -> bool,
) -> bool {
    let mut find = false;
    ui.horizontal_wrapped(|ui| {
        ui.label("Open in");
        egui::ComboBox::from_id_salt("app")
            .width(184.)
            .selected_text(choice.app.title())
            .show_ui(ui, |ui| {
                for app in App::ALL {
                    if allowed(app)
                        && ui
                            .selectable_label(choice.app == app, app.title())
                            .on_hover_text(app.accepts())
                            .clicked()
                    {
                        *choice = Destination::for_app(app);
                    }
                }
            });
        if choice.app.browser() {
            ui.label("Profile");
            ui.add(
                TextEdit::singleline(&mut choice.profile)
                    .desired_width(100.)
                    .hint_text("Default"),
            );
        }
        find = ui
            .button("Find")
            .on_hover_text("Check installed apps and profile directories")
            .clicked();
    });
    let entry = catalog.and_then(|list| list.iter().find(|e| e.app == choice.app));
    if let Some(entry) = entry {
        if entry.program.is_none() {
            ui.colored_label(t.warning, "Not found at a supported install location.");
        } else if choice.app.browser() {
            ui.horizontal_wrapped(|ui| {
                for profile in &entry.profiles {
                    ui.selectable_value(&mut choice.profile, profile.clone(), profile);
                }
                if !entry.profiles.contains(&choice.profile) {
                    ui.colored_label(t.warning, "Profile not found");
                }
            });
        } else {
            ui.label(ui::small(t, choice.app.accepts()));
        }
    } else if choice.app.browser() {
        ui.label(ui::small(t, "Use a folder ID like Default or Profile 1, not a display name. Find checks local installations."));
    } else {
        ui.label(ui::small(t, choice.app.accepts()));
    }
    find
}

fn rule_editor(
    ui: &mut Ui,
    t: Palette,
    rule: &mut Rule,
    catalog: Option<&[Installation]>,
    problem: &mut String,
) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label("Name");
        ui.add(
            TextEdit::singleline(&mut rule.name)
                .desired_width(225.)
                .hint_text("Rule name"),
        );
        ui.label("Priority");
        ui.add(egui::DragValue::new(&mut rule.priority).range(0..=999));
        ui.checkbox(&mut rule.enabled, "Enabled");
    });
    ui.label(ui::small(
        t,
        "Higher priority wins. Matching sources are exact, ignoring case.",
    ));
    ui.horizontal_wrapped(|ui| {
        let before = rule.scope;
        egui::ComboBox::from_id_salt("scope")
            .width(215.)
            .selected_text(rule.scope.title())
            .show_ui(ui, |ui| {
                for scope in Scope::ALL {
                    ui.selectable_value(&mut rule.scope, scope, scope.title());
                }
            });
        if before != rule.scope {
            if !matches!(
                (before, rule.scope),
                (Scope::Site | Scope::Host, Scope::Site | Scope::Host)
                    | (Scope::Url | Scope::Prefix, Scope::Url | Scope::Prefix)
            ) {
                rule.pattern.clear();
            }
            if rule.scope == Scope::Local {
                rule.destination = Destination::for_app(App::Notepad);
            } else if !rule.destination.app.browser() {
                rule.destination = Destination::for_app(App::Edge);
            }
        }
        ui.label("Source");
        ui.add(
            TextEdit::singleline(&mut rule.source)
                .desired_width(170.)
                .hint_text("Any app"),
        );
    });
    match rule.scope {
        Scope::Local => {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut rule.pattern)
                        .desired_width(400.)
                        .hint_text(r"Project folder · blank for any drive path"),
                );
                if ui.button("Browse…").clicked()
                    && let Some(p) = rfd::FileDialog::new().pick_folder()
                {
                    match p.into_os_string().into_string() {
                        Ok(path) => rule.pattern = path,
                        Err(_) => *problem = "Choose a Unicode path.".into(),
                    }
                }
            });
            ui.add(
                TextEdit::singleline(&mut rule.extensions)
                    .desired_width(f32::INFINITY)
                    .hint_text("File types: rs, txt, md · blank for all"),
            );
            ui.label(ui::small(t, "Folder includes its descendants. For browser PDFs set pdf; for Paint set image types. Only VS Code accepts folders."));
        }
        Scope::Web => {
            ui.label(ui::small(t, "All HTTP(S) links from the selected source."));
        }
        scope => {
            let hint = match scope {
                Scope::Host | Scope::Site => "example.org",
                Scope::Prefix => "https://example.org/work",
                _ => "https://example.org/path?q=1",
            };
            ui.add(
                TextEdit::singleline(&mut rule.pattern)
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            );
            if scope == Scope::Prefix {
                ui.label(ui::small(t, "Same scheme, host and port. Matches whole path segments; ignores query and fragment."));
            }
        }
    }
    ui.separator();
    let local = rule.scope == Scope::Local;
    destination_editor(ui, t, &mut rule.destination, catalog, |app| {
        local || app.browser()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_never_reuses_a_previous_choice_for_a_bad_line_or_tie() {
        let mut picker = Picker {
            text: "https://example.org\nbad\nhttps://a.example.org".into(),
            ..Default::default()
        };
        let first = Rule {
            name: "one".into(),
            scope: Scope::Web,
            ..Default::default()
        };
        let second = Rule {
            name: "two".into(),
            pattern: "a.example.org".into(),
            destination: Destination::for_app(App::Chrome),
            ..Default::default()
        };
        let list = [first, second];
        picker.test(&list);
        assert!(picker.trial.as_ref().unwrap().choice.is_some());
        picker.select(1, &list);
        assert!(picker.trial.is_none());
        assert!(!picker.problem.is_empty());
        picker.select(2, &list);
        assert!(picker.trial.unwrap().choice.is_none());
    }
}
