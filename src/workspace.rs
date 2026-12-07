use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, KeyBinding, Menu, MenuItem, Window,
    actions,
};

use crate::{
    context_menu::ContextMenu,
    group_ui::GroupEditor,
    host_trust::{Pin, TrustStore},
    hosts::{Host, HostStore},
    identities::Identity,
    identity_ui::IdentityEditor,
    monitor_ui::Monitor,
    session_ui::Sessions,
    terminal_theme::{
        self, Appearance, Choice, FONT_SIZE_SETTING, GROUPING_SETTING, Grouping, HEADER_SETTING,
        Header, NUMBERS_SETTING, Numbers, THEME_SETTING,
    },
    text_field::{TextChanged, TextField},
    toast::Toast,
    update_ui::{AUTOMATIC_SETTING, Updates},
    vault::Vault,
    widgets::keys,
    window_chrome::WindowChrome,
};

actions!(
    keyward,
    [
        NewHost,
        FindHosts,
        SaveHost,
        Dismiss,
        NextField,
        PreviousField,
        CheckUpdates,
        Quit
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Hosts,
    Monitor,
    Sessions,
    Identities,
    Updates,
}

/// The field a form error is about, so it shows next to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Field {
    Name,
    Address,
    Port,
    Identity,
    Key,
    GroupName,
    IdentityName,
    IdentityUser,
    Password,
}

pub(crate) struct FormError {
    /// `None` when it concerns the form as a whole.
    pub(crate) field: Option<Field>,
    pub(crate) message: String,
}

impl<T: Into<String>> From<T> for FormError {
    fn from(message: T) -> Self {
        Self {
            field: None,
            message: message.into(),
        }
    }
}

/// A failure with no form to show it.
pub(crate) struct Alert {
    pub(crate) title: String,
    pub(crate) detail: String,
    /// Host whose settings would fix it.
    pub(crate) host: Option<i64>,
}

pub(crate) struct Editor {
    pub(crate) id: Option<i64>,
    pub(crate) name: Entity<TextField>,
    pub(crate) hostname: Entity<TextField>,
    pub(crate) port: Entity<TextField>,
    pub(crate) group: Entity<TextField>,
    pub(crate) identity: Option<i64>,
    /// Typing the name of a group that does not exist yet.
    pub(crate) new_group: bool,
    /// A saved host that only lacks a way in; saving it connects.
    pub(crate) configuring: bool,
    pub(crate) theme: Option<&'static str>,
    pub(crate) unified_prompt: bool,
}

pub(crate) struct Workspace {
    pub(crate) store: Arc<Mutex<HostStore>>,
    pub(crate) vault: Vault,
    pub(crate) hosts: Vec<Host>,
    pub(crate) groups: Vec<String>,
    /// Group currently open in the inventory.
    pub(crate) group: Option<String>,
    pub(crate) group_editor: Option<GroupEditor>,
    pub(crate) menu: Option<ContextMenu>,
    pub(crate) monitor: Monitor,
    pub(crate) identities: Vec<Identity>,
    pub(crate) identity_editor: Option<IdentityEditor>,
    pub(crate) selected: Option<i64>,
    /// Last selected host, still drawn while the details panel closes.
    pub(crate) inspected: Option<i64>,
    pub(crate) view: View,
    pub(crate) sort_ascending: bool,
    pub(crate) search: Entity<TextField>,
    pub(crate) focus: FocusHandle,
    pub(crate) editor: Option<Editor>,
    pub(crate) toast: Option<Toast>,
    /// Number of toasts shown so far.
    pub(crate) toast_serial: u64,
    pub(crate) error: Option<FormError>,
    pub(crate) alert: Option<Alert>,
    /// Saved fingerprint of the host in the details panel, keyed by its address.
    pub(crate) pin: Option<((String, u16), Result<Pin, String>)>,
    /// Connect once the host being saved is stored.
    pub(crate) connect_after_save: bool,
    /// Host to connect to from the next frame, which has the window at hand.
    pub(crate) pending_connect: Option<i64>,
    pub(crate) confirm_delete: bool,
    pub(crate) saving: bool,
    pub(crate) ssh: Sessions,
    /// How terminals look unless their host has its own theme.
    pub(crate) appearance: Appearance,
    pub(crate) updates: Updates,
}

