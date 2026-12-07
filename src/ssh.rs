//! The SSH transport runs independently of the GPUI thread. Only terminal bytes
//! and explicit host-key challenges cross the bounded UI queues.
use std::{
    fmt,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use russh::{
    Channel, ChannelMsg, Disconnect, client,
    keys::{self, PublicKeyOrCertificate},
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot, watch},
    time::timeout,
};
use zeroize::Zeroizing;

use crate::{
    host_trust::{Conflict, Trust, TrustStore},
    monitor::{self, Metrics},
    prompt, suggest, system,
    vault::Vault,
};

pub(crate) const INITIAL_COLS: u16 = 80;
pub(crate) const INITIAL_ROWS: u16 = 24;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const VERIFY_TIMEOUT: Duration = Duration::from_secs(120);
const QUEUE_SIZE: usize = 64;
const EXEC_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) const PROBE_LIMIT: usize = 16 * 1024;
/// Room for every command name on a server; not user-configurable.
const COMMANDS_LIMIT: usize = 1024 * 1024;

#[derive(Clone)]
pub(crate) enum Auth {
    Password(Secret),
    /// The text of a private key.
    Key(Secret),
}

/// Where a secret is read from when the login needs it.
#[derive(Clone)]
pub(crate) enum Secret {
    Local {
        vault: Vault,
        account: String,
    },
    #[cfg(test)]
    Test(Zeroizing<String>),
}

#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) hostname: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) auth: Auth,
    /// Ask the server which system it runs once the login succeeds.
    pub(crate) detect_system: bool,
    /// Start the shell with Keyward's prompt; see `prompt`.
    pub(crate) unified_prompt: bool,
    /// Have the shell mark each command, to group its output; see `prompt`.
    pub(crate) command_marks: bool,
}

pub(crate) enum Command {
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    /// Whether to report on the server beside the shell.
    Metrics(bool),
    Close,
}

