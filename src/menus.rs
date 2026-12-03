//! What each context menu offers and what its rows do.
use gpui::{ClipboardItem, Context, Pixels, Point, Window};

use crate::{
    context_menu::Entry,
    hosts::Host,
    terminal_theme::{Grouping, Header, Numbers, Theme},
    workspace::{Change, View, Workspace},
};

#[derive(Clone)]
pub(crate) enum Action {
    NewHost,
    NewGroup,
    ConnectHost(i64),
    EditHost(i64),
    ShowHost(i64),
    DuplicateHost(i64),
    DeleteHost(i64),
    /// Moves a host to a group, or out of its group.
    AssignGroup(i64, Option<String>),
    AssignNewGroup(i64),
    CopyText(String),
    OpenGroup(String),
    NewHostInGroup(String),
    RenameGroup(String),
    DeleteGroup(String),
    ReconnectMonitor(i64),
    ReconnectAllMonitors,
    CopySelection(u64),
    Paste(u64),
    SelectAll(u64),
    ClearHistory(u64),
    DuplicateSession(u64),
    RetrySession(u64),
    CloseSession(u64),
    CloseOtherSessions(u64),
    HostTheme(i64, Option<&'static str>),
    DefaultTheme(&'static Theme),
    FontSize(u8),
    LineNumbers(Numbers),
    HostHeader(Header),
    Grouping(Grouping),
    /// Folds or unfolds a block of a session.
    ToggleBlock(u64, u64),
}

/// One argument as it must be typed into a shell.
fn quoted(argument: String) -> String {
    let plain = argument
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "@._-:".contains(c));
    if plain {
        argument
    } else {
        format!("'{}'", argument.replace('\'', r"'\''"))
    }
}

/// The command that removes an address from `known_hosts`.
pub(crate) fn keygen_removal(host: &str, port: u16) -> String {
    let entry = if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    };
    format!("ssh-keygen -R {}", quoted(entry))
}

/// A command that reaches this host from a shell. Quoted because it gets pasted into one.
pub(crate) fn ssh_command(host: &str, port: u16, username: Option<&str>) -> String {
    let destination = quoted(match username {
        Some(username) => format!("{username}@{host}"),
        None => host.to_owned(),
    });
    if port == 22 {
        format!("ssh {destination}")
    } else {
        format!("ssh -p {port} {destination}")
    }
}

impl Workspace {
    pub(crate) fn open_host_menu(
        &mut self,
        id: i64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.hosts.iter().find(|host| host.id == id) else {
            return;
        };
        let idle = !self.saving;
        let command = ssh_command(&host.hostname, host.port, self.host_username(host));
        let connect = if host.identity.is_some() {
            "Conectar"
        } else {
            "Configurar acceso…"
        };
        let entries = vec![
            Entry::action(connect, Action::ConnectHost(id)).enabled(idle),
            Entry::Separator,
            Entry::action("Editar…", Action::EditHost(id)).enabled(idle),
            Entry::action("Duplicar", Action::DuplicateHost(id)).enabled(idle),
            Entry::submenu("Asignar grupo", self.group_choices(host)).enabled(idle),
            Entry::Separator,
            Entry::action("Copiar dirección", Action::CopyText(host.hostname.clone())),
            Entry::action("Copiar comando SSH", Action::CopyText(command)),
            Entry::Separator,
            Entry::action("Eliminar…", Action::DeleteHost(id))
                .danger()
                .enabled(idle),
        ];
        self.open_menu(at, entries, window, cx);
    }

    fn group_choices(&self, host: &Host) -> Vec<Entry> {
        let choice = |label: String, group: Option<String>| {
            let current = host.group == group;
            Entry::action(label, Action::AssignGroup(host.id, group)).checked(current)
        };
        let mut entries = vec![choice("Sin grupo".into(), None)];
        entries.extend(
            self.groups
                .iter()
                .map(|name| choice(name.clone(), Some(name.clone()))),
        );
        entries.push(Entry::Separator);
        entries.push(Entry::action(
            "Nuevo grupo…",
            Action::AssignNewGroup(host.id),
        ));
        entries
    }

    pub(crate) fn open_group_menu(
        &mut self,
        name: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idle = !self.saving;
        let entries = vec![
            Entry::action("Abrir", Action::OpenGroup(name.clone())).enabled(idle),
            Entry::action("Nuevo host aquí", Action::NewHostInGroup(name.clone())).enabled(idle),
            Entry::action("Renombrar…", Action::RenameGroup(name.clone())).enabled(idle),
            Entry::Separator,
            Entry::action("Eliminar grupo…", Action::DeleteGroup(name))
                .danger()
                .enabled(idle),
        ];
        self.open_menu(at, entries, window, cx);
    }

