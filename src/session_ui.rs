//! SSH sessions: their tabs, what happens before a shell opens and the terminal.
use std::time::{Duration, Instant};

use gpui::{
    AppContext, ClipboardItem, Context, Div, Focusable, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, ScrollHandle, SharedString, Window, div, prelude::*, px,
    relative, rgb,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::AbortHandle,
};
use zeroize::Zeroizing;

use crate::{
    context_menu::Entry,
    host_header::Vitals,
    host_trust::{Conflict, TrustStore},
    hosts::Host,
    icons,
    menus::{Action, keygen_removal, ssh_command},
    motion::{Activate, MotionFrame, Palette, Rise},
    ssh::{self, Auth, Event, Failure, Reason, Secret, Target},
    terminal::{self, Terminal},
    terminal_theme::{Grouping, Header},
    text_field::TextField,
    theme::*,
    widgets::*,
    workspace::{View, Workspace, valid_username},
};

pub(crate) struct Login {
    pub(crate) host: Host,
    pub(crate) target: Target,
}

enum SessionStatus {
    Connecting,
    Verify {
        algorithm: String,
        fingerprint: String,
        reply: oneshot::Sender<bool>,
        deadline: Instant,
    },
    Passphrase {
        secret: gpui::Entity<TextField>,
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
        deadline: Instant,
    },
    Connected,
    Ended(Result<(), Failure>),
}

impl SessionStatus {
    fn label(&self, opened_shell: bool) -> &'static str {
        match self {
            Self::Connecting => "Conectando",
            Self::Verify { .. } => "Verificar huella",
            Self::Connected => "Conectado",
            Self::Passphrase { .. } => "Frase de paso",
            Self::Ended(_) if opened_shell => "Sesión terminada",
            Self::Ended(Ok(())) => "Sesión cerrada",
            Self::Ended(Err(failure)) if blocked(&failure.reason) => "Conexión bloqueada",
            Self::Ended(Err(_)) => "Error de conexión",
        }
    }

    fn tone(&self, opened_shell: bool) -> Tone {
        match self {
            Self::Connected => Tone::Ok,
            Self::Connecting => Tone::Info,
            Self::Verify { .. } | Self::Passphrase { .. } => Tone::Warn,
            Self::Ended(Err(_)) if !opened_shell => Tone::Danger,
            Self::Ended(_) => Tone::Neutral,
        }
    }

    /// Whether it waits for the user.
    fn waiting(&self) -> bool {
        matches!(self, Self::Verify { .. } | Self::Passphrase { .. })
    }
}

/// Refusals where trying again would only be refused again.
fn blocked(reason: &Reason) -> bool {
    matches!(reason, Reason::KeyChanged(_) | Reason::Certificate)
}

struct SessionTab {
    id: u64,
    host: Host,
    username: String,
    terminal: gpui::Entity<Terminal>,
    vitals: Vitals,
    status: SessionStatus,
    opened_shell: bool,
    /// Asking before the saved fingerprint is forgotten.
    confirm_forget: bool,
    /// The saved fingerprint is gone, so connecting again asks to verify.
    forgotten: bool,
    commands: mpsc::Sender<ssh::Command>,
    task: Option<AbortHandle>,
}

impl SessionTab {
    fn endpoint(&self) -> String {
        format!(
            "{}@{}:{}",
            self.username, self.host.hostname, self.host.port
        )
    }

    fn address(&self) -> String {
        format!("{}:{}", self.host.hostname, self.host.port)
    }
}

impl Drop for SessionTab {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

pub(crate) struct Sessions {
    pub(crate) trust: TrustStore,
    tabs: Vec<SessionTab>,
    tab_scroll: ScrollHandle,
    active: Option<u64>,
    next_id: u64,
}

impl Sessions {
    pub(crate) fn new(trust: TrustStore) -> Self {
        Self {
            trust,
            tabs: Vec::new(),
            tab_scroll: ScrollHandle::new(),
            active: None,
            next_id: 1,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.tabs.len()
    }

    /// Whether some tab waits for an answer.
    /// Sessions with a live shell, which quitting would end.
    pub(crate) fn open_shells(&self) -> usize {
        self.tabs
            .iter()
            .filter(|tab| matches!(tab.status, SessionStatus::Connected))
            .count()
    }

    pub(crate) fn needs_attention(&self) -> bool {
        self.tabs.iter().any(|tab| tab.status.waiting())
    }

    /// The liveliest session of a host, if it has one.
    pub(crate) fn status_for(&self, host_id: i64) -> Option<(&'static str, Tone)> {
        let status = self.tabs.iter().filter(|tab| tab.host.id == host_id);
        if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Connected))
        {
            Some(("Conectado", Tone::Ok))
        } else if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Verify { .. }))
        {
            Some(("Verificar huella", Tone::Warn))
        } else if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Passphrase { .. }))
        {
            Some(("Frase de paso", Tone::Warn))
        } else if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Connecting))
        {
            Some(("Conectando", Tone::Info))
        } else {
            None
        }
    }
}

/// Short name of a key algorithm, and the word OpenSSH uses in its file names.
fn key_kind(algorithm: &str) -> (&str, &str) {
    if algorithm.contains("ed25519") {
        ("ED25519", "ed25519")
    } else if algorithm.contains("ecdsa") {
        ("ECDSA", "ecdsa")
    } else if algorithm.contains("rsa") {
        ("RSA", "rsa")
    } else {
        (algorithm, "*")
    }
}

