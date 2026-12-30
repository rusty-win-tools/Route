use crate::{
    input::{self, Target},
    launch::{App, Destination},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::BTreeSet, fs, io, path::Path};
use url::{Host, Url};

const LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Scope {
    Host,
    Site,
    Url,
    Prefix,
    Web,
    Local,
}

impl Scope {
    pub const ALL: [Self; 6] = [
        Self::Host,
        Self::Site,
        Self::Url,
        Self::Prefix,
        Self::Web,
        Self::Local,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Host => "Exact domain",
            Self::Site => "Domain + subdomains",
            Self::Url => "Exact URL",
            Self::Prefix => "URL path tree",
            Self::Web => "Any web link",
            Self::Local => "Local project / file type",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    pub priority: u16,
    pub source: String,
    pub scope: Scope,
    pub pattern: String,
    pub extensions: String,
    pub destination: Destination,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            priority: 50,
            source: String::new(),
            scope: Scope::Host,
            pattern: String::new(),
            extensions: String::new(),
            destination: Destination::for_app(App::Edge),
        }
    }
}

fn extensions(text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    let mut items = BTreeSet::new();
    for part in text.split(',') {
        let part = part.trim().strip_prefix('.').unwrap_or(part.trim());
        ensure!(
            (1..=32).contains(&part.len())
                && part
                    .bytes()
                    .all(|v| v.is_ascii_alphanumeric() || b"+_-".contains(&v)),
            "Use comma-separated final extensions, e.g. txt, md, rs."
        );
        items.insert(part.to_ascii_lowercase());
    }
    ensure!(items.len() <= 32, "Use up to 32 file types per rule.");
    Ok(items.into_iter().collect::<Vec<_>>().join(", "))
}

fn under(value: &str, prefix: &str, separator: char) -> bool {
    value.strip_prefix(prefix).is_some_and(|rest| {
        rest.is_empty() || prefix.ends_with(separator) || rest.starts_with(separator)
    })
}

impl Rule {
    pub fn from_target(target: &Target, source: &str, destination: Destination) -> Self {
        let mut rule = Self {
            source: source.to_owned(),
            destination,
            ..Self::default()
        };
        match target {
            Target::Web(url) => rule.pattern = url.host_str().unwrap_or_default().into(),
            Target::Local(path) => {
                rule.scope = Scope::Local;
                rule.extensions = target.extension();
                rule.pattern = if rule.extensions.is_empty() {
                    path.clone()
                } else {
                    Path::new(path)
                        .parent()
                        .and_then(|p| p.to_str())
                        .unwrap_or_default()
                        .to_owned()
                };
            }
        }
        rule
    }

    pub fn normalized(mut self) -> Result<Self> {
        self.name = self.name.trim().to_owned();
        ensure!(
            !self.name.is_empty()
                && self.name.chars().count() <= 80
                && !input::unsafe_text(&self.name),
            "Give the rule a name of up to 80 characters."
        );
        self.source = input::source_label(&self.source)?;
        ensure!(self.priority <= 999, "Priority must be in 0–999.");
        self.destination.profile = self.destination.profile.trim().to_owned();
        self.destination.validate()?;
        let pattern = self.pattern.trim();
        self.pattern = match self.scope {
            Scope::Web => String::new(),
            Scope::Host | Scope::Site => input::domain(pattern)?,
            Scope::Url | Scope::Prefix => {
                let url = input::web_url(pattern)?;
                if self.scope == Scope::Prefix {
                    ensure!(
                        url.query().is_none() && url.fragment().is_none(),
                        "Use a URL without a query or fragment for a path tree."
                    );
                }
                url.into()
            }
            Scope::Local if pattern.is_empty() => String::new(),
            Scope::Local => input::local_path(pattern)?,
        };
        let app = self.destination.app;
        if self.scope == Scope::Local {
            self.extensions = extensions(&self.extensions)?;
            ensure!(
                self.extensions
                    .split(", ")
                    .all(|ext| app.accepts_extension(ext)),
                "{} accepts {}. Set matching file types or choose another app.",
                app.title(),
                app.accepts()
            );
        } else {
            self.extensions.clear();
            ensure!(app.browser(), "A web rule needs a browser profile.");
        }
        Ok(self)
    }

    pub fn conditions(&self) -> String {
        let mut text = match self.scope {
            Scope::Web => self.scope.title().into(),
            Scope::Local => {
                let mut text = if self.pattern.is_empty() {
                    "Any local path".into()
                } else {
                    self.pattern.clone()
                };
                if !self.extensions.is_empty() {
                    text.push_str(&format!(" · types: {}", self.extensions));
                }
                text
            }
            _ => format!("{}: {}", self.scope.title(), self.pattern),
        };
        if !self.source.is_empty() {
            text.push_str(&format!(" · from {}", self.source));
        }
        text
    }

