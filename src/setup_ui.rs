//! The window of the setup: one screen to install or uninstall, one while it works
//! and one when it is done.
use std::{path::PathBuf, process::Command};

use gpui::{
    App, AppContext, Application, Context, Div, FocusHandle, FontWeight, PathPromptOptions,
    SharedString, Stateful, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    WindowOptions, div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, size,
};

use crate::{
    branding, icons,
    motion::{self, Activate, MotionFrame, Palette},
    setup::{self, Install, Request, STEPS, Task},
    theme::*,
    update,
    widgets::*,
    window_chrome,
};

const WIDTH: f32 = 560.;
const HEIGHT: f32 = 420.;

#[derive(Clone, PartialEq)]
enum State {
    Ready,
    /// The step of `STEPS` under way.
    Working(usize),
    Done,
    Failed(SharedString),
}

struct Setup {
    task: Task,
    folder: PathBuf,
    desktop: bool,
    state: State,
    focus: FocusHandle,
}

pub(crate) fn open(request: Request, folder: PathBuf) {
    Application::new()
        .with_assets(icons::Icons)
        .run(move |cx: &mut App| {
            #[cfg(target_os = "macos")]
            branding::set_dock_icon();
            branding::load_fonts(cx);
            motion::bind_keys(cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(WIDTH), px(HEIGHT)), cx)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Instalador de Keyward".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                is_resizable: false,
                ..Default::default()
            };
            let window = cx
                .open_window(options, |window, cx| {
                    window_chrome::hide_standard_buttons(window);
                    let setup = cx.new(|cx| Setup {
                        task: request.task,
                        folder,
                        desktop: request.desktop,
                        state: State::Ready,
                        focus: cx.focus_handle(),
                    });
                    setup.read(cx).focus.focus(window);
                    setup
                })
                .expect("No se pudo abrir el instalador de Keyward");
            cx.activate(true);
            window
                .update(cx, |_, window, _| window.activate_window())
                .expect("No se pudo activar el instalador de Keyward");
        });
}

enum Event {
    Step(usize),
    Finished(Result<(), String>),
}

impl Setup {
    fn start(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, State::Working(_)) {
            return;
        }
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let (task, folder, desktop) = (self.task, self.folder.clone(), self.desktop);
        std::thread::spawn(move || {
            let result = match task {
                Task::Install => std::env::current_exe()
                    .map_err(|error| format!("No se pudo localizar el instalador: {error}"))
                    .and_then(|source| {
                        Install {
                            source,
                            folder,
                            desktop,
                        }
                        .run(|step| {
                            let _ = sender.send(Event::Step(step));
                        })
                    }),
                Task::Uninstall => setup::uninstall(&folder),
            };
            let _ = sender.send(Event::Finished(result));
        });
        self.state = State::Working(0);
        cx.spawn(async move |setup, cx| {
            while let Some(event) = events.recv().await {
                let applied = setup.update(cx, |this, cx| {
                    this.state = match event {
                        Event::Step(step) => State::Working(step),
                        Event::Finished(Ok(())) => State::Done,
                        Event::Finished(Err(message)) => State::Failed(message.into()),
                    };
                    cx.notify();
                });
                if applied.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Instalar aquí".into()),
        });
        cx.spawn(async move |setup, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            let _ = setup.update(cx, |this, cx| {
                this.folder = setup::within(chosen);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_app(&mut self, cx: &mut Context<Self>) {
        match Command::new(self.folder.join(setup::PROGRAM)).spawn() {
            Ok(_) => cx.quit(),
            Err(error) => {
                self.state = State::Failed(format!("No se pudo abrir Keyward: {error}").into());
                cx.notify();
            }
        }
    }

    fn header(&self) -> Div {
        let control = |id: &'static str, icon, area, action: fn(&mut Window)| {
            div()
                .id(id)
                .w(px(44.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff1a)))
                .child(glyph(icon, 14., 0xaeb6c4))
                .when(cfg!(windows), |control| control.window_control_area(area))
                .on_click(move |_, window, _| action(window))
        };
        let pill = |label: SharedString, fill, ink| {
            text(label)
                .px(px(10.))
                .h(px(22.))
                .rounded(px(11.))
                .bg(rgba(fill))
                .text_color(rgb(ink))
                .text_size(px(11.))
                .line_height(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
        };
        let title = match self.task {
            Task::Install => "Instalador de Keyward",
            Task::Uninstall => "Desinstalar Keyward",
        };
        div()
            .h(px(186.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                155.,
                linear_color_stop(rgb(0x2b3654), 0.),
                linear_color_stop(rgb(0x11141b), 0.75),
            ))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .child(window_chrome::drag_region(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            // Room for the buttons macOS would draw there.
                            .pl(px(16.))
                            .text_size(px(12.))
                            .text_color(rgb(0xaeb6c4))
                            .child(title),
                    ))
                    .child(control(
                        "setup-minimize",
                        icons::WINDOW_MINIMIZE,
                        WindowControlArea::Min,
                        |window| window.minimize_window(),
                    ))
                    .child(control(
                        "setup-close",
                        icons::WINDOW_CLOSE,
                        WindowControlArea::Close,
                        |window| window.remove_window(),
                    )),
            )
            .child(window_chrome::drag_region(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(24.))
                    .pb(px(10.))
                    .child(img(branding::logo()).size(px(86.)).flex_shrink_0())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                text("Keyward")
                                    .text_size(px(30.))
                                    .line_height(px(36.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xf5f7fa)),
                            )
                            .child(
                                text("Tu espacio SSH local-first.")
                                    .text_size(px(14.))
                                    .text_color(rgb(0xaeb6c4)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .mt(px(4.))
                                    .child(pill(
                                        format!("Versión {}", update::CURRENT).into(),
                                        0xffffff12,
                                        0xd5dae4,
                                    ))
                                    .child(pill("Sin nube".into(), 0x7c9bff2e, 0xb7c7ff)),
                            ),
                    ),
            ))
    }

