//! Updates from the repository's releases: every copy of Keyward downloads the build
//! published for its system, checks it and replaces itself.
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use ring::digest;

pub(crate) const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// What each release publishes for this system, next to its `.sha256`.
const ASSET: &str = if cfg!(windows) {
    "Keyward-windows-x86_64.exe"
} else if cfg!(target_arch = "aarch64") {
    "Keyward-macos-arm64.zip"
} else {
    "Keyward-macos-x86_64.zip"
};
const CANCELLED: &str = "Actualización cancelada.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) version: [u64; 3],
    pub(crate) tag: String,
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

/// What an update replaces: this bundle on macOS (or the usual place for a loose
/// binary), this executable elsewhere. `None` for a development build that was not
/// told what to replace.
pub(crate) fn destination() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return dev_override("KEYWARD_DEV_UPDATE_DEST").map(PathBuf::from);
    }
    let executable = std::env::current_exe().ok();
    if cfg!(target_os = "macos") {
        Some(
            executable
                .and_then(|path| bundle_of(&path))
                .unwrap_or_else(|| "/Applications/Keyward.app".into()),
        )
    } else {
        executable
    }
}

/// Where downloads are unpacked.
pub(crate) fn workspace_dir() -> Option<PathBuf> {
    dev_override("KEYWARD_DEV_UPDATE_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::cache_dir().map(|cache| cache.join("Keyward")))
}

/// A program that ships with the system, never one found on the `PATH`.
fn system_tool(name: &str) -> Command {
    let path = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
            .join("System32")
            .join(format!("{name}.exe"))
    } else {
        Path::new("/usr/bin").join(name)
    };
    quiet(Command::new(path))
}

/// Keeps a tool from reading the terminal or opening a console window of its own.
pub(crate) fn quiet(mut command: Command) -> Command {
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    command
}

fn curl(url: &str) -> Command {
    let mut command = system_tool("curl");
    // `--disable` comes first: the user's `.curlrc` must not change what is printed.
    command.args([
        "--disable",
        "--silent",
        "--show-error",
        "--connect-timeout",
        "20",
    ]);
    if url.starts_with("https://") {
        command.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    command
}

fn reason(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(|| output.status.to_string(), str::to_owned)
}

/// What `releases/latest` answered: it redirects to the tag of the latest release,
/// or to the list of releases when there is none.
fn released(status: &str, redirect: &str) -> Result<Option<Release>, String> {
    if status == "404" {
        return Err("No se encontró el repositorio de las versiones.".into());
    }
    if status.starts_with('3') {
        if let Some((_, tag)) = redirect.split_once("/releases/tag/") {
            let number = tag.strip_prefix('v').and_then(version);
            return Ok(number.map(|version| Release {
                version,
                tag: tag.to_owned(),
            }));
        }
        if redirect.ends_with("/releases") {
            return Ok(None);
        }
    }
    Err(format!(
        "El repositorio respondió algo inesperado (código {status})."
    ))
}

/// The latest release of a repository, whether or not it is newer than this one.
pub(crate) fn find(repository: &str) -> Result<Option<Release>, String> {
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let output = curl(repository)
        .args(["--head", "--max-time", "30", "--output", nowhere])
        .args(["--write-out", "%{http_code} %{redirect_url}"])
        .arg(format!("{repository}/releases/latest"))
        .output()
        .map_err(|error| format!("No se pudo ejecutar curl: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "No se pudo consultar el repositorio: {}",
            reason(&output)
        ));
    }
    let answer = String::from_utf8_lossy(&output.stdout);
    let answer = answer.trim();
    let (status, redirect) = answer.split_once(' ').unwrap_or((answer, ""));
    released(status, redirect)
}

pub(crate) enum Progress {
    Step(String),
    Line(String),
    Finished(Result<(), String>),
}

/// An update under way. Dropping it stops it, unless it is already replacing the app.
#[derive(Default)]
pub(crate) struct Job(Arc<AtomicBool>);

