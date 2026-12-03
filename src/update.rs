//! Updates from the source repository: a release is a `vX.Y.Z` tag, and every copy
//! of Keyward fetches it, compiles it on this Mac and replaces itself.
use std::{
    ffi::OsString,
    fs::File,
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

pub(crate) const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const SCRIPT: &str = "scripts/install-macos.sh";
/// How the build script announces what it is doing.
const STEP_MARK: &str = "==> ";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) version: [u64; 3],
    pub(crate) tag: String,
    /// The commit the tag pointed to when it was found; nothing else gets built.
    pub(crate) commit: String,
}

impl Release {
    pub(crate) fn name(&self) -> &str {
        self.tag.trim_start_matches('v')
    }

    pub(crate) fn is_newer(&self) -> bool {
        version(CURRENT).is_some_and(|current| self.version > current)
    }
}

/// `1.2.3`, and nothing else: pre-releases are not offered.
fn version(text: &str) -> Option<[u64; 3]> {
    let mut parts = text.split('.').map(|part| {
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    });
    let found = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(found)
}

/// The highest release in the output of `git ls-remote --tags`.
fn latest(listing: &str) -> Option<Release> {
    let mut best: Option<Release> = None;
    for line in listing.lines() {
        let Some((commit, name)) = line.split_once('\t') else {
            continue;
        };
        let Some(name) = name.strip_prefix("refs/tags/") else {
            continue;
        };
        // An annotated tag is listed twice; the `^{}` line carries its commit.
        let (tag, peeled) = match name.strip_suffix("^{}") {
            Some(tag) => (tag, true),
            None => (name, false),
        };
        let Some(number) = tag.strip_prefix('v').and_then(version) else {
            continue;
        };
        let newer = best.as_ref().is_none_or(|best| number > best.version);
        let same = best.as_ref().is_some_and(|best| best.tag == tag);
        if newer || same && peeled {
            best = Some(Release {
                version: number,
                tag: tag.to_owned(),
                commit: commit.to_owned(),
            });
        }
    }
    best
}

/// A development build can be pointed at a repository of its own.
fn dev_override(name: &str) -> Option<OsString> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os(name))
        .flatten()
}

pub(crate) fn repository() -> String {
    dev_override("KEYWARD_DEV_UPDATE_REPO")
        .and_then(|value| value.into_string().ok())
        .unwrap_or_else(|| REPOSITORY.to_owned())
}

/// Whether releases are looked up without being asked. Development builds only do
/// it against a repository of their own.
pub(crate) fn checks_by_itself() -> bool {
    !cfg!(debug_assertions) || dev_override("KEYWARD_DEV_UPDATE_REPO").is_some()
}

pub(crate) fn release_page(release: &Release) -> String {
    format!("{REPOSITORY}/releases/tag/{}", release.tag)
}

/// The bundle a running executable belongs to.
fn bundle_of(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.ends_with("Contents/MacOS") && bundle.extension()? == "app").then(|| bundle.to_owned())
}

/// The app an update replaces: this one, or the usual place for a loose binary.
/// `None` for a development build that was not told what to replace.
pub(crate) fn destination() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return dev_override("KEYWARD_DEV_UPDATE_DEST").map(PathBuf::from);
    }
    Some(
        std::env::current_exe()
            .ok()
            .and_then(|path| bundle_of(&path))
            .unwrap_or_else(|| "/Applications/Keyward.app".into()),
    )
}

