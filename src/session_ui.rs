use gpui::{
    AppContext, Context, Div, Focusable, FontWeight, MouseButton, MouseDownEvent, Pixels, Point,
    ScrollHandle, SharedString, Window, div, prelude::*, px, rgb, svg,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::AbortHandle,
};
use zeroize::Zeroizing;

use crate::{
    context_menu::Entry,
    host_trust::TrustStore,
    hosts::{Host, HostAuth},
    icons,
    menus::Action,
    motion::{Activate, MotionFrame, Palette, Rise},
    ssh::{self, Auth, Event, Password, Target},
    terminal::Terminal,
    text_field::TextField,
    ui::{Button, button},
    workspace::{View, Workspace, valid_username},
};

const MUTED: u32 = 0x626772;
const LINE: u32 = 0xdce0e5;
const CHROME: u32 = 0xeff0f3;
const FAILED: u32 = 0xa63136;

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
    },
    Passphrase {
        secret: gpui::Entity<TextField>,
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
    },
    Connected,
    Ended(Result<(), String>),
}

impl SessionStatus {
    fn label(&self) -> &'static str {
        match self {
            Self::Connecting => "Conectando",
            Self::Verify { .. } => "Verificar huella",
            Self::Connected => "Conectado",
            Self::Passphrase { .. } => "Frase de paso",
            Self::Ended(Ok(())) => "Sesión cerrada",
            Self::Ended(Err(_)) => "Error de conexión",
        }
    }

    fn color(&self) -> u32 {
        match self {
            Self::Connected => 0x278061,
            Self::Verify { .. } | Self::Passphrase { .. } => 0x9d691c,
            Self::Ended(Err(_)) => FAILED,
            _ => MUTED,
        }
    }
}

struct SessionTab {
    id: u64,
    host: Host,
    username: String,
    terminal: gpui::Entity<Terminal>,
    status: SessionStatus,
    opened_shell: bool,
    commands: mpsc::Sender<ssh::Command>,
    task: Option<AbortHandle>,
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

    pub(crate) fn status_for(&self, host_id: i64) -> (&'static str, u32) {
        let status = self.tabs.iter().filter(|tab| tab.host.id == host_id);
        if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Connected))
        {
            ("Conectado", 0x24674f)
        } else if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Verify { .. }))
        {
            ("Verificar huella", 0x785214)
        } else if status
            .clone()
            .any(|tab| matches!(tab.status, SessionStatus::Connecting))
        {
            ("Conectando", 0x465872)
        } else {
            ("Sin sesión activa", MUTED)
        }
    }
}