impl Job {
    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn check(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::SeqCst) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

/// Runs a tool to its end, or kills it when the update is cancelled. Only for tools
/// that print little: their output is read once they are done.
fn run(
    command: &mut Command,
    cancelled: &AtomicBool,
    mut meanwhile: impl FnMut(),
) -> Result<Output, String> {
    let failed = |error: io::Error| format!("No se pudo ejecutar un paso: {error}");
    check(cancelled)?;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    while child.try_wait().map_err(failed)?.is_none() {
        if let Err(message) = check(cancelled) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(message);
        }
        meanwhile();
        std::thread::sleep(Duration::from_millis(100));
    }
    let output = child.wait_with_output().map_err(failed)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(reason(&output))
    }
}

fn download(
    url: &str,
    to: &Path,
    cancelled: &AtomicBool,
    report: &impl Fn(Progress),
) -> Result<(), String> {
    let mut command = curl(url);
    command
        .args(["--fail", "--location", "--max-redirs", "5"])
        // Gives up on a connection that stalls instead of waiting forever.
        .args(["--speed-limit", "1000", "--speed-time", "30", "--output"])
        .arg(to)
        .arg(url);
    let mut seen = 0;
    run(&mut command, cancelled, || {
        let size = fs::metadata(to).map_or(0, |found| found.len());
        if size != seen {
            seen = size;
            report(Progress::Line(format!(
                "{:.1} MB descargados",
                size as f64 / 1_000_000.
            )));
        }
    })
    .map(drop)
    .map_err(|error| {
        if error == CANCELLED {
            error
        } else {
            format!("No se pudo descargar la versión: {error}")
        }
    })
}

fn sha256(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        context.update(&buffer[..read]);
    }
    Ok(context
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Compares a download with the sum published next to it (`<hex>  <name>`).
fn verify_sum(file: &Path, sum: &Path) -> Result<(), String> {
    let unreadable = |error: io::Error| format!("No se pudo leer la descarga: {error}");
    let published = fs::read_to_string(sum).map_err(unreadable)?;
    let expected = published.split_whitespace().next().unwrap_or_default();
    if sha256(file)
        .map_err(unreadable)?
        .eq_ignore_ascii_case(expected)
    {
        Ok(())
    } else {
        Err("La descarga no coincide con su suma de verificación. No se instaló nada.".into())
    }
}

/// The program inside what a release unpacks to.
fn executable(app: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        app.join("Contents/MacOS/keyward")
    } else {
        app.to_owned()
    }
}

/// The app a download holds: on macOS a zipped bundle, elsewhere the program itself.
fn unpack(download: &Path, into: &Path, cancelled: &AtomicBool) -> Result<PathBuf, String> {
    if !cfg!(target_os = "macos") {
        return Ok(download.to_owned());
    }
    fs::create_dir_all(into).map_err(|error| format!("No se pudo descomprimir: {error}"))?;
    let mut command = system_tool("ditto");
    command.args(["-x", "-k"]).arg(download).arg(into);
    run(&mut command, cancelled, || {})?;
    let app = into.join("Keyward.app");
    if app.exists() {
        Ok(app)
    } else {
        Err("La descarga no contiene Keyward.app.".into())
    }
}

/// An intact build of the release it claims to be, before it replaces anything.
fn verify_app(app: &Path, release: &Release, cancelled: &AtomicBool) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let mut signature = system_tool("codesign");
        signature.args(["--verify", "--deep", "--strict"]).arg(app);
        run(&mut signature, cancelled, || {})
            .map_err(|error| format!("La app descargada está dañada: {error}"))?;
    }
    let mut ask = quiet(Command::new(executable(app)));
    ask.arg("--version");
    let output = run(&mut ask, cancelled, || {})
        .map_err(|error| format!("La app descargada no arranca: {error}"))?;
    let found = String::from_utf8_lossy(&output.stdout);
    if found.trim() == release.name() {
        Ok(())
    } else {
        Err(format!(
            "La descarga dice ser la versión «{}» y no la {}.",
            found.trim(),
            release.name()
        ))
    }
}

