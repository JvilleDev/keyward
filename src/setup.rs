//! Installing and uninstalling on Windows. The setup is the app itself under another
//! name: run as `Keyward-Setup-x86_64.exe`, it installs a copy of itself for the
//! user, without administrator rights, so that it can later update itself.
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crate::update;

pub(crate) const PROGRAM: &str = "keyward.exe";
/// What the install shows as it goes.
pub(crate) const STEPS: [&str; 3] = [
    "Copiar Keyward",
    "Crear los accesos directos",
    "Registrar la desinstalación",
];
const LICENSES: [(&str, &str); 4] = [
    ("LICENSE.txt", include_str!("../LICENSE")),
    (
        "GPUI-APACHE-2.0.txt",
        include_str!("../licenses/GPUI-APACHE-2.0.txt"),
    ),
    ("INTER-OFL.txt", include_str!("../licenses/INTER-OFL.txt")),
    (
        "SIMPLE-ICONS.txt",
        include_str!("../licenses/SIMPLE-ICONS.txt"),
    ),
];
const LICENSE_FOLDER: &str = "licenses";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Task {
    Install,
    Uninstall,
}

#[derive(PartialEq, Eq, Debug)]
pub(crate) struct Request {
    pub(crate) task: Task,
    /// No window: for `scripts/install.ps1` and for CI.
    pub(crate) quiet: bool,
    pub(crate) desktop: bool,
    pub(crate) folder: Option<PathBuf>,
}

/// Whether this run is the setup, and what it was asked to do.
pub(crate) fn request(program: &Path, arguments: &[OsString]) -> Option<Request> {
    let has = |flag: &str| arguments.iter().any(|argument| argument == flag);
    let named_setup = program
        .file_stem()
        .is_some_and(|name| name.to_string_lossy().to_lowercase().contains("setup"));
    let task = if has("--uninstall") {
        Task::Uninstall
    } else if has("--install") || named_setup {
        Task::Install
    } else {
        return None;
    };
    Some(Request {
        task,
        quiet: has("--quiet"),
        desktop: has("--desktop"),
        folder: arguments
            .iter()
            .position(|argument| argument == "--dir")
            .and_then(|at| arguments.get(at + 1))
            .map(PathBuf::from),
    })
}

/// Where a development build pretends to install, to try the window out.
fn dev_folder() -> Option<PathBuf> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("KEYWARD_DEV_SETUP"))
        .flatten()
        .map(PathBuf::from)
}

/// The setup only means something on Windows.
pub(crate) fn available() -> bool {
    cfg!(windows) || dev_folder().is_some()
}

/// Where this run installs to, or uninstalls from.
pub(crate) fn folder(request: &Request) -> Result<PathBuf, String> {
    if let Some(folder) = dev_folder().or_else(|| request.folder.clone()) {
        return Ok(folder);
    }
    match request.task {
        Task::Install => os::installed_folder()
            .or_else(|| dirs::data_local_dir().map(|data| data.join("Programs").join("Keyward")))
            .ok_or_else(|| "No se pudo saber dónde instalar.".into()),
        Task::Uninstall => std::env::current_exe()
            .ok()
            .and_then(|program| program.parent().map(Path::to_owned))
            .ok_or_else(|| "No se pudo saber qué desinstalar.".into()),
    }
}

/// A folder the user picked gets one of its own inside, unless it already is one.
pub(crate) fn within(chosen: PathBuf) -> PathBuf {
    let own = chosen
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("keyward"));
    if own { chosen } else { chosen.join("Keyward") }
}

pub(crate) struct Install {
    /// The program to install: the setup itself.
    pub(crate) source: PathBuf,
    pub(crate) folder: PathBuf,
    pub(crate) desktop: bool,
}

impl Install {
    /// `step` is told which of `STEPS` is starting.
    pub(crate) fn run(&self, step: impl Fn(usize)) -> Result<(), String> {
        let program = self.folder.join(PROGRAM);
        step(0);
        // A Keyward that is open keeps running: its program is moved aside.
        update::swap(&self.source, &program)?;
        write_licenses(&self.folder)
            .map_err(|error| format!("No se pudieron copiar las licencias: {error}"))?;
        step(1);
        os::create_shortcuts(&program, self.desktop)?;
        step(2);
        os::register(&self.folder)
    }
}

fn write_licenses(folder: &Path) -> std::io::Result<()> {
    let licenses = folder.join(LICENSE_FOLDER);
    fs::create_dir_all(&licenses)?;
    for (name, text) in LICENSES {
        fs::write(licenses.join(name), text)?;
    }
    Ok(())
}

