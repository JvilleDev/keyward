//! Live overview of every host. Polling only runs while this screen is open.
use std::collections::HashMap;

use gpui::{
    Context, Div, FontWeight, MouseButton, MouseDownEvent, Window, div, prelude::*, px, relative,
    rgb,
};

use crate::{
    hosts::{Host, HostAuth},
    menus::Action,
    monitor::{self, Metrics, Update},
    motion::{Activate, MotionFrame, Palette},
    ui::{Button, LINE, MUTED, button, host_tile, text},
    workspace::Workspace,
};

const GOOD: u32 = 0x278061;
const WARNING: u32 = 0xc07a12;
const CRITICAL: u32 = 0xc03a3f;
/// Three cards fit beside the sidebar in the default window.
const CARD_WIDTH: f32 = 296.;

enum State {
    Connecting,
    Online,
    Failed {
        message: String,
        retry: bool,
    },
    /// The host lacks something needed to log in unattended.
    Unconfigured(&'static str),
}

pub(crate) struct HostMonitor {
    hostname: String,
    port: u16,
    state: State,
    metrics: Option<Box<Metrics>>,
    /// Tells apart updates of a replaced poller.
    generation: u64,
    _watch: Option<monitor::Watch>,
}

#[derive(Default)]
pub(crate) struct Monitor {
    hosts: HashMap<i64, HostMonitor>,
    generation: u64,
}

impl Workspace {
    pub(crate) fn start_monitoring(&mut self, cx: &mut Context<Self>) {
        self.stop_monitoring();
        for host in self.hosts.clone() {
            self.monitor_host(host, cx);
        }
    }

    pub(crate) fn stop_monitoring(&mut self) {
        self.monitor.hosts.clear();
    }

    fn monitor_host(&mut self, host: Host, cx: &mut Context<Self>) {
        let id = host.id;
        self.monitor.generation += 1;
        let generation = self.monitor.generation;
        let mut entry = HostMonitor {
            hostname: host.hostname.clone(),
            port: host.port,
            state: State::Connecting,
            metrics: None,
            generation,
            _watch: None,
        };
        let pending_password = matches!(host.auth, Some(HostAuth::Identity(identity))
            if self.identity(identity).is_some_and(|identity| !identity.password_local));
        let login = if pending_password {
            Err("Guarda en Keyward la contraseña de su identidad.")
        } else {
            self.saved_login(host)
        };
        match login {
            Err(message) => entry.state = State::Unconfigured(message),
            Ok(login) => match monitor::start(login.target, self.ssh.trust.clone()) {
                Err(message) => {
                    entry.state = State::Failed {
                        message,
                        retry: false,
                    }
                }
                Ok((watch, mut updates)) => {
                    entry._watch = Some(watch);
                    cx.spawn(async move |workspace, cx| {
                        while let Some(update) = updates.recv().await {
                            let applied = workspace.update(cx, |this, cx| {
                                this.receive_update(id, generation, update, cx)
                            });
                            if applied.is_err() {
                                return;
                            }
                        }
                    })
                    .detach();
                }
            },
        }
        self.monitor.hosts.insert(id, entry);
        cx.notify();
    }

    /// The latest reading of a host as plain text, for the clipboard.
    pub(crate) fn monitor_summary(&self, host: &Host) -> Option<String> {
        let metrics = self.monitor.hosts.get(&host.id)?.metrics.as_ref()?;
        Some(summary(&host.name, &host.hostname, metrics))
    }

    pub(crate) fn retry_monitor(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(host) = self.hosts.iter().find(|host| host.id == id).cloned() {
            self.monitor_host(host, cx);
        }
    }

    fn receive_update(&mut self, id: i64, generation: u64, update: Update, cx: &mut Context<Self>) {
        let Some(entry) = self
            .monitor
            .hosts
            .get_mut(&id)
            .filter(|entry| entry.generation == generation)
        else {
            return;
        };
        match update {
            Update::System(system) => {
                let (hostname, port) = (entry.hostname.clone(), entry.port);
                self.remember_system(id, hostname, port, system, cx);
                return;
            }
            Update::Metrics(metrics) => {
                entry.state = State::Online;
                entry.metrics = Some(metrics);
            }
            Update::Failed { message, retry } => {
                entry.state = State::Failed { message, retry };
                entry.metrics = None;
            }
        }
        cx.notify();
    }