/// `path` with something appended to its name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn remove(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Puts `new` where `destination` is. The old one is moved aside rather than
/// overwritten: Windows allows renaming a running program, not deleting it.
pub(crate) fn swap(new: &Path, destination: &Path) -> Result<(), String> {
    let failed = |error: String| format!("No se pudo reemplazar la app: {error}");
    let staged = beside(destination, ".new");
    let old = beside(destination, &format!(".{}.old", std::process::id()));
    for leftover in [&staged, &old] {
        if leftover.exists() {
            remove(leftover).map_err(|error| failed(error.to_string()))?;
        }
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| failed(error.to_string()))?;
    }
    if new.is_dir() {
        // `ditto` keeps what the signature depends on.
        let mut copy = system_tool("ditto");
        copy.arg(new).arg(&staged);
        run(&mut copy, &AtomicBool::new(false), || {}).map_err(failed)?;
    } else {
        fs::copy(new, &staged).map_err(|error| failed(error.to_string()))?;
    }
    let existed = destination.exists();
    if existed {
        fs::rename(destination, &old).map_err(|error| failed(error.to_string()))?;
    }
    if let Err(error) = fs::rename(&staged, destination) {
        if existed {
            let _ = fs::rename(&old, destination);
        }
        return Err(failed(error.to_string()));
    }
    if existed {
        // A running program stays until the next start.
        let _ = remove(&old);
    }
    Ok(())
}

/// The apps that earlier updates moved aside.
fn leftovers(destination: &Path) -> Vec<PathBuf> {
    let (Some(parent), Some(name)) = (destination.parent(), destination.file_name()) else {
        return Vec::new();
    };
    let prefix = format!("{}.", name.to_string_lossy());
    fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(".old"))
                .is_some_and(|id| id.parse::<u32>().is_ok())
        })
        .map(|entry| entry.path())
        .collect()
}

/// Removes, without holding up the start, what earlier updates left behind.
pub(crate) fn clean_up() {
    std::thread::spawn(|| {
        if let Some(destination) = destination() {
            for leftover in leftovers(&destination) {
                let _ = remove(&leftover);
            }
        }
        if !cfg!(debug_assertions) {
            crate::setup::refresh_registration();
        }
        // Version 0.2 compiled every release here, over a gigabyte of it.
        if !cfg!(debug_assertions)
            && let Some(directory) = workspace_dir()
        {
            let _ = fs::remove_dir_all(directory.join("source"));
            let _ = fs::remove_file(directory.join("update.log"));
        }
    });
}

pub(crate) struct Plan {
    pub(crate) repository: String,
    pub(crate) release: Release,
    /// Holds the download while it is checked.
    pub(crate) directory: PathBuf,
    pub(crate) destination: PathBuf,
}

impl Plan {
    /// Downloads and installs on a thread of its own, reporting as it goes.
    pub(crate) fn start(self, report: impl Fn(Progress) + Send + 'static) -> Job {
        let job = Job::default();
        let cancelled = job.0.clone();
        std::thread::spawn(move || {
            let work = self.directory.join("download");
            let result = self.run(&work, &cancelled, &report);
            let _ = fs::remove_dir_all(work);
            report(Progress::Finished(result));
        });
        job
    }

    fn run(
        &self,
        work: &Path,
        cancelled: &AtomicBool,
        report: &impl Fn(Progress),
    ) -> Result<(), String> {
        // macOS runs a freshly downloaded app from a read-only copy of itself.
        if self
            .destination
            .components()
            .any(|part| part.as_os_str() == "AppTranslocation")
        {
            return Err("Mueve Keyward a Aplicaciones, vuelve a abrirla y reintenta.".into());
        }
        let _ = fs::remove_dir_all(work);
        fs::create_dir_all(work)
            .map_err(|error| format!("No se pudo crear {}: {error}", work.display()))?;
        report(Progress::Step(format!(
            "Descargando Keyward {}",
            self.release.name()
        )));
        let url = format!(
            "{}/releases/download/{}/{ASSET}",
            self.repository, self.release.tag
        );
        let archive = work.join(ASSET);
        let sum = work.join(format!("{ASSET}.sha256"));
        download(&format!("{url}.sha256"), &sum, cancelled, &|_| {})?;
        download(&url, &archive, cancelled, report)?;
        report(Progress::Step("Verificando la descarga".into()));
        verify_sum(&archive, &sum)?;
        let app = unpack(&archive, &work.join("unpacked"), cancelled)?;
        verify_app(&app, &self.release, cancelled)?;
        check(cancelled)?;
        report(Progress::Step("Instalando".into()));
        swap(&app, &self.destination)
    }
}

