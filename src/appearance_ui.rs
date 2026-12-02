//! Choosing how terminals look: the default theme and size, or a theme per host.
use gpui::Context;

use crate::{
    context_menu::Entry,
    hosts::Host,
    menus::Action,
    terminal_theme::{
        self, Appearance, FONT_SIZE_SETTING, FONT_SIZES, THEME_SETTING, THEMES, Theme,
    },
    workspace::{Change, Workspace},
};

impl Workspace {
    /// The default appearance, with the host's own theme if it has one.
    pub(crate) fn appearance_for(&self, host: &Host) -> Appearance {
        match &host.theme {
            Some(id) => Appearance {
                theme: terminal_theme::theme(Some(id)),
                ..self.appearance
            },
            None => self.appearance,
        }
    }

    pub(crate) fn appearance_entries(&self, host_id: i64) -> Vec<Entry> {
        let mut entries = Vec::new();
        // A deleted host keeps its sessions but has nothing left to save.
        if let Some(host) = self.hosts.iter().find(|host| host.id == host_id) {
            let own = |label: &'static str, theme: Option<&'static Theme>| {
                let id = theme.map(|theme| theme.id);
                Entry::action(label, Action::HostTheme(host_id, id))
                    .checked(host.theme.as_deref() == id)
            };
            let mut choices = vec![own("El predeterminado", None), Entry::Separator];
            choices.extend(THEMES.iter().map(|theme| own(theme.label, Some(theme))));
            entries.push(Entry::submenu("Tema de este host", choices).enabled(!self.saving));
        }
        let themes = THEMES
            .iter()
            .map(|theme| {
                Entry::action(theme.label, Action::DefaultTheme(theme))
                    .checked(self.appearance.theme == theme)
            })
            .collect();
        let sizes = FONT_SIZES
            .iter()
            .map(|&size| {
                Entry::action(format!("{size} pt"), Action::FontSize(size))
                    .checked(self.appearance.font_size == size)
            })
            .collect();
        entries.push(Entry::submenu("Tema predeterminado", themes));
        entries.push(Entry::submenu("Tamaño de texto", sizes));
        entries
    }

    pub(crate) fn set_host_theme(
        &mut self,
        id: i64,
        theme: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        if let Some(host) = self.hosts.iter().find(|host| host.id == id) {
            let changed = Host {
                theme: theme.map(str::to_owned),
                ..host.clone()
            };
            self.apply_change(Change::Theme(changed), cx);
        }
    }

    pub(crate) fn set_default_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        self.appearance.theme = theme;
        self.restyle_terminals(cx);
        self.save_setting(THEME_SETTING, theme.id.to_owned(), cx);
    }

    pub(crate) fn set_font_size(&mut self, size: u8, cx: &mut Context<Self>) {
        self.appearance.font_size = size;
        self.restyle_terminals(cx);
        self.save_setting(FONT_SIZE_SETTING, size.to_string(), cx);
    }

    fn save_setting(&mut self, name: &'static str, value: String, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let store = store
                .lock()
                .map_err(|_| "No se pudo acceder a la base local".to_owned())?;
            store
                .set_setting(name, &value)
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |workspace, cx| {
            if let Err(error) = task.await {
                let _ = workspace.update(cx, |this, cx| {
                    this.report("No se pudo guardar la apariencia", error, None, cx)
                });
            }
        })
        .detach();
    }
}
