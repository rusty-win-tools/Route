use crate::input::Target;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
};
use url::Url;
use windows_sys::{
    Win32::{
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW},
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
            FOLDERID_System, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut ptr = null_mut();
    // SHGetKnownFolderPath gives the caller a CoTaskMem-allocated, NUL-terminated path.
    unsafe {
        if SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut ptr) < 0 {
            return None;
        }
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let path = OsString::from_wide(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr.cast());
        Some(path.into())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum App {
    Edge,
    Chrome,
    Brave,
    Notepad,
    Code,
    Paint,
}

impl App {
    pub const ALL: [Self; 6] = [
        Self::Edge,
        Self::Chrome,
        Self::Brave,
        Self::Notepad,
        Self::Code,
        Self::Paint,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Edge => "Microsoft Edge",
            Self::Chrome => "Google Chrome",
            Self::Brave => "Brave",
            Self::Notepad => "Notepad",
            Self::Code => "Visual Studio Code",
            Self::Paint => "Paint",
        }
    }

    pub fn accepts(self) -> &'static str {
        match self {
            Self::Notepad => "Local files as text",
            Self::Code => "Local files and project folders",
            Self::Paint => "PNG, JPEG, BMP, GIF and TIFF files",
            _ => "Web links and local PDFs",
        }
    }

    pub fn browser(self) -> bool {
        matches!(self, Self::Edge | Self::Chrome | Self::Brave)
    }

    pub fn accepts_target(self, target: &Target) -> bool {
        match target {
            Target::Web(_) => self.browser(),
            Target::Local(_) => self.accepts_extension(&target.extension()),
        }
    }

    pub fn accepts_extension(self, extension: &str) -> bool {
        match self {
            Self::Notepad | Self::Code => true,
            Self::Paint => matches!(
                extension,
                "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff"
            ),
            _ => extension == "pdf",
        }
    }

    fn relative_exe(self) -> &'static str {
        match self {
            Self::Edge => r"Microsoft\Edge\Application\msedge.exe",
            Self::Chrome => r"Google\Chrome\Application\chrome.exe",
            Self::Brave => r"BraveSoftware\Brave-Browser\Application\brave.exe",
            Self::Notepad => "notepad.exe",
            Self::Code => r"Microsoft VS Code\Code.exe",
            Self::Paint => "mspaint.exe",
        }
    }

    fn executable(self) -> Option<PathBuf> {
        let rel = self.relative_exe();
        if matches!(self, Self::Notepad | Self::Paint) {
            return known_folder(&FOLDERID_System)
                .map(|p| p.join(rel))
                .filter(|p| p.is_file());
        }
        let per_user = known_folder(&FOLDERID_LocalAppData).map(|p| {
            if self == Self::Code {
                p.join("Programs")
            } else {
                p
            }
        });
        [
            known_folder(&FOLDERID_ProgramFiles),
            known_folder(&FOLDERID_ProgramFilesX86),
            per_user,
        ]
        .into_iter()
        .flatten()
        .map(|root| root.join(rel))
        .find(|p| p.is_file())
    }

    fn profile_root(self) -> Option<PathBuf> {
        let sub = match self {
            Self::Edge => r"Microsoft\Edge\User Data",
            Self::Chrome => r"Google\Chrome\User Data",
            Self::Brave => r"BraveSoftware\Brave-Browser\User Data",
            _ => return None,
        };
        Some(known_folder(&FOLDERID_LocalAppData)?.join(sub))
    }
}

pub fn profile_name(name: &str) -> bool {
    name == "Default"
        || name.strip_prefix("Profile ").is_some_and(|digits| {
            (1..=8).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit())
        })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub app: App,
    pub profile: String,
}

impl Destination {
    pub fn for_app(app: App) -> Self {
        Self {
            app,
            profile: if app.browser() {
                "Default".into()
            } else {
                String::new()
            },
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.app.browser() {
            ensure!(
                profile_name(&self.profile),
                "Choose Default or a profile directory such as Profile 1."
            );
        } else {
            ensure!(
                self.profile.is_empty(),
                "This app doesn't accept browser profiles."
            );
        }
        Ok(())
    }

    pub fn label(&self) -> String {
        if self.app.browser() {
            format!("{} · {}", self.app.title(), self.profile)
        } else {
            self.app.title().into()
        }
    }
}

pub struct Installation {
    pub app: App,
    pub program: Option<PathBuf>,
    pub profiles: Vec<String>,
}

fn profile_exists(root: &Path, name: &str) -> bool {
    profile_name(name) && root.join(name).join("Preferences").is_file()
}

fn profiles(root: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| profile_exists(root, name))
        .collect();
    names.sort_by_key(|name| {
        name.strip_prefix("Profile ")
            .and_then(|p| p.parse::<u32>().ok())
    });
    names
}

