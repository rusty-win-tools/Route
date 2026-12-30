use anyhow::{Context, Result, ensure};
use std::{ffi::OsString, path::Path};
use url::{Host, Url};

pub const MAX_ITEMS: usize = 100;

pub fn unsafe_text(text: &str) -> bool {
    text.chars().any(|ch| {
        ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}

pub fn source_label(value: &str) -> Result<String> {
    let value = value.trim();
    ensure!(
        value.chars().count() <= 80
            && !unsafe_text(value)
            && !value.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']),
        "Source must be a short app label, not a path or command."
    );
    Ok(value.to_owned())
}

pub fn arguments(args: impl IntoIterator<Item = OsString>) -> Result<(String, String)> {
    let mut lines = Vec::new();
    let mut source = None;
    let mut positional = false;
    let mut args = args.into_iter().map(|arg| {
        arg.into_string()
            .map_err(|_| anyhow::anyhow!("An argument isn't valid Unicode."))
    });
    while let Some(arg) = args.next() {
        let arg = arg?;
        if !positional && arg == "--" {
            positional = true;
        } else if !positional && (arg == "--source" || arg.starts_with("--source=")) {
            ensure!(source.is_none(), "Give --source only once.");
            let value = match arg.strip_prefix("--source=") {
                Some(label) => label.to_owned(),
                None => args
                    .next()
                    .context("Expected an app label after --source.")??,
            };
            let label = source_label(&value)?;
            ensure!(
                !label.is_empty() && !label.starts_with('-'),
                "Expected a source label."
            );
            source = Some(label);
        } else {
            ensure!(
                positional || !arg.starts_with('-'),
                "Only --source <app> and -- are supported."
            );
            ensure!(!unsafe_text(&arg), "One URL or path per argument, please.");
            ensure!(
                lines.len() < MAX_ITEMS,
                "Limit each batch to {MAX_ITEMS} inputs."
            );
            lines.push(arg);
        }
    }
    Ok((lines.join("\n"), source.unwrap_or_default()))
}

pub fn domain(value: &str) -> Result<String> {
    let value = value.strip_suffix('.').unwrap_or(value);
    ensure!(
        !value.is_empty()
            && !value.contains(['/', '\\', '?', '#', '@', '%', '*'])
            && !unsafe_text(value)
            && !value.chars().any(char::is_whitespace),
        "Enter a host without a scheme, port, wildcard or path."
    );
    let host = Host::parse(value).context("Expected a domain or IP address, without a port.")?;
    if let Host::Domain(name) = &host {
        ensure!(
            name.len() <= 253
                && name.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part
                            .bytes()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
                }),
            "Invalid host name."
        );
    }
    Ok(host.to_string())
}

pub fn web_url(value: &str) -> Result<Url> {
    let (scheme, rest) = value
        .split_once("://")
        .context("Use an absolute http:// or https:// URL.")?;
    ensure!(
        value.len() <= 8192
            && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !rest.starts_with('/')
            && !value.chars().any(char::is_whitespace)
            && !unsafe_text(value)
            && !value.contains(['\\', '"'])
            && !rest
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .contains('@'),
        "Use a full HTTP(S) URL without credentials, spaces or backslashes."
    );
    let mut url = Url::parse(value).context("Invalid web URL.")?;
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Credentials aren't allowed."
    );
    let name = url.host_str().context("The URL needs a host.")?;
    let canonical = domain(name)?;
    if name != canonical {
        url.set_host(Some(&canonical))?;
    }
    Ok(url)
}

pub fn local_path(value: &str) -> Result<String> {
    let value = value.replace('/', "\\");
    let bytes = value.as_bytes();
    ensure!(
        (3..=8192).contains(&bytes.len())
            && bytes[0].is_ascii_alphabetic()
            && bytes[1..3] == *b":\\"
            && !unsafe_text(&value)
            && !value[3..].contains([':', '"', '|', '*', '?', '<', '>']),
        r"Use a local drive path such as C:\Projects\readme.txt. No network, device or relative paths."
    );
    let mut normalized = format!("{}:\\", (bytes[0] as char).to_ascii_uppercase());
    for part in value[3..].split('\\').filter(|p| !p.is_empty()) {
        let base = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let device = matches!(
            base.as_str(),
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        ) || base
            .strip_prefix("COM")
            .or_else(|| base.strip_prefix("LPT"))
            .is_some_and(|s| {
                matches!(
                    s,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
        ensure!(
            !device && !part.ends_with([' ', '.']),
            "Remove device names, . or .. segments and trailing dots or spaces."
        );
        if !normalized.ends_with('\\') {
            normalized.push('\\');
        }
        normalized.push_str(part);
    }
    Ok(normalized)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Web(Url),
    Local(String),
}

impl Target {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let text = text
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(text);
        if text.as_bytes().get(1) == Some(&b':') {
            local_path(text).map(Self::Local)
        } else {
            web_url(text).map(Self::Web)
        }
    }

    pub fn value(&self) -> &str {
        match self {
            Self::Web(url) => url.as_str(),
            Self::Local(path) => path,
        }
    }

    pub fn extension(&self) -> String {
        match self {
            Self::Local(path) => Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase(),
            Self::Web(_) => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_arguments_without_command_parsing() {
        let input = [
            "--source",
            "Mail.exe",
            "https://host/a?b=1&c=2",
            r"C:\A & B\My file.txt",
        ];
        let (lines, label) = arguments(input.map(OsString::from)).unwrap();
        assert_eq!(label, "Mail.exe");
        assert_eq!(lines.lines().collect::<Vec<_>>(), input[2..]);
        for invalid in [
            vec!["--open"],
            vec!["--source"],
            vec!["--source=a", "--source=b"],
            vec!["a\nb"],
        ] {
            assert!(arguments(invalid.into_iter().map(OsString::from)).is_err());
        }
    }

    #[test]
    fn canonicalizes_web_hosts_and_drive_paths() {
        assert_eq!(
            web_url("HTTPS://ExAmple.org.:443/A").unwrap().as_str(),
            "https://example.org/A"
        );
        assert_eq!(domain("Bücher.example").unwrap(), "xn--bcher-kva.example");
        assert_eq!(
            Target::parse(r#""d:/Projects\\read me.PDF""#)
                .unwrap()
                .value(),
            r"D:\Projects\read me.PDF"
        );
        assert_eq!(local_path("c:/").unwrap(), "C:\\");
    }

    #[test]
    fn rejects_ambiguous_or_executable_inputs() {
        for text in [
            "--a",
            "file:///C:/a",
            "javascript:alert(1)",
            "mailto:someone@host",
            "https://safe.org@other.org",
            "http:///host",
            "https://safe.org\\@other",
            "https://example.org/\u{202e}exe",
            "http://e\nx",
            r"C:relative",
            r"\\server\path",
            r"\\?\C:\folder",
            r"C:\foo:bar",
            r"C:\foo\..\bar",
            r"C:\nul.txt",
            r"C:\LPT2",
            r"C:\folder.\file",
        ] {
            assert!(Target::parse(text).is_err(), "accepted {text}");
        }
        for host in [
            "example.org:90",
            "*.test",
            "host/path",
            "host?u",
            "host..test",
        ] {
            assert!(domain(host).is_err());
        }
    }
}
