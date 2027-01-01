<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Route: Choose browser profiles and apps by context"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Route</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Route/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Route/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Route/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Route/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#use-it">Use it</a> &middot; <a href="#local-data-and-build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Route/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Route is a local, review-first picker for Windows. Test which browser profile or desktop app should receive a URL, project folder or file. Testing never opens anything.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Route/releases/latest/download/Route-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Route/releases/latest/download/Route-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Route/releases/latest/download/Route-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Route/releases/latest/download/Route-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Route** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Route.exe`. Keep `rusty-route-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Route.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Route-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Route/releases/latest/download/SHA256SUMS.txt) from the same release.

## Use it

1. On **Destinations**, choose **Find apps & profiles**. This checks conventional executable locations and looks for initialized `Default` and `Profile N` folders. It checks for a `Preferences` file without reading it. To identify a profile, look at the last component of **Profile path** on `edge://version`, `chrome://version` or `brave://version` in that profile.
2. In **Picker**, paste HTTP(S) links or absolute drive paths, one per line, or pick/drop files and folders. A batch can contain up to 100 inputs. Enter an optional **Source** label and choose **Test**. Use **Previous** and **Next** to inspect a batch.
3. Select a destination. **Rule from this** proposes an exact host or the local folder and final file extension, plus the supplied source. Review the conditions and give it a name. Alternatively, use **Rules → New rule** to start empty.
4. Inspect **Why this route?** to see matches and exclusions. Click a row to edit it. Highest numeric priority wins (0–999); equal-priority matches with the same destination agree. If top destinations differ, no winner is selected. Choose one for this request, change priorities or disable a rule. **Other** overrides a result without saving it.
5. **Review open** verifies the input, installation and profile. Inspect the executable and each separate argument. **Open once** rechecks and starts the application directly. It doesn't run a command string, change defaults or automatically advance through a batch.

## Rule semantics

- Conditions within a rule are ANDed. Source is an optional, exact case-insensitive label, not a verified process identity. A missing label doesn't match a source-specific rule.
- **Exact domain** ignores port, path and scheme. **Domain + subdomains** includes the domain itself and actual dot-delimited subdomains, not lookalike suffixes. Domains are URL-normalized, including internationalized names. There's no wildcard or public-suffix policy.
- **Exact URL** compares the normalized URL including query and fragment. **URL path tree** matches the same origin and a case-sensitive path on segment boundaries, ignoring query and fragment. `/team` includes `/team/tasks`, not `/teams`; `/team/` doesn't include `/team`. **Any web link** can be used for a low-priority fallback.
- **Local project / file type** uses a drive folder and its descendants, ignoring case. Use comma-separated final extensions such as `txt, md` or `.pdf`. Blank folder or file types remove that constraint. Matching is lexical: you can test hypothetical or missing paths without accessing them. Only review checks existence and file-vs-folder type. A dotted directory can match an extension rule; only VS Code can receive a folder.

## Integration

Launch a **new** Route session with arguments from a trusted caller, a shortcut or a tool's external-open action. PowerShell examples from the extracted directory:

```powershell
.\Route.exe --source "Mail" "https://example.org/work?q=a&b=2"
.\Route.exe --source=Editor "C:\Work\Read me.md" "C:\Work"
```

`--source <label>` or `--source=<label>` applies to every input. `--` ends options. Pass one input per argument; don't splice untrusted values into a shell command. **There is no automatic source detection.** Copy, paste, drag-and-drop and normal Windows file arguments do not reliably convey the originating application. Use a caller that supplies a fixed label or enter it yourself. Route doesn't intercept clicks, register a protocol or install a background service.

Argument launches open a separate picker even if Route is already running. Each window works with a snapshot of the rules. Choose **Reload rules** after changes elsewhere; saving an outdated snapshot is blocked rather than overwriting newer rules.

**Shortcuts:** Ctrl+L focuses input, Ctrl+O picks files, Ctrl+Enter tests, Ctrl+N starts a rule, Ctrl+S saves the rule editor, Ctrl+F filters Rules, Ctrl+B toggles the sidebar. Esc cancels a dialog.

## Supported destinations and limits

| Application | Inputs |
| --- | --- |
| Edge, Chrome, Brave (stable) | HTTP(S) or a local PDF as a file URL; passes `--profile-directory=…` and the URL separately |
| Visual Studio Code | One local file or folder |
| Notepad | One local file as text |
| Paint | PNG, JPEG, BMP, GIF or TIFF file |

Route checks standard Program Files, Program Files (x86) and per-user Local AppData installs, including `Programs` for VS Code. Paint and Notepad require the Windows system-directory executables. Browsers must have initialized profiles in their usual Local AppData `User Data` directory. If missing, open the desired profile in a supported installation first and run **Find** again. Custom locations, redirected profile roots, arbitrary executables, additional flags and shell templates are unsupported.

Use only trusted apps, workspaces, files and websites. Route checks known locations, not executable signatures. A successful request means the process started, not that a particular document loaded. Browser policies, existing sessions and app settings can override profile or viewer behavior. Only use a profile after verifying it; routing is not access control. Local opening rejects network and device paths, alternate streams, relative paths, traversal, and reparse points including junctions and many cloud placeholders. Use a real local copy. Web inputs reject credentials, non-HTTP schemes and raw whitespace. Use percent encoding where needed.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Route.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyRoute.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Route.exe` in the build output. Keep `rusty-route-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Local data and build

Rules are stored as versioned JSON in `%LOCALAPPDATA%\Rusty\Route.WinUI\rules.json` (500 rules / 2 MiB maximum). Appearance and lock files are kept alongside. The picker doesn't record input history. **Saved rules can contain private locations and URL parameters in plain text.** Avoid saving secrets. Route doesn't visit the websites in your rules; a destination you open may do so. Optional update checks contact GitHub. Back up the rules file with Route closed. If loading fails, editing is locked to prevent overwriting it; repair or move it aside and reload.

Build from source on Windows with stable Rust, the MSVC toolchain and Windows SDK, including the resource compiler. The shared UI source is vendored in `ui`; no browser extension or service is required.

```powershell
cargo test --locked
.\release.ps1
```

The release script also accepts `-Architecture x64` or `-Architecture arm64` with the matching Rust target and MSVC libraries installed. Tests use synthetic inputs and isolated local fixtures, not real profiles or launches.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
