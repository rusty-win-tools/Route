use anyhow::{Context, Result, bail, ensure};
use rusty_route_engine::{
    input::{self, MAX_ITEMS, Target},
    launch::{self, App, Destination, Plan},
    rules::{self, Decision, Rule, Scope},
};
use serde_json::{Value, json};
use std::{ffi::OsString, path::PathBuf};

struct Trial {
    source: String,
    target: Target,
}

#[derive(Default)]
pub struct Engine {
    file: Option<PathBuf>,
    rules: Option<Vec<Rule>>,
    trial: Option<Trial>,
    selection: u64,
    pending: Option<Plan>,
    ticket: u64,
}

fn apps(find: bool) -> Value {
    let catalog = if find { launch::discover() } else { vec![] };
    let apps = App::ALL.map(|app| {
        let entry = catalog.iter().find(|i| i.app == app);
        json!({"app":app,"title":app.title(),"browser":app.browser(),"accepts":app.accepts(),
            "program":entry.and_then(|e| e.program.as_ref()),"profiles":entry.map(|e| &e.profiles)})
    });
    json!({"apps":apps,"found":find,
        "scopes":Scope::ALL.map(|scope| json!({"scope":scope,"title":scope.title()}))})
}

fn rule_info(rule: &Rule) -> Value {
    json!({"rule":rule,"conditions":rule.conditions(),"destination":rule.destination.label()})
}

fn incoming(request: &Value) -> Result<Value> {
    let paths: Vec<String> = serde_json::from_value(request["paths"].clone())?;
    let existing = request["existing"].as_str().unwrap_or_default();
    let count = existing
        .split(['\r', '\n'])
        .filter(|s| !s.trim().is_empty())
        .count();
    ensure!(
        !paths.is_empty() && count + paths.len() <= MAX_ITEMS,
        "Keep the batch to {MAX_ITEMS} inputs including existing lines."
    );
    let lines = paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            launch::check_input(path).with_context(|| format!("Input {} · nothing added", i + 1))
        })
        .collect::<Result<Vec<_>>>()?;
    let separator = if existing.is_empty() || existing.ends_with(['\r', '\n']) {
        ""
    } else {
        "\r\n"
    };
    let next = format!("{existing}{separator}{}", lines.join("\r\n"));
    ensure!(
        next.encode_utf16().count() <= 820000,
        "The batch is too large."
    );
    Ok(json!(next))
}

fn received_arguments(request: &Value) -> Result<Value> {
    ensure!(
        request["requested"] == true,
        "Review the supplied arguments first."
    );
    let args: Vec<String> = serde_json::from_value(request["args"].clone())?;
    let (input, source) = input::arguments(args.into_iter().map(OsString::from))?;
    ensure!(
        !input.is_empty(),
        "Supply one or more web links or local paths."
    );
    let existing = request["existing"].as_str().unwrap_or_default();
    let count = existing
        .split(['\r', '\n'])
        .filter(|s| !s.trim().is_empty())
        .count();
    let raw = input.split('\n').collect::<Vec<_>>();
    ensure!(
        count + raw.len() <= MAX_ITEMS,
        "Use up to {MAX_ITEMS} inputs including existing lines."
    );
    let prior = request["label"].as_str().unwrap_or_default();
    ensure!(
        source.is_empty() || (count == 0 && prior.is_empty()) || prior == source,
        "This label differs from the current batch. Clear the picker first or keep the current label."
    );
    let mut lines = vec![];
    for (index, text) in raw.iter().enumerate() {
        let target = Target::parse(text)
            .with_context(|| format!("Argument {} · nothing added", index + 1))?;
        if let Target::Local(path) = &target {
            launch::check_input(path)
                .with_context(|| format!("Argument {} · nothing added", index + 1))?;
        }
        lines.push(target.value().to_owned());
    }
    let separator = if existing.is_empty() || existing.ends_with(['\r', '\n']) {
        ""
    } else {
        "\r\n"
    };
    let next = format!("{existing}{separator}{}", lines.join("\r\n"));
    ensure!(
        next.encode_utf16().count() <= 820000,
        "The batch is too large."
    );
    Ok(
        json!({"input":next,"source":if source.is_empty() { prior } else { &source }, "count":lines.len()}),
    )
}