pub(crate) enum Event {
    Verify {
        algorithm: String,
        fingerprint: String,
        reply: oneshot::Sender<bool>,
    },
    Passphrase(oneshot::Sender<Option<Zeroizing<String>>>),
    Connected,
    System(&'static str),
    /// Names a shell can run, for command suggestions.
    Commands(Vec<String>),
    /// A reading of the server, or why there is none.
    Metrics(Result<Box<Metrics>, String>),
    Data(Vec<u8>),
    Ended(Result<(), Failure>),
}

pub(crate) struct Session {
    pub(crate) commands: mpsc::Sender<Command>,
    pub(crate) events: mpsc::Receiver<Event>,
    pub(crate) task: tokio::task::AbortHandle,
}

pub(crate) fn runtime() -> Result<&'static Runtime, String> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("keyward-ssh")
                .enable_all()
                .build()
                .map_err(|e| format!("No se pudo iniciar el transporte SSH: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub(crate) fn start(target: Target, trust: TrustStore) -> Result<Session, String> {
    if target.hostname.trim().is_empty() || target.username.trim().is_empty() || target.port == 0 {
        return Err("El servidor, el usuario y el puerto SSH deben ser válidos.".into());
    }
    let (commands, mut command_rx) = mpsc::channel(QUEUE_SIZE);
    let (event_tx, events) = mpsc::channel(QUEUE_SIZE);
    let task = runtime()?.spawn(async move {
        let result = run(target, trust, &mut command_rx, &event_tx).await;
        let _ = timeout(IO_TIMEOUT, event_tx.send(Event::Ended(result))).await;
    });
    Ok(Session {
        commands,
        events,
        task: task.abort_handle(),
    })
}

#[derive(Debug)]
struct TransportError(String);
impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for TransportError {}
impl From<russh::Error> for TransportError {
    fn from(error: russh::Error) -> Self {
        Self(error.to_string())
    }
}

struct Client {
    hostname: String,
    port: u16,
    trust: TrustStore,
    events: mpsc::Sender<Event>,
    cancelled: watch::Receiver<bool>,
    /// Why the server key was not accepted, when that ended the connection.
    cause: Arc<Mutex<Option<Failure>>>,
}

impl Client {
    /// Records why the key was refused; russh only carries text back.
    fn refuse(&self, message: impl Into<String>, retry: bool, reason: Reason) -> TransportError {
        let message = message.into();
        if let Ok(mut cause) = self.cause.lock() {
            *cause = Some(Failure {
                message: message.clone(),
                retry,
                reason,
            });
        }
        TransportError(message)
    }
}

impl client::Handler for Client {
    type Error = TransportError;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let trust = self
            .trust
            .check(&self.hostname, self.port, key)
            .map_err(|e| {
                if key.certificate().is_some() {
                    self.refuse(e, false, Reason::Certificate)
                } else {
                    self.refuse(e, true, Reason::Blocked)
                }
            })?;
        match trust {
            Trust::Known => Ok(true),
            Trust::Changed => {
                let conflict = self
                    .trust
                    .conflict(&self.hostname, self.port, key)
                    .map_err(|e| self.refuse(e, false, Reason::Blocked))?;
                Err(self.refuse(
                    "La clave del servidor cambió. Se bloqueó la conexión.",
                    false,
                    Reason::KeyChanged(Box::new(conflict)),
                ))
            }
            Trust::Unknown => {
                let public = key.public_key();
                let (reply, decision) = oneshot::channel();
                self.events
                    .send(Event::Verify {
                        algorithm: public.algorithm().to_string(),
                        fingerprint: public.fingerprint(keys::HashAlg::Sha256).to_string(),
                        reply,
                    })
                    .await
                    .map_err(|_| {
                        TransportError("Se canceló la verificación del servidor.".into())
                    })?;
                let decision = tokio::select! {
                    result = timeout(VERIFY_TIMEOUT, decision) => result,
                    _ = self.cancelled.changed() => return Err(TransportError("Se canceló la conexión SSH.".into())),
                };
                let approved = decision
                    .map_err(|_| {
                        self.refuse(
                            "Se agotó el tiempo para verificar el servidor.",
                            true,
                            Reason::Other,
                        )
                    })?
                    .map_err(|_| {
                        TransportError("Se canceló la verificación del servidor.".into())
                    })?;
                if !approved {
                    return Err(self.refuse(
                        "No se autorizó la clave del servidor.",
                        false,
                        Reason::Other,
                    ));
                }
                self.trust
                    .remember(&self.hostname, self.port, key)
                    .map_err(|e| self.refuse(e, false, Reason::Blocked))?;
                Ok(true)
            }
        }
    }
}

// Dropping/aborting a UI task still closes the underlying russh connection.
struct SocketGuard {
    socket: std::net::TcpStream,
    cancelled: watch::Sender<bool>,
}
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = self.cancelled.send(true);
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}
pub(crate) struct Connection(Option<client::Handle<Client>>, Option<SocketGuard>);
impl Connection {
    /// Runs a command on its own channel and returns its standard output.
    pub(crate) async fn exec(&self, command: &str, limit: usize) -> Result<String, String> {
        let handle = self.0.as_ref().ok_or("La conexión SSH está cerrada.")?;
        let mut channel = timed(
            "No se pudo abrir el canal SSH",
            handle.channel_open_session(),
        )
        .await?;
        let result = timeout(EXEC_TIMEOUT, async {
            channel
                .exec(true, command)
                .await
                .map_err(|e| format!("No se pudo ejecutar la consulta: {e}"))?;
            let mut output = Vec::new();
            loop {
                match channel.wait().await {
                    Some(ChannelMsg::Data { data }) => {
                        if output.len() + data.len() > limit {
                            return Err("La respuesta del servidor es demasiado grande.".into());
                        }
                        output.extend_from_slice(&data);
                    }
                    Some(ChannelMsg::Failure) => {
                        return Err("El servidor no permite ejecutar consultas.".into());
                    }
                    Some(ChannelMsg::Close) => break,
                    None => return Err("Se perdió la conexión SSH.".to_string()),
                    _ => {}
                }
            }
            Ok(String::from_utf8_lossy(&output).into_owned())
        })
        .await
        .unwrap_or_else(|_| Err("El servidor no respondió a tiempo.".into()));
        let _ = timeout(Duration::from_secs(2), channel.close()).await;
        result
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let socket = self.1.take();
            tokio::spawn(async move {
                let _ = timeout(
                    Duration::from_secs(2),
                    handle.disconnect(Disconnect::ByApplication, "Sesión cerrada", "es"),
                )
                .await;
                let _ = timeout(Duration::from_secs(2), handle).await;
                drop(socket);
            });
        }
    }
}

