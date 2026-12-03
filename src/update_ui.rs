//! The updates screen: what is published, building it, and restarting into it.
use std::{path::PathBuf, time::Duration};

use gpui::{Context, Div, FontWeight, SharedString, Window, div, prelude::*, px, rgb};

use crate::{
    icons,
    motion::MotionFrame,
    theme::*,
    ui::page_header,
    update::{self, Job, Plan, Progress, Release},
    widgets::*,
    workspace::{View, Workspace},
};

pub(crate) const AUTOMATIC_SETTING: &str = "update_check";
/// How often a running copy looks again.
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Building {
        release: Release,
        step: SharedString,
        line: SharedString,
        job: Job,
        cancelling: bool,
    },
    Installed {
        release: Release,
        app: PathBuf,
    },
    Failed {
        /// What to build again; `None` when looking for it is what failed.
        release: Option<Release>,
        message: SharedString,
    },
}

pub(crate) struct Updates {
    pub(crate) state: State,
    /// Look for releases without being asked.
    pub(crate) automatic: bool,
}

impl Updates {
    pub(crate) fn new(setting: Option<&str>) -> Self {
        Self {
            state: State::Idle,
            automatic: setting != Some("off"),
        }
    }

    /// A release waiting for the user: to build it, or to restart into it.
    pub(crate) fn pending(&self) -> bool {
        matches!(self.state, State::Available(_) | State::Installed { .. })
    }

    fn busy(&self) -> bool {
        matches!(self.state, State::Building { .. } | State::Installed { .. })
    }

    pub(crate) fn stop(&self) {
        if let State::Building { job, .. } = &self.state {
            job.cancel();
        }
    }
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap_3()
        .p_4()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(SURFACE))
}

impl Workspace {
    /// Looks for releases now and then, for as long as the app is open.
    pub(crate) fn watch_updates(&mut self, cx: &mut Context<Self>) {
        if !update::checks_by_itself() {
            return;
        }
        cx.spawn(async move |workspace, cx| {
            loop {
                let alive = workspace.update(cx, |this, cx| {
                    if this.updates.automatic {
                        this.check_updates(false, cx);
                    }
                });
                if alive.is_err() {
                    return;
                }
                cx.background_executor().timer(INTERVAL).await;
            }
        })
        .detach();
    }

    /// `asked` is a check the user is waiting on; the others stay quiet unless they
    /// find something.
    pub(crate) fn check_updates(&mut self, asked: bool, cx: &mut Context<Self>) {
        if self.updates.busy() || matches!(self.updates.state, State::Checking) {
            return;
        }
        if asked {
            self.updates.state = State::Checking;
            cx.notify();
        }
        let task = cx
            .background_executor()
            .spawn(async move { update::find(&update::repository()) });
        cx.spawn(async move |workspace, cx| {
            let found = task.await;
            let _ = workspace.update(cx, |this, cx| this.checked(asked, found, cx));
        })
        .detach();
    }

    fn checked(
        &mut self,
        asked: bool,
        found: Result<Option<Release>, String>,
        cx: &mut Context<Self>,
    ) {
        // A quiet check never talks over a build or a check the user started.
        if self.updates.busy() || !asked && matches!(self.updates.state, State::Checking) {
            return;
        }
        match found {
            Ok(Some(release)) if release.is_newer() => {
                let known = matches!(&self.updates.state, State::Available(old) if *old == release);
                if !asked && !known && self.view != View::Updates {
                    self.announce(format!("Keyward {} está disponible", release.name()), cx);
                }
                self.updates.state = State::Available(release);
            }
            Ok(_) => self.updates.state = State::UpToDate,
            Err(message) if asked => {
                self.updates.state = State::Failed {
                    release: None,
                    message: message.into(),
                }
            }
            Err(_) => {}
        }
        cx.notify();
    }