    pub(crate) fn render_monitor(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut hosts: Vec<&Host> = self.hosts.iter().collect();
        hosts.sort_by_cached_key(|host| {
            (
                host.group.is_none(),
                host.group.as_ref().map(|group| group.to_lowercase()),
                host.name.to_lowercase(),
                host.id,
            )
        });
        let count = |wanted: fn(&State) -> bool| {
            self.monitor
                .hosts
                .values()
                .filter(|entry| wanted(&entry.state))
                .count()
        };
        let summary = format!(
            "{} en línea · {} conectando · {} sin datos",
            count(|state| matches!(state, State::Online)),
            count(|state| matches!(state, State::Connecting)),
            count(|state| matches!(state, State::Failed { .. } | State::Unconfigured(_))),
        );
        let mut cards = div().flex().flex_wrap().items_start().gap_3().pb_4();
        for host in hosts {
            cards = cards.child(self.render_monitor_card(host, motion, window, cx));
        }
        if self.hosts.is_empty() {
            cards = cards.child(
                text("Añade un host para empezar a monitorizarlo.")
                    .text_sm()
                    .text_color(rgb(MUTED)),
            );
        }
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .px_7()
            .pt_8()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .mb_4()
                    .child(
                        div()
                            .child(
                                text("Monitor")
                                    .text_size(px(36.))
                                    .font_weight(FontWeight::BOLD),
                            )
                            .child(
                                text("Todos tus hosts, actualizados cada 10 segundos.")
                                    .mt_1()
                                    .text_size(px(13.))
                                    .text_color(rgb(MUTED)),
                            ),
                    )
                    .child(
                        button(
                            "monitor-reconnect",
                            "Reconectar todo",
                            Button::Secondary,
                            !self.saving,
                            motion,
                            window,
                            cx,
                        )
                        .on_activate(cx.listener(|this, _, _, cx| this.start_monitoring(cx))),
                    ),
            )
            .child(text(summary).mb_3().text_xs().text_color(rgb(MUTED)))
            .child(
                div()
                    .id("monitor-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(cards),
            )
    }

    fn render_monitor_card(
        &self,
        host: &Host,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = host.id;
        let entry = self.monitor.hosts.get(&id);
        let (status, color) = match entry.map(|entry| &entry.state) {
            None | Some(State::Connecting) => ("Conectando", 0x465872),
            Some(State::Online) => ("En línea", GOOD),
            Some(State::Failed { retry: true, .. }) => ("Reintentando", WARNING),
            Some(State::Failed { .. }) => ("Detenido", CRITICAL),
            Some(State::Unconfigured(_)) => ("Sin acceso", MUTED),
        };
        let subtitle = match &host.group {
            Some(group) => format!("{} · {group}", host.hostname),
            None => host.hostname.clone(),
        };
        let mut card = div()
            .w(px(CARD_WIDTH))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(0xffffff))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_monitor_menu(id, event.position, window, cx)
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(host_tile(host.os.as_deref(), false))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                text(host.name.clone())
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(subtitle)
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED)),
                            ),
                    )
                    .child(
                        text(status)
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(color)),
                    ),
            );
        let Some(entry) = entry else {
            return card;
        };
        match &entry.state {
            State::Connecting => card.child(note("Esperando la primera lectura…")),
            State::Online => match &entry.metrics {
                Some(metrics) => card.children(readings(metrics)),
                None => card,
            },
            State::Failed { message, retry } => {
                card = card.child(note(message.clone()));
                if *retry {
                    return card.child(note("Nuevo intento en 30 segundos."));
                }
                card.child(
                    card_action(
                        ("monitor-retry", id as u64),
                        "Reintentar",
                        motion,
                        window,
                        cx,
                    )
                    .on_activate(cx.listener(move |this, _, _, cx| this.retry_monitor(id, cx))),
                )
            }
            State::Unconfigured(message) => card.child(note(*message)).child(
                card_action(
                    ("monitor-configure", id as u64),
                    "Configurar acceso",
                    motion,
                    window,
                    cx,
                )
                .on_activate(cx.listener(move |this, _, window, cx| {
                    this.perform(Action::EditHost(id), window, cx)
                })),
            ),
        }
    }
}

