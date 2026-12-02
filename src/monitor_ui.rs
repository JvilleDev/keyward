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
    motion::{MotionFrame, Rise},
    theme::*,
    ui::page_header,
    widgets::*,
    workspace::{View, Workspace},
};

const TRACK: u32 = 0xe8ebef;
const SKELETON: u32 = 0xdde1e7;
/// How long a bar takes to reach a new reading.
const FILL_TIME: Duration = Duration::from_millis(500);
/// Three cards fit beside the sidebar in the default window.
const CARD_WIDTH: f32 = 296.;
/// Every card is this tall, so none of them moves its neighbours.
const CARD_HEIGHT: f32 = 272.;
const PENDING_PASSWORD: &str = "Guarda en Keyward la contraseña de su identidad.";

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

impl State {
    /// Stopped for want of something only the user can provide.
    fn locked(&self) -> bool {
        match self {
            Self::Unconfigured(_) => true,
            Self::Failed { message, .. } => {
                message == monitor::UNVERIFIED || message == monitor::NEEDS_PASSPHRASE
            }
            _ => false,
        }
    }

    fn label(&self) -> (&'static str, Tone) {
        match self {
            state if state.locked() => ("Sin acceso", Tone::Neutral),
            Self::Connecting => ("Conectando", Tone::Info),
            Self::Online => ("En línea", Tone::Ok),
            Self::Failed { retry: true, .. } => ("Reintentando", Tone::Warn),
            Self::Failed { .. } | Self::Unconfigured(_) => ("Detenido", Tone::Danger),
        }
    }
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
        let login = if self.pending_password(&host).is_some() {
            Err(PENDING_PASSWORD)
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

    /// The identity of a host whose password is still not saved in Keyward.
    fn pending_password(&self, host: &Host) -> Option<i64> {
        match host.auth {
            Some(HostAuth::Identity(id)) => self
                .identity(id)
                .filter(|identity| !identity.password_local)
                .map(|identity| identity.id),
            _ => None,
        }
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
        const DETAIL: &str = "Se actualiza cada 10 s mientras esta pantalla está abierta.";
        let main = div().flex_1().min_w_0().min_h_0().flex().flex_col();
        if self.hosts.is_empty() {
            let action = button("monitor-new-host", "Nuevo host", Kind::Primary)
                .icon(icons::PLUS)
                .shortcut("⌘N")
                .run(motion, window, cx, |this, window, cx| {
                    this.new_host(window, cx)
                });
            return main
                .child(page_header("Monitor", None, Some(DETAIL), None, div()))
                .child(empty(
                    icons::ACTIVITY,
                    "Nada que monitorizar",
                    "Cuando añadas hosts Linux con acceso configurado, verás aquí su CPU, memoria, discos y red, sin instalar nada en ellos.",
                    action,
                ));
        }
        let mut hosts: Vec<&Host> = self.hosts.iter().collect();
        hosts.sort_by_cached_key(|host| {
            (
                host.group.is_none(),
                host.group.as_ref().map(|group| group.to_lowercase()),
                host.name.to_lowercase(),
                host.id,
            )
        });
        let count = |wanted: Tone| {
            self.monitor
                .hosts
                .values()
                .filter(|entry| entry.state.label().1 == wanted)
                .count()
        };
        let online = count(Tone::Ok);
        let connecting = count(Tone::Info);
        let silent = self.monitor.hosts.len() - online - connecting;
        let mut actions = div();
        for (total, label, tone) in [
            (online, "en línea", Tone::Ok),
            (connecting, "conectando", Tone::Info),
            (silent, "sin datos", Tone::Neutral),
        ] {
            if total > 0 {
                actions = actions.child(badge(format!("{total} {label}"), tone, None));
            }
        }
        actions = actions.child(
            button("monitor-reconnect", "Reconectar todo", Kind::Secondary)
                .icon(icons::REFRESH)
                .enabled(!self.saving)
                .run(motion, window, cx, |this, _, cx| this.start_monitoring(cx)),
        );
        let mut cards = div().flex().flex_wrap().items_start().gap_3().px_6().pb_5();
        for (position, host) in hosts.into_iter().enumerate() {
            cards = cards.child(self.render_monitor_card(host, position, motion, window, cx));
        }
        main.child(page_header("Monitor", None, Some(DETAIL), None, actions))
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
        let (label, tone) = entry.map_or(("Conectando", Tone::Info), |entry| entry.state.label());
        let subtitle = match &host.group {
            Some(group) => format!("{} · {group}", host.hostname),
            None => host.hostname.clone(),
        };
        let card = div()
            .rise(shown)
            .w(px(CARD_WIDTH))
            .h(px(CARD_HEIGHT))
            .px(px(14.))
            .py_3()
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(SURFACE))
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
                    .gap(px(10.))
                    .child(host_tile(host.os.as_deref(), 28.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                text(host.name.clone())
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(subtitle)
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK3)),
                            ),
                    )
                    .child(
                        status(label, tone, motion.cycle_if(tone == Tone::Info))
                            .flex_shrink_0()
                            .text_size(px(11.5)),
                    ),
            );

        if let Some(entry) = entry
            && matches!(entry.state, State::Failed { .. } | State::Unconfigured(_))
        {
            return card.child(self.render_monitor_problem(host, &entry.state, motion, window, cx));
        }

        let metrics = entry.and_then(|entry| entry.metrics.as_deref());
        let readings = metrics.map_or_else(|| placeholders(|| Reading::Loading), gauges);
        let mut bars = div().flex().flex_col().gap(px(6.));
        for (slot, reading) in readings.into_iter().enumerate() {
            let key = format!("gauge-{id}-{slot}");
            bars = bars.child(gauge(key, reading, motion, window, cx));
        }
        let values = metrics.map_or_else(|| DETAILS.map(|_| Reading::Loading), details);
        let mut footer = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pt_2()
            .border_t_1()
            .border_color(rgb(LINE));
        for (slot, (label, reading)) in DETAILS.into_iter().zip(values).enumerate() {
            let key = format!("detail-{id}-{slot}");
            footer = footer.child(stat_line(key, label.into(), reading, motion, window, cx));
        }
        card.child(bars).child(footer)
    }

    /// One reason and what to do about it, in place of the readings.
    fn render_monitor_problem(
        &self,
        host: &Host,
        state: &State,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = host.id;
        let (message, retry): (SharedString, bool) = match state {
            State::Failed { message, retry } => (message.clone().into(), *retry),
            State::Unconfigured(message) => ((*message).into(), false),
            _ => (SharedString::default(), false),
        };
        let (icon, color) = if state.locked() {
            (icons::LOCK, INK2)
        } else if retry {
            (icons::REFRESH, WARN)
        } else {
            (icons::PAUSE, DANGER)
        };
        let action = |name: &'static str, label: &'static str, path: &'static str| {
            button((name, id as u64), label, Kind::Secondary)
                .icon(path)
                .small()
        };
        let edit = move |this: &mut Workspace, window: &mut Window, cx: &mut Context<Self>| {
            this.perform(Action::EditHost(id), window, cx)
        };
        let mut actions = div().flex().flex_wrap().items_center().gap_2();
        if state.locked() {
            actions = if message.as_ref() == monitor::UNVERIFIED {
                actions.child(
                    action("monitor-connect", "Conectar por terminal", icons::TERMINAL).run(
                        motion,
                        window,
                        cx,
                        move |this, window, cx| this.perform(Action::ConnectHost(id), window, cx),
                    ),
                )
            } else if host.auth.is_none() {
                actions.child(
                    action("monitor-configure", "Configurar acceso", icons::KEY)
                        .run(motion, window, cx, edit),
                )
            } else if let Some(identity) = self.pending_password(host) {
                actions.child(
                    action("monitor-identity", "Abrir identidad", icons::KEY).run(
                        motion,
                        window,
                        cx,
                        move |this, window, cx| {
                            this.switch_view(View::Identities, cx);
                            this.open_identity_editor(Some(identity), window, cx);
                        },
                    ),
                )
            } else {
                actions.child(
                    action("monitor-edit", "Editar host", icons::PENCIL)
                        .run(motion, window, cx, edit),
                )
            };
        } else {
            actions = actions.child(
                action(
                    "monitor-retry",
                    if retry {
                        "Reintentar ahora"
                    } else {
                        "Reintentar"
                    },
                    icons::REFRESH,
                )
                .run(motion, window, cx, move |this, _, cx| {
                    this.retry_monitor(id, cx)
                }),
            );
            actions = if retry {
                actions.child(hint("Automático cada 30 s").text_size(px(11.5)))
            } else {
                actions.child(
                    button(("monitor-edit", id as u64), "Editar host", Kind::Ghost)
                        .small()
                        .on(SUNKEN)
                        .run(motion, window, cx, edit),
                )
            };
        }
        let shown = motion.enter(("monitor-problem", id as u64), window, cx);
        div()
            .rise(shown)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(10.))
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(SUNKEN))
            .child(
                div().flex().gap_2().child(glyph(icon, 15., color)).child(
                    paragraph(message)
                        .flex_1()
                        .min_w_0()
                        .line_clamp(6)
                        .text_color(rgb(INK)),
                ),
            )
            .child(actions)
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

