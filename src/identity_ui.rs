//! Reusable SSH identities: their list and the form in the side panel.
use std::path::{Path, PathBuf};

use gpui::{
    AppContext, Context, Div, Entity, Focusable, FontWeight, PathPromptOptions, SharedString,
    Window, div, prelude::*, px, rgb,
};

use crate::{
    hosts::Host,
    icons,
    identities::{Identity, SecretUpdate, read_private_key},
    motion::{Activate, MotionFrame, Palette, Rise},
    text_field::TextField,
    theme::*,
    ui::{Panel, SIDEBAR_WIDTH, column, home_path, page_header, row_palette, table, table_header},
    widgets::*,
    workspace::{Change, Field, FormError, View, Workspace, valid_username},
};

pub(crate) struct IdentityEditor {
    pub(crate) id: Option<i64>,
    name: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    /// Logs in with a private key instead of a password.
    uses_key: bool,
    /// Key file picked to be imported on save.
    key_file: Option<PathBuf>,
    confirm_delete: bool,
}

/// What an identity logs in with, and whether it is ready.
fn credential_badge(identity: &Identity) -> Div {
    div().flex().child(if !identity.saved {
        badge("Pendiente", Tone::Warn, Some(icons::ALERT))
    } else if identity.key.is_some() {
        badge("Clave", Tone::Ok, Some(icons::KEY))
    } else {
        badge("Contraseña", Tone::Ok, Some(icons::LOCK))
    })
}

impl Workspace {
    pub(crate) fn open_identity_editor(
        &mut self,
        id: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || (self.view != View::Identities && self.editor.is_none()) {
            return;
        }
        let identity = id.and_then(|id| self.identity(id)).cloned();
        if id.is_some() && identity.is_none() {
            return;
        }
        let uses_key = identity.as_ref().is_some_and(|saved| saved.key.is_some());
        let password_hint = match &identity {
            Some(saved) if saved.saved && !uses_key => "Sin cambios",
            Some(saved) if !saved.saved => "O escribe una contraseña nueva",
            _ => "Contraseña SSH",
        };
        let name = identity
            .as_ref()
            .map_or_else(String::new, |identity| identity.name.clone());
        let username = identity.map_or_else(String::new, |identity| identity.username);
        let editor = IdentityEditor {
            id,
            name: cx.new(|cx| TextField::new(name, "p. ej. Deploy", cx)),
            username: cx.new(|cx| {
                let mut field = TextField::new(username, "p. ej. deploy", cx);
                field.monospaced = true;
                field
            }),
            password: cx.new(|cx| TextField::secret(password_hint, cx)),
            uses_key,
            key_file: None,
            confirm_delete: false,
        };
        editor.name.read(cx).focus_handle(cx).focus(window);
        self.identity_editor = Some(editor);
        self.error = None;
        self.toast = None;
        self.alert = None;
        cx.notify();
    }

    pub(crate) fn save_identity(&mut self, cx: &mut Context<Self>) {
        self.save_identity_from(false, cx);
    }

    fn confirm_identity_delete(&mut self, confirm: bool, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &mut self.identity_editor
        {
            editor.confirm_delete = confirm;
            self.error = None;
            cx.notify();
        }
    }

    fn delete_identity(&mut self, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &self.identity_editor
            && editor.confirm_delete
            && let Some(id) = editor.id
        {
            self.apply_change(Change::DeleteIdentity(id), cx);
        }
    }

    fn set_credential_kind(&mut self, uses_key: bool, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &mut self.identity_editor
        {
            editor.uses_key = uses_key;
            self.error = None;
            cx.notify();
        }
    }