/// Where the source is checked out and compiled. `scripts/install.sh` uses the same
/// place, so the first update does not start from nothing.
pub(crate) fn workspace_dir() -> Option<PathBuf> {
    dev_override("KEYWARD_DEV_UPDATE_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::cache_dir().map(|cache| cache.join("Keyward")))
}

/// An app started from Finder gets a bare `PATH`, without Rust or Homebrew.
fn search_path() -> OsString {
    let mut places: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        places.push(home.join(".cargo/bin"));
    }
    places.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    if let Some(path) = std::env::var_os("PATH") {
        places.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(places).unwrap_or_default()
}

fn tool(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env("PATH", search_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        // Gives up on a connection that stalls instead of waiting forever.
        .env("GIT_HTTP_LOW_SPEED_LIMIT", "1000")
        .env("GIT_HTTP_LOW_SPEED_TIME", "30")
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null());
    command
}

fn succeeds(program: &str, arguments: &[&str]) -> bool {
    tool(program)
        .args(arguments)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Without the command line tools `git` only opens an installer dialog.
fn require_git() -> Result<(), String> {
    if succeeds("/usr/bin/xcode-select", &["--print-path"]) {
        Ok(())
    } else {
        Err("Faltan las herramientas de Xcode. Instálalas con «xcode-select --install».".into())
    }
}

/// Everything a build needs, checked before spending minutes on it.
pub(crate) fn preflight() -> Result<(), String> {
    require_git()?;
    if !succeeds("cargo", &["--version"]) {
        return Err("No se encontró Rust. Instálalo desde https://rustup.rs.".into());
    }
    if !succeeds("/usr/bin/xcrun", &["--sdk", "macosx", "metal", "--version"]) {
        return Err("Falta el compilador de Metal. Instala Xcode y ejecuta \
             «xcodebuild -downloadComponent MetalToolchain»."
            .into());
    }
    Ok(())
}

/// The newest release of a repository, whether or not it is newer than this one.
pub(crate) fn find(repository: &str) -> Result<Option<Release>, String> {
    require_git()?;
    let output = tool("git")
        .args(["ls-remote", "--tags", "--", repository])
        .output()
        .map_err(|error| format!("No se pudo ejecutar git: {error}"))?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "No se pudo consultar el repositorio: {}",
            reason.trim().lines().last().unwrap_or("git falló")
        ));
    }
    Ok(latest(&String::from_utf8_lossy(&output.stdout)))
}

pub(crate) enum Progress {
    Step(String),
    Line(String),
    Finished(Result<(), String>),
}

#[derive(Default)]
struct Control {
    cancelled: bool,
    /// Leader of the process group now running.
    running: Option<u32>,
}

/// A build under way. Dropping it stops whatever it is running.
#[derive(Default)]
pub(crate) struct Job(Arc<Mutex<Control>>);