    fn evaluate(&self, target: &Target, source: &str) -> Result<(), String> {
        if !self.enabled {
            return Err("Rule disabled".into());
        }
        if !self.source.is_empty() && self.source.to_lowercase() != source.to_lowercase() {
            return Err(format!("Requires source {}", self.source));
        }
        let matched = match (target, self.scope) {
            (Target::Local(path), Scope::Local) => {
                if !self.pattern.is_empty()
                    && !under(&path.to_lowercase(), &self.pattern.to_lowercase(), '\\')
                {
                    return Err(format!("Outside {}", self.pattern));
                }
                if !self.extensions.is_empty()
                    && !self
                        .extensions
                        .split(", ")
                        .any(|ext| ext == target.extension())
                {
                    return Err(format!("File type must be {}", self.extensions));
                }
                true
            }
            (Target::Local(_), _) => return Err("Requires a web link".into()),
            (Target::Web(_), Scope::Local) => return Err("Requires a local path".into()),
            (Target::Web(_), Scope::Web) => true,
            (Target::Web(url), Scope::Host | Scope::Site) => {
                let host = url.host_str().unwrap_or_default();
                host == self.pattern
                    || (self.scope == Scope::Site
                        && url.domain().is_some()
                        && matches!(Host::parse(&self.pattern), Ok(Host::Domain(_)))
                        && host
                            .strip_suffix(&self.pattern)
                            .is_some_and(|prefix| prefix.ends_with('.')))
            }
            (Target::Web(url), Scope::Url) => url.as_str() == self.pattern,
            (Target::Web(url), Scope::Prefix) => Url::parse(&self.pattern).is_ok_and(|prefix| {
                url.origin() == prefix.origin() && under(url.path(), prefix.path(), '/')
            }),
        };
        if matched {
            Ok(())
        } else {
            Err(format!("Requires {}", self.conditions()))
        }
    }
}

pub struct Outcome {
    pub index: usize,
    pub matched: bool,
    pub reason: String,
}

pub struct Decision {
    pub picks: Vec<Destination>,
    pub outcomes: Vec<Outcome>,
}

impl Decision {
    pub fn test(rules: &[Rule], target: &Target, source: &str) -> Self {
        let mut outcomes: Vec<_> = rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let result = rule.evaluate(target, source);
                Outcome {
                    index,
                    matched: result.is_ok(),
                    reason: result.err().unwrap_or_else(|| rule.conditions()),
                }
            })
            .collect();
        outcomes.sort_by_key(|o| Reverse((o.matched, rules[o.index].priority)));
        let mut picks = Vec::new();
        if let Some(first) = outcomes.first().filter(|o| o.matched) {
            let priority = rules[first.index].priority;
            for o in outcomes
                .iter()
                .take_while(|o| o.matched && rules[o.index].priority == priority)
            {
                let destination = &rules[o.index].destination;
                if !picks.contains(destination) {
                    picks.push(destination.clone());
                }
            }
        }
        Self { outcomes, picks }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u8,
    rules: Vec<Rule>,
}

fn validated(file: File) -> Result<Vec<Rule>> {
    ensure!(
        file.version == 1,
        "Unsupported rules version {}.",
        file.version
    );
    ensure!(file.rules.len() <= 500, "The rule limit is 500.");
    let mut names = BTreeSet::new();
    file.rules
        .into_iter()
        .enumerate()
        .map(|(i, rule)| {
            let rule = rule
                .normalized()
                .with_context(|| format!("Rule {}", i + 1))?;
            ensure!(
                names.insert(rule.name.to_lowercase()),
                "Choose a unique rule name."
            );
            Ok(rule)
        })
        .collect()
}

pub fn load(path: &Path) -> Result<Vec<Rule>> {
    match fs::metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
        Ok(info) => ensure!(info.len() <= LIMIT, "Rules file exceeds 2 MiB."),
    }
    validated(serde_json::from_slice(&fs::read(path)?)?)
}