    pub(crate) fn open_inventory_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let idle = !self.saving;
        let entries = vec![
            Entry::action("Nuevo host", Action::NewHost)
                .shortcut(crate::widgets::keys("⌘N", "Ctrl+Shift+N"))
                .enabled(idle),
            Entry::action("Nuevo grupo", Action::NewGroup).enabled(idle),
        ];
        self.open_menu(at, entries, window, cx);
    }

    pub(crate) fn open_monitor_menu(
        &mut self,
        id: i64,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.hosts.iter().find(|host| host.id == id) else {
            return;
        };
        let summary = self.monitor_summary(host);
        let entries = vec![
            Entry::action("Conectar por terminal", Action::ConnectHost(id))
                .enabled(host.identity.is_some()),
            Entry::action("Reconectar monitor", Action::ReconnectMonitor(id)),
            Entry::Separator,
            Entry::action("Copiar dirección", Action::CopyText(host.hostname.clone())),
            Entry::action(
                "Copiar resumen",
                Action::CopyText(summary.clone().unwrap_or_default()),
            )
            .enabled(summary.is_some()),
            Entry::Separator,
            Entry::action("Ver en Hosts", Action::ShowHost(id)),
            Entry::action("Editar host…", Action::EditHost(id)),
            Entry::Separator,
            Entry::action("Reconectar todo", Action::ReconnectAllMonitors),
        ];
        self.open_menu(at, entries, window, cx);
    }

    /// Opens the inventory with this host selected and visible.
    pub(crate) fn reveal_host(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(host) = self.hosts.iter().find(|host| host.id == id) else {
            return;
        };
        if self.group.is_some() && self.group != host.group {
            self.group = None;
        }
        self.switch_view(View::Hosts, cx);
        if !self.visible_hosts(cx).iter().any(|host| host.id == id) {
            self.search
                .update(cx, |search, cx| search.set_value("", cx));
        }
        self.select_host(id, cx);
    }

    pub(crate) fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::NewHost => self.new_host(window, cx),
            Action::NewGroup => self.open_group_editor(None, window, cx),
            Action::ConnectHost(id) => {
                if !self.saving && self.hosts.iter().any(|host| host.id == id) {
                    // Stay on the current screen unless connecting needs another one.
                    self.selected = Some(id);
                    if self.view == View::Hosts {
                        self.select_host(id, cx);
                    }
                    self.open_connection(window, cx);
                }
            }
            Action::EditHost(id) => {
                self.reveal_host(id, cx);
                if self.selected == Some(id) {
                    self.edit_host(window, cx);
                }
            }
            Action::ShowHost(id) => self.reveal_host(id, cx),
            Action::DuplicateHost(id) => {
                if let Some(host) = self.hosts.iter().find(|host| host.id == id)
                    && !self.saving
                {
                    let copy = Host {
                        id: 0,
                        name: format!("{} (copia)", host.name),
                        os: None,
                        ..host.clone()
                    };
                    self.apply_change(Change::Save(copy), cx);
                }
            }
            Action::DeleteHost(id) => {
                self.reveal_host(id, cx);
                if self.selected == Some(id) {
                    self.request_delete(cx);
                }
            }
            Action::AssignGroup(id, group) => self.assign_group(id, group, cx),
            Action::AssignNewGroup(id) => {
                self.open_group_editor(None, window, cx);
                if let Some(editor) = &mut self.group_editor {
                    editor.assign = Some(id);
                }
            }
            Action::CopyText(value) => cx.write_to_clipboard(ClipboardItem::new_string(value)),
            Action::OpenGroup(name) => self.open_group(Some(name), cx),
            Action::NewHostInGroup(name) => {
                self.open_group(Some(name), cx);
                self.new_host(window, cx);
            }
            Action::RenameGroup(name) => self.open_group_editor(Some(name), window, cx),
            Action::DeleteGroup(name) => {
                self.open_group_editor(Some(name), window, cx);
                self.confirm_group_delete(true, cx);
            }
            Action::ReconnectMonitor(id) => self.retry_monitor(id, cx),
            Action::ReconnectAllMonitors => self.start_monitoring(cx),
            Action::CopySelection(id) => self.copy_from_session(id, window, cx),
            Action::Paste(id) => self.paste_into_session(id, window, cx),
            Action::SelectAll(id) => self.select_all_in_session(id, window, cx),
            Action::ClearHistory(id) => self.clear_session_history(id, window, cx),
            Action::DuplicateSession(id) => self.duplicate_session(id, window, cx),
            Action::RetrySession(id) => self.retry_session_tab(id, window, cx),
            Action::CloseSession(id) => self.close_session(id, window, cx),
            Action::CloseOtherSessions(id) => self.close_other_sessions(id, window, cx),
            Action::HostTheme(id, theme) => {
                self.set_host_theme(id, theme, cx);
                self.focus_active_session(window, cx);
            }
            Action::DefaultTheme(theme) => {
                self.set_default_theme(theme, cx);
                self.focus_active_session(window, cx);
            }
            Action::FontSize(size) => {
                self.set_font_size(size, cx);
                self.focus_active_session(window, cx);
            }
            Action::LineNumbers(numbers) => {
                self.set_line_numbers(numbers, cx);
                self.focus_active_session(window, cx);
            }
            Action::HostHeader(header) => {
                self.set_header(header, cx);
                self.focus_active_session(window, cx);
            }
            Action::Grouping(grouping) => {
                self.set_grouping(grouping, cx);
                self.focus_active_session(window, cx);
            }
            Action::ToggleBlock(id, block) => self.toggle_session_block(id, block, window, cx),
        }
    }

    pub(crate) fn assign_group(&mut self, id: i64, group: Option<String>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(host) = self.hosts.iter().find(|host| host.id == id) else {
            return;
        };
        if host.group != group {
            let moved = Host {
                group,
                ..host.clone()
            };
            self.apply_change(Change::Assign(moved), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_commands_are_safe_to_paste() {
        assert_eq!(
            ssh_command("example.org", 22, Some("debian")),
            "ssh debian@example.org"
        );
        assert_eq!(ssh_command("::1", 2222, None), "ssh -p 2222 ::1");
        assert_eq!(
            ssh_command("example.org", 22, Some("a;reboot")),
            "ssh 'a;reboot@example.org'"
        );
        assert_eq!(ssh_command("h", 22, Some("o'x")), r"ssh 'o'\''x@h'");
        assert_eq!(
            keygen_removal("example.org", 22),
            "ssh-keygen -R example.org"
        );
        assert_eq!(
            keygen_removal("example.org", 2222),
            "ssh-keygen -R '[example.org]:2222'"
        );
    }
}
