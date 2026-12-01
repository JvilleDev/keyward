//! Live overview of every host. Polling only runs while this screen is open.
use std::{collections::HashMap, time::Duration};

use gpui::{
    Context, Div, FontWeight, MouseButton, MouseDownEvent, SharedString, Window, div, prelude::*,
    px, relative, rgb,
};

use crate::{
    hosts::{Host, HostAuth},
    icons,
    menus::Action,
    monitor::{self, Metrics, Update},
    motion::{Activate, MotionFrame, Palette, Rise},
    ui::{Button, LINE, MUTED, button, glyph, host_tile, text},
    workspace::{View, Workspace},
};

const GOOD: u32 = 0x278061;
const WARNING: u32 = 0xc07a12;
const CRITICAL: u32 = 0xc03a3f;
const TRACK: u32 = 0xe8eaee;
const SKELETON: u32 = 0xd3d7df;
/// How long a bar takes to reach a new reading.
const FILL_TIME: Duration = Duration::from_millis(500);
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
                        let _ =
                            workspace.update(cx, |this, cx| this.monitor_ended(id, generation, cx));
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

    /// Picks up a host added while the screen is open.
    pub(crate) fn monitor_new_host(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.view == View::Monitor && !self.monitor.hosts.contains_key(&id) {
            self.retry_monitor(id, cx);
        }
    }

    /// The poller is gone; unless it explained why, nothing else will arrive.
    fn monitor_ended(&mut self, id: i64, generation: u64, cx: &mut Context<Self>) {
        let silent = self.monitor.hosts.get(&id).is_some_and(|entry| {
            entry.generation == generation && !matches!(entry.state, State::Failed { .. })
        });
        if silent {
            let failed = Update::Failed {
                message: "El monitor se detuvo inesperadamente.".into(),
                retry: false,
            };
            self.receive_update(id, generation, failed, cx);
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
            Update::Connecting => entry.state = State::Connecting,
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
        for (position, host) in hosts.into_iter().enumerate() {
            cards = cards.child(self.render_monitor_card(host, position, motion, window, cx));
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
        position: usize,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = host.id;
        let entry = self.monitor.hosts.get(&id);
        let shown = motion.enter_nth(("monitor-card", id as u64), position, window, cx);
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
        let card = div()
            .rise(shown)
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
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .when(status == "Conectando", |dot| {
                                        dot.opacity(motion.pulse())
                                    }),
                            )
                            .child(
                                text(status)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(color)),
                            ),
                    ),
            );

        let metrics = entry.and_then(|entry| entry.metrics.as_deref());
        let readings = match entry.map(|entry| &entry.state) {
            Some(State::Failed { .. }) => placeholders(|| Reading::Failed),
            Some(State::Unconfigured(_)) => placeholders(|| Reading::Empty("—")),
            _ => metrics.map_or_else(|| placeholders(|| Reading::Loading), gauges),
        };
        let mut card = card;
        for (slot, reading) in readings.into_iter().enumerate() {
            let key = format!("gauge-{id}-{slot}");
            card = card.child(gauge(key, reading, motion, window, cx));
        }

        // The details of a healthy host, or what went wrong and what to do about it.
        let footer = div()
            .h(px(64.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_between();
        let footer = match entry.map(|entry| &entry.state) {
            Some(State::Failed { message, retry }) => {
                let shown = motion.enter(("monitor-failed", id as u64), window, cx);
                let label = if *retry {
                    "Reintentar ahora · automático en 30 s"
                } else {
                    "Reintentar"
                };
                footer.rise(shown).child(note(message.clone())).child(
                    card_action(("monitor-retry", id as u64), label, motion, window, cx)
                        .on_activate(cx.listener(move |this, _, _, cx| this.retry_monitor(id, cx))),
                )
            }
            Some(State::Unconfigured(message)) => {
                let shown = motion.enter(("monitor-unconfigured", id as u64), window, cx);
                footer.rise(shown).child(note(*message)).child(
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
                )
            }
            _ => {
                let values = metrics.map_or_else(|| DETAILS.map(|_| Reading::Loading), details);
                let mut footer = footer;
                for (slot, (label, reading)) in DETAILS.into_iter().zip(values).enumerate() {
                    let key = format!("detail-{id}-{slot}");
                    footer =
                        footer.child(stat_line(key, label.into(), reading, motion, window, cx));
                }
                footer
            }
        };
        card.child(footer)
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
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .h(px(26.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(LINE))
        .text_xs()
        .cursor_pointer()
        .child(label)
}

fn note(message: impl Into<gpui::SharedString>) -> Div {
    text(message)
        .text_size(px(11.))
        .line_height(px(15.))
        .line_clamp(2)
        .overflow_hidden()
        .text_ellipsis()
        .text_color(rgb(MUTED))
}

/// What one statistic of a card can show.
#[derive(Debug, PartialEq)]
enum Reading {
    Loading,
    Failed,
    /// Nothing to measure, or not allowed to yet.
    Empty(&'static str),
    Value(String),
}

#[derive(Debug, PartialEq)]
struct Gauge {
    label: String,
    reading: Reading,
    fraction: f32,
}

impl Gauge {
    fn new(label: impl Into<String>, reading: Reading) -> Self {
        Self {
            label: label.into(),
            reading,
            fraction: 0.,
        }
    }

    fn value(label: impl Into<String>, value: String, fraction: f32) -> Self {
        Self {
            fraction,
            ..Self::new(label, Reading::Value(value))
        }
    }

    fn usage(label: impl Into<String>, used: u64, total: u64, fraction: f32) -> Self {
        let value = format!("{} / {} · {}", size(used), size(total), percent(fraction));
        Self::value(label, value, fraction)
    }
}

/// Every card has the same rows in every state, so none of them changes size.
const GAUGES: [&str; 5] = ["CPU", "RAM", "Swap", "Disco /", "Disco adicional"];
const DETAILS: [&str; 3] = ["Carga", "Red", "Encendido"];

/// The gauges while there are no metrics.
fn placeholders(reading: fn() -> Reading) -> [Gauge; 5] {
    GAUGES.map(|label| Gauge::new(label, reading()))
}

fn gauges(metrics: &Metrics) -> [Gauge; 5] {
    let cpu_label = format!("CPU · {} núcleos", metrics.cores);
    let cpu = match metrics.cpu {
        Some(cpu) => Gauge::value(cpu_label, percent(cpu), cpu),
        // Needs a second reading to compare with.
        None => Gauge::new(cpu_label, Reading::Loading),
    };
    let memory = Gauge::usage(
        "RAM",
        metrics.memory.used,
        metrics.memory.total,
        metrics.memory.fraction(),
    );
    let swap = if metrics.swap.total > 0 {
        Gauge::usage(
            "Swap",
            metrics.swap.used,
            metrics.swap.total,
            metrics.swap.fraction(),
        )
    } else {
        Gauge::new("Swap", Reading::Empty("No configurada"))
    };
    let disk_gauge = |disk: &monitor::Disk, more: usize| {
        let label = match more {
            0 => format!("Disco {}", disk.mount),
            more => format!("Disco {} · {more} más", disk.mount),
        };
        Gauge::usage(label, disk.used, disk.total, disk.fraction())
    };
    // The root disk comes first; the second row is for the fullest of the rest.
    let (root, others) = match metrics.disks.split_first() {
        Some((root, others)) => (disk_gauge(root, 0), others),
        None => (Gauge::new("Disco /", Reading::Failed), &[][..]),
    };
    let other = others
        .iter()
        .max_by(|a, b| a.fraction().total_cmp(&b.fraction()))
        .map_or_else(
            || Gauge::new("Disco adicional", Reading::Empty("—")),
            |disk| disk_gauge(disk, others.len() - 1),
        );
    [cpu, memory, swap, root, other]
}

fn details(metrics: &Metrics) -> [Reading; 3] {
    let [one, five, fifteen] = metrics.load;
    [
        Reading::Value(format!("{one:.2}  {five:.2}  {fifteen:.2}")),
        metrics
            .network
            .map_or(Reading::Loading, |(received, sent)| {
                Reading::Value(format!("↓ {}/s  ↑ {}/s", bytes(received), bytes(sent)))
            }),
        Reading::Value(format!("hace {}", duration(metrics.uptime))),
    ]
}

/// A label with its reading on the right, in a line of fixed height.
fn stat_line(
    key: String,
    label: String,
    reading: Reading,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Div {
    let value = match reading {
        Reading::Loading => div()
            .w(px(54.))
            .h(px(8.))
            .rounded_full()
            .bg(rgb(SKELETON))
            .opacity(motion.pulse()),
        Reading::Failed => {
            let shown = motion.enter(SharedString::from(format!("{key}-failed")), window, cx);
            div()
                .opacity(shown)
                .child(glyph(icons::WINDOW_CLOSE, 13., CRITICAL))
        }
        Reading::Empty(value) => text(value).text_color(rgb(MUTED)),
        Reading::Value(value) => {
            let shown = motion.enter(SharedString::from(format!("{key}-value")), window, cx);
            text(value).font_weight(FontWeight::MEDIUM).opacity(shown)
        }
    };
    div()
        .h(px(16.))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(px(11.))
        .child(text(label).min_w_0().truncate().text_color(rgb(MUTED)))
        .child(value.flex_shrink_0())
}

fn gauge(
    key: String,
    gauge: Gauge,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Div {
    let track = div()
        .relative()
        .h(px(5.))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(TRACK));
    let fill = match gauge.reading {
        Reading::Empty(_) => None,
        Reading::Loading => Some(motion.sweep(SKELETON)),
        Reading::Failed | Reading::Value(_) => {
            let (fraction, color) = match gauge.reading {
                Reading::Failed => (1., CRITICAL),
                _ => (gauge.fraction.clamp(0., 1.), level(gauge.fraction)),
            };
            let fraction = motion.tween(
                SharedString::from(format!("{key}-fill")),
                0.,
                fraction,
                FILL_TIME,
                Duration::ZERO,
                window,
                cx,
            );
            Some(
                div()
                    .h_full()
                    .w(relative(fraction))
                    .rounded_full()
                    .bg(rgb(color)),
            )
        }
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(stat_line(
            key,
            gauge.label,
            gauge.reading,
            motion,
            window,
            cx,
        ))
        .child(track.children(fill))
}

fn level(fraction: f32) -> u32 {
    if fraction >= 0.9 {
        CRITICAL
    } else if fraction >= 0.7 {
        WARNING
    } else {
        GOOD
    }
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
    fn a_reading_with_less_data_keeps_every_row() {
        let metrics = Metrics {
            cpu: None,
            cores: 2,
            memory: monitor::Usage { used: 1, total: 2 },
            swap: monitor::Usage::default(),
            load: [0.; 3],
            uptime: 60,
            network: None,
            disks: Vec::new(),
        };
        let readings = gauges(&metrics).map(|gauge| gauge.reading);
        assert_eq!(readings[0], Reading::Loading);
        assert_eq!(readings[2], Reading::Empty("No configurada"));
        // Without any disk the command that lists them failed.
        assert_eq!(readings[3], Reading::Failed);
        assert_eq!(readings[4], Reading::Empty("—"));
        assert_eq!(details(&metrics)[1], Reading::Loading);
    }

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