async fn timed<T, E: fmt::Display>(
    context: &str,
    future: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, String> {
    timeout(IO_TIMEOUT, future)
        .await
        .map_err(|_| format!("{context}: se agotó el tiempo de espera."))?
        .map_err(|e| format!("{context}: {e}"))
}

async fn authenticate(
    handle: &mut client::Handle<Client>,
    username: String,
    auth: Auth,
    events: &mpsc::Sender<Event>,
) -> Result<(), String> {
    let accepted = match auth {
        Auth::Password(source) => {
            let password = reveal(source).await?;
            timed(
                "No se pudo autenticar con contraseña",
                handle.authenticate_password(username, password.as_str()),
            )
            .await?
            .success()
        }
        Auth::Key(source) => {
            let key = unlock_private_key(reveal(source).await?, events).await?;
            let hash = timed(
                "No se pudo negociar la firma RSA",
                handle.best_supported_rsa_hash(),
            )
            .await?
            .flatten();
            timed(
                "No se pudo autenticar con la clave privada",
                handle.authenticate_publickey(
                    username,
                    keys::PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                ),
            )
            .await?
            .success()
        }
    };
    if accepted {
        Ok(())
    } else {
        Err(REJECTED.into())
    }
}

/// Takes a secret out of the vault, away from the transport threads.
async fn reveal(source: Secret) -> Result<Zeroizing<String>, String> {
    match source {
        Secret::Local { vault, account } => {
            tokio::task::spawn_blocking(move || vault.load(&account))
                .await
                .map_err(|error| format!("No se pudo leer la credencial local. {error}"))?
        }
        #[cfg(test)]
        Secret::Test(secret) => Ok(secret),
    }
}

/// Decodes a private key, asking for its passphrase when it has one.
async fn unlock_private_key(
    text: Zeroizing<String>,
    events: &mpsc::Sender<Event>,
) -> Result<keys::PrivateKey, String> {
    let attempt = text.clone();
    let read_error = |error| format!("No se pudo leer la clave privada: {error}");
    let initial = tokio::task::spawn_blocking(move || keys::decode_secret_key(&attempt, None))
        .await
        .map_err(read_error)?;
    let key = if matches!(initial, Err(keys::Error::KeyIsEncrypted)) {
        let (reply, passphrase) = oneshot::channel();
        timed(
            "No se pudo solicitar la frase de paso",
            events.send(Event::Passphrase(reply)),
        )
        .await?;
        let secret = timeout(VERIFY_TIMEOUT, passphrase)
            .await
            .map_err(|_| "Se agotó el tiempo para introducir la frase de paso.")?
            .ok()
            .flatten()
            .ok_or("Se canceló el desbloqueo de la clave.")?;
        tokio::task::spawn_blocking(move || keys::decode_secret_key(&text, Some(secret.as_str())))
            .await
            .map_err(read_error)?
    } else {
        initial
    };
    key.map_err(|error| format!("No se pudo abrir la clave privada: {error}"))
}

async fn confirmation(
    channel: &mut Channel<client::Msg>,
    events: &mpsc::Sender<Event>,
    request: &str,
) -> Result<(), String> {
    timeout(IO_TIMEOUT, async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) => return Err(format!("El servidor rechazó {request}.")),
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    events
                        .send(Event::Data(data.to_vec()))
                        .await
                        .map_err(|_| "Se cerró la terminal.".to_string())?;
                }
                Some(ChannelMsg::Close | ChannelMsg::Eof) | None => {
                    return Err(format!(
                        "El servidor cerró la sesión al solicitar {request}."
                    ));
                }
                _ => {}
            }
        }
    })
    .await
    .map_err(|_| format!("El servidor no confirmó {request} a tiempo."))?
}

const REJECTED: &str = "El servidor rechazó las credenciales SSH.";

/// What kind of trouble ended a connection, so each can be explained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The server was not reached, or the negotiation broke down.
    Network,
    Credentials,
    /// The server presented a different key than the recorded one.
    KeyChanged(Box<Conflict>),
    /// The server identifies itself with a host certificate.
    Certificate,
    /// Its key could not be checked against the records, so nothing was sent.
    Blocked,
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub(crate) message: String,
    /// Whether trying again unattended is safe: network trouble, never a refused
    /// key or credential, which could get this address banned.
    pub(crate) retry: bool,
    pub(crate) reason: Reason,
}

impl<T: Into<String>> From<T> for Failure {
    fn from(message: T) -> Self {
        Self {
            message: message.into(),
            retry: false,
            reason: Reason::Other,
        }
    }
}

fn unreachable_server(message: String) -> Failure {
    Failure {
        message,
        retry: true,
        reason: Reason::Network,
    }
}