pub fn save(path: &Path, expected: &[Rule], rules: Vec<Rule>) -> Result<Vec<Rule>> {
    let rules = validated(File { version: 1, rules })?;
    let file = File { version: 1, rules };
    let bytes = serde_json::to_vec_pretty(&file)?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "Rules file would exceed 2 MiB."
    );
    // Argument launches have their own windows. Never overwrite a newer set of rules.
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_added_extension("lock"))?;
    guard
        .try_lock()
        .context("Another window is saving. Try again.")?;
    ensure!(
        load(path)? == expected,
        "Rules have changed in another window. Cancel, choose Reload rules, then reapply your edit."
    );
    pulse_ui::save(path, bytes)?;
    Ok(file.rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(scope: Scope, pattern: &str) -> Rule {
        let mut rule = Rule {
            name: "route".into(),
            pattern: pattern.into(),
            scope,
            ..Rule::default()
        };
        if scope == Scope::Local {
            rule.destination = Destination::for_app(App::Notepad);
        }
        rule.normalized().unwrap()
    }

    fn matches(rule: &Rule, target: &str) -> bool {
        rule.evaluate(&Target::parse(target).unwrap(), "").is_ok()
    }

    #[test]
    fn web_rules_use_host_and_path_boundaries() {
        let domain = rule(Scope::Site, "Example.ORG");
        assert!(matches(&domain, "https://x.example.org/path"));
        assert!(matches(&domain, "http://example.org:80"));
        assert!(!matches(&domain, "https://notexample.org"));
        assert!(!matches(&domain, "https://example.org.invalid"));
        assert!(!matches(
            &rule(Scope::Host, "example.org"),
            "https://x.example.org"
        ));
        let prefix = rule(Scope::Prefix, "https://example.org/work");
        assert!(matches(
            &prefix,
            "https://example.org/work/reports?q=x#today"
        ));
        for input in [
            "https://example.org/working",
            "https://example.org/work/../other",
            "http://example.org/work",
            "https://example.org:8443/work",
        ] {
            assert!(!matches(&prefix, input));
        }
        let exact = rule(Scope::Url, "https://EXAMPLE.org/work?x=2");
        assert!(matches(&exact, "https://example.org/work?x=2"));
        assert!(!matches(&exact, "https://example.org/work?x=1"));
    }

    #[test]
    fn combines_source_project_and_extensions() {
        let mut local = rule(Scope::Local, r"c:\Work\Tools");
        local.extensions = ".RS, txt, .rs".into();
        local.source = "Editor.exe".into();
        let local = local.normalized().unwrap();
        let correct = Target::parse(r"C:\work\tools\src\lib.RS").unwrap();
        assert!(local.evaluate(&correct, "editor.EXE").is_ok());
        assert!(local.evaluate(&correct, "").is_err());
        for wrong in [
            r"C:\work\toolset\lib.rs",
            r"C:\work\tools\lib.rs.bak",
            r"D:\work\tools\a.txt",
        ] {
            assert!(
                local
                    .evaluate(&Target::parse(wrong).unwrap(), "Editor.exe")
                    .is_err()
            );
        }
        assert!(matches(&rule(Scope::Local, r"C:\"), r"C:\A"));
    }

    #[test]
    fn ties_require_a_choice_only_when_destinations_differ() {
        let target = Target::parse("https://intranet/work").unwrap();
        let mut rules = vec![rule(Scope::Web, ""), rule(Scope::Host, "intranet")];
        assert_eq!(Decision::test(&rules, &target, "").picks.len(), 1);
        rules[1].destination.profile = "Profile 2".into();
        assert_eq!(Decision::test(&rules, &target, "").picks.len(), 2);
        rules[1].priority += 1;
        let decision = Decision::test(&rules, &target, "");
        assert_eq!(decision.picks, [rules[1].destination.clone()]);
        assert_eq!(decision.outcomes[0].index, 1);
        rules[1].enabled = false;
        assert_eq!(
            Decision::test(&rules, &target, "").picks,
            [rules[0].destination.clone()]
        );
        rules[0].enabled = false;
        assert!(Decision::test(&rules, &target, "").picks.is_empty());
    }

    #[test]
    fn rules_roundtrip_and_a_failed_update_leaves_the_previous_file() {
        let path = std::path::PathBuf::from(format!(".route-{}-test.json", std::process::id()));
        assert!(!path.exists());
        let list = vec![rule(Scope::Host, "work.example")];
        save(&path, &[], list.clone()).unwrap();
        let mut invalid = list.clone();
        invalid[0].destination.profile = "--flag".into();
        assert!(save(&path, &list, invalid).is_err());
        let loaded = load(&path).unwrap();
        fs::write(&path, br#"{"version":2,"rules":[]}"#).unwrap();
        let unsupported = load(&path);
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_added_extension("lock")).unwrap();
        assert_eq!(loaded, list);
        assert!(unsupported.is_err());
    }

    #[test]
    fn separate_picker_windows_cannot_discard_newer_rules() {
        let path =
            std::path::PathBuf::from(format!(".route-{}-concurrent.json", std::process::id()));
        assert!(!path.exists());
        let original = save(&path, &[], vec![rule(Scope::Host, "old.test")]).unwrap();
        let newer = save(&path, &original, vec![rule(Scope::Host, "new.test")]).unwrap();
        let stale = save(&path, &original, vec![]);
        let loaded = load(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_added_extension("lock")).unwrap();
        assert!(stale.is_err());
        assert_eq!(loaded, newer);
    }
}