/// Removes what an install put there and nothing else: the folder may be one the
/// user chose. Hosts and identities live elsewhere and stay.
pub(crate) fn uninstall(folder: &Path) -> Result<(), String> {
    if os::installed_folder().is_some_and(|installed| installed != folder) {
        return Err("Esta no es la copia instalada de Keyward.".into());
    }
    os::remove_shortcuts();
    let licenses = folder.join(LICENSE_FOLDER);
    for (name, _) in LICENSES {
        let _ = fs::remove_file(licenses.join(name));
    }
    // Only succeeds once empty.
    let _ = fs::remove_dir(licenses);
    os::unregister()?;
    // A running program cannot delete itself.
    os::remove_when_gone(folder)
}

/// Keeps the version Windows lists up to date after the app updates itself.
pub(crate) fn refresh_registration() {
    let here = std::env::current_exe()
        .ok()
        .and_then(|program| program.parent().map(Path::to_owned));
    if let Some(installed) = os::installed_folder()
        && Some(&installed) == here.as_ref()
    {
        let _ = os::register(&installed);
    }
}

#[cfg(windows)]
mod os {
    use std::{
        fs, io,
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    use super::PROGRAM;
    use crate::update;

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Keyward";
    const SHORTCUT: &str = "Keyward.lnk";

    pub(super) fn installed_folder() -> Option<PathBuf> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(KEY)
            .ok()?
            .get_value::<String, _>("InstallLocation")
            .ok()
            .map(PathBuf::from)
    }

    /// The entry in "Installed apps", which also remembers where Keyward is.
    pub(super) fn register(folder: &Path) -> Result<(), String> {
        let program = folder.join(PROGRAM);
        let write = || -> io::Result<()> {
            let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
            let uninstall = format!("\"{}\" --uninstall", program.display());
            key.set_value("DisplayName", &"Keyward")?;
            key.set_value("DisplayVersion", &update::CURRENT)?;
            key.set_value("Publisher", &"JvilleDev")?;
            key.set_value("URLInfoAbout", &env!("CARGO_PKG_REPOSITORY"))?;
            key.set_value("InstallLocation", &folder.as_os_str())?;
            key.set_value("DisplayIcon", &program.as_os_str())?;
            key.set_value("UninstallString", &uninstall)?;
            key.set_value("QuietUninstallString", &format!("{uninstall} --quiet"))?;
            let size = fs::metadata(&program).map_or(0, |found| found.len() / 1024);
            key.set_value("EstimatedSize", &(size as u32))?;
            key.set_value("NoModify", &1u32)?;
            key.set_value("NoRepair", &1u32)
        };
        write().map_err(|error| format!("No se pudo registrar la instalación: {error}"))
    }