fn summary(name: &str, hostname: &str, metrics: &Metrics) -> String {
    let mut lines = vec![format!("{name} ({hostname})")];
    if let Some(cpu) = metrics.cpu {
        lines.push(format!(
            "CPU: {} de {} núcleos",
            percent(cpu),
            metrics.cores
        ));
    }
    lines.push(format!(
        "RAM: {} / {}",
        size(metrics.memory.used),
        size(metrics.memory.total)
    ));
    if metrics.swap.total > 0 {
        lines.push(format!(
            "Swap: {} / {}",
            size(metrics.swap.used),
            size(metrics.swap.total)
        ));
    }
    for disk in &metrics.disks {
        lines.push(format!(
            "Disco {}: {} / {} ({})",
            disk.mount,
            size(disk.used),
            size(disk.total),
            percent(disk.fraction())
        ));
    }
    let [one, five, fifteen] = metrics.load;
    lines.push(format!("Carga: {one:.2} {five:.2} {fifteen:.2}"));
    lines.push(format!("Encendido hace {}", duration(metrics.uptime)));
    lines.join("\n")
}

fn card_action(
    id: (&'static str, u64),
    label: &'static str,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<Div> {
    motion
        .surface(
            id,
            Palette::new(0xf1f2f5, 0xe4e9f1, 0xd6dfec),
            true,
            window,
            cx,
        )
        .flex()
        .justify_center()
        .py_1()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(LINE))
        .text_xs()
        .cursor_pointer()
        .child(label)
}

fn note(message: impl Into<gpui::SharedString>) -> Div {
    text(message).text_size(px(11.)).text_color(rgb(MUTED))
}

fn readings(metrics: &Metrics) -> Vec<Div> {
    let mut rows = vec![
        gauge(
            format!("CPU · {} núcleos", metrics.cores),
            metrics.cpu.map_or_else(|| "Midiendo…".into(), percent),
            metrics.cpu.unwrap_or_default(),
        ),
        gauge(
            "RAM".into(),
            format!(
                "{} / {} · {}",
                size(metrics.memory.used),
                size(metrics.memory.total),
                percent(metrics.memory.fraction())
            ),
            metrics.memory.fraction(),
        ),
    ];
    if metrics.swap.total > 0 {
        rows.push(gauge(
            "Swap".into(),
            format!("{} / {}", size(metrics.swap.used), size(metrics.swap.total)),
            metrics.swap.fraction(),
        ));
    }
    for disk in metrics.disks.iter().take(4) {
        rows.push(gauge(
            format!("Disco {}", disk.mount),
            format!(
                "{} / {} · {}",
                size(disk.used),
                size(disk.total),
                percent(disk.fraction())
            ),
            disk.fraction(),
        ));
    }
    if metrics.disks.len() > 4 {
        rows.push(note(format!("y {} discos más", metrics.disks.len() - 4)));
    }
    let [one, five, fifteen] = metrics.load;
    rows.push(note(format!("Carga {one:.2}  {five:.2}  {fifteen:.2}")));
    if let Some((received, sent)) = metrics.network {
        rows.push(note(format!(
            "Red ↓ {}/s  ↑ {}/s",
            bytes(received),
            bytes(sent)
        )));
    }
    rows.push(note(format!("Encendido hace {}", duration(metrics.uptime))));
    rows
}

fn gauge(label: String, value: String, fraction: f32) -> Div {
    let color = if fraction >= 0.9 {
        CRITICAL
    } else if fraction >= 0.7 {
        WARNING
    } else {
        GOOD
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .text_size(px(11.))
        .child(
            div()
                .flex()
                .justify_between()
                .gap_2()
                .child(text(label).min_w_0().truncate().text_color(rgb(MUTED)))
                .child(text(value).flex_shrink_0().font_weight(FontWeight::MEDIUM)),
        )
        .child(
            div().h(px(5.)).rounded_full().bg(rgb(0xe8eaee)).child(
                div()
                    .h_full()
                    .w(relative(fraction.clamp(0., 1.)))
                    .rounded_full()
                    .bg(rgb(color)),
            ),
        )
}

fn percent(fraction: f32) -> String {
    format!("{:.0} %", fraction * 100.)
}

fn bytes(bytes: f64) -> String {
    let mut value = bytes;
    let mut units = ["B", "KB", "MB", "GB", "TB", "PB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    while value >= 1024. {
        let Some(next) = units.next() else { break };
        value /= 1024.;
        unit = next;
    }
    if value < 10. && unit != "B" {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

fn size(kib: u64) -> String {
    bytes(kib as f64 * 1024.)
}

fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else {
        format!("{minutes} min")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_durations_for_people() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1536), "1.5 MB");
        assert_eq!(size(80 * 1024 * 1024), "80 GB");
        assert_eq!(duration(59), "0 min");
        assert_eq!(duration(3_660), "1 h 1 min");
        assert_eq!(duration(90_061), "1 d 1 h");
    }
}