pub(crate) enum Change {
    Save(Host),
    Delete(i64),
    /// A host saved only to move it between groups; the screen stays where it is.
    Assign(Host),
    /// A host saved only to change its terminal theme.
    Theme(Host),
    SaveGroup {
        original: Option<String>,
        name: String,
        /// Host to move into the group once it exists.
        assign: Option<i64>,
    },
    DeleteGroup(String),
    DeleteIdentity(i64),
}

impl Workspace {
    pub(crate) fn new(
        store: HostStore,
        hosts: Vec<Host>,
        groups: Vec<String>,
        identities: Vec<Identity>,
        trust: TrustStore,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            let mut field = TextField::new("", "Buscar hosts", cx);
            field.bare = true;
            field
        });
        cx.subscribe(&search, |workspace, _, _: &TextChanged, cx| {
            workspace.reconcile_selection(cx);
            cx.notify();
        })
        .detach();
        // Unreadable preferences are not worth refusing to start over.
        let setting = |name| store.setting(name).ok().flatten();
        let appearance = Appearance {
            theme: terminal_theme::theme(setting(THEME_SETTING).as_deref()),
            font_size: terminal_theme::font_size(setting(FONT_SIZE_SETTING).as_deref()),
            numbers: Numbers::stored(setting(NUMBERS_SETTING).as_deref()),
            header: Header::stored(setting(HEADER_SETTING).as_deref()),
            grouping: Grouping::stored(setting(GROUPING_SETTING).as_deref()),
        };
        let updates = Updates::new(setting(AUTOMATIC_SETTING).as_deref());
        // A build must not outlive the app that would report on it.
        cx.on_app_quit(|this, _| {
            this.updates.stop();
            async {}
        })
        .detach();
        let mut workspace = Self {
            appearance,
            updates,
            vault: store.vault(),
            store: Arc::new(Mutex::new(store)),
            hosts,
            groups,
            group: None,
            group_editor: None,
            menu: None,
            monitor: Monitor::default(),
            identities,
            identity_editor: None,
            selected: None,
            inspected: None,
            view: View::Hosts,
            sort_ascending: true,
            search,
            focus: cx.focus_handle(),
            editor: None,
            toast: None,
            toast_serial: 0,
            error: None,
            alert: None,
            pin: None,
            connect_after_save: false,
            pending_connect: None,
            confirm_delete: false,
            saving: false,
            ssh: Sessions::new(trust),
        };
        workspace.watch_updates(cx);
        workspace
    }

    pub(crate) fn bind_keys(cx: &mut App) {
        // First: a binding without context ties with the focused one, and the last
        // one wins. The terminal needs Tab and Escape for itself.
        cx.bind_keys([
            // Global, so away from the Ctrl combinations a terminal needs.
            KeyBinding::new(keys("cmd-n", "ctrl-shift-n"), NewHost, None),
            KeyBinding::new(keys("cmd-k", "ctrl-shift-k"), FindHosts, None),
            KeyBinding::new(keys("cmd-s", "ctrl-shift-s"), SaveHost, None),
            KeyBinding::new("escape", Dismiss, None),
            KeyBinding::new("tab", NextField, None),
            KeyBinding::new("shift-tab", PreviousField, None),
            KeyBinding::new(keys("cmd-q", "ctrl-shift-q"), Quit, None),
        ]);
        crate::text_field::bind_keys(cx);
        crate::motion::bind_keys(cx);
        crate::terminal::bind_keys(cx);
        crate::context_menu::bind_keys(cx);
        WindowChrome::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &NewHost, cx| {
            if let Some(window) = cx
                .active_window()
                .and_then(|handle| handle.downcast::<Self>())
            {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |workspace, window, cx| {
                        workspace.action_new_host(&NewHost, window, cx);
                    });
                });
            }
        });
        cx.on_action(|_: &FindHosts, cx| {
            if let Some(window) = cx
                .active_window()
                .and_then(|handle| handle.downcast::<Self>())
            {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |workspace, window, cx| {
                        workspace.action_find(&FindHosts, window, cx);
                    });
                });
            }
        });
        cx.on_action(|_: &CheckUpdates, cx| {
            if let Some(window) = cx
                .active_window()
                .and_then(|handle| handle.downcast::<Self>())
            {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |workspace, _, cx| {
                        workspace.switch_view(View::Updates, cx);
                        workspace.check_updates(true, cx);
                    });
                });
            }
        });
        cx.set_menus(vec![
            Menu {
                name: "Keyward".into(),
                items: vec![
                    MenuItem::action("Buscar actualizaciones…", CheckUpdates),
                    MenuItem::separator(),
                    MenuItem::action("Salir de Keyward", Quit),
                ],
            },
            Menu {
                name: "Hosts".into(),
                items: vec![
                    MenuItem::action("Nuevo host", NewHost),
                    MenuItem::action("Buscar hosts", FindHosts),
                ],
            },
            WindowChrome::menu(),
        ]);
    }

    pub(crate) fn visible_hosts(&self, cx: &App) -> Vec<Host> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut matching: Vec<_> = self
            .hosts
            .iter()
            .filter(|host| self.group.is_none() || host.group == self.group)
            .filter(|host| {
                query.is_empty()
                    || [
                        Some(host.name.as_str()),
                        Some(host.hostname.as_str()),
                        self.host_username(host),
                        host.group.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|field| field.to_lowercase().contains(&query))
                    || host.port.to_string().contains(&query)
            })
            .cloned()
            .collect();
        matching.sort_by_cached_key(|host| (host.name.to_lowercase(), host.id));
        if !self.sort_ascending {
            matching.reverse();
        }
        matching
    }

    pub(crate) fn selected_host(&self) -> Option<&Host> {
        let id = self.selected?;
        self.hosts.iter().find(|host| host.id == id)
    }

    pub(crate) fn identity(&self, id: i64) -> Option<&Identity> {
        self.identities.iter().find(|identity| identity.id == id)
    }

    /// The user a host logs in as, which its identity decides.
    pub(crate) fn host_username(&self, host: &Host) -> Option<&str> {
        self.identity(host.identity?)
            .map(|identity| identity.username.as_str())
    }

    pub(crate) fn reconcile_selection(&mut self, cx: &App) {
        if let Some(id) = self.selected
            && !self.visible_hosts(cx).iter().any(|host| host.id == id)
        {
            self.selected = None;
            self.confirm_delete = false;
        }
    }

    pub(crate) fn switch_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.saving || self.view == view {
            return;
        }
        self.view = view;
        self.dismiss_editor();
        self.toast = None;
        self.alert = None;
        self.pin = None;
        if view == View::Monitor {
            self.start_monitoring(cx);
        } else {
            self.stop_monitoring();
        }
        cx.notify();
    }

    pub(crate) fn remember_system(
        &mut self,
        id: i64,
        hostname: String,
        port: u16,
        system: &'static str,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let address = hostname.clone();
        let task = cx.background_executor().spawn(async move {
            let store = store.lock().ok()?;
            store.set_os(id, &address, port, system).ok()
        });
        cx.spawn(async move |workspace, cx| {
            if task.await != Some(true) {
                return;
            }
            let _ =
                workspace.update(cx, |this, cx| {
                    if let Some(host) = this.hosts.iter_mut().find(|host| {
                        host.id == id && host.hostname == hostname && host.port == port
                    }) {
                        host.os = Some(system.into());
                        cx.notify();
                    }
                });
        })
        .detach();
    }

    /// Shows why something failed where no form can.
    pub(crate) fn report(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        host: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        self.alert = Some(Alert {
            title: title.into(),
            detail: detail.into(),
            host,
        });
        cx.notify();
    }

    /// Points a form error at one of its fields.
    pub(crate) fn reject(
        &mut self,
        field: Field,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.error = Some(FormError {
            field: Some(field),
            message: message.into(),
        });
        cx.notify();
    }

    /// The error to draw under `field`, if that is what failed.
    pub(crate) fn error_for(&self, field: Field) -> Option<gpui::SharedString> {
        self.error
            .as_ref()
            .filter(|error| error.field == Some(field))
            .map(|error| error.message.clone().into())
    }

    /// The error that belongs to no field.
    pub(crate) fn form_error(&self) -> Option<gpui::SharedString> {
        self.error
            .as_ref()
            .filter(|error| error.field.is_none())
            .map(|error| error.message.clone().into())
    }

    /// Reads the saved fingerprint of an address once, not on every frame.
    pub(crate) fn pin_for(&mut self, hostname: &str, port: u16) -> Result<Pin, String> {
        if let Some(((cached, cached_port), pin)) = &self.pin
            && cached == hostname
            && *cached_port == port
        {
            return pin.clone();
        }
        let pin = self.ssh.trust.status(hostname, port);
        self.pin = Some(((hostname.to_owned(), port), pin.clone()));
        pin
    }

    pub(crate) fn select_host(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.selected = Some(id);
        self.dismiss_editor();
        self.toast = None;
        self.alert = None;
        self.pin = None;
        cx.notify();
    }

    pub(crate) fn toggle_sort(&mut self, cx: &mut Context<Self>) {
        self.sort_ascending = !self.sort_ascending;
        cx.notify();
    }

    pub(crate) fn new_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_editor(None, window, cx);
    }

    pub(crate) fn edit_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = self.selected_host().cloned() {
            self.open_editor(Some(host), window, cx);
        }
    }

    fn open_editor(&mut self, host: Option<Host>, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.view = View::Hosts;
        self.stop_monitoring();
        self.dismiss_editor();
        self.toast = None;
        self.alert = None;
        let identity = host.as_ref().and_then(|host| host.identity);
        let theme = host
            .as_ref()
            .and_then(|host| host.theme.as_deref())
            .map(|id| terminal_theme::theme(Some(id)).id);
        let unified_prompt = host.as_ref().is_some_and(|host| host.unified_prompt);
        let monospaced = |value: String, placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = TextField::new(value, placeholder, cx);
                field.monospaced = true;
                field
            })
        };
        let editor = Editor {
            new_group: false,
            configuring: host.is_some() && identity.is_none(),
            id: host.as_ref().map(|host| host.id),
            name: cx.new(|cx| {
                TextField::new(
                    host.as_ref()
                        .map(|host| host.name.clone())
                        .unwrap_or_default(),
                    "p. ej. atlas-prod",
                    cx,
                )
            }),
            hostname: monospaced(
                host.as_ref()
                    .map(|host| host.hostname.clone())
                    .unwrap_or_default(),
                "servidor.example.net",
                cx,
            ),
            port: monospaced(
                host.as_ref()
                    .map(|host| host.port)
                    .unwrap_or(22)
                    .to_string(),
                "22",
                cx,
            ),
            group: cx.new(|cx| {
                TextField::new(
                    host.as_ref()
                        .map_or_else(|| self.group.clone(), |host| host.group.clone())
                        .unwrap_or_default(),
                    "p. ej. Producción",
                    cx,
                )
            }),
            identity,
            theme,
            unified_prompt,
        };
        editor.name.read(cx).focus_handle(cx).focus(window);
        self.editor = Some(editor);
        cx.notify();
    }

    pub(crate) fn dismiss_editor(&mut self) {
        self.menu = None;
        self.editor = None;
        self.group_editor = None;
        self.identity_editor = None;
        self.confirm_delete = false;
        self.error = None;
    }

    pub(crate) fn cancel_editor(&mut self, cx: &mut Context<Self>) {
        if !self.saving {
            if self.identity_editor.take().is_some() {
                self.error = None;
            } else {
                self.dismiss_editor();
            }
            cx.notify();
        }
    }

    pub(crate) fn select_host_identity(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &mut self.editor
        {
            editor.identity = Some(id);
            self.error = None;
            cx.notify();
        }
    }

    pub(crate) fn save_host(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.identity_editor.is_some() {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let read = |field: &Entity<TextField>| field.read(cx).value().trim().to_owned();
        let configuring = editor.configuring;
        let values = validate_host(
            editor.id,
            read(&editor.name),
            read(&editor.hostname),
            &read(&editor.port),
            read(&editor.group),
        )
        .and_then(|mut host| {
            let id = editor
                .identity
                .filter(|id| self.identity(*id).is_some())
                .ok_or((Field::Identity, "Selecciona una identidad SSH."))?;
            host.identity = Some(id);
            host.theme = editor.theme.map(str::to_owned);
            host.unified_prompt = editor.unified_prompt;
            Ok(host)
        });
        match values {
            Ok(host) => {
                self.connect_after_save = configuring;
                self.apply_change(Change::Save(host), cx)
            }
            Err((field, message)) => self.reject(field, message, cx),
        }
    }

    pub(crate) fn request_delete(&mut self, cx: &mut Context<Self>) {
        if !self.saving && self.selected.is_some() {
            self.confirm_delete = true;
            self.error = None;
            self.toast = None;
            cx.notify();
        }
    }

    pub(crate) fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        if !self.saving {
            self.confirm_delete = false;
            self.error = None;
            cx.notify();
        }
    }

    pub(crate) fn delete_host(&mut self, cx: &mut Context<Self>) {
        if !self.saving
            && self.confirm_delete
            && let Some(id) = self.selected
        {
            self.apply_change(Change::Delete(id), cx);
        }
    }

    pub(crate) fn apply_change(&mut self, change: Change, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        self.alert = None;
        self.toast = None;
        cx.notify();

        let store = self.store.clone();
        let storage_task = cx.background_executor().spawn(async move {
            let mut store = store
                .lock()
                .map_err(|_| "No se pudo acceder a la base local".to_owned())?;
            change.persist(&mut store)
        });
        cx.spawn(async move |workspace, cx| {
            let result = storage_task.await;
            let _ = workspace.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(Change::Save(host)) => {
                        let id = host.id;
                        this.dismiss_editor();
                        this.selected = Some(id);
                        this.include_group(host.group.as_deref());
                        // Follow the host if it left the open group.
                        if this.group.is_some() {
                            this.group = host.group.clone();
                        }
                        this.pin = None;
                        let name = host.name.clone();
                        if let Some(existing) =
                            this.hosts.iter_mut().find(|item| item.id == host.id)
                        {
                            *existing = host;
                            this.announce(format!("Cambios guardados en {name}"), cx);
                        } else {
                            this.hosts.push(host);
                            this.announce(format!("Host añadido: {name}"), cx);
                        }
                        this.reconcile_selection(cx);
                        this.restyle_terminals(cx);
                        this.monitor_new_host(id, cx);
                        if std::mem::take(&mut this.connect_after_save) {
                            this.pending_connect = Some(id);
                        }
                    }
                    Ok(Change::Delete(id)) => {
                        let name = this.host_name(id);
                        this.hosts.retain(|host| host.id != id);
                        this.dismiss_editor();
                        this.reconcile_selection(cx);
                        this.announce(format!("{name} eliminado"), cx);
                    }
                    Ok(Change::Assign(host)) => {
                        this.include_group(host.group.as_deref());
                        // An editor opened meanwhile would save the old group back.
                        if this
                            .editor
                            .as_ref()
                            .is_some_and(|editor| editor.id == Some(host.id))
                        {
                            this.dismiss_editor();
                        }
                        let moved = match &host.group {
                            Some(group) => format!("{} movido a {group}", host.name),
                            None => format!("{} quedó sin grupo", host.name),
                        };
                        this.announce(moved, cx);
                        if let Some(existing) =
                            this.hosts.iter_mut().find(|item| item.id == host.id)
                        {
                            *existing = host;
                        }
                        this.reconcile_selection(cx);
                    }
                    Ok(Change::Theme(host)) => {
                        // An editor opened meanwhile would save the old theme back.
                        if this
                            .editor
                            .as_ref()
                            .is_some_and(|editor| editor.id == Some(host.id))
                        {
                            this.dismiss_editor();
                        }
                        if let Some(existing) =
                            this.hosts.iter_mut().find(|item| item.id == host.id)
                        {
                            *existing = host;
                        }
                        this.restyle_terminals(cx);
                    }
                    Ok(Change::SaveGroup {
                        original,
                        name,
                        assign,
                    }) => {
                        this.dismiss_editor();
                        if let Some(original) = &original {
                            this.groups.retain(|group| group != original);
                            for host in &mut this.hosts {
                                if host.group.as_ref() == Some(original) {
                                    host.group = Some(name.clone());
                                }
                            }
                        }
                        this.groups.push(name.clone());
                        this.sort_groups();
                        if original.is_some() && this.group == original {
                            this.group = Some(name.clone());
                        }
                        this.reconcile_selection(cx);
                        this.announce(format!("Grupo «{name}» guardado"), cx);
                        if let Some(id) = assign {
                            this.assign_group(id, Some(name), cx);
                        }
                    }
                    Ok(Change::DeleteGroup(name)) => {
                        this.dismiss_editor();
                        this.groups.retain(|group| *group != name);
                        for host in &mut this.hosts {
                            if host.group.as_ref() == Some(&name) {
                                host.group = None;
                            }
                        }
                        this.group = None;
                        this.reconcile_selection(cx);
                        this.announce(format!("Grupo «{name}» eliminado"), cx);
                    }
                    Ok(Change::DeleteIdentity(id)) => {
                        let name = this
                            .identity(id)
                            .map(|identity| identity.name.clone())
                            .unwrap_or_default();
                        this.dismiss_editor();
                        this.identities.retain(|identity| identity.id != id);
                        this.announce(format!("Identidad «{name}» eliminada"), cx);
                    }
                    Err(error) => {
                        this.connect_after_save = false;
                        if this.editor.is_some()
                            || this.group_editor.is_some()
                            || this.identity_editor.is_some()
                        {
                            this.error =
                                Some(format!("No se pudo guardar el cambio. {error}").into());
                        } else {
                            this.report("No se pudo guardar el cambio", error, None, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn host_name(&self, id: i64) -> String {
        self.hosts
            .iter()
            .find(|host| host.id == id)
            .map(|host| host.name.clone())
            .unwrap_or_default()
    }

    fn include_group(&mut self, group: Option<&str>) {
        if let Some(group) = group
            && !self.groups.iter().any(|name| name == group)
        {
            self.groups.push(group.to_owned());
            self.sort_groups();
        }
    }

    fn sort_groups(&mut self) {
        self.groups
            .sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    }

    pub(crate) fn action_new_host(
        &mut self,
        _: &NewHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_host(window, cx);
    }

    pub(crate) fn action_find(
        &mut self,
        _: &FindHosts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.switch_view(View::Hosts, cx);
        self.search.read(cx).focus_handle(cx).focus(window);
    }

    pub(crate) fn action_save(&mut self, _: &SaveHost, _: &mut Window, cx: &mut Context<Self>) {
        if self.identity_editor.is_some() {
            self.save_identity(cx);
        } else if self.group_editor.is_some() {
            self.save_group(cx);
        } else {
            self.save_host(cx);
        }
    }

    pub(crate) fn action_escape(
        &mut self,
        _: &Dismiss,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A session waiting for an answer takes Escape as "no".
        if self.view == View::Sessions && self.cancel_pending_session(window, cx) {
            return;
        }
        self.alert = None;
        // With nothing else to dismiss, Escape closes the host details.
        if !self.saving
            && self.view == View::Hosts
            && self.editor.is_none()
            && self.group_editor.is_none()
            && self.identity_editor.is_none()
            && !self.confirm_delete
        {
            self.selected = None;
        }
        self.cancel_editor(cx);
        if !self.saving {
            self.focus.focus(window);
        }
    }

    pub(crate) fn action_next(
        &mut self,
        _: &NextField,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.focus_next();
    }

    pub(crate) fn action_previous(
        &mut self,
        _: &PreviousField,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.focus_prev();
    }
}

impl Change {
    fn persist(self, store: &mut HostStore) -> Result<Self, String> {
        let storage_error = |error: rusqlite::Error| error.to_string();
        match self {
            Self::Save(mut host) => {
                store.save_host(&mut host).map_err(storage_error)?;
                Ok(Self::Save(host))
            }
            Self::Delete(id) => {
                store.delete(id).map_err(storage_error)?;
                Ok(Self::Delete(id))
            }
            Self::Assign(mut host) => {
                store.save_host(&mut host).map_err(storage_error)?;
                Ok(Self::Assign(host))
            }
            Self::Theme(mut host) => {
                store.save_host(&mut host).map_err(storage_error)?;
                Ok(Self::Theme(host))
            }
            Self::SaveGroup {
                original,
                name,
                assign,
            } => {
                store.save_group(original.as_deref(), &name)?;
                Ok(Self::SaveGroup {
                    original,
                    name,
                    assign,
                })
            }
            Self::DeleteGroup(name) => {
                store.delete_group(&name).map_err(storage_error)?;
                Ok(Self::DeleteGroup(name))
            }
            Self::DeleteIdentity(id) => {
                store.delete_identity(id)?;
                Ok(Self::DeleteIdentity(id))
            }
        }
    }
}

pub(crate) fn valid_username(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

fn validate_host(
    id: Option<i64>,
    name: String,
    hostname: String,
    port: &str,
    group: String,
) -> Result<Host, (Field, &'static str)> {
    if name.is_empty() {
        return Err((Field::Name, "Escribe un nombre para identificar el host."));
    }
    if hostname.is_empty()
        || hostname.starts_with('-')
        || hostname
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        || hostname.contains(['/', '@', '\\'])
    {
        return Err((
            Field::Address,
            "Escribe una dirección válida, sin espacios, protocolo ni usuario.",
        ));
    }
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|&port| port != 0)
        .ok_or((Field::Port, "El puerto debe ser un número entre 1 y 65535."))?;

    Ok(Host {
        id: id.unwrap_or_default(),
        name,
        hostname,
        port,
        group: (!group.is_empty()).then_some(group),
        identity: None,
        os: None,
        theme: None,
        unified_prompt: false,
    })
}