/// Opens the replaced app. On macOS only once this process is gone.
pub(crate) fn relaunch(app: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let mut command = quiet(Command::new("/bin/sh"));
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command
            .args([
                "-c",
                r#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open -n "$1""#,
            ])
            .arg(std::process::id().to_string())
            .arg(app)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
    }
    #[cfg(not(unix))]
    {
        Command::new(app).spawn().map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::mpsc,
    };

    use super::*;

    enum Reply {
        Redirect(&'static str),
        Body(Vec<u8>),
        /// Promises more than it ever sends.
        Stall,
    }

    /// A stand-in for the repository, and its address.
    fn serve(routes: Vec<(String, Reply)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let routes: Arc<HashMap<_, _>> = Arc::new(routes.into_iter().collect());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let routes = routes.clone();
                std::thread::spawn(move || answer(stream, &routes));
            }
        });
        address
    }

    fn answer(mut stream: std::net::TcpStream, routes: &HashMap<String, Reply>) -> Option<()> {
        let mut lines = BufReader::new(stream.try_clone().ok()?).lines();
        let request = lines.next()?.ok()?;
        while !lines.next()?.ok()?.is_empty() {}
        let mut words = request.split(' ');
        let (method, path) = (words.next()?, words.next()?);
        let head = |status: &str, length: usize, extra: &str| {
            format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{extra}Connection: close\r\n\r\n"
            )
        };
        match routes.get(path) {
            Some(Reply::Redirect(to)) => stream
                .write_all(head("302 Found", 0, &format!("Location: {to}\r\n")).as_bytes())
                .ok()?,
            Some(Reply::Body(body)) => {
                stream
                    .write_all(head("200 OK", body.len(), "").as_bytes())
                    .ok()?;
                if method != "HEAD" {
                    stream.write_all(body).ok()?;
                }
            }
            Some(Reply::Stall) => {
                stream
                    .write_all(head("200 OK", 1_000_000, "").as_bytes())
                    .ok()?;
                stream.write_all(&[0; 4096]).ok()?;
                std::thread::sleep(Duration::from_secs(60));
            }
            None => stream
                .write_all(head("404 Not Found", 0, "").as_bytes())
                .ok()?,
        }
        Some(())
    }

    fn release() -> Release {
        Release {
            version: [9, 0, 0],
            tag: "v9.0.0".into(),
        }
    }

    /// The two files a release publishes, with the sum given or the right one.
    fn published(archive: Vec<u8>, sum: Option<&str>) -> Vec<(String, Reply)> {
        let sum = sum.map(str::to_owned).unwrap_or_else(|| {
            digest::digest(&digest::SHA256, &archive)
                .as_ref()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        });
        let path = format!("/releases/download/v9.0.0/{ASSET}");
        vec![
            (
                format!("{path}.sha256"),
                Reply::Body(format!("{sum}  {ASSET}\n").into_bytes()),
            ),
            (path, Reply::Body(archive)),
        ]
    }

    fn start(repository: String, work: &Path) -> (Job, mpsc::Receiver<Progress>) {
        let (sender, events) = mpsc::channel();
        let job = Plan {
            repository,
            release: release(),
            directory: work.join("cache"),
            destination: work.join("installed"),
        }
        .start(move |progress| {
            let _ = sender.send(progress);
        });
        (job, events)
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

    #[test]
    fn the_latest_release_is_read_from_the_redirect() {
        let found = released("302", "https://host/a/b/releases/tag/v0.10.0").unwrap();
        assert_eq!(found.unwrap().name(), "0.10.0");
        assert_eq!(released("302", "https://host/a/b/releases"), Ok(None));
        assert_eq!(
            released("302", "https://host/a/b/releases/tag/nightly"),
            Ok(None)
        );
        assert!(released("301", "https://host/a/renamed/releases/latest").is_err());
        assert!(released("200", "").is_err());
        for invalid in ["1.2", "1.2.3.4", "1.2.x", "+1.2.3", ""] {
            assert_eq!(version(invalid), None, "{invalid}");
        }
        assert!(version(CURRENT).is_some());
    }

    #[test]
    fn a_repository_is_asked_for_its_latest_release() {
        let repository = serve(vec![(
            "/releases/latest".into(),
            Reply::Redirect("/releases/tag/v9.0.0"),
        )]);
        assert_eq!(find(&repository), Ok(Some(release())));
        assert!(release().is_newer());
        let empty = serve(vec![(
            "/releases/latest".into(),
            Reply::Redirect("/releases"),
        )]);
        assert_eq!(find(&empty), Ok(None));
        assert!(find(&serve(Vec::new())).is_err());
    }

    #[test]
    fn a_download_that_does_not_match_its_sum_installs_nothing() {
        let repository = serve(published(b"alterado".to_vec(), Some(&"0".repeat(64))));
        let work = tempfile::tempdir().unwrap();
        let (_job, events) = start(repository, work.path());
        assert!(finish(&events).0.unwrap_err().contains("no coincide"));
        assert!(!work.path().join("installed").exists());
        assert!(!work.path().join("cache/download").exists());
    }

    #[test]
    fn a_missing_build_is_explained_and_a_download_can_be_cancelled() {
        let work = tempfile::tempdir().unwrap();
        let (_job, events) = start(serve(Vec::new()), work.path());
        assert!(finish(&events).0.unwrap_err().contains("404"));

        let mut routes = published(Vec::new(), None);
        routes[1].1 = Reply::Stall;
        let (job, events) = start(serve(routes), work.path());
        while !matches!(
            events.recv_timeout(Duration::from_secs(30)).unwrap(),
            Progress::Line(_)
        ) {}
        job.cancel();
        assert_eq!(finish(&events).0, Err(CANCELLED.to_owned()));
    }

    #[test]
    fn swapping_replaces_what_was_there_and_leaves_nothing_behind() {
        let work = tempfile::tempdir().unwrap();
        let (new, installed) = (work.path().join("new"), work.path().join("installed"));
        for content in ["uno", "dos"] {
            fs::write(&new, content).unwrap();
            swap(&new, &installed).unwrap();
            assert_eq!(fs::read_to_string(&installed).unwrap(), content);
        }
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 2);
        let aside = beside(&installed, ".123.old");
        fs::write(&aside, "viejo").unwrap();
        fs::write(beside(&installed, ".copia.old"), "ajeno").unwrap();
        assert_eq!(leftovers(&installed), vec![aside]);
    }

    #[test]
    fn only_a_bundled_executable_has_a_bundle() {
        assert_eq!(
            bundle_of(Path::new("/Apps/Keyward.app/Contents/MacOS/keyward")),
            Some("/Apps/Keyward.app".into())
        );
        assert_eq!(bundle_of(Path::new("/repo/target/debug/keyward")), None);
    }

    /// A signed bundle whose executable only says which version it is, zipped the
    /// way releases are.
    #[cfg(target_os = "macos")]
    fn archive(says: &str) -> Vec<u8> {
        use std::os::unix::fs::PermissionsExt;

        let work = tempfile::tempdir().unwrap();
        let app = work.path().join("Keyward.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
             <key>CFBundleExecutable</key><string>keyward</string>\
             <key>CFBundleIdentifier</key><string>com.keyward.test</string>\
             </dict></plist>",
        )
        .unwrap();
        let program = executable(&app);
        fs::write(&program, format!("#!/bin/sh\necho {says}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let go = AtomicBool::new(false);
        let mut sign = system_tool("codesign");
        sign.args(["--force", "--sign", "-"]).arg(&app);
        run(&mut sign, &go, || {}).unwrap();
        let zip = work.path().join(ASSET);
        let mut pack = system_tool("ditto");
        pack.args(["-c", "-k", "--keepParent"]).arg(&app).arg(&zip);
        run(&mut pack, &go, || {}).unwrap();
        fs::read(zip).unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_published_app_is_downloaded_checked_and_installed() {
        let repository = serve(published(archive("9.0.0"), None));
        let work = tempfile::tempdir().unwrap();
        // Twice: the second time there is an app to replace.
        for _ in 0..2 {
            let (_job, events) = start(repository.clone(), work.path());
            let (result, seen) = finish(&events);
            assert_eq!(result, Ok(()), "{seen:?}");
            assert!(seen.contains(&"# Instalando".to_owned()));
        }
        let installed = work.path().join("installed");
        assert!(executable(&installed).exists());
        verify_app(&installed, &release(), &AtomicBool::new(false)).unwrap();

        let mislabelled = serve(published(archive("8.0.0"), None));
        let (_job, events) = start(mislabelled, work.path());
        assert!(finish(&events).0.unwrap_err().contains("8.0.0"));
        verify_app(&installed, &release(), &AtomicBool::new(false)).unwrap();
    }
}