impl Engine {
    fn clear_trial(&mut self) {
        self.pending = None;
        self.trial = None;
        self.selection += 1;
    }

    fn load_rules(&mut self) -> Result<()> {
        if self.file.is_none() {
            self.file = Some(crate::data_dir()?.join("rules.json"));
        }
        if self.rules.is_none() {
            let file = self.file.as_ref().context("Missing rules path.")?;
            self.rules = Some(
                rules::load(file)
                    .context("Rules unavailable. Restore rules.json, then reload rules.")?,
            );
        }
        Ok(())
    }

    fn test(&mut self, request: &Value) -> Result<Value> {
        self.clear_trial();
        let text = request["input"].as_str().unwrap_or_default();
        let lines = text
            .split(['\r', '\n'])
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(MAX_ITEMS + 1)
            .collect::<Vec<_>>();
        ensure!(
            lines.len() <= MAX_ITEMS,
            "Test at most {MAX_ITEMS} inputs at once."
        );
        ensure!(
            !lines.is_empty(),
            "Enter a web URL or local drive path first."
        );
        let index: usize = request["index"].as_u64().unwrap_or_default().try_into()?;
        let raw = lines
            .get(index)
            .context("Choose an input from the batch.")?;
        let source = input::source_label(request["source"].as_str().unwrap_or_default())?;
        let target = match Target::parse(raw) {
            Ok(target) => target,
            Err(e) => {
                return Ok(json!({"count":lines.len(),"index":index,"invalid":format!("{e:#}")}));
            }
        };
        self.load_rules()?;
        let rules = self.rules.as_ref().context("Rules unavailable.")?;
        let decision = Decision::test(rules, &target, &source);
        let top = decision
            .outcomes
            .first()
            .filter(|o| o.matched)
            .map(|o| rules[o.index].priority);
        let outcomes = decision.outcomes.iter().map(|outcome| {
            let rule = &rules[outcome.index];
            let status = if !outcome.matched { "Skipped" } else if Some(rule.priority) == top { "Top" } else { "Lower" };
            json!({"status":status, "rule":rule, "reason":outcome.reason,"destination":rule.destination.label()})
        }).collect::<Vec<_>>();
        let accepted = App::ALL
            .into_iter()
            .filter(|a| a.accepts_target(&target))
            .collect::<Vec<_>>();
        let fallback = Destination::for_app(match target {
            Target::Web(_) => App::Edge,
            Target::Local(_) => App::Notepad,
        });
        let choice = match decision.picks.as_slice() {
            [] => Some(fallback),
            [one] => Some(one.clone()),
            _ => None,
        };
        let response = json!({"index":index,"count":lines.len(),"target":target.value(),"accepted":accepted,
            "selection":self.selection,"choice":choice,"picks":decision.picks,"outcomes":outcomes});
        self.trial = Some(Trial { source, target });
        Ok(response)
    }

    fn choice(&self, request: &Value) -> Result<(&Trial, Destination)> {
        ensure!(
            request["selection"] == self.selection,
            "The input changed. Test again."
        );
        let trial = self
            .trial
            .as_ref()
            .context("Test this input before choosing a destination.")?;
        let destination: Destination = serde_json::from_value(request["destination"].clone())
            .context("Choose a supported app.")?;
        destination.validate()?;
        ensure!(
            destination.app.accepts_target(&trial.target),
            "Choose a compatible app."
        );
        Ok((trial, destination))
    }

    fn review(&mut self, request: &Value) -> Result<Value> {
        self.pending = None;
        let (trial, destination) = self.choice(request)?;
        let plan = Plan::prepare(trial.target.clone(), destination)?;
        self.ticket += 1;
        let result = json!({"ticket":self.ticket,"destination":plan.destination.label(),"program":plan.program,"args":plan.args});
        self.pending = Some(plan);
        Ok(result)
    }