    fn choose_key_file(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.identity_editor else {
            return;
        };
        if self.saving {
            return;
        }
        let editor_name = editor.name.clone();
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Elegir clave privada SSH".into()),
        });
        cx.spawn(async move |workspace, cx| {
            if let Ok(Ok(Some(paths))) = choice.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = workspace.update(cx, |this, cx| {
                    if !this.saving
                        && let Some(editor) = &mut this.identity_editor
                        && editor.name == editor_name
                    {
                        editor.key_file = Some(path);
                        this.error = None;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn save_identity_from(&mut self, import_keychain: bool, cx: &mut Context<Self>) {
        let Some(editor) = &self.identity_editor else {
            return;
        };
        if self.saving {
            return;
        }
        let name = editor.name.read(cx).value().trim().to_owned();
        let username = editor.username.read(cx).value().trim().to_owned();
        let uses_key = editor.uses_key && !import_keychain;
        let key_file = uses_key.then(|| editor.key_file.clone()).flatten();
        let has_password = !uses_key && !editor.password.read(cx).value().is_empty();
        // Without a new secret, the saved one has to be of the chosen kind.
        let kept = self.keeps_secret(editor, uses_key);
        let problem = if name.is_empty() {
            Some((Field::IdentityName, "Escribe un nombre para la identidad."))
        } else if !valid_username(&username) {
            Some((Field::IdentityUser, "Escribe un usuario de SSH válido."))
        } else if import_keychain || has_password || key_file.is_some() || kept {
            None
        } else if uses_key {
            Some((Field::Key, "Elige el archivo de la clave privada."))
        } else {
            Some((Field::Password, "Escribe la contraseña SSH."))
        };
        if let Some((field, message)) = problem {
            self.reject(field, message, cx);
            return;
        }
        let password = (!import_keychain && has_password)
            .then(|| editor.password.update(cx, TextField::take_secret));
        let id = editor.id;
        self.saving = true;
        self.error = None;
        cx.notify();
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let key = match &key_file {
                Some(path) => Some((
                    path.file_name().map_or_else(
                        || "clave privada".into(),
                        |name| name.to_string_lossy().into_owned(),
                    ),
                    read_private_key(path).map_err(|error| (Some(Field::Key), error))?,
                )),
                None => None,
            };
            let update = match (&key, &password) {
                (Some((name, content)), _) => SecretUpdate::Key {
                    name,
                    content: content.as_str(),
                },
                (None, Some(value)) => SecretUpdate::Password(value.as_str()),
                (None, None) if import_keychain => SecretUpdate::ImportKeychain,
                (None, None) => SecretUpdate::Keep,
            };
            store
                .lock()
                .map_err(|_| (None, "No se pudo acceder a la base local.".to_string()))?
                .save_identity(id, name, username, update)
                .map_err(|error| (None, error))
        });
        cx.spawn(async move |workspace, cx| {
            let result = task.await;
            let _ = workspace.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(identity) => {
                        let id = identity.id;
                        let name = identity.name.clone();
                        this.identity_editor = None;
                        this.identities.retain(|item| item.id != id);
                        this.identities.push(identity);
                        this.identities.sort_by(|a, b| {
                            a.name
                                .to_ascii_lowercase()
                                .cmp(&b.name.to_ascii_lowercase())
                        });
                        if let Some(editor) = &mut this.editor {
                            editor.identity = Some(id);
                        } else {
                            this.announce(format!("Identidad «{name}» guardada"), cx);
                        }
                    }
                    Err((field, message)) => {
                        this.error = Some(FormError { field, message });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the identity being edited already has a saved secret of that kind.
    fn keeps_secret(&self, editor: &IdentityEditor, uses_key: bool) -> bool {
        editor
            .id
            .and_then(|id| self.identity(id))
            .is_some_and(|identity| identity.saved && identity.key.is_some() == uses_key)
    }

    /// The hosts that log in with this identity.
    pub(crate) fn identity_hosts(&self, id: i64) -> impl Iterator<Item = &Host> {
        self.hosts
            .iter()
            .filter(move |host| host.identity == Some(id))
    }

    pub(crate) fn render_identities(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = !self.saving;
        let panel = if self.identity_editor.is_some() {
            320.
        } else {
            0.
        };
        let available = f32::from(window.viewport_size().width) - SIDEBAR_WIDTH - panel - 48.;
        let main = div().flex_1().min_w_0().min_h_0().flex().flex_col();
        let create = |id: &'static str, label: &'static str| {
            button(id, label, Kind::Primary)
                .icon(icons::PLUS)
                .enabled(enabled)
        };
        if self.identities.is_empty() {
            let shown = motion.enter("identities-empty", window, cx);
            let action = create("empty-new-identity", "Crear identidad").run(
                motion,
                window,
                cx,
                |this, window, cx| this.open_identity_editor(None, window, cx),
            );
            return main
                .child(page_header("Identidades", None, None, None, div()))
                .child(
                    empty(
                        icons::KEY,
                        "Sin identidades",
                        "Una identidad guarda un usuario de SSH y su contraseña o clave privada, cifradas en este equipo. Asígnala a tantos hosts como quieras.",
                        action,
                    )
                    .rise(shown),
                );
        }
        let action = div().child(create("new-identity", "Nueva identidad").run(
            motion,
            window,
            cx,
            |this, window, cx| this.open_identity_editor(None, window, cx),
        ));
        let show_hosts = available >= 420.;
        let mut list = table().child(
            table_header()
                .child(div().flex_1().child("Identidad"))
                .when(show_hosts, |row| row.child(column(96.).child("Hosts")))
                .child(column(104.).child("Credencial")),
        );
        for (position, identity) in self.identities.clone().into_iter().enumerate() {
            if position > 0 {
                list = list.child(divider());
            }
            list = list.child(
                self.render_identity_row(&identity, position, show_hosts, motion, window, cx),
            );
        }
        main.child(page_header(
            "Identidades",
            Some(self.identities.len()),
            Some("Usuarios de SSH con su contraseña o clave, cifradas en este equipo."),
            None,
            action,
        ))
        .child(
            div()
                .id("identities-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px_6()
                .pb_5()
                .child(list),
        )
    }

    fn render_identity_row(
        &self,
        identity: &Identity,
        position: usize,
        show_hosts: bool,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = identity.id;
        let selected = self
            .identity_editor
            .as_ref()
            .is_some_and(|editor| editor.id == Some(id));
        let (palette, fill) = row_palette(selected);
        let shown = motion.enter_nth(("identity-in", id as u64), position, window, cx);
        let uses = self.identity_hosts(id).count();
        motion
            .surface(("identity-row", id as u64), palette, true, window, cx)
            .rise(shown)
            .h(px(48.))
            .px_3()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .border_1()
            .border_color(rgb(fill))
            .cursor_pointer()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(tile(icons::KEY, IDENTITY, 28.))
                    .child(
                        div()
                            .min_w_0()
                            .child(
                                text(identity.name.clone())
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                mono(identity.username.clone())
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(if selected { INK2 } else { INK3 })),
                            ),
                    ),
            )
            .when(show_hosts, |row| {
                row.child(
                    column(96.).child(
                        text(match uses {
                            0 => "Ninguno".to_owned(),
                            count => host_count(count),
                        })
                        .text_size(px(12.5))
                        .text_color(rgb(if uses == 0 {
                            INK3
                        } else {
                            INK2
                        })),
                    ),
                )
            })
            .child(column(104.).child(credential_badge(identity)))
            .on_activate(cx.listener(move |this, _, window, cx| {
                this.open_identity_editor(Some(id), window, cx)
            }))
    }

    /// The hosts that use an identity, each a way to get to it.
    fn render_identity_usage(
        &self,
        id: i64,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let hosts: Vec<Host> = self.identity_hosts(id).cloned().collect();
        let title = if hosts.is_empty() {
            "Se usa en".to_owned()
        } else {
            format!("Se usa en · {}", hosts.len())
        };
        let mut usage = div().flex().flex_col().gap_1().child(section(title));
        if hosts.is_empty() {
            return usage.child(paragraph("Ningún host la usa todavía."));
        }
        for host in hosts {
            let host_id = host.id;
            usage = usage.child(
                motion
                    .surface(
                        ("identity-host", host_id as u64),
                        Palette::new(SURFACE, HOVER, PRESSED),
                        !self.saving,
                        window,
                        cx,
                    )
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px_2()
                    .py(px(6.))
                    .mx(px(-8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(SURFACE))
                    .cursor_pointer()
                    .child(host_tile(host.os.as_deref(), 24.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                text(host.name.clone())
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                mono(host.hostname.clone())
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK3)),
                            ),
                    )
                    .child(text("Ver host").text_size(px(12.)).text_color(rgb(ACCENT)))
                    .child(glyph(icons::CHEVRON_RIGHT, 13., ACCENT))
                    .on_activate(cx.listener(move |this, _, _, cx| {
                        if !this.saving {
                            this.identity_editor = None;
                            this.reveal_host(host_id, cx);
                        }
                    })),
            );
        }
        usage
    }

    /// Password or private key.
    fn render_credential_kind(
        &self,
        uses_key: bool,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut options = div()
            .flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(rgb(PRESSED));
        for (id, title, key) in [
            ("credential-password", "Contraseña", false),
            ("credential-key", "Clave privada", true),
        ] {
            let active = uses_key == key;
            let fill = if active { SURFACE } else { PRESSED };
            options = options.child(
                motion
                    .surface(
                        id,
                        Palette::new(fill, if active { SURFACE } else { 0xdfe3ea }, 0xd6dbe4),
                        !self.saving,
                        window,
                        cx,
                    )
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(26.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if active { LINE } else { fill }))
                    .text_size(px(12.5))
                    .text_color(rgb(if active { INK } else { INK2 }))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .child(title)
                    .on_activate(
                        cx.listener(move |this, _, _, cx| this.set_credential_kind(key, cx)),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("Credencial"))
            .child(options)
    }

    /// The key file to import, or the one already saved.
    fn render_key_file(
        &self,
        chosen: Option<&Path>,
        saved: Option<&str>,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let error = self.error_for(Field::Key);
        let invalid = error.is_some();
        let (name, empty): (SharedString, bool) = match (chosen, saved) {
            (Some(path), _) => (home_path(path).into(), false),
            (None, Some(saved)) => (format!("{saved} · guardada").into(), false),
            (None, None) => ("Ningún archivo elegido".into(), true),
        };
        let picker = div()
            .h(px(34.))
            .flex()
            .items_center()
            .gap_2()
            .pl(px(10.))
            .pr_1()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(if invalid { DANGER } else { LINE_STRONG }))
            .bg(rgb(SURFACE))
            .when(invalid, |picker| picker.shadow(halo(DANGER)))
            .child(glyph(icons::FILE_KEY, 15., INK3))
            .child(
                text(name)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .when(!empty, |name| name.font_family(MONO))
                    .text_color(rgb(if empty { INK3 } else { INK })),
            )
            .child(
                button(
                    "identity-choose-key",
                    if empty { "Elegir…" } else { "Cambiar…" },
                    Kind::Secondary,
                )
                .small()
                .enabled(!self.saving)
                .run(motion, window, cx, |this, _, cx| this.choose_key_file(cx)),
            );
        field(
            "Archivo de la clave",
            false,
            picker,
            Some(
                "Keyward guarda una copia cifrada. Si tiene frase de paso, se pedirá al conectar y no se guarda.",
            ),
            error,
        )
    }

    /// The identity form, opened from Identities or from the host editor.
    pub(crate) fn identity_panel(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        let editor = self.identity_editor.as_ref()?;
        let (id, confirming) = (editor.id, editor.confirm_delete);
        let (name, username, password) = (
            editor.name.clone(),
            editor.username.clone(),
            editor.password.clone(),
        );
        let (uses_key, key_file) = (editor.uses_key, editor.key_file.clone());
        let kept = self.keeps_secret(editor, uses_key);
        let saved = id.and_then(|id| self.identity(id)).cloned();
        let legacy = saved.as_ref().is_some_and(|identity| !identity.saved);
        let enabled = !self.saving;
        // Set while the form sits on top of a host being edited.
        let host = self.editor.as_ref().map(|editor| {
            let typed = editor.name.read(cx).value().trim().to_owned();
            let os = editor
                .id
                .and_then(|id| self.hosts.iter().find(|host| host.id == id))
                .and_then(|host| host.os.clone());
            (editor.id.is_some(), typed, os)
        });
        let mut body = div();
        if let Some((_, host_name, os)) = &host {
            let target = if host_name.is_empty() {
                "este host"
            } else {
                host_name
            };
            body = body.child(note(
                host_tile(os.as_deref(), 26.),
                format!("Al crearla quedará asignada a {target}. Los demás cambios del host se conservan."),
            ));
        }
        if legacy && !uses_key {
            let import = button(
                "import-keychain-identity",
                "Importar del Llavero…",
                Kind::Secondary,
            )
            .icon(icons::IMPORT)
            .small()
            .enabled(enabled)
            .run(motion, window, cx, |this, _, cx| {
                this.save_identity_from(true, cx)
            });
            body = body.child(banner_with(
                Tone::Warn,
                "Contraseña pendiente",
                Some(
                    "Viene de una versión anterior y su contraseña sigue en el Llavero de macOS. Impórtala una vez o escribe una nueva."
                        .into(),
                ),
                Some(div().child(import).child(hint("macOS puede pedirte permiso."))),
            ));
        }
        body = body
            .child(
                self.text_input(
                    "Nombre",
                    false,
                    &name,
                    Field::IdentityName,
                    saved
                        .is_none()
                        .then_some("Así la reconocerás al asignarla."),
                    cx,
                ),
            )
            .child(self.text_input(
                "Usuario de SSH",
                false,
                &username,
                Field::IdentityUser,
                None,
                cx,
            ))
            .child(self.render_credential_kind(uses_key, motion, window, cx));
        body = body.child(if uses_key {
            let saved_name = saved
                .as_ref()
                .filter(|_| kept)
                .and_then(|identity| identity.key.as_deref());
            self.render_key_file(key_file.as_deref(), saved_name, motion, window, cx)
        } else {
            self.text_input(
                "Contraseña",
                false,
                &password,
                Field::Password,
                if kept {
                    Some("Déjala vacía para conservar la guardada.")
                } else if legacy {
                    None
                } else {
                    Some("Se cifra antes de guardarse.")
                },
                cx,
            )
        });
        if let Some(identity) = &saved {
            let usage = self.render_identity_usage(identity.id, motion, window, cx);
            body = body.child(usage);
            let uses = self.identity_hosts(identity.id).count();
            if confirming {
                let (question, consequence) = if !identity.saved {
                    (
                        format!("¿Eliminar «{}»?", identity.name),
                        "No se puede deshacer.",
                    )
                } else if identity.key.is_some() {
                    (
                        format!("¿Eliminar «{}» y su clave?", identity.name),
                        "La copia de la clave se borra de la bóveda local; tu archivo original no se toca. No se puede deshacer.",
                    )
                } else {
                    (
                        format!("¿Eliminar «{}» y su contraseña?", identity.name),
                        "La contraseña se borra de la bóveda local. No se puede deshacer.",
                    )
                };
                let shown = motion.enter("identity-delete-confirmation", window, cx);
                body = body.child(
                    confirmation(
                        question,
                        consequence,
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                button("keep-identity", "Conservar", Kind::Secondary)
                                    .enabled(enabled)
                                    .run(motion, window, cx, |this, _, cx| {
                                        this.confirm_identity_delete(false, cx)
                                    }),
                            )
                            .child(
                                button(
                                    "confirm-identity-delete",
                                    "Eliminar identidad",
                                    Kind::Danger,
                                )
                                .icon(icons::TRASH)
                                .working(self.saving)
                                .run(
                                    motion,
                                    window,
                                    cx,
                                    |this, _, cx| this.delete_identity(cx),
                                ),
                            ),
                    )
                    .rise(shown),
                );
                if let Some(error) = self.form_error() {
                    body = body.child(banner(Tone::Danger, error, None));
                }
            } else {
                let delete = button("delete-identity", "Eliminar identidad…", Kind::DangerGhost)
                    .icon(icons::TRASH)
                    .small()
                    .enabled(enabled && uses == 0)
                    .run(motion, window, cx, |this, _, cx| {
                        this.confirm_identity_delete(true, cx)
                    });
                body = body.child(divider()).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().flex().child(delete))
                        .when(uses > 0, |column| {
                            let users = if uses == 1 { "use" } else { "usen" };
                            column.child(paragraph(format!(
                                "No se puede eliminar mientras la {users} {}. Cambia antes su identidad.",
                                host_count(uses)
                            )))
                        }),
                );
            }
        } else {
            body = body.child(
                div()
                    .flex()
                    .gap_2()
                    .child(glyph(icons::LOCK, 14., INK3))
                    .child(
                    paragraph(
                        "Keyward cifra la credencial en su bóveda local. No sale de este equipo.",
                    )
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.)),
                ),
            );
        }

        let save = if self.saving {
            "Guardando…"
        } else if saved.is_some() {
            "Guardar cambios"
        } else if host.is_some() {
            "Crear y asignar"
        } else {
            "Crear identidad"
        };
        let footer = (!confirming).then(|| {
            self.form_footer(
                div()
                    .child(
                        button(
                            "cancel-identity",
                            if host.is_some() { "Volver" } else { "Cancelar" },
                            Kind::Secondary,
                        )
                        .enabled(enabled)
                        .run(motion, window, cx, |this, _, cx| this.cancel_editor(cx)),
                    )
                    .child(
                        button("save-identity", save, Kind::Primary)
                            .shortcut(keys("⌘S", "Ctrl+Shift+S"))
                            .working(self.saving)
                            .run(motion, window, cx, |this, _, cx| this.save_identity(cx)),
                    ),
            )
        });
        Some(Panel {
            key: format!("panel-identity-{id:?}"),
            title: if saved.is_some() {
                "Editar identidad".into()
            } else {
                "Nueva identidad".into()
            },
            back: host.map(|(existing, name, _)| {
                if existing {
                    format!("Editar {name}").into()
                } else {
                    "Nuevo host".into()
                }
            }),
            closable: enabled,
            body,
            footer,
        })
    }
}