/// Every card has the same rows while it has readings or waits for them.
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
    let color = match reading {
        Reading::Value(_) => INK,
        _ => INK3,
    };
    let value = match reading {
        Reading::Loading => div()
            .w(px(52.))
            .h(px(7.))
            .rounded_full()
            .bg(rgb(SKELETON))
            .opacity(motion.pulse()),
        Reading::Failed => {
            let shown = motion.enter(SharedString::from(format!("{key}-failed")), window, cx);
            text("No disponible").opacity(shown)
        }
        Reading::Empty(value) => text(value),
        Reading::Value(value) => {
            let shown = motion.enter(SharedString::from(format!("{key}-value")), window, cx);
            text(value).font_weight(FontWeight::MEDIUM).opacity(shown)
        }
    };
    div()
        .h(px(15.))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(px(11.5))
        .child(text(label).min_w_0().truncate().text_color(rgb(INK2)))
        .child(value.flex_shrink_0().text_color(rgb(color)))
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
        .h(px(4.))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(TRACK));
    let fill = match gauge.reading {
        Reading::Empty(_) | Reading::Failed => None,
        Reading::Loading => Some(motion.sweep(SKELETON)),
        Reading::Value(_) => {
            let fraction = motion.tween(
                SharedString::from(format!("{key}-fill")),
                0.,
                gauge.fraction.clamp(0., 1.),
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
                    .bg(rgb(level(gauge.fraction).dot())),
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

fn level(fraction: f32) -> Tone {
    if fraction >= 0.9 {
        Tone::Danger
    } else if fraction >= 0.7 {
        Tone::Warn
    } else {
        Tone::Ok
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