    fn build_update(&mut self, release: Release, cx: &mut Context<Self>) {
        if self.updates.busy() {
            return;
        }
        let (Some(destination), Some(directory)) = (update::destination(), update::workspace_dir())
        else {
            self.updates.state = State::Failed {
                release: Some(release),
                message: "Una compilación de desarrollo no se reemplaza a sí misma.".into(),
            };
            cx.notify();
            return;
        };
        let (sender, mut progress) = tokio::sync::mpsc::unbounded_channel();
        let job = Plan {
            repository: update::repository(),
            release: release.clone(),
            directory,
            destination: destination.clone(),
        }
        .start(true, move |event| {
            let _ = sender.send(event);
        });
        self.updates.state = State::Building {
            release,
            step: "Preparando".into(),
            line: SharedString::default(),
            job,
            cancelling: false,
        };
        cx.spawn(async move |workspace, cx| {
            while let Some(event) = progress.recv().await {
                let applied = workspace.update(cx, |this, cx| {
                    this.build_progressed(event, &destination, cx)
                });
                if applied.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn build_progressed(&mut self, event: Progress, app: &std::path::Path, cx: &mut Context<Self>) {
        let State::Building {
            release,
            step,
            line,
            cancelling,
            ..
        } = &mut self.updates.state
        else {
            return;
        };
        match event {
            Progress::Step(next) => {
                *step = next.into();
                *line = SharedString::default();
            }
            Progress::Line(next) => *line = next.trim().to_owned().into(),
            Progress::Finished(result) => {
                let (release, cancelled) = (release.clone(), *cancelling);
                self.updates.state = match result {
                    Ok(()) => {
                        if self.view != View::Updates {
                            self.announce(
                                format!("Keyward {} instalado. Falta reiniciar.", release.name()),
                                cx,
                            );
                        }
                        State::Installed {
                            release,
                            app: app.to_owned(),
                        }
                    }
                    Err(_) if cancelled => State::Available(release),
                    Err(message) => State::Failed {
                        release: Some(release),
                        message: message.into(),
                    },
                };
            }
        }
        cx.notify();
    }

    fn cancel_update(&mut self, cx: &mut Context<Self>) {
        if let State::Building {
            job,
            step,
            cancelling,
            ..
        } = &mut self.updates.state
        {
            job.cancel();
            *cancelling = true;
            *step = "Cancelando".into();
            cx.notify();
        }
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        let State::Installed { app, .. } = &self.updates.state else {
            return;
        };
        match update::relaunch(app) {
            Ok(()) => cx.quit(),
            Err(error) => self.report(
                "No se pudo reiniciar Keyward",
                format!("Ciérrala y vuelve a abrirla. {error}"),
                None,
                cx,
            ),
        }
    }

    fn toggle_automatic_updates(&mut self, cx: &mut Context<Self>) {
        self.updates.automatic = !self.updates.automatic;
        let value = if self.updates.automatic { "on" } else { "off" };
        self.save_setting(AUTOMATIC_SETTING, value.to_owned(), cx);
        cx.notify();
    }

    pub(crate) fn render_updates(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let source = button("update-source", "Ver en GitHub", Kind::Secondary).run(
            motion,
            window,
            cx,
            |_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY")),
        );
        let header = page_header(
            "Actualizaciones",
            None,
            Some("Keyward se compila en tu Mac a partir del código publicado."),
            None,
            div().child(source),
        );
        let release = self.release_card(motion, window, cx);
        let automatic = self.updates.automatic;
        let mut toggle = button(
            "update-automatic",
            if automatic { "Activado" } else { "Desactivado" },
            Kind::Secondary,
        )
        .small();
        if automatic {
            toggle = toggle.icon(icons::CHECK);
        }
        let preference = card().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(label("Buscar actualizaciones automáticamente"))
                        .child(hint(
                            "Al abrir Keyward y una vez al día. Solo consulta las etiquetas del \
                             repositorio; nunca instala sin que lo pidas.",
                        )),
                )
                .child(toggle.run(motion, window, cx, |this, _, cx| {
                    this.toggle_automatic_updates(cx)
                })),
        );
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("updates-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(24.))
                    .pb(px(24.))
                    .child(
                        div()
                            // A fixed width, which fits the smallest window: under a
                            // mere maximum, text is measured wider than it is drawn.
                            .w(px(620.))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(release)
                            .child(preference)
                            .child(note(
                                glyph(icons::SHIELD, 16., INK2),
                                "Actualizar ejecuta el código publicado en el repositorio. Si \
                                 quieres revisarlo antes, abre la versión en GitHub.",
                            )),
                    ),
            )
    }

    fn release_card(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (summary, tone): (SharedString, Tone) = match &self.updates.state {
            State::Idle => ("Aún no se ha buscado".into(), Tone::Neutral),
            State::Checking => ("Buscando…".into(), Tone::Info),
            State::UpToDate => ("Tienes la última versión".into(), Tone::Ok),
            State::Available(release) => (
                format!("Disponible la versión {}", release.name()).into(),
                Tone::Info,
            ),
            State::Building { release, .. } => (
                format!("Compilando la versión {}", release.name()).into(),
                Tone::Info,
            ),
            State::Installed { release, .. } => (
                format!("Versión {} instalada", release.name()).into(),
                Tone::Ok,
            ),
            State::Failed { release: None, .. } => ("No se pudo buscar".into(), Tone::Danger),
            State::Failed { .. } => ("No se pudo actualizar".into(), Tone::Danger),
        };
        let heading = div()
            .flex()
            .items_center()
            .gap_3()
            .child(tile(icons::IMPORT, PRIMARY, 36.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        text(format!("Keyward {}", update::CURRENT))
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(dot(tone))
                            .child(paragraph(summary)),
                    ),
            );
        let look =
            |id, label: &'static str| button(id, label, Kind::Secondary).icon(icons::REFRESH);
        let actions = div().flex().flex_wrap().items_center().gap_2();
        let card = card().child(heading);
        match &self.updates.state {
            State::Idle | State::UpToDate | State::Checking => {
                let checking = matches!(self.updates.state, State::Checking);
                card.child(
                    actions.child(
                        look("update-check", "Buscar actualizaciones")
                            .working(checking)
                            .run(motion, window, cx, |this, _, cx| {
                                this.check_updates(true, cx)
                            }),
                    ),
                )
            }
            State::Available(release) => {
                let (build, page) = (release.clone(), update::release_page(release));
                card.child(paragraph(
                    "Se descargará el código y se compilará aquí. La primera vez tarda varios \
                     minutos y ocupa algunos GB; mientras tanto puedes seguir usando Keyward.",
                ))
                .child(
                    actions
                        .child(
                            button("update-build", "Compilar e instalar", Kind::Primary).run(
                                motion,
                                window,
                                cx,
                                move |this, _, cx| this.build_update(build.clone(), cx),
                            ),
                        )
                        .child(button("update-notes", "Ver cambios", Kind::Secondary).run(
                            motion,
                            window,
                            cx,
                            move |_, _, cx| cx.open_url(&page),
                        )),
                )
            }
            State::Building {
                step,
                line,
                cancelling,
                ..
            } => {
                let (step, line, cancelling) = (step.clone(), line.clone(), *cancelling);
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(spinner(15., ACCENT, motion))
                        .child(label(step)),
                )
                .child(
                    mono(line)
                        .h(px(30.))
                        .px(px(10.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .bg(rgb(SUNKEN))
                        .text_size(px(11.5))
                        .line_height(px(30.))
                        .text_color(rgb(INK2))
                        .truncate(),
                )
                .child(
                    actions.child(
                        button("update-cancel", "Cancelar", Kind::Secondary)
                            .enabled(!cancelling)
                            .run(motion, window, cx, |this, _, cx| this.cancel_update(cx)),
                    ),
                )
            }
            State::Installed { .. } => {
                let open = self.ssh.open_shells();
                let warning = match open {
                    0 => "Reinicia para empezar a usarla.".to_owned(),
                    1 => "Reiniciar cierra la sesión SSH abierta.".to_owned(),
                    count => format!("Reiniciar cierra las {count} sesiones SSH abiertas."),
                };
                card.child(paragraph(warning)).child(actions.child(
                    button("update-restart", "Reiniciar Keyward", Kind::Primary).run(
                        motion,
                        window,
                        cx,
                        |this, _, cx| this.restart(cx),
                    ),
                ))
            }
            State::Failed { release, message } => {
                let release = release.clone();
                let message = message.clone();
                let log = update::workspace_dir()
                    .map(|directory| directory.join("update.log"))
                    .filter(|log| release.is_some() && log.exists());
                let again = match release {
                    Some(release) => button("update-retry", "Reintentar", Kind::Primary).run(
                        motion,
                        window,
                        cx,
                        move |this, _, cx| this.build_update(release.clone(), cx),
                    ),
                    None => look("update-recheck", "Reintentar").run(
                        motion,
                        window,
                        cx,
                        |this, _, cx| this.check_updates(true, cx),
                    ),
                };
                let log = log.map(|log| {
                    button("update-log", "Mostrar registro", Kind::Secondary).run(
                        motion,
                        window,
                        cx,
                        move |_, _, cx| cx.reveal_path(&log),
                    )
                });
                card.child(banner(Tone::Danger, message, None))
                    .child(actions.child(again).children(log))
            }
        }
    }
}