    pub(super) fn unregister() -> Result<(), String> {
        match RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(KEY) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(format!("No se pudo quitar el registro: {error}"))
            }
            _ => Ok(()),
        }
    }

    fn start_menu() -> Option<PathBuf> {
        dirs::config_dir().map(|data| {
            data.join(r"Microsoft\Windows\Start Menu\Programs")
                .join(SHORTCUT)
        })
    }

    fn desktop() -> Option<PathBuf> {
        dirs::desktop_dir().map(|desktop| desktop.join(SHORTCUT))
    }

    /// Paths reach the script through the environment, never inside its text.
    fn powershell(script: &str) -> Command {
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut command = update::quiet(Command::new(
            PathBuf::from(system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        ));
        command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        command
    }

    fn create_shortcut(link: &Path, program: &Path) -> Result<(), String> {
        let output = powershell(
            "$ErrorActionPreference = 'Stop'; \
             $link = (New-Object -ComObject WScript.Shell).CreateShortcut($env:KEYWARD_LINK); \
             $link.TargetPath = $env:KEYWARD_TARGET; \
             $link.WorkingDirectory = Split-Path -LiteralPath $env:KEYWARD_TARGET; \
             $link.Save()",
        )
        .env("KEYWARD_LINK", link)
        .env("KEYWARD_TARGET", program)
        .output()
        .map_err(|error| format!("No se pudo crear el acceso directo: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "No se pudo crear el acceso directo: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }

    pub(super) fn create_shortcuts(program: &Path, on_desktop: bool) -> Result<(), String> {
        let menu = start_menu().ok_or("No se encontró el menú Inicio.")?;
        create_shortcut(&menu, program)?;
        if on_desktop {
            let link = desktop().ok_or("No se encontró el escritorio.")?;
            create_shortcut(&link, program)?;
        }
        Ok(())
    }

    pub(super) fn remove_shortcuts() {
        for link in [start_menu(), desktop()].into_iter().flatten() {
            let _ = fs::remove_file(link);
        }
    }

    pub(super) fn remove_when_gone(folder: &Path) -> Result<(), String> {
        powershell(
            "Wait-Process -Id $env:KEYWARD_PID -ErrorAction SilentlyContinue; \
             foreach ($try in 1..60) { \
                 Remove-Item -LiteralPath $env:KEYWARD_TARGET -Force -ErrorAction SilentlyContinue; \
                 if (-not (Test-Path -LiteralPath $env:KEYWARD_TARGET)) { break }; \
                 Start-Sleep -Milliseconds 500 \
             }; \
             Get-ChildItem -LiteralPath $env:KEYWARD_FOLDER -Filter 'keyward.exe.*' | \
                 Remove-Item -Force -ErrorAction SilentlyContinue; \
             if (-not (Get-ChildItem -LiteralPath $env:KEYWARD_FOLDER -Force)) { \
                 Remove-Item -LiteralPath $env:KEYWARD_FOLDER \
             }",
        )
        // Its working directory would otherwise keep the folder in use.
        .current_dir(std::env::temp_dir())
        .env("KEYWARD_PID", std::process::id().to_string())
        .env("KEYWARD_TARGET", folder.join(PROGRAM))
        .env("KEYWARD_FOLDER", folder)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("No se pudo borrar el programa: {error}"))
    }
}

/// Elsewhere there is nothing to register: a development build only shows the window.
#[cfg(not(windows))]
mod os {
    use std::path::{Path, PathBuf};

    pub(super) fn installed_folder() -> Option<PathBuf> {
        None
    }

    pub(super) fn register(_: &Path) -> Result<(), String> {
        Ok(())
    }

    pub(super) fn unregister() -> Result<(), String> {
        Ok(())
    }

    pub(super) fn create_shortcuts(_: &Path, _: bool) -> Result<(), String> {
        Ok(())
    }

    pub(super) fn remove_shortcuts() {}

    pub(super) fn remove_when_gone(_: &Path) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(program: &str, arguments: &[&str]) -> Option<Request> {
        let arguments: Vec<OsString> = arguments.iter().map(Into::into).collect();
        request(Path::new(program), &arguments)
    }

    #[test]
    fn the_setup_is_recognised_by_its_name_or_its_arguments() {
        for name in ["Keyward-Setup-x86_64.exe", "Keyward-Setup-x86_64 (1).exe"] {
            assert_eq!(asked(name, &[]).unwrap().task, Task::Install, "{name}");
        }
        for name in ["keyward.exe", "Keyward-windows-x86_64.exe"] {
            assert_eq!(asked(name, &[]), None, "{name}");
        }
        let silent = asked("keyward.exe", &["--install", "--quiet", "--dir", "there"]).unwrap();
        assert!(silent.quiet && !silent.desktop);
        assert_eq!(silent.folder, Some("there".into()));
        let removal = asked("keyward.exe", &["--uninstall"]).unwrap();
        assert_eq!(removal.task, Task::Uninstall);
    }

    #[test]
    fn a_chosen_folder_gets_one_of_its_own() {
        assert_eq!(within("apps".into()), Path::new("apps").join("Keyward"));
        assert_eq!(within("apps/keyward".into()), Path::new("apps/keyward"));
    }

    // On Windows this would write to the real registry; CI runs the setup instead.
    #[cfg(not(windows))]
    #[test]
    fn installing_and_uninstalling_leaves_foreign_files_alone() {
        let work = tempfile::tempdir().unwrap();
        let source = work.path().join("setup");
        fs::write(&source, "programa").unwrap();
        let folder = work.path().join("Keyward");
        let install = Install {
            source,
            folder: folder.clone(),
            desktop: false,
        };
        install.run(|_| {}).unwrap();
        assert_eq!(
            fs::read_to_string(folder.join(PROGRAM)).unwrap(),
            "programa"
        );
        assert!(folder.join("licenses/LICENSE.txt").exists());
        fs::write(folder.join("licenses/ajeno.txt"), "").unwrap();
        uninstall(&folder).unwrap();
        assert!(!folder.join("licenses/LICENSE.txt").exists());
        assert!(folder.join("licenses/ajeno.txt").exists());
    }
}