impl Workspace {
    pub(crate) fn open_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(host) = self.selected_host().cloned() else {
            return;
        };
        if host.auth.is_none() {
            self.edit_host(window, cx);
            return;
        }
        if let Some(HostAuth::Identity(id)) = host.auth
            && self
                .identity(id)
                .is_some_and(|identity| !identity.password_local)
        {
            self.switch_view(View::Identities, cx);
            self.open_identity_editor(Some(id), window, cx);
            return;
        }
        match self.saved_login(host) {
            Ok(login) => self.connect(login, None, window, cx),
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
            }
        }
    }

    pub(crate) fn saved_login(&self, host: Host) -> Result<Login, &'static str> {
        let auth = match &host.auth {
            Some(HostAuth::Agent) => Auth::Agent,
            Some(HostAuth::Identity(id)) => {
                let identity = self
                    .identity(*id)
                    .ok_or("La identidad guardada ya no existe.")?;
                if !identity.password_local {
                    return Err(
                        "Abre esta identidad en Identidades para guardar su contraseña en Keyward.",
                    );
                }
                Auth::Password(Password::Local {
                    vault: self.vault.clone(),
                    account: identity.password_ref.clone(),
                })
            }
            Some(HostAuth::Key(path)) => Auth::Key(path.clone()),
            None => return Err("Configura la autenticación del host antes de conectar."),
        };
        let username = self
            .host_username(&host)
            .map(str::to_owned)
            .or_else(|| std::env::var("USER").ok())
            .filter(|name| valid_username(name))
            .ok_or("Configura un usuario de SSH válido en el host.")?;
        let target = Target {
            hostname: host.hostname.clone(),
            port: host.port,
            username,
            auth,
            detect_system: host.os.is_none(),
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
        let ended = matches!(tab.status, SessionStatus::Ended(_));
        let others = self.ssh.tabs.len() > 1;
        let mut entries = Vec::new();
        if !on_tab {
            let terminal = tab.terminal.read(cx);
            let connected = matches!(tab.status, SessionStatus::Connected);
            let clipboard = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|text| !text.is_empty());
            entries.extend([
                Entry::action("Copiar", Action::CopySelection(id))
                    .shortcut("⌘C")
                    .enabled(terminal.selected_text().is_some()),
                Entry::action("Pegar", Action::Paste(id))
                    .shortcut("⌘V")
                    .enabled(connected && clipboard),
                Entry::action("Seleccionar todo", Action::SelectAll(id))
                    .shortcut("⌘A")
                    .enabled(tab.opened_shell),
                Entry::Separator,
                Entry::action("Limpiar historial", Action::ClearHistory(id))
                    .enabled(tab.opened_shell),
                Entry::Separator,
            ]);
        }
        entries.extend([
            Entry::action("Duplicar sesión", Action::DuplicateSession(id)),
            Entry::action("Reconectar", Action::RetrySession(id)).enabled(ended),
            Entry::action(
                "Copiar dirección",
                Action::CopyText(tab.host.hostname.clone()),
            ),
            Entry::Separator,
            Entry::action("Cerrar sesión", Action::CloseSession(id)),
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
            tab.status = SessionStatus::Ended(Err(error));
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
                    self.error = Some(error);
                    cx.notify();
                }
                return;
            }
        };

        let id = self.ssh.next_id;
        self.ssh.next_id += 1;
        let terminal = cx.new(|cx| Terminal::new(commands.clone(), cx));
        let tab = SessionTab {
            id,
            host,
            username,
            terminal,
            status: SessionStatus::Connecting,
            opened_shell: false,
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
                };
            }
            Event::Passphrase(reply) => {
                let secret = cx.new(|cx| TextField::secret("Frase de paso", cx));
                if focused && window.is_window_active() {
                    secret.read(cx).focus_handle(cx).focus(window);
                }
                tab.status = SessionStatus::Passphrase { secret, reply };
            }
            Event::Connected => {
                tab.status = SessionStatus::Connected;
                tab.opened_shell = true;
                if focused && window.is_window_active() {
                    self.focus_terminal_on_next_frame(id, window, cx);
                }
            }
            Event::System(system) => {
                let host = tab.host.clone();
                self.remember_system(host.id, host.hostname, host.port, system, cx);
                return;
            }
            Event::Ended(result) => {
                tab.status = SessionStatus::Ended(result);
                if focused && tab.terminal.read(cx).focus_handle(cx).is_focused(window) {
                    self.focus.focus(window);
                }
            }
        }
        cx.notify();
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
            .gap_1()
            .px_1();

        for tab in &self.ssh.tabs {
            let id = tab.id;
            let selected = self.ssh.active == Some(id);
            let fill = if selected { 0xfcfcfd } else { CHROME };
            let label = tab.host.name.clone();
            let shown = motion.enter(("ssh-tab-in", id), window, cx);
            let waiting = matches!(tab.status, SessionStatus::Connecting);
            tabs = tabs.child(
                div()
                    .rise(shown)
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(if selected { 0xd3d7df } else { CHROME }))
                    .bg(rgb(fill))
                    .pr_1()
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
                                Palette::new(fill, 0xe4e7ec, 0xd6dbe4),
                                true,
                                window,
                                cx,
                            )
                            .flex()
                            .items_center()
                            .gap_2()
                            .pl_3()
                            .pr_2()
                            .h(px(30.))
                            .rounded(px(6.))
                            .text_xs()
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if selected { 0x23252a } else { MUTED }))
                            .child(
                                status_dot(tab.status.color())
                                    .when(waiting, |dot| dot.opacity(motion.pulse())),
                            )
                            .child(div().max_w(px(145.)).truncate().child(label))
                            .on_activate(cx.listener(move |this, _, window, cx| {
                                this.select_session(id, window, cx)
                            })),
                    )
                    .child(
                        motion
                            .surface(
                                ("ssh-close", id),
                                Palette::new(fill, 0xe1e4ea, 0xd3d9e2),
                                true,
                                window,
                                cx,
                            )
                            .size(px(22.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(icons::WINDOW_CLOSE)
                                    .size(px(14.))
                                    .text_color(rgb(MUTED)),
                            )
                            .on_activate(cx.listener(move |this, _, window, cx| {
                                this.close_session(id, window, cx)
                            })),
                    ),
            );
        }

        div()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .pl_3()
            .child(tabs)
    }

    pub(crate) fn render_sessions(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let pane = div().flex_1().min_h_0().min_w_0().flex().flex_col();
        let Some(tab) = self
            .ssh
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == self.ssh.active)
        else {
            let shown = motion.enter("ssh-no-sessions", window, cx);
            return pane.child(session_state(
                state_heading(
                    icons::TERMINAL,
                    MUTED,
                    "No hay sesiones abiertas",
                    "Elige un host para iniciar una sesión SSH.",
                )
                .rise(shown)
                .child(
                    button(
                        "ssh-go-hosts",
                        "Ver hosts",
                        Button::Primary,
                        true,
                        motion,
                        window,
                        cx,
                    )
                    .on_activate(cx.listener(|this, _, _, cx| this.switch_view(View::Hosts, cx))),
                ),
            ));
        };

        let id = tab.id;
        let endpoint = format!("{}@{}:{}", tab.username, tab.host.hostname, tab.host.port);

        let body = if tab.opened_shell {
            let shown = motion.enter(("ssh-terminal-in", id), window, cx);
            div()
                .opacity(shown)
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(tab.terminal.clone())
                .into_any_element()
        } else {
            let state = match &tab.status {
                SessionStatus::Connecting => state_heading(
                    icons::TERMINAL,
                    MUTED,
                    "Conectando por SSH…",
                    "Esperando respuesta del servidor.",
                )
                .child(
                    div()
                        .relative()
                        .w(px(160.))
                        .h(px(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(0xe8eaee))
                        .child(motion.sweep(0x8f99ab)),
                ),
                SessionStatus::Ended(result) => {
                    let (title, message) = match result {
                        Ok(()) => ("Sesión cerrada", "El servidor terminó la sesión."),
                        Err(error) => ("No se pudo conectar", error.as_str()),
                    };
                    state_heading(icons::TERMINAL, tab.status.color(), title, message).child(
                        button(
                            "ssh-retry",
                            "Reintentar",
                            Button::Primary,
                            true,
                            motion,
                            window,
                            cx,
                        )
                        .on_activate(cx.listener(
                            move |this, _, window, cx| this.retry_session(id, window, cx),
                        )),
                    )
                }
                SessionStatus::Verify {
                    algorithm,
                    fingerprint,
                    ..
                } => state_heading(
                    icons::SHIELD,
                    tab.status.color(),
                    "Verifica la clave del servidor",
                    "Compara la huella con una fuente confiable antes de continuar.",
                )
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .bg(rgb(0xebedf2))
                        .font_family("Menlo")
                        .text_xs()
                        .child(format!("{algorithm} · {fingerprint}")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button(
                                "ssh-reject-key",
                                "Cancelar",
                                Button::Secondary,
                                true,
                                motion,
                                window,
                                cx,
                            )
                            .on_activate(cx.listener(
                                move |this, _, _, cx| {
                                    this.answer_verification(id, false, cx);
                                },
                            )),
                        )
                        .child(
                            button(
                                "ssh-trust-key",
                                "Confiar y conectar",
                                Button::Primary,
                                true,
                                motion,
                                window,
                                cx,
                            )
                            .on_activate(cx.listener(
                                move |this, _, _, cx| {
                                    this.answer_verification(id, true, cx);
                                },
                            )),
                        ),
                ),
                SessionStatus::Passphrase { secret, .. } => div()
                    .w(px(390.))
                    .max_w_full()
                    .p_5()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(0xfcfcfd))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Desbloquea la clave privada"),
                    )
                    .child(secret.clone())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                button(
                                    "cancel-passphrase",
                                    "Cancelar",
                                    Button::Secondary,
                                    true,
                                    motion,
                                    window,
                                    cx,
                                )
                                .on_activate(cx.listener(
                                    move |this, _, _, cx| this.answer_passphrase(id, false, cx),
                                )),
                            )
                            .child(
                                button(
                                    "unlock-key",
                                    "Desbloquear",
                                    Button::Primary,
                                    true,
                                    motion,
                                    window,
                                    cx,
                                )
                                .on_activate(cx.listener(
                                    move |this, _, _, cx| this.answer_passphrase(id, true, cx),
                                )),
                            ),
                    ),
                SessionStatus::Connected => unreachable!("connected sessions have an open shell"),
            };
            let key = format!("ssh-state-{id}-{}", tab.status.label());
            let shown = motion.enter(SharedString::from(key), window, cx);
            session_state(state.rise(shown)).into_any_element()
        };

        let mut footer = div()
            .h(px(26.))
            .flex_shrink_0()
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(CHROME))
            .text_size(px(11.))
            .text_color(rgb(MUTED))
            .child(
                status_dot(tab.status.color())
                    .when(matches!(tab.status, SessionStatus::Connecting), |dot| {
                        dot.opacity(motion.pulse())
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tab.status.label()),
            )
            .child(div().flex_shrink_0().child("·"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family("Menlo")
                    .child(endpoint),
            );
        if tab.opened_shell
            && let SessionStatus::Ended(result) = &tab.status
        {
            if let Err(error) = result {
                footer = footer.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(FAILED))
                        .child(error.clone()),
                );
            }
            footer = footer.child(
                motion
                    .surface(
                        "ssh-retry-ended",
                        Palette::new(CHROME, 0xe1e4ea, 0xd3d9e2),
                        true,
                        window,
                        cx,
                    )
                    .ml_auto()
                    .flex_shrink_0()
                    .px_2()
                    .rounded(px(4.))
                    .child("Reintentar")
                    .on_activate(
                        cx.listener(move |this, _, window, cx| this.retry_session(id, window, cx)),
                    ),
            );
        }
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
        pane.child(body).child(footer)
    }
}

fn status_dot(color: u32) -> Div {
    div()
        .size(px(6.))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(color))
}

fn session_state(content: Div) -> gpui::Stateful<Div> {
    div()
        .id("ssh-session-state")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .px_5()
        .py_10()
        .bg(rgb(0xf7f8fa))
        .child(content.flex_shrink_0())
}

fn state_heading(icon: &'static str, color: u32, title: &'static str, message: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .gap_3()
        .max_w(px(520.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(38.))
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(0xeff0f3))
                .child(svg().path(icon).size(px(20.)).text_color(rgb(color))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(div().text_color(rgb(MUTED)).child(message.to_owned())),
        )
}