    /// Where it goes and whether the desktop gets a shortcut.
    fn options(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let folder = shortened(&self.folder.display().to_string());
        let change = button("setup-folder", "Cambiar…", Kind::Secondary)
            .small()
            .run(motion, window, cx, |this, _, cx| this.choose_folder(cx));
        let desktop = self.desktop;
        let check = div()
            .size(px(16.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(if desktop { ACCENT } else { LINE_STRONG }))
            .bg(rgb(if desktop { ACCENT } else { SURFACE }))
            .when(desktop, |check| {
                check.child(glyph(icons::CHECK, 12., 0xffffff))
            });
        let shortcut = motion
            .surface(
                "setup-desktop",
                Palette::new(SURFACE, HOVER, PRESSED),
                true,
                window,
                cx,
            )
            .h(px(46.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .rounded_b(px(7.))
            .cursor_pointer()
            .child(check)
            .child(text("Crear un acceso directo en el escritorio").text_size(px(13.)))
            .on_activate(cx.listener(|this, _: &(), _, cx| {
                this.desktop = !this.desktop;
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(SURFACE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px(px(14.))
                    .py(px(10.))
                    .child(glyph(icons::GROUP, 18., INK2))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(hint("Se instalará en"))
                            .child(mono(folder).truncate()),
                    )
                    .child(change),
            )
            .child(divider())
            .child(shortcut)
    }

    fn steps(current: usize, motion: &MotionFrame) -> Div {
        let bar = div().h(px(6.)).rounded(px(3.)).bg(rgb(PRESSED)).child(
            div()
                .h_full()
                .w(px(
                    (WIDTH - 64.) * (current as f32 + 0.5) / STEPS.len() as f32
                ))
                .rounded(px(3.))
                .bg(rgb(ACCENT)),
        );
        let list = STEPS.iter().enumerate().map(|(index, step)| {
            let mark = if index < current {
                glyph(icons::CHECK, 16., OK).into_any_element()
            } else if index == current {
                spinner(16., ACCENT, motion).into_any_element()
            } else {
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(dot(Tone::Neutral))
                    .into_any_element()
            };
            div().flex().items_center().gap(px(10.)).child(mark).child(
                text(*step)
                    .text_size(px(13.))
                    .text_color(rgb(if index > current { INK3 } else { INK })),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title("Instalando Keyward"))
            .child(bar)
            .children(list)
    }

    fn body(&mut self, motion: &MotionFrame, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match (&self.state, self.task) {
            (State::Ready, Task::Install) => self.options(motion, window, cx),
            (State::Ready, Task::Uninstall) => message(
                "¿Desinstalar Keyward?",
                "Se quitan la app y sus accesos directos. Tus hosts e identidades se conservan.",
            ),
            (State::Working(step), Task::Install) => Self::steps(*step, motion),
            (State::Working(_), Task::Uninstall) => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(spinner(16., ACCENT, motion))
                .child(title("Desinstalando…")),
            (State::Done, Task::Install) => done(
                "Keyward ya está instalada",
                "La encontrarás en el menú Inicio. Las próximas versiones se instalan desde la \
                 propia app. Si tenías Keyward abierta, ciérrala y vuelve a abrirla.",
            ),
            (State::Done, Task::Uninstall) => done(
                "Keyward se desinstaló",
                "Tus hosts e identidades siguen en este equipo.",
            ),
            (State::Failed(error), task) => div().child(banner(
                Tone::Danger,
                match task {
                    Task::Install => "No se pudo instalar",
                    Task::Uninstall => "No se pudo desinstalar",
                },
                Some(error.clone()),
            )),
        }
    }

    fn footer(&mut self, motion: &MotionFrame, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let footer = div()
            .h(px(64.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px(px(24.))
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(SUNKEN));
        let about = match (&self.state, self.task) {
            (State::Ready, Task::Install) => "Solo para tu usuario. Sin permisos de administrador.",
            (State::Working(_), _) => "Tus hosts e identidades no se tocan.",
            _ => "",
        };
        let footer = footer.child(hint(about).flex_1().min_w_0());
        let close = |motion: &MotionFrame, window: &mut Window, cx: &mut Context<Self>| {
            button("setup-dismiss", "Cerrar", Kind::Secondary)
                .on(SUNKEN)
                .run(motion, window, cx, |_, window, _| window.remove_window())
        };
        match (&self.state, self.task) {
            (State::Working(_), _) => footer,
            (State::Ready, Task::Install) => footer.child(
                button("setup-install", "Instalar", Kind::Primary)
                    .icon(icons::IMPORT)
                    .run(motion, window, cx, |this, _, cx| this.start(cx)),
            ),
            (State::Ready, Task::Uninstall) => footer.child(close(motion, window, cx)).child(
                button("setup-uninstall", "Desinstalar", Kind::Danger).run(
                    motion,
                    window,
                    cx,
                    |this, _, cx| this.start(cx),
                ),
            ),
            (State::Done, Task::Install) => footer.child(close(motion, window, cx)).child(
                button("setup-open", "Abrir Keyward", Kind::Primary).run(
                    motion,
                    window,
                    cx,
                    |this, _, cx| this.open_app(cx),
                ),
            ),
            (State::Done, Task::Uninstall) => footer.child(close(motion, window, cx)),
            (State::Failed(_), _) => footer.child(close(motion, window, cx)).child(
                button("setup-retry", "Reintentar", Kind::Primary).run(
                    motion,
                    window,
                    cx,
                    |this, _, cx| this.start(cx),
                ),
            ),
        }
    }
}

/// A long path with its middle left out, so the folder at its end stays in view.
fn shortened(path: &str) -> String {
    // What the box holds at 12 px monospace.
    const FITS: usize = 44;
    let length = path.chars().count();
    if length <= FITS {
        return path.into();
    }
    let start: String = path.chars().take(15).collect();
    let end: String = path.chars().skip(length - (FITS - 16)).collect();
    format!("{start}…{end}")
}

fn title(value: &'static str) -> Div {
    text(value)
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
}

fn message(heading: &'static str, detail: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(title(heading))
        .child(paragraph(detail).text_size(px(13.)))
}

fn done(heading: &'static str, detail: &'static str) -> Div {
    div()
        .flex()
        .gap(px(14.))
        .child(tile(icons::CHECK, OK_FILL, 40.))
        .child(message(heading, detail).flex_1().min_w_0())
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let motion = MotionFrame::new(window);
        let header = self.header();
        let body = self.body(&motion, window, cx);
        let footer = self.footer(&motion, window, cx);
        let root: Stateful<Div> = div()
            .id("setup")
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .bg(rgb(GROUND))
            .text_color(rgb(INK))
            .font_family(branding::UI_FONT)
            .text_size(px(13.))
            .child(header)
            .child(div().flex_1().min_h_0().px(px(24.)).pt(px(22.)).child(body))
            .child(footer);
        motion.finish(window);
        root
    }
}