impl Job {
    pub(crate) fn cancel(&self) {
        let Ok(mut control) = self.0.lock() else {
            return;
        };
        control.cancelled = true;
        if let Some(leader) = control.running.take() {
            // The whole group: cargo and the compilers it started.
            let _ = Command::new("/bin/kill")
                .args(["-TERM", &format!("-{leader}")])
                .stderr(Stdio::null())
                .status();
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(crate) struct Plan {
    pub(crate) repository: String,
    pub(crate) release: Release,
    /// Holds the checkout, the compiled artifacts and the log.
    pub(crate) directory: PathBuf,
    pub(crate) destination: PathBuf,
}

impl Plan {
    pub(crate) fn log(&self) -> PathBuf {
        self.directory.join("update.log")
    }

    /// Builds and installs on a thread of its own, reporting as it goes.
    pub(crate) fn start(
        self,
        check_tools: bool,
        report: impl Fn(Progress) + Send + 'static,
    ) -> Job {
        let job = Job::default();
        let control = job.0.clone();
        std::thread::spawn(move || {
            let result = self.run(check_tools, &control, &report);
            report(Progress::Finished(result));
        });
        job
    }

    fn run(
        &self,
        check_tools: bool,
        control: &Mutex<Control>,
        report: &impl Fn(Progress),
    ) -> Result<(), String> {
        report(Progress::Step("Comprobando herramientas".into()));
        if check_tools {
            preflight()?;
        }
        let source = self.directory.join("source");
        std::fs::create_dir_all(&source)
            .map_err(|error| format!("No se pudo crear {}: {error}", source.display()))?;
        let mut log = File::create(self.log())
            .map_err(|error| format!("No se pudo escribir el registro: {error}"))?;
        let mut step = |command: &mut Command| {
            command.current_dir(&source);
            stream(command, control, &mut log, report)
        };
        let git = |arguments: &[&str]| {
            let mut command = tool("git");
            command.args(arguments);
            command
        };

        report(Progress::Step(format!("Descargando {}", self.release.tag)));
        if !source.join(".git").exists() {
            step(&mut git(&["init", "--quiet"]))?;
        }
        let reference = format!("refs/tags/{}", self.release.tag);
        step(&mut git(&[
            "fetch",
            "--depth",
            "1",
            "--no-tags",
            "--force",
            "--",
            &self.repository,
            &reference,
        ]))?;
        step(&mut git(&[
            "checkout",
            "--quiet",
            "--force",
            "--detach",
            "FETCH_HEAD",
        ]))?;
        // Ignored files stay, so the compiled dependencies are reused.
        step(&mut git(&["clean", "--quiet", "--force", "-d"]))?;
        let head = git(&["rev-parse", "HEAD"])
            .current_dir(&source)
            .output()
            .map_err(|error| format!("No se pudo ejecutar git: {error}"))?;
        if String::from_utf8_lossy(&head.stdout).trim() != self.release.commit {
            return Err(format!(
                "La etiqueta {} cambió desde que se encontró. Vuelve a buscar.",
                self.release.tag
            ));
        }

        let mut build = tool("/bin/sh");
        build.arg(SCRIPT).env("KEYWARD_APP_DEST", &self.destination);
        step(&mut build)
    }
}

/// Runs one command in its own process group, passing on every line it prints.
fn stream(
    command: &mut Command,
    control: &Mutex<Control>,
    log: &mut File,
    report: &impl Fn(Progress),
) -> Result<(), String> {
    let cancelled = || "Actualización cancelada.".to_owned();
    let failed = |error: std::io::Error| format!("No se pudo ejecutar la compilación: {error}");
    let (reader, writer) = std::io::pipe().map_err(failed)?;
    command
        .stdout(writer.try_clone().map_err(failed)?)
        .stderr(writer)
        .process_group(0);
    let mut child = {
        let mut control = control.lock().map_err(|_| cancelled())?;
        if control.cancelled {
            return Err(cancelled());
        }
        let child = command.spawn().map_err(failed)?;
        control.running = Some(child.id());
        child
    };
    // The command still holds the writing end; reading would never finish.
    command.stdout(Stdio::null()).stderr(Stdio::null());

    let mut reader = BufReader::new(reader);
    let mut bytes = Vec::new();
    let mut last = String::new();
    while reader.read_until(b'\n', &mut bytes).map_err(failed)? > 0 {
        let line = String::from_utf8_lossy(&bytes).trim_end().to_owned();
        bytes.clear();
        let _ = writeln!(log, "{line}");
        if let Some(step) = line.strip_prefix(STEP_MARK) {
            report(Progress::Step(step.to_owned()));
        } else if !line.trim().is_empty() {
            last.clone_from(&line);
            report(Progress::Line(line));
        }
    }
    let status = child.wait().map_err(failed)?;
    let mut control = control.lock().map_err(|_| cancelled())?;
    control.running = None;
    if control.cancelled {
        Err(cancelled())
    } else if status.success() {
        Ok(())
    } else if last.is_empty() {
        Err(format!("Un paso terminó con error ({status})."))
    } else {
        Err(last.trim().to_owned())
    }
}

/// Opens the replaced app once this process is gone.
pub(crate) fn relaunch(app: &Path) -> std::io::Result<()> {
    Command::new("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open -n "$1""#,
        ])
        .arg(std::process::id().to_string())
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::*;

    #[test]
    fn the_highest_release_tag_wins() {
        let listing = "aaa\trefs/tags/v0.9.0\n\
                       bbb\trefs/tags/v0.10.0\n\
                       ccc\trefs/tags/v0.10.0^{}\n\
                       ddd\trefs/tags/v0.2.0\n\
                       eee\trefs/tags/v1.0.0-rc1\n\
                       fff\trefs/tags/nightly\n\
                       ggg\trefs/heads/v9.0.0\n";
        let release = latest(listing).unwrap();
        assert_eq!(release.tag, "v0.10.0");
        assert_eq!(release.commit, "ccc");
        assert_eq!(release.name(), "0.10.0");
        assert_eq!(latest("aaa\trefs/tags/other\n"), None);
        for invalid in ["1.2", "1.2.3.4", "1.2.x", "+1.2.3", ""] {
            assert_eq!(version(invalid), None, "{invalid}");
        }
        assert!(version(CURRENT).is_some());
    }

    #[test]
    fn only_a_bundled_executable_has_a_bundle() {
        assert_eq!(
            bundle_of(Path::new("/Apps/Keyward.app/Contents/MacOS/keyward")),
            Some("/Apps/Keyward.app".into())
        );
        assert_eq!(bundle_of(Path::new("/repo/target/debug/keyward")), None);
    }

    fn git(directory: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(arguments)
            .current_dir(directory)
            .status()
            .unwrap();
        assert!(status.success(), "git {arguments:?}");
    }

    /// A repository whose build script is the one given, tagged `v9.0.0`.
    fn repository_with(script: &str) -> tempfile::TempDir {
        let origin = tempfile::tempdir().unwrap();
        std::fs::create_dir(origin.path().join("scripts")).unwrap();
        std::fs::write(origin.path().join(SCRIPT), script).unwrap();
        git(origin.path(), &["init", "--quiet"]);
        git(origin.path(), &["add", "."]);
        git(origin.path(), &["commit", "--quiet", "-m", "release"]);
        git(origin.path(), &["tag", "-a", "v9.0.0", "-m", "v9.0.0"]);
        origin
    }

    fn plan(origin: &Path, work: &Path) -> Plan {
        let repository = origin.display().to_string();
        let release = find(&repository).unwrap().unwrap();
        assert!(release.is_newer());
        Plan {
            repository,
            release,
            directory: work.join("cache"),
            destination: work.join("Keyward.app"),
        }
    }

    fn finish(events: &mpsc::Receiver<Progress>) -> (Result<(), String>, Vec<String>) {
        let mut seen = Vec::new();
        loop {
            match events.recv_timeout(Duration::from_secs(30)).unwrap() {
                Progress::Step(step) => seen.push(format!("# {step}")),
                Progress::Line(line) => seen.push(line),
                Progress::Finished(result) => return (result, seen),
            }
        }
    }

    fn start(plan: Plan) -> (Job, mpsc::Receiver<Progress>) {
        let (sender, events) = mpsc::channel();
        let job = plan.start(false, move |progress| {
            let _ = sender.send(progress);
        });
        (job, events)
    }

    #[test]
    fn a_release_is_fetched_and_its_script_installs_it() {
        let origin = repository_with(
            "echo '==> Instalando'\necho hecho\necho nuevo > \"$KEYWARD_APP_DEST\"\n",
        );
        let work = tempfile::tempdir().unwrap();
        // Twice: the second time the checkout is already there.
        for _ in 0..2 {
            let (_job, events) = start(plan(origin.path(), work.path()));
            let (result, seen) = finish(&events);
            assert_eq!(result, Ok(()), "{seen:?}");
            assert!(seen.contains(&"# Instalando".to_owned()));
            assert!(seen.contains(&"hecho".to_owned()));
        }
        let installed = std::fs::read_to_string(work.path().join("Keyward.app")).unwrap();
        assert_eq!(installed, "nuevo\n");
    }

    #[test]
    fn a_moved_tag_is_not_built() {
        let origin = repository_with("echo no\n");
        let work = tempfile::tempdir().unwrap();
        let mut plan = plan(origin.path(), work.path());
        plan.release.commit = "0".repeat(40);
        let (_job, events) = start(plan);
        let (result, seen) = finish(&events);
        assert!(result.unwrap_err().contains("cambió"));
        assert!(!seen.contains(&"no".to_owned()));
    }

    #[test]
    fn a_failing_script_explains_itself_and_cancelling_stops_it() {
        let origin = repository_with("echo 'sin espacio' >&2\nexit 3\n");
        let work = tempfile::tempdir().unwrap();
        let (_job, events) = start(plan(origin.path(), work.path()));
        assert_eq!(finish(&events).0, Err("sin espacio".to_owned()));

        let origin = repository_with("echo empezando\nsleep 60\necho tarde\n");
        let (job, events) = start(plan(origin.path(), work.path()));
        while !matches!(
            events.recv_timeout(Duration::from_secs(30)).unwrap(),
            Progress::Line(line) if line == "empezando"
        ) {}
        job.cancel();
        let (result, seen) = finish(&events);
        assert_eq!(result, Err("Actualización cancelada.".to_owned()));
        assert!(!seen.contains(&"tarde".to_owned()));
    }
}