/// Opens a verified and authenticated connection.
pub(crate) async fn connect(
    target: Target,
    trust: TrustStore,
    events: &mpsc::Sender<Event>,
) -> Result<Connection, Failure> {
    let config = client::Config {
        channel_buffer_size: QUEUE_SIZE,
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    };
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let cause = Arc::new(Mutex::new(None));
    let handler = Client {
        hostname: target.hostname.clone(),
        port: target.port,
        trust,
        events: events.clone(),
        cancelled: cancel_rx,
        cause: cause.clone(),
    };
    // Allow time for the user's host-key decision without weakening the TCP timeout.
    let socket = timed(
        "No se pudo conectar al servidor SSH",
        tokio::net::TcpStream::connect((target.hostname.as_str(), target.port)),
    )
    .await
    .map_err(unreachable_server)?;
    let _ = socket.set_nodelay(true);
    // russh spawns its protocol task during negotiation. Retain a shutdown
    // handle so cancelling that negotiation also closes its socket immediately.
    let socket = socket
        .into_std()
        .map_err(|e| unreachable_server(format!("No se pudo preparar el socket SSH: {e}")))?;
    let socket_guard = SocketGuard {
        socket: socket
            .try_clone()
            .map_err(|e| unreachable_server(format!("No se pudo preparar el cierre SSH: {e}")))?,
        cancelled: cancel_tx,
    };
    let socket = tokio::net::TcpStream::from_std(socket)
        .map_err(|e| unreachable_server(format!("No se pudo preparar el socket SSH: {e}")))?;
    let handle = timeout(
        VERIFY_TIMEOUT + IO_TIMEOUT,
        client::connect_stream(Arc::new(config), socket, handler),
    )
    .await
    .map_err(|_| unreachable_server("Se agotó el tiempo al negociar la conexión SSH.".to_string()))?
    .map_err(|e| {
        cause
            .lock()
            .ok()
            .and_then(|mut cause| cause.take())
            .unwrap_or_else(|| {
                unreachable_server(format!(
                    "No se pudo verificar o negociar el servidor SSH: {e}"
                ))
            })
    })?;
    let mut connection = Connection(Some(handle), Some(socket_guard));
    let handle = connection.0.as_mut().expect("connection owns its handle");
    authenticate(handle, target.username, target.auth, events)
        .await
        .map_err(|message| {
            let reason = if message == REJECTED {
                Reason::Credentials
            } else {
                Reason::Other
            };
            Failure {
                message,
                retry: false,
                reason,
            }
        })?;
    Ok(connection)
}

async fn setup(
    target: Target,
    trust: TrustStore,
    events: &mpsc::Sender<Event>,
) -> Result<(Connection, Channel<client::Msg>), Failure> {
    let (style, marks) = (target.unified_prompt, target.command_marks);
    let connection = connect(target, trust, events).await?;
    let handle = connection.0.as_ref().expect("connection owns its handle");
    let mut channel = timed(
        "No se pudo abrir el canal SSH",
        handle.channel_open_session(),
    )
    .await?;
    timed(
        "No se pudo solicitar la terminal remota",
        channel.request_pty(
            true,
            "xterm-256color",
            INITIAL_COLS.into(),
            INITIAL_ROWS.into(),
            0,
            0,
            &[],
        ),
    )
    .await?;
    confirmation(&mut channel, events, "la terminal remota").await?;
    if style || marks {
        timed(
            "No se pudo iniciar el shell remoto",
            channel.exec(true, prompt::command(style, marks)),
        )
        .await?;
    } else {
        timed(
            "No se pudo iniciar el shell remoto",
            channel.request_shell(true),
        )
        .await?;
    }
    confirmation(&mut channel, events, "el shell remoto").await?;
    Ok((connection, channel))
}