    fn save(&mut self, request: &Value) -> Result<Value> {
        self.load_rules()?;
        let previous = self.rules.as_ref().context("Rules unavailable.")?;
        let mut next = previous.clone();
        let index = if request["previous"].is_null() {
            None
        } else {
            let rule: Rule = serde_json::from_value(request["previous"].clone())?;
            Some(
                next.iter()
                    .position(|r| r == &rule)
                    .context("The rule changed. Refresh your selection.")?,
            )
        };
        match request["op"].as_str() {
            Some("save") => {
                let rule: Rule = serde_json::from_value(request["rule"].clone())
                    .context("Check the rule fields.")?;
                if let Some(i) = index {
                    next[i] = rule;
                } else {
                    next.push(rule);
                }
            }
            Some("toggle") => {
                let i = index.context("Choose a rule to toggle.")?;
                next[i].enabled = !next[i].enabled;
            }
            Some("remove") => {
                next.remove(index.context("Choose a rule to remove.")?);
            }
            _ => bail!("Unknown edit."),
        }
        let file = self.file.as_ref().context("Rules unavailable.")?;
        self.rules = Some(rules::save(file, previous, next)?);
        self.clear_trial();
        Ok(json!(true))
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        match request["op"].as_str().unwrap_or_default() {
            "catalog" => Ok(apps(false)),
            "incoming" => incoming(request),
            "find" => {
                ensure!(
                    request["requested"] == true,
                    "Choose Find apps and profiles first."
                );
                Ok(apps(true))
            }
            "arguments" => received_arguments(request),
            "test" => self.test(request),
            "draft" => {
                let (trial, destination) = self.choice(request)?;
                Ok(json!(Rule::from_target(
                    &trial.target,
                    &trial.source,
                    destination
                )))
            }
            "new" => Ok(json!(Rule::default())),
            "rules" | "reload" => {
                if request["op"] == "reload" {
                    self.rules = None;
                    self.clear_trial();
                }
                self.load_rules()?;
                let query = request["query"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                let rules = self.rules.as_ref().context("Rules unavailable.")?;
                let mut list = rules
                    .iter()
                    .filter(|rule| {
                        let terms = format!(
                            "{}\n{}\n{}",
                            rule.name,
                            rule.conditions(),
                            rule.destination.label()
                        )
                        .to_lowercase();
                        query.split_whitespace().all(|word| terms.contains(word))
                    })
                    .collect::<Vec<_>>();
                list.sort_by_key(|rule| std::cmp::Reverse(rule.priority));
                Ok(
                    json!({"count":rules.len(),"items":list.into_iter().map(rule_info).collect::<Vec<_>>()}),
                )
            }
            "save" | "toggle" | "remove" => self.save(request),
            "review" => self.review(request),
            "cancel" => {
                self.pending = None;
                Ok(json!(true))
            }
            "clear" => {
                self.clear_trial();
                Ok(json!(true))
            }
            "open" => {
                let plan = self
                    .pending
                    .take()
                    .context("Review the destination before opening.")?;
                ensure!(
                    request["confirmed"] == true
                        && request["ticket"] == self.ticket
                        && request["selection"] == self.selection,
                    "The selection changed. Review the destination again."
                );
                plan.open()?;
                Ok(json!(true))
            }
            _ => bail!("Unknown routing action."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_arguments_validate_the_whole_batch_without_selecting_a_destination() -> Result<()> {
        let mut engine = Engine::default();
        let file = std::env::current_dir()?.join("Cargo.toml");
        let mut request = json!({"op":"arguments","args":["--source=Mail","--","https://example.invalid/work?q=a&b=2",&file]});
        assert!(engine.handle(&request).is_err());
        request["requested"] = json!(true);
        let batch = engine.handle(&request)?;
        assert_eq!(batch["source"], "Mail");
        assert_eq!(batch["count"], 2);
        assert!(
            batch["input"]
                .as_str()
                .unwrap()
                .starts_with("https://example.invalid/work?q=a&b=2\r\n")
        );
        request["existing"] = json!("https://draft.invalid/");
        request["label"] = json!("Editor");
        assert!(engine.handle(&request).is_err());
        request["args"] = json!(["https://valid.invalid/", "file://remote.invalid/a"]);
        assert!(engine.handle(&request).is_err());
        request["args"] = json!(["https://valid.invalid/"]);
        assert_eq!(engine.handle(&request)?["source"], "Editor");
        assert!(engine.trial.is_none() && engine.pending.is_none() && engine.rules.is_none());
        Ok(())
    }

    #[test]
    fn mixed_handoff_is_validated_before_appending_to_a_draft() -> Result<()> {
        let mut engine = Engine::default();
        let dir = std::env::current_dir()?;
        let file = dir.join("Cargo.toml");
        let mut request =
            json!({"op":"incoming","existing":"https://example.invalid/  ","paths":[&dir,&file]});
        let combined = engine.handle(&request)?;
        assert!(
            combined
                .as_str()
                .unwrap()
                .starts_with("https://example.invalid/  \r\n")
        );
        assert_eq!(combined.as_str().unwrap().lines().count(), 3);
        request["paths"] = json!([&dir, "https://not-a-path.invalid"]);
        assert!(engine.handle(&request).is_err());
        request["paths"] = json!(vec![&file; MAX_ITEMS]);
        assert!(engine.handle(&request).is_err());
        assert!(engine.rules.is_none() && engine.pending.is_none() && engine.trial.is_none());
        Ok(())
    }

    #[test]
    fn batch_rejects_old_selections_and_does_not_pick_an_arbitrary_tie() -> Result<()> {
        let first = Rule {
            name: "Default".into(),
            scope: Scope::Web,
            ..Rule::default()
        };
        let second = Rule {
            name: "Other".into(),
            pattern: "example.test".into(),
            destination: Destination::for_app(App::Brave),
            ..Rule::default()
        };
        let mut engine = Engine {
            rules: Some(vec![first, second]),
            file: Some("unused.json".into()),
            ..Engine::default()
        };
        let mut test = json!({"op":"test","input":"https://site.test\rwrong\r\nhttps://example.test", "source":"Mail"});
        let result = engine.handle(&test)?;
        let draft =
            json!({"op":"draft","selection":result["selection"],"destination":result["choice"]});
        assert_eq!(engine.handle(&draft)?["source"], "Mail");
        test["index"] = json!(1);
        assert!(engine.handle(&test)?["invalid"].is_string());
        assert!(engine.handle(&draft).is_err());
        test["index"] = json!(2);
        let tie = engine.handle(&test)?;
        assert!(tie["choice"].is_null());
        assert_eq!(tie["picks"].as_array().unwrap().len(), 2);
        assert!(engine.pending.is_none());
        Ok(())
    }

    #[test]
    fn lexical_local_test_and_rule_draft_require_no_file_or_profile_access() -> Result<()> {
        let mut engine = Engine {
            rules: Some(vec![]),
            file: Some("unused.json".into()),
            ..Engine::default()
        };
        let result = engine.handle(&json!({"op":"test","input":r"C:\Synthetic\Idea.PDF"}))?;
        let draft = engine.handle(
            &json!({"op":"draft","selection":result["selection"],"destination":result["choice"]}),
        )?;
        assert_eq!(draft["extensions"], "pdf");
        assert_eq!(draft["pattern"], r"C:\Synthetic");
        assert!(
            engine
                .handle(&json!({"op":"test","input":"x\n".repeat(101)}))
                .is_err()
        );
        assert!(engine.trial.is_none());
        assert!(
            engine
                .handle(&json!({"op":"find","requested":false}))
                .is_err()
        );
        Ok(())
    }
}