fn remaining(deadline: Instant) -> String {
    let seconds = deadline
        .saturating_duration_since(Instant::now())
        .as_secs_f32()
        .ceil() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl Workspace {
    pub(crate) fn open_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(host) = self.selected_host().cloned() else {
            return;
        };
        if host.identity.is_none() {
            self.edit_host(window, cx);
            return;
        }
        if let Some(id) = host.identity
            && self.identity(id).is_some_and(|identity| !identity.saved)
        {
            self.switch_view(View::Identities, cx);
            self.open_identity_editor(Some(id), window, cx);
            return;
        }
        let (id, name) = (host.id, host.name.clone());
        match self.saved_login(host) {
            Ok(login) => self.connect(login, None, window, cx),
            Err(error) => self.report(
                format!("No se puede conectar a {name}"),
                error,
                Some(id),
                cx,
            ),
        }
    }

    pub(crate) fn saved_login(&self, host: Host) -> Result<Login, &'static str> {
        let id = host
            .identity
            .ok_or("Elige una identidad para el host antes de conectar.")?;
        let identity = self
            .identity(id)
            .ok_or("La identidad guardada ya no existe.")?;
        if !identity.saved {
            return Err(
                "Abre esta identidad en Identidades para guardar su contraseña en Keyward.",
            );
        }
        let secret = Secret::Local {
            vault: self.vault.clone(),
            account: identity.secret_ref.clone(),
        };
        let auth = if identity.key.is_some() {
            Auth::Key(secret)
        } else {
            Auth::Password(secret)
        };
        let username = identity.username.clone();
        if !valid_username(&username) {
            return Err("La identidad no tiene un usuario de SSH válido.");
        }
        let target = Target {
            hostname: host.hostname.clone(),
            port: host.port,
            username,
            auth,
            detect_system: host.os.is_none(),
            unified_prompt: host.unified_prompt,
            // Marking commands needs `sh`, so only for systems known to have it.
            command_marks: self.appearance.grouping == Grouping::On
                && host.os.as_deref().is_some_and(|os| os != "windows"),
        };
        Ok(Login { host, target })
    }

    fn open_session_menu(
        &mut self,
        id: u64,
        on_tab: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.ssh.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let retryable = match &tab.status {
            SessionStatus::Ended(Err(failure)) => !blocked(&failure.reason) || tab.forgotten,
            SessionStatus::Ended(Ok(())) => true,
            _ => false,
        };
        let others = self.ssh.tabs.len() > 1;
        let mut entries = Vec::new();
        if !on_tab {
            let terminal = tab.terminal.read(cx);
            if let Some(block) = terminal.block_at(at) {
                let fold = if block.folded {
                    "Desplegar salida"
                } else {
                    "Plegar salida"
                };
                let output = block.output.clone().unwrap_or_default();
                entries.extend([
                    Entry::action("Copiar comando", Action::CopyText(block.command)),
                    Entry::action("Copiar salida", Action::CopyText(output))
                        .enabled(block.output.is_some()),
                    Entry::action(fold, Action::ToggleBlock(id, block.id))
                        .enabled(block.output.is_some()),
                    Entry::Separator,
                ]);
            }
            let connected = matches!(tab.status, SessionStatus::Connected);
            let clipboard = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|text| !text.is_empty());
            entries.extend([
                Entry::action("Copiar", Action::CopySelection(id))
                    .shortcut(keys("⌘C", "Ctrl+Shift+C"))
                    .enabled(terminal.selected_text().is_some()),
                Entry::action("Pegar", Action::Paste(id))
                    .shortcut(keys("⌘V", "Ctrl+Shift+V"))
                    .enabled(connected && clipboard),
                Entry::action("Seleccionar todo", Action::SelectAll(id))
                    .shortcut(keys("⌘A", "Ctrl+Shift+A"))
                    .enabled(tab.opened_shell),
                Entry::Separator,
                Entry::action("Limpiar historial", Action::ClearHistory(id))
                    .enabled(tab.opened_shell),
                Entry::Separator,
            ]);
            entries.extend(self.appearance_entries(tab.host.id));
            entries.push(Entry::Separator);
        }
        entries.extend([
            Entry::action("Duplicar sesión", Action::DuplicateSession(id)),
            Entry::action("Reconectar", Action::RetrySession(id)).enabled(retryable),
            Entry::action(
                "Copiar dirección",
                Action::CopyText(tab.host.hostname.clone()),
            ),
            Entry::Separator,
            Entry::action("Cerrar pestaña", Action::CloseSession(id))
                .shortcut(keys("⌘W", "Ctrl+Shift+W")),
            Entry::action("Cerrar las demás", Action::CloseOtherSessions(id)).enabled(others),
        ]);
        self.open_menu(at, entries, window, cx);
    }

    /// Runs a terminal command from the menu and returns the keyboard to the terminal.
    fn with_terminal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
        command: impl FnOnce(&mut Terminal, &mut Context<Terminal>),
    ) {
        if let Some(tab) = self.ssh.tabs.iter().find(|tab| tab.id == id) {
            let terminal = tab.terminal.clone();
            terminal.update(cx, command);
            terminal.read(cx).focus_handle(cx).focus(window);
        }
    }

    pub(crate) fn copy_from_session(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_terminal(id, window, cx, Terminal::copy_selection);
    }

    pub(crate) fn paste_into_session(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_terminal(id, window, cx, Terminal::paste_clipboard);
    }

    pub(crate) fn select_all_in_session(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_terminal(id, window, cx, Terminal::select_all);
    }

    pub(crate) fn clear_session_history(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_terminal(id, window, cx, Terminal::clear_history);
    }

    pub(crate) fn toggle_session_block(
        &mut self,
        id: u64,
        block: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_terminal(id, window, cx, |terminal, cx| {
            terminal.toggle_block(block, cx)
        });
    }

    /// Applies the current appearance to every open terminal.
    pub(crate) fn restyle_terminals(&mut self, cx: &mut Context<Self>) {
        for tab in &self.ssh.tabs {
            // A deleted host keeps the theme it connected with.
            let host = self
                .hosts
                .iter()
                .find(|host| host.id == tab.host.id)
                .unwrap_or(&tab.host);
            let appearance = self.appearance_for(host);
            tab.terminal
                .update(cx, |terminal, cx| terminal.set_appearance(appearance, cx));
            if matches!(tab.status, SessionStatus::Connected) {
                let _ = tab.commands.try_send(self.metrics_command());
            }
        }
        cx.notify();
    }

    /// Readings cost the server a command now and then; a hidden header asks none.
    fn metrics_command(&self) -> ssh::Command {
        ssh::Command::Metrics(self.appearance.header != Header::Hidden)
    }

    /// Measures how fast output arrives while a session stays connected.
    fn follow_output(&self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |workspace, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let connected = workspace.update(cx, |this, cx| {
                    let active = this.view == View::Sessions && this.ssh.active == Some(id);
                    let shown = active && this.appearance.header != Header::Hidden;
                    let Some(tab) = this.ssh.tabs.iter_mut().find(|tab| tab.id == id) else {
                        return false;
                    };
                    let received = tab.terminal.read(cx).received_lines();
                    if tab.vitals.tick(received) && shown {
                        cx.notify();
                    }
                    // A running command shows for how long.
                    if active && tab.terminal.read(cx).timing() {
                        tab.terminal.update(cx, |_, cx| cx.notify());
                    }
                    matches!(tab.status, SessionStatus::Connected)
                });
                if !matches!(connected, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Opens another tab with the host's current settings.
    pub(crate) fn duplicate_session(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.ssh.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let host_id = tab.host.id;
        if self.hosts.iter().any(|host| host.id == host_id) {
            self.selected = Some(host_id);
            self.open_connection(window, cx);
        } else {
            self.retry_error(id, "El host fue eliminado.".into(), cx);
        }
    }

    pub(crate) fn retry_session_tab(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_session(id, window, cx);
        self.retry_session(id, window, cx);
    }

    pub(crate) fn close_other_sessions(
        &mut self,
        keep: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_session(keep, window, cx);
        let others: Vec<_> = self
            .ssh
            .tabs
            .iter()
            .map(|tab| tab.id)
            .filter(|&id| id != keep)
            .collect();
        for id in others {
            self.close_session(id, window, cx);
        }
    }

    /// Closes the session in view. `false` when there is none to close.
    pub(crate) fn close_current_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.ssh.active.filter(|_| self.view == View::Sessions) {
            Some(id) => {
                self.close_session(id, window, cx);
                true
            }
            None => false,
        }
    }

    /// Says no to whatever the session in view is waiting for.
    pub(crate) fn cancel_pending_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self
            .ssh
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == self.ssh.active)
        else {
            return false;
        };
        let id = tab.id;
        match tab.status {
            SessionStatus::Verify { .. } => self.answer_verification(id, false, cx),
            SessionStatus::Passphrase { .. } => self.answer_passphrase(id, false, cx),
            SessionStatus::Connecting if !tab.opened_shell => self.close_session(id, window, cx),
            _ => return false,
        }
        self.focus.focus(window);
        true
    }

    fn retry_session(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.ssh.active != Some(id) {
            return;
        }
        let Some(tab) = self.ssh.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let Some(host) = self
            .hosts
            .iter()
            .find(|host| {
                host.id == tab.host.id
                    && host.hostname == tab.host.hostname
                    && host.port == tab.host.port
            })
            .cloned()
        else {
            self.retry_error(
                id,
                "El host cambió o fue eliminado. Vuelve a Hosts para iniciar otra conexión.".into(),
                cx,
            );
            return;
        };
        if !matches!(tab.status, SessionStatus::Ended(_)) {
            return;
        }
        match self.saved_login(host) {
            Ok(login) => self.connect(login, Some(id), window, cx),
            Err(error) => self.retry_error(id, error.into(), cx),
        }
    }

    fn retry_error(&mut self, id: u64, error: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.ssh.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.status = SessionStatus::Ended(Err(error.into()));
            cx.notify();
        }
    }

    fn connect(
        &mut self,
        login: Login,
        retry_tab: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Login { host, target } = login;
        let username = target.username.clone();
        let ssh::Session {
            commands,
            mut events,
            task,
        } = match ssh::start(target, self.ssh.trust.clone()) {
            Ok(session) => session,
            Err(error) => {
                if let Some(id) = retry_tab {
                    self.retry_error(id, error, cx);
                } else {
                    self.report(
                        format!("No se puede conectar a {}", host.name),
                        error,
                        Some(host.id),
                        cx,
                    );
                }
                return;
            }
        };

        let id = self.ssh.next_id;
        self.ssh.next_id += 1;
        let appearance = self.appearance_for(&host);
        let terminal = cx.new(|cx| Terminal::new(commands.clone(), appearance, cx));
        let tab = SessionTab {
            id,
            host,
            username,
            terminal,
            vitals: Vitals::default(),
            status: SessionStatus::Connecting,
            opened_shell: false,
            confirm_forget: false,
            forgotten: false,
            commands,
            task: Some(task),
        };
        if let Some(position) = self
            .ssh
            .tabs
            .iter()
            .position(|tab| retry_tab == Some(tab.id))
        {
            self.ssh.tabs[position] = tab;
            self.ssh.tab_scroll.scroll_to_item(position);
        } else {
            self.ssh.tabs.push(tab);
            self.ssh.tab_scroll.scroll_to_item(self.ssh.tabs.len() - 1);
        }
        self.switch_view(View::Sessions, cx);
        self.ssh.active = Some(id);
        self.focus.focus(window);
        cx.notify();

        cx.spawn_in(window, async move |workspace, cx| {
            while let Some(event) = events.recv().await {
                let ended = matches!(&event, Event::Ended(_));
                if !matches!(
                    cx.update(|window, cx| workspace.update(cx, |this, cx| {
                        this.receive_session_event(id, event, window, cx)
                    })),
                    Ok(Ok(()))
                ) {
                    return;
                }
                if ended {
                    return;
                }
            }
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |this, cx| {
                    this.receive_session_event(
                        id,
                        Event::Ended(Err("La sesión finalizó sin respuesta.".into())),
                        window,
                        cx,
                    );
                })
            });
        })
        .detach();
    }

    fn receive_session_event(
        &mut self,
        id: u64,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.view == View::Sessions && self.ssh.active == Some(id);
        let metrics = self.metrics_command();
        let Some(tab) = self.ssh.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        match event {
            Event::Data(bytes) => {
                tab.terminal
                    .update(cx, |terminal, cx| terminal.feed(&bytes, cx));
                return;
            }
            Event::Verify {
                algorithm,
                fingerprint,
                reply,
            } => {
                tab.status = SessionStatus::Verify {
                    algorithm,
                    fingerprint,
                    reply,
                    deadline: Instant::now() + ssh::VERIFY_TIMEOUT,
                };
                self.count_down(id, cx);
            }
            Event::Passphrase(reply) => {
                let secret = cx.new(|cx| TextField::secret("Frase de paso", cx));
                if focused && window.is_window_active() {
                    secret.read(cx).focus_handle(cx).focus(window);
                }
                tab.status = SessionStatus::Passphrase {
                    secret,
                    reply,
                    deadline: Instant::now() + ssh::VERIFY_TIMEOUT,
                };
                self.count_down(id, cx);
            }
            Event::Connected => {
                tab.status = SessionStatus::Connected;
                tab.opened_shell = true;
                let _ = tab.commands.try_send(metrics);
                // A key approved on the way in is now on record.
                self.pin = None;
                self.follow_output(id, cx);
                if focused && window.is_window_active() {
                    self.focus_terminal_on_next_frame(id, window, cx);
                }
            }
            Event::Commands(commands) => {
                tab.terminal.update(cx, |terminal, cx| {
                    terminal.set_command_suggestions(commands, cx)
                });
                return;
            }
            Event::Metrics(reading) => tab.vitals.read(reading),
            Event::System(system) => {
                let host = tab.host.clone();
                self.remember_system(host.id, host.hostname, host.port, system, cx);
                return;
            }
            Event::Ended(result) => {
                tab.terminal.update(cx, |terminal, cx| terminal.finish(cx));
                tab.status = SessionStatus::Ended(result);
                if focused && tab.terminal.read(cx).focus_handle(cx).is_focused(window) {
                    self.focus.focus(window);
                }
            }
        }
        cx.notify();
    }

    /// Redraws each second while a tab waits against the clock.
    fn count_down(&self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |workspace, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let waiting = workspace.update(cx, |this, cx| {
                    let waiting = this
                        .ssh
                        .tabs
                        .iter()
                        .any(|tab| tab.id == id && tab.status.waiting());
                    cx.notify();
                    waiting
                });
                if !matches!(waiting, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    pub(crate) fn focus_active_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view == View::Sessions
            && let Some(id) = self.ssh.active
        {
            self.select_session(id, window, cx);
        }
    }

    fn select_session(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(position) = self.ssh.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.ssh.active = Some(id);
        self.ssh.tab_scroll.scroll_to_item(position);
        if matches!(self.ssh.tabs[position].status, SessionStatus::Connected) {
            self.focus_terminal_on_next_frame(id, window, cx);
        }
        cx.notify();
    }

    fn focus_terminal_on_next_frame(&self, id: u64, window: &Window, cx: &Context<Self>) {
        let workspace = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let Some(workspace) = workspace.upgrade() else {
                return;
            };
            let workspace = workspace.read(cx);
            if workspace.view != View::Sessions || workspace.ssh.active != Some(id) {
                return;
            }
            if let Some(tab) = workspace.ssh.tabs.iter().find(|tab| tab.id == id)
                && matches!(tab.status, SessionStatus::Connected)
            {
                tab.terminal.read(cx).focus_handle(cx).focus(window);
            }
        });
    }

    pub(crate) fn close_session(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(position) = self.ssh.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let mut tab = self.ssh.tabs.remove(position);
        if matches!(tab.status, SessionStatus::Connected)
            && tab.commands.try_send(ssh::Command::Close).is_ok()
        {
            tab.task.take();
        }
        if self.ssh.active == Some(id) {
            self.ssh.active = None;
            self.focus.focus(window);
            if let Some(next) = self.ssh.tabs.get(position).or_else(|| self.ssh.tabs.last()) {
                let next = next.id;
                self.select_session(next, window, cx);
            } else if self.view == View::Sessions {
                self.switch_view(View::Hosts, cx);
            }
        }
        cx.notify();
    }

    fn answer_verification(&mut self, id: u64, accepted: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.ssh.tabs.iter_mut().find(|tab| tab.id == id)
            && matches!(tab.status, SessionStatus::Verify { .. })
        {
            let status = std::mem::replace(&mut tab.status, SessionStatus::Connecting);
            if let SessionStatus::Verify { reply, .. } = status {
                let _ = reply.send(accepted);
            }
            cx.notify();
        }
    }

    fn answer_passphrase(&mut self, id: u64, accepted: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.ssh.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        if let SessionStatus::Passphrase { secret, .. } = &tab.status {
            if accepted && secret.read(cx).value().is_empty() {
                return;
            }
            let response = accepted.then(|| secret.update(cx, TextField::take_secret));
            if let SessionStatus::Passphrase { reply, .. } =
                std::mem::replace(&mut tab.status, SessionStatus::Connecting)
            {
                let _ = reply.send(response);
            }
            cx.notify();
        }
    }

    fn ask_to_forget(&mut self, id: u64, asking: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.ssh.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.confirm_forget = asking;
            cx.notify();
        }
    }

    /// Drops the fingerprint Keyward saved for the address of a blocked session.
    fn forget_pin(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.ssh.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        if !tab.confirm_forget {
            return;
        }
        tab.confirm_forget = false;
        let address = tab.address();
        match self.ssh.trust.forget(&tab.host.hostname, tab.host.port) {
            Ok(()) => {
                tab.forgotten = true;
                self.pin = None;
                self.announce(format!("Huella de {address} olvidada"), cx);
            }
            Err(error) => self.report("No se pudo olvidar la huella", error, None, cx),
        }
    }

    pub(crate) fn render_session_tabs(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut tabs = div()
            .id("ssh-session-tabs")
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.ssh.tab_scroll)
            .flex()
            .items_center()
            .gap(px(3.))
            .px_2();

        for tab in &self.ssh.tabs {
            let id = tab.id;
            let selected = self.ssh.active == Some(id);
            let fill = if selected { SURFACE } else { CHROME };
            let label = tab.host.name.clone();
            let shown = motion.enter(("ssh-tab-in", id), window, cx);
            let connecting = matches!(tab.status, SessionStatus::Connecting);
            let tone = tab.status.tone(tab.opened_shell);
            tabs = tabs.child(
                div()
                    .rise(shown)
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .h(px(28.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if selected { LINE_STRONG } else { CHROME }))
                    .bg(rgb(fill))
                    .pr(px(3.))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_session_menu(id, true, event.position, window, cx)
                        }),
                    )
                    .child(
                        motion
                            .surface(
                                ("ssh-tab", id),
                                Palette::new(fill, 0xe2e6ec, 0xd8dde5),
                                true,
                                window,
                                cx,
                            )
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .pl(px(10.))
                            .pr_1()
                            .h(px(26.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(fill))
                            .text_size(px(12.5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if selected { INK } else { INK2 }))
                            .child(dot(tone).opacity(motion.cycle_if(connecting)))
                            .child(div().max_w(px(140.)).truncate().child(label))
                            .on_activate(cx.listener(move |this, _, window, cx| {
                                this.select_session(id, window, cx)
                            })),
                    )
                    .child(
                        icon_button(
                            ("ssh-close", id),
                            icons::WINDOW_CLOSE,
                            "Cerrar pestaña",
                            20.,
                            fill,
                            motion,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.close_session(id, window, cx),
                        )),
                    ),
            );
        }

        div().min_w_0().h_full().flex().items_center().child(tabs)
    }

    pub(crate) fn render_sessions(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(rgb(SUNKEN));
        let Some(tab) = self
            .ssh
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == self.ssh.active)
        else {
            let shown = motion.enter("ssh-no-sessions", window, cx);
            let action = button("ssh-go-hosts", "Ir a Hosts", Kind::Primary)
                .icon(icons::SERVER)
                .run(motion, window, cx, |this, _, cx| {
                    this.switch_view(View::Hosts, cx)
                });
            return pane.child(
                empty(
                    icons::TERMINAL,
                    "No hay sesiones abiertas",
                    "Conéctate a un host desde Hosts o desde su menú contextual. Cada conexión se abre en una pestaña aquí arriba.",
                    action,
                )
                .rise(shown),
            );
        };

        let id = tab.id;
        let ended = matches!(tab.status, SessionStatus::Ended(_));
        let body = if tab.opened_shell {
            let shown = motion.enter(("ssh-terminal-in", id), window, cx);
            div()
                // Dimmed once nothing else will arrive; still there to read and copy.
                .opacity(if ended { 0.65 * shown } else { shown })
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(tab.terminal.clone())
                .into_any_element()
        } else {
            let state = match &tab.status {
                SessionStatus::Connecting => self.connecting_card(tab, motion, window, cx),
                SessionStatus::Verify {
                    algorithm,
                    fingerprint,
                    deadline,
                    ..
                } => self.verify_card(tab, algorithm, fingerprint, *deadline, motion, window, cx),
                SessionStatus::Passphrase {
                    secret, deadline, ..
                } => self.passphrase_card(tab, secret, *deadline, motion, window, cx),
                SessionStatus::Ended(Ok(())) => self.closed_card(tab, motion, window, cx),
                SessionStatus::Ended(Err(failure)) => match &failure.reason {
                    Reason::KeyChanged(conflict) => {
                        self.changed_card(tab, conflict, motion, window, cx)
                    }
                    Reason::Certificate => self.certificate_card(tab, motion, window, cx),
                    _ => self.failure_card(tab, failure, motion, window, cx),
                },
                SessionStatus::Connected => unreachable!("connected sessions have an open shell"),
            };
            let key = format!("ssh-state-{id}-{}", tab.status.label(false));
            let shown = motion.enter(SharedString::from(key), window, cx);
            div()
                .id("ssh-session-state")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .px_6()
                .py(px(32.))
                .child(state.rise(shown).flex_shrink_0())
                .into_any_element()
        };

        let header = tab.opened_shell.then(|| {
            let lines = tab.terminal.read(cx).status().position;
            self.host_header(
                &tab.host,
                &tab.vitals,
                lines.map(|position| position.total),
                ended,
                motion,
                window,
                cx,
            )
        });
        let footer = self.session_bar(tab, motion, window, cx);
        let body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_session_menu(id, false, event.position, window, cx)
                }),
            )
            .child(body);
        pane.children(header.flatten()).child(body).child(footer)
    }

    /// The status line under a session; taller, with actions, once a shell ended.
    fn session_bar(
        &self,
        tab: &SessionTab,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = tab.id;
        let over = tab.opened_shell && matches!(tab.status, SessionStatus::Ended(_));
        let connecting = matches!(tab.status, SessionStatus::Connecting);
        let separator = || text("·").flex_shrink_0().text_color(rgb(INK3));
        let mut bar = div()
            .h(px(if over { 38. } else { 28. }))
            .flex_shrink_0()
            .pl_3()
            .pr_2()
            .flex()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(CHROME))
            .text_size(px(11.5))
            .text_color(rgb(INK2))
            .child(
                status(
                    tab.status.label(tab.opened_shell),
                    tab.status.tone(tab.opened_shell),
                    motion.cycle_if(connecting),
                )
                .flex_shrink_0(),
            )
            .child(separator())
            .child(
                mono(tab.endpoint())
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5)),
            );
        if !over {
            if !tab.opened_shell {
                return bar;
            }
            let host = tab.host.id;
            let mut shown = tab.terminal.read(cx).status();
            let commands = shown.commands.take();
            bar = bar.child(div().flex_1());
            if let Some(commands) = commands {
                let failed = (commands.failed > 0).then(|| {
                    text(format!("{} con error", commands.failed))
                        .flex_shrink_0()
                        .text_color(rgb(DANGER))
                });
                let (errors, fold) = (
                    if commands.errors_only {
                        "Ver todos"
                    } else {
                        "Solo errores"
                    },
                    if commands.all_folded {
                        "Desplegar todo"
                    } else {
                        "Plegar todo"
                    },
                );
                let (filtered, folded) = (tab.terminal.clone(), tab.terminal.clone());
                bar = bar
                    .child(
                        text(counted(commands.count, "comando", "comandos"))
                            .flex_shrink_0()
                            .whitespace_nowrap(),
                    )
                    .children(failed)
                    .when(commands.failed > 0 || commands.errors_only, |bar| {
                        bar.child(
                            button("ssh-errors-only", errors, Kind::Ghost)
                                .small()
                                .on(CHROME)
                                .run(motion, window, cx, move |_, _, cx| {
                                    filtered.update(cx, |t, cx| t.toggle_errors_only(cx));
                                    cx.notify();
                                })
                                .h(px(22.)),
                        )
                    })
                    .child(
                        button("ssh-fold-all", fold, Kind::Ghost)
                            .small()
                            .on(CHROME)
                            .run(motion, window, cx, move |_, _, cx| {
                                folded.update(cx, |t, cx| t.toggle_all_blocks(cx));
                                cx.notify();
                            })
                            .h(px(22.)),
                    )
                    .child(separator());
            }
            return counter(bar, shown).child(
                button("ssh-appearance", "Apariencia", Kind::Ghost)
                    .small()
                    .on(CHROME)
                    .run(motion, window, cx, move |this, window, cx| {
                        let at = window.mouse_position();
                        let entries = this.appearance_entries(host);
                        this.open_menu(at, entries, window, cx)
                    })
                    .h(px(22.)),
            );
        }
        if let SessionStatus::Ended(Err(failure)) = &tab.status {
            bar = bar.child(separator()).child(
                text(failure.message.clone())
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(DANGER)),
            );
        }
        bar.child(div().flex_1())
            .child(
                button("ssh-close-ended", "Cerrar pestaña", Kind::Ghost)
                    .small()
                    .on(CHROME)
                    .run(motion, window, cx, move |this, window, cx| {
                        this.close_session(id, window, cx)
                    }),
            )
            .child(
                button("ssh-retry-ended", "Reconectar", Kind::Secondary)
                    .icon(icons::REFRESH)
                    .small()
                    .run(motion, window, cx, move |this, window, cx| {
                        this.retry_session(id, window, cx)
                    }),
            )
    }

    fn connecting_card(
        &self,
        tab: &SessionTab,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = tab.id;
        card(480., LINE)
            .child(card_head(
                host_tile(tab.host.os.as_deref(), 36.),
                format!("Conectando a {}", tab.host.name),
                mono(tab.endpoint()).text_color(rgb(INK2)),
            ))
            .child(
                div()
                    .relative()
                    .h(px(4.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(rgb(PRESSED))
                    .child(motion.sweep(0x8f99ab)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(paragraph("Esperando respuesta del servidor…"))
                    .child(
                        button("ssh-cancel-connect", "Cancelar", Kind::Secondary)
                            .shortcut("Esc")
                            .run(motion, window, cx, move |this, window, cx| {
                                this.close_session(id, window, cx)
                            }),
                    ),
            )
    }

    /// The first time a server is seen: what it presents, and how to check it.
    #[allow(clippy::too_many_arguments)]
    fn verify_card(
        &self,
        tab: &SessionTab,
        algorithm: &str,
        fingerprint: &str,
        deadline: Instant,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = tab.id;
        let (kind, file) = key_kind(algorithm);
        let command = format!("ssh-keygen -lf /etc/ssh/ssh_host_{file}_key.pub");
        let copied = fingerprint.to_owned();
        let presented = sunken()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(14.))
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        section(format!("Huella de la clave · {kind} · SHA-256"))
                            .text_size(px(11.5)),
                    )
                    .child(
                        button("ssh-copy-fingerprint", "Copiar", Kind::Ghost)
                            .icon(icons::COPY)
                            .small()
                            .on(SUNKEN)
                            .run(motion, window, cx, move |this, _, cx| {
                                this.copy("Huella copiada", copied.clone(), cx)
                            }),
                    ),
            )
            .child(
                mono(fingerprint.to_owned())
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::BOLD),
            );
        card(600., WARN_LINE)
            .child(card_head(
                tinted_tile(icons::SHIELD, Tone::Warn, 36.),
                format!("Primera conexión a {}", tab.host.name),
                paragraph(
                    "Keyward aún no conoce la clave de este servidor. Compárala con una fuente de confianza antes de enviar tus credenciales.",
                )
                .text_size(px(13.)),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(pair("Servidor", mono(tab.address())))
                    .child(pair("Usuario", mono(tab.username.clone()))),
            )
            .child(presented)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(paragraph(
                        "Pídela a quien administra el servidor, o ejecútalo allí:",
                    ))
                    .child(self.command_box("ssh-copy-check", command, motion, window, cx)),
            )
            .child(divider())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(countdown(deadline))
                    .child(div().flex_1())
                    .child(
                        button("ssh-reject-key", "No conectar", Kind::Secondary)
                            .shortcut("Esc")
                            .run(motion, window, cx, move |this, _, cx| {
                                this.answer_verification(id, false, cx)
                            }),
                    )
                    .child(
                        button("ssh-trust-key", "Confiar y conectar", Kind::Primary)
                            .icon(icons::SHIELD_CHECK)
                            .run(motion, window, cx, move |this, _, cx| {
                                this.answer_verification(id, true, cx)
                            }),
                    ),
            )
            .child(hint(format!(
                "Si confías, la huella se guarda en Keyward para {} y no se vuelve a preguntar. ~/.ssh/known_hosts no se modifica.",
                tab.address()
            )))
    }

    /// A server whose key differs from the recorded one. There is no retry here.
    fn changed_card(
        &self,
        tab: &SessionTab,
        conflict: &Conflict,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = tab.id;
        let line = |name: String, value: String, alarm: bool| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    text(name)
                        .text_size(px(12.))
                        .text_color(rgb(if alarm { DANGER } else { INK2 }))
                        .when(alarm, |name| name.font_weight(FontWeight::SEMIBOLD)),
                )
                .child(
                    mono(value)
                        .text_size(px(12.5))
                        .when(alarm, |value| value.text_color(rgb(DANGER))),
                )
        };
        let mut compare = sunken().flex().flex_col().gap_2().px(px(14.)).py_3();
        if let Some(saved) = &conflict.keyward {
            compare = compare.child(line("Guardada en Keyward".into(), saved.clone(), false));
        }
        if let Some((number, saved)) = &conflict.known_hosts {
            compare = compare.child(line(
                format!("En ~/.ssh/known_hosts, línea {number}"),
                saved.clone(),
                false,
            ));
        }
        compare = compare.child(line(
            "Presentada ahora".into(),
            conflict.presented.clone(),
            true,
        ));
        let mut details = format!(
            "La clave de {} ({}) ha cambiado.\n",
            tab.host.name,
            tab.address()
        );
        if let Some(saved) = &conflict.keyward {
            details.push_str(&format!("Guardada en Keyward: {saved}\n"));
        }
        if let Some((number, saved)) = &conflict.known_hosts {
            details.push_str(&format!("known_hosts, línea {number}: {saved}\n"));
        }
        details.push_str(&format!("Presentada ahora: {}", conflict.presented));

        let mut legit = div().flex().flex_col().gap_2().child(
            text("Si el cambio es legítimo")
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD),
        );
        if conflict.known_hosts.is_some() {
            legit = legit
                .child(paragraph(
                    "Keyward no modifica ~/.ssh/known_hosts. Borra allí la entrada antigua con:",
                ))
                .child(self.command_box(
                    "ssh-copy-removal",
                    keygen_removal(&tab.host.hostname, tab.host.port),
                    motion,
                    window,
                    cx,
                ));
        }
        if tab.forgotten {
            legit = legit
                .child(paragraph(
                    "La huella guardada en Keyward se olvidó. Al conectar de nuevo tendrás que verificar la que presente el servidor.",
                ))
                .child(div().flex().child(
                    button("ssh-reconnect-forgotten", "Conectar y verificar", Kind::Secondary)
                        .icon(icons::REFRESH)
                        .small()
                        .run(motion, window, cx, move |this, window, cx| {
                            this.retry_session(id, window, cx)
                        }),
                ));
        } else if conflict.keyward.is_some() {
            if tab.confirm_forget {
                legit = legit.child(confirmation(
                    format!("¿Olvidar la huella de {}?", tab.address()),
                    "Hazlo solo si has confirmado el cambio con quien administra el servidor. La próxima conexión te pedirá verificar la nueva.",
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            button("ssh-keep-pin", "Conservar", Kind::Secondary).run(
                                motion,
                                window,
                                cx,
                                move |this, _, cx| this.ask_to_forget(id, false, cx),
                            ),
                        )
                        .child(
                            button("ssh-forget-pin", "Olvidar huella", Kind::Danger)
                                .icon(icons::TRASH)
                                .run(motion, window, cx, move |this, _, cx| {
                                    this.forget_pin(id, cx)
                                }),
                        ),
                ));
            } else {
                legit = legit.child(paragraph(
                    "Olvida la huella guardada y vuelve a conectar para verificar la nueva.",
                ));
                legit = legit.child(
                    div().flex().child(
                        button(
                            "ssh-ask-forget",
                            "Olvidar la huella guardada…",
                            Kind::DangerGhost,
                        )
                        .icon(icons::TRASH)
                        .small()
                        .run(motion, window, cx, move |this, _, cx| {
                            this.ask_to_forget(id, true, cx)
                        }),
                    ),
                );
            }
        }

        card(600., DANGER_LINE)
            .child(card_head(
                tinted_tile(icons::SHIELD, Tone::Danger, 36.),
                format!("La clave de {} ha cambiado", tab.host.name),
                paragraph("Keyward bloqueó la conexión antes de enviar tus credenciales.")
                    .text_size(px(13.)),
            ))
            .child(
                paragraph(
                    "Puede deberse a una reinstalación del servidor o a que alguien intercepta la conexión. No continúes hasta confirmarlo con quien lo administra.",
                )
                .text_size(px(13.))
                .text_color(rgb(INK)),
            )
            .child(compare)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("ssh-copy-details", "Copiar detalles", Kind::Secondary)
                            .icon(icons::COPY)
                            .run(motion, window, cx, move |this, _, cx| {
                                this.copy("Detalles copiados", details.clone(), cx)
                            }),
                    )
                    .child(
                        button("ssh-close-blocked", "Cerrar pestaña", Kind::Primary).run(
                            motion,
                            window,
                            cx,
                            move |this, window, cx| this.close_session(id, window, cx),
                        ),
                    ),
            )
            .child(divider())
            .child(legit)
    }

    fn certificate_card(
        &self,
        tab: &SessionTab,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (id, host_id) = (tab.id, tab.host.id);
        let command = ssh_command(&tab.host.hostname, tab.host.port, Some(&tab.username));
        card(560., LINE)
            .child(card_head(
                tinted_tile(icons::LOCK, Tone::Neutral, 36.),
                format!("Keyward no admite el certificado de {}", tab.host.name),
                paragraph(
                    "El servidor se identifica con un certificado de host y Keyward todavía no puede validarlo. Se bloqueó la conexión; no se enviaron credenciales.",
                )
                .text_size(px(13.)),
            ))
            .child(pair("Servidor", mono(tab.address())))
            .child(paragraph(
                "Mientras tanto, puedes conectarte desde Terminal, que valida certificados con @cert-authority:",
            ))
            .child(self.command_box("ssh-copy-command", command, motion, window, cx))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("ssh-show-host", "Ver host", Kind::Secondary).run(
                            motion,
                            window,
                            cx,
                            move |this, _, cx| this.reveal_host(host_id, cx),
                        ),
                    )
                    .child(
                        button("ssh-close-blocked", "Cerrar pestaña", Kind::Primary).run(
                            motion,
                            window,
                            cx,
                            move |this, window, cx| this.close_session(id, window, cx),
                        ),
                    ),
            )
    }

    /// A connection that failed, with what is worth checking for that kind of failure.
    fn failure_card(
        &self,
        tab: &SessionTab,
        failure: &Failure,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (id, host_id) = (tab.id, tab.host.id);
        let identity = tab.host.identity.and_then(|id| self.identity(id));
        let access = identity.map_or_else(
            || "Identidad no disponible".to_owned(),
            |identity| format!("Identidad · {}", identity.name),
        );
        // The system's own words stay available, under a cause people can read.
        let (cause, technical) = match (&failure.reason, failure.message.split_once(": ")) {
            (Reason::Network, Some((cause, detail))) => {
                (format!("{cause}."), Some(detail.to_owned()))
            }
            _ => (failure.message.clone(), None),
        };
        let user = &tab.username;
        let checks: Vec<String> = match (&failure.reason, identity) {
            (Reason::Network, _) => vec![
                format!(
                    "La dirección {} y el puerto {}.",
                    tab.host.hostname, tab.host.port
                ),
                "Que el servidor esté encendido y acepte conexiones SSH.".into(),
                "Tu red, VPN o cortafuegos.".into(),
            ],
            (Reason::Credentials, Some(identity)) if identity.key.is_some() => vec![format!(
                "El usuario {user} y que su authorized_keys incluya la clave de la identidad «{}».",
                identity.name
            )],
            (Reason::Credentials, Some(identity)) => vec![
                format!(
                    "El usuario {user} y la contraseña de la identidad «{}».",
                    identity.name
                ),
                "Que el servidor acepte contraseñas (PasswordAuthentication).".into(),
            ],
            _ => Vec::new(),
        };
        let details = format!(
            "{} ({})\n{}",
            tab.host.name,
            tab.endpoint(),
            failure.message
        );
        let mut card = card(520., LINE)
            .child(card_head(
                tinted_tile(icons::ALERT, Tone::Danger, 36.),
                format!("No se pudo conectar a {}", tab.host.name),
                paragraph(cause).text_size(px(13.)),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(pair("Servidor", mono(tab.endpoint())))
                    .child(pair("Acceso", text(access).truncate())),
            );
        if let Some(technical) = technical {
            card = card.child(
                sunken()
                    .px(px(14.))
                    .py_2()
                    .child(hint("Detalle técnico"))
                    .child(mono(technical)),
            );
        }
        if !checks.is_empty() {
            let mut list = sunken()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(14.))
                .py_3()
                .child(
                    text("Qué revisar")
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD),
                );
            for check in checks {
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(paragraph("•"))
                        .child(paragraph(check).flex_1().min_w_0()),
                );
            }
            card = card.child(list);
        }
        card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button("ssh-copy-error", "Copiar detalles", Kind::Ghost)
                        .icon(icons::COPY)
                        .run(motion, window, cx, move |this, _, cx| {
                            this.copy("Detalles copiados", details.clone(), cx)
                        }),
                )
                .child(div().flex_1())
                .child(
                    button("ssh-edit-host", "Editar host", Kind::Secondary)
                        .icon(icons::PENCIL)
                        .run(motion, window, cx, move |this, window, cx| {
                            this.perform(Action::EditHost(host_id), window, cx)
                        }),
                )
                .child(
                    button("ssh-retry", "Reintentar", Kind::Primary)
                        .icon(icons::REFRESH)
                        .run(motion, window, cx, move |this, window, cx| {
                            this.retry_session(id, window, cx)
                        }),
                ),
        )
    }

    fn closed_card(
        &self,
        tab: &SessionTab,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = tab.id;
        card(460., LINE)
            .child(card_head(
                tinted_tile(icons::TERMINAL, Tone::Neutral, 36.),
                format!("La sesión con {} terminó", tab.host.name),
                paragraph("El servidor cerró la sesión antes de abrir la terminal.")
                    .text_size(px(13.)),
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("ssh-close-closed", "Cerrar pestaña", Kind::Secondary).run(
                            motion,
                            window,
                            cx,
                            move |this, window, cx| this.close_session(id, window, cx),
                        ),
                    )
                    .child(
                        button("ssh-retry", "Reconectar", Kind::Primary)
                            .icon(icons::REFRESH)
                            .run(motion, window, cx, move |this, window, cx| {
                                this.retry_session(id, window, cx)
                            }),
                    ),
            )
    }

    fn passphrase_card(
        &self,
        tab: &SessionTab,
        secret: &gpui::Entity<TextField>,
        deadline: Instant,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = tab.id;
        let key = tab
            .host
            .identity
            .and_then(|id| self.identity(id))
            .map_or_else(
                || "Clave privada".to_owned(),
                |identity| match &identity.key {
                    Some(file) => format!("{} · {file}", identity.name),
                    None => identity.name.clone(),
                },
            );
        card(480., LINE)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    this.answer_passphrase(id, true, cx);
                }
            }))
            .child(card_head(
                tinted_tile(icons::LOCK, Tone::Neutral, 36.),
                format!("Desbloquea la clave de {}", tab.host.name),
                paragraph(
                    "La clave privada está cifrada. Escribe su frase de paso para continuar.",
                )
                .text_size(px(13.)),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(pair("Identidad", text(key).truncate()))
                    .child(pair("Servidor", mono(tab.endpoint()))),
            )
            .child(field(
                "Frase de paso",
                false,
                secret.clone(),
                Some("Solo se usa para esta conexión. No se guarda."),
                None,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(countdown(deadline))
                    .child(div().flex_1())
                    .child(
                        button("cancel-passphrase", "Cancelar", Kind::Secondary)
                            .shortcut("Esc")
                            .run(motion, window, cx, move |this, _, cx| {
                                this.answer_passphrase(id, false, cx)
                            }),
                    )
                    .child(
                        button("unlock-key", "Desbloquear", Kind::Primary)
                            .icon(icons::LOCK)
                            .shortcut("↩")
                            .run(motion, window, cx, move |this, _, cx| {
                                this.answer_passphrase(id, true, cx)
                            }),
                    ),
            )
    }

    /// Something to run elsewhere, with a button that copies it.
    fn command_box(
        &self,
        id: &'static str,
        command: String,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let copied = command.clone();
        sunken()
            .flex()
            .items_center()
            .gap_2()
            .pl(px(10.))
            .pr(px(6.))
            .py(px(4.))
            .child(mono(command).flex_1().min_w_0())
            .child(
                button(id, "Copiar", Kind::Ghost)
                    .icon(icons::COPY)
                    .small()
                    .on(SUNKEN)
                    .run(motion, window, cx, move |this, _, cx| {
                        this.copy("Comando copiado", copied.clone(), cx)
                    }),
            )
    }

    fn copy(&mut self, confirmation: &'static str, value: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.announce(confirmation, cx);
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Adds the line and size counter of a terminal to the session bar.
fn counter(bar: Div, status: terminal::Status) -> Div {
    let item = |value: String| text(value).flex_shrink_0().whitespace_nowrap();
    let separator = || text("·").flex_shrink_0().text_color(rgb(INK3));
    let bar = bar.when_some(status.selected, |bar, lines| {
        bar.child(badge(
            counted(lines, "línea seleccionada", "líneas seleccionadas"),
            Tone::Info,
            None,
        ))
    });
    let bar = match status.position {
        Some(position) => bar
            .child(
                item(counted(position.total, "línea", "líneas"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK)),
            )
            .child(separator())
            .child(item(format!(
                "Lín {}, Col {}",
                position.line, position.column
            ))),
        None => bar.child(item("Pantalla completa".into())),
    };
    bar.child(separator())
        .child(item(format!("{} × {}", status.cols, status.rows)))
}

/// The box that holds what a session has to say before its terminal.
fn card(width: f32, edge: u32) -> Div {
    div()
        .w(px(width))
        .max_w_full()
        .flex()
        .flex_col()
        .gap_4()
        .px_6()
        .py(px(22.))
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(edge))
        .bg(rgb(SURFACE))
}

fn card_head(leading: Div, title: String, detail: impl IntoElement) -> Div {
    div().flex().gap(px(14.)).child(leading).child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                text(title)
                    .text_size(px(16.))
                    .line_height(relative(1.35))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(detail),
    )
}

fn sunken() -> Div {
    div()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(SUNKEN))
}

fn countdown(deadline: Instant) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(rgb(INK2))
        .child(glyph(icons::CLOCK, 14., INK3))
        .child(format!("Caduca en {}", remaining(deadline)))
}