async fn run(
    target: Target,
    trust: TrustStore,
    commands: &mut mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<(), Failure> {
    let mut detecting = target.detect_system;
    let command_marks = target.command_marks;
    let setup = setup(target, trust, events);
    tokio::pin!(setup);
    let mut pending = std::collections::VecDeque::new();
    let (connection, mut channel) = loop {
        tokio::select! {
            result = &mut setup => break result?,
            command = commands.recv() => match command {
                Some(Command::Close) | None => return Ok(()),
                Some(command) if pending.len() < QUEUE_SIZE => pending.push_back(command),
                Some(_) => return Err(Failure::from("Hay demasiadas entradas pendientes durante la conexión SSH.")),
            },
            _ = events.closed() => return Ok(()),
        }
    };
    events
        .send(Event::Connected)
        .await
        .map_err(|_| "Se cerró la terminal.".to_string())?;
    // Polled beside the shell so a slow server never delays the terminal.
    let probe = connection.exec(system::PROBE, PROBE_LIMIT);
    tokio::pin!(probe);
    let suggestions = connection.exec(suggest::LIST, COMMANDS_LIMIT);
    tokio::pin!(suggestions);
    let mut suggesting = command_marks;
    let (reporting, wanted) = watch::channel(false);
    let readings = monitor::follow(&connection, wanted, events.clone());
    tokio::pin!(readings);
    let mut exit_status = 0;
    loop {
        let command = if let Some(command) = pending.pop_front() {
            Some(command)
        } else {
            tokio::select! {
                command = commands.recv() => command,
                message = channel.wait() => {
                    match message {
                        Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                            timed("No se pudo entregar la salida de la terminal", events.send(Event::Data(data.to_vec()))).await?;
                        }
                        Some(ChannelMsg::ExitStatus { exit_status: status }) => exit_status = status,
                        Some(ChannelMsg::ExitSignal { signal_name, .. }) => return Err(format!("El shell remoto terminó por la señal {signal_name:?}.").into()),
                        Some(ChannelMsg::Close) | None => return if exit_status == 0 { Ok(()) } else { Err(format!("El shell remoto terminó con código {exit_status}.").into()) },
                        _ => {}
                    }
                    continue;
                },
                output = &mut probe, if detecting => {
                    detecting = false;
                    if let Some(system) = output.ok().and_then(|output| system::identify(&output)) {
                        let _ = timeout(IO_TIMEOUT, events.send(Event::System(system))).await;
                    }
                    continue;
                },
                output = &mut suggestions, if suggesting => {
                    suggesting = false;
                    if let Ok(output) = output {
                        let _ = timeout(IO_TIMEOUT, events.send(Event::Commands(suggest::parse(&output)))).await;
                    }
                    continue;
                },
                () = &mut readings => continue,
                _ = events.closed() => None,
            }
        };
        match command {
            Some(Command::Input(bytes)) => {
                timed(
                    "No se pudo enviar la entrada a la terminal",
                    channel.data(bytes.as_slice()),
                )
                .await?
            }
            Some(Command::Resize { cols, rows }) => {
                timed(
                    "No se pudo redimensionar la terminal",
                    channel.window_change(cols.max(1).into(), rows.max(1).into(), 0, 0),
                )
                .await?
            }
            Some(Command::Metrics(wanted)) => {
                reporting.send_replace(wanted);
            }
            Some(Command::Close) | None => {
                let _ = timeout(Duration::from_secs(2), channel.eof()).await;
                let _ = timeout(Duration::from_secs(2), channel.close()).await;
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::{self, Update};
    use russh::{ChannelId, Pty, server};
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Fixture {
        directory: PathBuf,
        port: u16,
        auth_calls: Arc<AtomicUsize>,
        list_calls: Arc<AtomicUsize>,
        sizes: mpsc::Receiver<(u32, u32)>,
        server: tokio::task::JoinHandle<()>,
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.server.abort();
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
    impl Fixture {
        async fn new(reject_pty: bool) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let directory = std::env::temp_dir().join(format!(
                "keyward-ssh-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&directory).unwrap();
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let port = listener.local_addr().unwrap().port();
            let auth_calls = Arc::new(AtomicUsize::new(0));
            let list_calls = Arc::new(AtomicUsize::new(0));
            let (sizes_tx, sizes) = mpsc::channel(4);
            let handler = Echo {
                auth_calls: auth_calls.clone(),
                list_calls: list_calls.clone(),
                sizes: sizes_tx,
                reject_pty,
            };
            let config = Arc::new(server::Config {
                keys: vec![test_key(1)],
                auth_rejection_time: Duration::ZERO,
                auth_rejection_time_initial: Some(Duration::ZERO),
                ..Default::default()
            });
            let server = tokio::spawn(async move {
                let (socket, _) = listener.accept().await.unwrap();
                if let Ok(session) = server::run_stream(config, socket, handler).await {
                    let _ = session.await;
                }
            });
            Self {
                directory,
                port,
                auth_calls,
                list_calls,
                sizes,
                server,
            }
        }
        fn trust(&self) -> TrustStore {
            TrustStore::new(self.directory.join("trust.sqlite"))
        }
        fn target(&self, auth: Auth) -> Target {
            Target {
                hostname: "127.0.0.1".into(),
                port: self.port,
                username: "tester".into(),
                auth,
                detect_system: false,
                unified_prompt: false,
                command_marks: false,
            }
        }
        fn start(&self, auth: Auth) -> Session {
            start(self.target(auth), self.trust()).unwrap()
        }
        fn remember_server(&self) {
            self.trust()
                .remember(
                    "127.0.0.1",
                    self.port,
                    &test_key(1).public_key().clone().into(),
                )
                .unwrap();
        }
    }

    fn test_key(seed: u8) -> keys::PrivateKey {
        keys::ssh_key::private::Ed25519Keypair::from_seed(&[seed; 32]).into()
    }
    struct Echo {
        auth_calls: Arc<AtomicUsize>,
        list_calls: Arc<AtomicUsize>,
        sizes: mpsc::Sender<(u32, u32)>,
        reject_pty: bool,
    }
    impl server::Handler for Echo {
        type Error = russh::Error;
        async fn auth_password(
            &mut self,
            user: &str,
            password: &str,
        ) -> Result<server::Auth, Self::Error> {
            self.auth_calls.fetch_add(1, Ordering::SeqCst);
            Ok(if user == "tester" && password == "test-password" {
                server::Auth::Accept
            } else {
                server::Auth::reject()
            })
        }
        async fn auth_publickey(
            &mut self,
            _: &str,
            _: server::VerifiedPublicKey<'_>,
        ) -> Result<server::Auth, Self::Error> {
            self.auth_calls.fetch_add(1, Ordering::SeqCst);
            Ok(server::Auth::Accept)
        }
        async fn channel_open_session(
            &mut self,
            _: Channel<server::Msg>,
            reply: server::ChannelOpenHandle,
            _: &mut server::Session,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }
        async fn pty_request(
            &mut self,
            channel: ChannelId,
            term: &str,
            cols: u32,
            rows: u32,
            _: u32,
            _: u32,
            _: &[(Pty, u32)],
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            assert_eq!(term, "xterm-256color");
            assert_eq!((cols, rows), (INITIAL_COLS.into(), INITIAL_ROWS.into()));
            if self.reject_pty {
                session.channel_failure(channel)?;
            } else {
                session.channel_success(channel)?;
            }
            Ok(())
        }
        async fn shell_request(
            &mut self,
            channel: ChannelId,
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            Ok(())
        }
        async fn exec_request(
            &mut self,
            channel: ChannelId,
            command: &[u8],
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            if [(true, false), (false, true)]
                .iter()
                .any(|&(style, marks)| command == prompt::command(style, marks).as_bytes())
            {
                session.channel_success(channel)?;
                session.data(channel, b"listo".to_vec())?;
                return Ok(());
            }
            if command == suggest::LIST.as_bytes() {
                self.list_calls.fetch_add(1, Ordering::SeqCst);
                session.channel_success(channel)?;
                session.data(channel, b"ls\ngrep\nls\nnot a command\n".to_vec())?;
                session.exit_status_request(channel, 0)?;
                session.eof(channel)?;
                session.close(channel)?;
                return Ok(());
            }
            let output: &[u8] = if command == system::PROBE.as_bytes() {
                b"Linux\nID=debian\n"
            } else {
                include_bytes!("../tests/fixtures/linux-metrics.txt")
            };
            session.channel_success(channel)?;
            session.data(channel, output.to_vec())?;
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
            Ok(())
        }
        async fn data(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            session.data(channel, data.to_vec())?;
            Ok(())
        }
        async fn window_change_request(
            &mut self,
            _: ChannelId,
            cols: u32,
            rows: u32,
            _: u32,
            _: u32,
            _: &mut server::Session,
        ) -> Result<(), Self::Error> {
            let _ = self.sizes.send((cols, rows)).await;
            Ok(())
        }
    }
    async fn event(session: &mut Session) -> Event {
        timeout(Duration::from_secs(10), session.events.recv())
            .await
            .expect("SSH event timed out")
            .expect("SSH events closed")
    }
    async fn approve(session: &mut Session) {
        match event(session).await {
            Event::Verify {
                algorithm,
                fingerprint,
                reply,
            } => {
                assert_eq!(algorithm, "ssh-ed25519");
                assert!(fingerprint.starts_with("SHA256:"));
                reply.send(true).unwrap();
            }
            _ => panic!("expected host key challenge"),
        }
    }
    fn password() -> Auth {
        Auth::Password(Secret::Test(Zeroizing::new("test-password".into())))
    }

    #[tokio::test]
    async fn the_prompt_and_command_marks_start_the_shell_with_a_command() {
        for (unified_prompt, command_marks) in [(true, false), (false, true)] {
            // The test server takes a single connection.
            let fixture = Fixture::new(false).await;
            fixture.remember_server();
            let target = Target {
                unified_prompt,
                command_marks,
                ..fixture.target(password())
            };
            let mut session = start(target, fixture.trust()).unwrap();
            assert!(matches!(event(&mut session).await, Event::Connected));
            assert!(matches!(event(&mut session).await, Event::Data(data) if data == b"listo"));
        }
    }

    #[tokio::test]
    async fn command_marks_loads_suggestions_once_only_when_marked() {
        let fixture = Fixture::new(false).await;
        fixture.remember_server();
        let target = Target {
            command_marks: true,
            ..fixture.target(password())
        };
        let mut session = start(target, fixture.trust()).unwrap();
        let mut commands = None;
        while commands.is_none() {
            match event(&mut session).await {
                Event::Commands(names) => commands = Some(names),
                Event::Ended(result) => panic!("session ended: {result:?}"),
                _ => {}
            }
        }
        assert_eq!(commands.unwrap(), ["grep", "ls"]);
        assert_eq!(fixture.list_calls.load(Ordering::SeqCst), 1);
        session.commands.send(Command::Close).await.unwrap();
    }

    #[tokio::test]
    async fn command_marks_disabled_does_not_load_suggestions() {
        let fixture = Fixture::new(false).await;
        fixture.remember_server();
        let mut session = fixture.start(password());
        while !matches!(event(&mut session).await, Event::Connected) {}
        session.commands.send(Command::Close).await.unwrap();
        while !matches!(event(&mut session).await, Event::Ended(_)) {}
        assert_eq!(fixture.list_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn ssh_roundtrips_raw_bytes_resizes_and_closes() {
        let mut fixture = Fixture::new(false).await;
        let mut session = fixture.start(password());
        approve(&mut session).await;
        assert!(matches!(event(&mut session).await, Event::Connected));
        let bytes = b"\x1b[31mtest\r\n\0\xff".to_vec();
        session
            .commands
            .send(Command::Input(bytes.clone()))
            .await
            .unwrap();
        assert!(matches!(event(&mut session).await, Event::Data(data) if data == bytes));
        session
            .commands
            .send(Command::Resize {
                cols: 123,
                rows: 47,
            })
            .await
            .unwrap();
        assert_eq!(
            timeout(Duration::from_secs(5), fixture.sizes.recv())
                .await
                .unwrap(),
            Some((123, 47))
        );
        session.commands.send(Command::Close).await.unwrap();
        assert!(matches!(event(&mut session).await, Event::Ended(Ok(()))));
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            fixture
                .trust()
                .check(
                    "127.0.0.1",
                    fixture.port,
                    &test_key(1).public_key().clone().into()
                )
                .unwrap(),
            Trust::Known
        );
    }

    #[tokio::test]
    async fn an_open_session_reports_metrics_over_its_own_login() {
        let fixture = Fixture::new(false).await;
        fixture.remember_server();
        let mut session = fixture.start(password());
        assert!(matches!(event(&mut session).await, Event::Connected));
        session.commands.send(Command::Metrics(true)).await.unwrap();
        for _ in 0..2 {
            assert!(matches!(
                event(&mut session).await,
                Event::Metrics(Ok(metrics)) if metrics.cores == 2
            ));
        }
        session.commands.send(Command::Close).await.unwrap();
        assert!(matches!(event(&mut session).await, Event::Ended(Ok(()))));
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn reports_the_remote_system_after_login() {
        let fixture = Fixture::new(false).await;
        fixture.remember_server();
        let target = Target {
            detect_system: true,
            ..fixture.target(password())
        };
        let mut session = start(target, fixture.trust()).unwrap();
        assert!(matches!(event(&mut session).await, Event::Connected));
        assert!(matches!(event(&mut session).await, Event::System("debian")));
        session.commands.send(Command::Close).await.unwrap();
        assert!(matches!(event(&mut session).await, Event::Ended(Ok(()))));
    }

    async fn update(updates: &mut mpsc::Receiver<Update>) -> Update {
        timeout(Duration::from_secs(10), updates.recv())
            .await
            .expect("monitor update timed out")
            .expect("monitor closed")
    }

    #[tokio::test]
    async fn monitor_samples_repeatedly_over_one_login() {
        let fixture = Fixture::new(false).await;
        fixture.remember_server();
        let target = Target {
            detect_system: true,
            ..fixture.target(password())
        };
        let (_watch, mut updates) = monitor::start(target, fixture.trust()).unwrap();
        assert!(matches!(
            update(&mut updates).await,
            Update::System("debian")
        ));
        for _ in 0..2 {
            assert!(matches!(
                update(&mut updates).await,
                Update::Metrics(metrics) if metrics.cores == 2
            ));
        }
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn monitor_never_approves_unknown_keys_or_retries_them() {
        let fixture = Fixture::new(false).await;
        let (_watch, mut updates) =
            monitor::start(fixture.target(password()), fixture.trust()).unwrap();
        assert!(matches!(
            update(&mut updates).await,
            Update::Failed { retry: false, message } if message.contains("huella")
        ));
        assert!(
            timeout(Duration::from_secs(2), updates.recv())
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn monitor_stops_after_rejected_credentials() {
        let fixture = Fixture::new(false).await;
        fixture.remember_server();
        let wrong = Auth::Password(Secret::Test(Zeroizing::new("wrong".into())));
        let (_watch, mut updates) = monitor::start(fixture.target(wrong), fixture.trust()).unwrap();
        assert!(matches!(
            update(&mut updates).await,
            Update::Failed { retry: false, .. }
        ));
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn rejects_unknown_host_before_credentials() {
        let fixture = Fixture::new(false).await;
        let mut session = fixture.start(password());
        match event(&mut session).await {
            Event::Verify { reply, .. } => reply.send(false).unwrap(),
            _ => panic!("expected host key challenge"),
        }
        assert!(matches!(event(&mut session).await, Event::Ended(Err(_))));
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            fixture
                .trust()
                .check(
                    "127.0.0.1",
                    fixture.port,
                    &test_key(1).public_key().clone().into()
                )
                .unwrap(),
            Trust::Unknown
        );
    }

    #[tokio::test]
    async fn rejects_changed_host_without_challenge_or_credentials() {
        let fixture = Fixture::new(false).await;
        fixture
            .trust()
            .remember(
                "127.0.0.1",
                fixture.port,
                &test_key(2).public_key().clone().into(),
            )
            .unwrap();
        let mut session = fixture.start(password());
        assert!(
            matches!(event(&mut session).await, Event::Ended(Err(error)) if error.message.contains("cambió") && matches!(error.reason, Reason::KeyChanged(_)))
        );
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn pty_denial_never_reports_connected() {
        let fixture = Fixture::new(true).await;
        let mut session = fixture.start(password());
        approve(&mut session).await;
        assert!(
            matches!(event(&mut session).await, Event::Ended(Err(error)) if error.message.contains("rechazó"))
        );
    }

    #[tokio::test]
    async fn close_during_host_verification_disconnects_without_credentials() {
        let mut fixture = Fixture::new(false).await;
        let mut session = fixture.start(password());
        let reply = match event(&mut session).await {
            Event::Verify { reply, .. } => reply,
            _ => panic!("expected host key challenge"),
        };
        session.commands.send(Command::Close).await.unwrap();
        assert!(matches!(event(&mut session).await, Event::Ended(Ok(()))));
        timeout(Duration::from_secs(3), &mut fixture.server)
            .await
            .unwrap()
            .unwrap();
        assert!(reply.send(true).is_err());
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn abort_during_host_verification_disconnects_without_credentials() {
        let mut fixture = Fixture::new(false).await;
        let mut session = fixture.start(password());
        let reply = match event(&mut session).await {
            Event::Verify { reply, .. } => reply,
            _ => panic!("expected host key challenge"),
        };
        session.task.abort();
        timeout(Duration::from_secs(3), &mut fixture.server)
            .await
            .unwrap()
            .unwrap();
        assert!(reply.send(true).is_err());
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn authenticates_with_a_private_key() {
        let fixture = Fixture::new(false).await;
        let encoded = test_key(3).to_openssh(Default::default()).unwrap();
        let mut session =
            fixture.start(Auth::Key(Secret::Test(Zeroizing::new(encoded.to_string()))));
        approve(&mut session).await;
        assert!(matches!(event(&mut session).await, Event::Connected));
        session.commands.send(Command::Close).await.unwrap();
        assert!(matches!(event(&mut session).await, Event::Ended(Ok(()))));
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn requests_encrypted_key_passphrase_after_host_verification() {
        use keys::ssh_key::{Cipher, Kdf};

        let fixture = Fixture::new(false).await;
        let phrase = "test-passphrase";
        let key = test_key(3)
            .encrypt_with(
                Cipher::Aes256Ctr,
                Kdf::Bcrypt {
                    salt: vec![42; 16],
                    rounds: 1,
                },
                42,
                phrase,
            )
            .unwrap();
        let encoded = key.to_openssh(Default::default()).unwrap();
        let mut session =
            fixture.start(Auth::Key(Secret::Test(Zeroizing::new(encoded.to_string()))));
        approve(&mut session).await;
        let Event::Passphrase(reply) = event(&mut session).await else {
            panic!("expected encrypted key challenge");
        };
        assert_eq!(fixture.auth_calls.load(Ordering::SeqCst), 0);
        reply.send(Some(Zeroizing::new(phrase.into()))).unwrap();
        assert!(matches!(event(&mut session).await, Event::Connected));
        session.commands.send(Command::Close).await.unwrap();
        assert!(matches!(event(&mut session).await, Event::Ended(Ok(()))));
    }
}