pub fn discover() -> Vec<Installation> {
    App::ALL
        .into_iter()
        .map(|app| {
            let program = app.executable();
            let profiles = if program.is_some() {
                app.profile_root()
                    .map(|root| profiles(&root))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            Installation {
                app,
                program,
                profiles,
            }
        })
        .collect()
}

fn check_local(path: &str, app: App) -> Result<()> {
    let root = [path.as_bytes()[0] as u16, 58, 92, 0];
    // Allow removable, fixed and optical drives; refuse mapped network drives.
    ensure!(
        matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5),
        "Use an available local drive."
    );
    for part in Path::new(path)
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let meta = fs::symlink_metadata(part)
            .with_context(|| format!("Cannot find or access {}", part.display()))?;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Use the real local path, not a junction, cloud placeholder or symbolic link."
        );
        if part == Path::new(path) {
            ensure!(
                meta.is_file() || (app == App::Code && meta.is_dir()),
                "Only Visual Studio Code can receive a project folder. Other apps need a file."
            );
        }
    }
    Ok(())
}

fn arguments(target: &Target, destination: &Destination) -> Result<Vec<String>> {
    destination.validate()?;
    ensure!(
        destination.app.accepts_target(target),
        "{} accepts {}.",
        destination.app.title(),
        destination.app.accepts()
    );
    if destination.app.browser() {
        let url = match target {
            Target::Web(url) => url.to_string(),
            Target::Local(path) => Url::from_file_path(path)
                .map_err(|_| anyhow::anyhow!("Can't encode the PDF path."))?
                .to_string(),
        };
        Ok(vec![
            format!("--profile-directory={}", destination.profile),
            url,
        ])
    } else {
        Ok(vec![target.value().to_owned()])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub target: Target,
    pub destination: Destination,
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Plan {
    pub fn prepare(target: Target, destination: Destination) -> Result<Self> {
        let args = arguments(&target, &destination)?;
        let app = destination.app;
        if let Target::Local(path) = &target {
            check_local(path, app)?;
        }
        let program = app.executable().with_context(|| {
            format!(
                "{} wasn't found. Check Destinations for supported installations.",
                app.title()
            )
        })?;
        if app.browser() {
            ensure!(
                app.profile_root()
                    .is_some_and(|p| profile_exists(&p, &destination.profile)),
                "Couldn't verify {}. Open the desired profile in the browser first, then use Find on Destinations.",
                destination.label()
            );
        }
        Ok(Self {
            target,
            destination,
            program,
            args,
        })
    }

    pub fn open(self) -> Result<()> {
        let current = Self::prepare(self.target.clone(), self.destination.clone())?;
        ensure!(
            current == self,
            "The destination changed. Review the route again."
        );
        Command::new(&self.program)
            .current_dir(self.program.parent().context("Missing program folder.")?)
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Could not start {}", self.destination.label()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructs_only_separate_arguments_for_known_destinations() {
        let mut edge = Destination::for_app(App::Edge);
        edge.profile = "Profile 2".into();
        let target = Target::parse("https://site.test/item?a=one&b=two").unwrap();
        assert_eq!(
            arguments(&target, &edge).unwrap(),
            ["--profile-directory=Profile 2", target.value()]
        );
        assert!(arguments(&target, &Destination::for_app(App::Code)).is_err());
        let file = Target::parse(r"C:\Project & notes\name #1.pdf").unwrap();
        assert_eq!(
            arguments(&file, &edge).unwrap()[1],
            "file:///C:/Project%20&%20notes/name%20%231.pdf"
        );
        assert_eq!(
            arguments(&file, &Destination::for_app(App::Notepad)).unwrap(),
            [file.value()]
        );
        assert!(arguments(&Target::parse(r"C:\notes\app.html").unwrap(), &edge).is_err());
        for malicious in [
            "",
            r"..\Default",
            "--incognito",
            "Profile 2 -x",
            r"Profile 1\other",
        ] {
            edge.profile = malicious.into();
            assert!(arguments(&target, &edge).is_err());
        }
    }

    #[test]
    fn finds_only_initialized_standard_profile_directories() {
        let root = PathBuf::from(format!(".route-profiles-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for name in [
            "Profile 10",
            "Profile 2",
            "Default",
            "Guest Profile",
            "Profile 3",
        ] {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            if name != "Profile 3" {
                fs::write(dir.join("Preferences"), []).unwrap();
            }
        }
        let found = profiles(&root);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(found, ["Default", "Profile 2", "Profile 10"]);
    }
}
