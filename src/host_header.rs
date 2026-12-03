//! The state of a session's host above its terminal: load, memory, disk and how
//! fast output arrives. The readings come over the session's own connection.
use std::collections::VecDeque;

use gpui::{Context, Div, FontWeight, Window, div, prelude::*, px, relative, rgb};

use crate::{
    hosts::Host,
    icons,
    monitor::Metrics,
    monitor_ui::{duration, level, percent, size},
    motion::MotionFrame,
    system,
    terminal_theme::Header,
    theme::*,
    widgets::*,
    workspace::Workspace,
};

/// Readings and seconds that the small charts cover.
const SPAN: usize = 30;
const CHART: f32 = 22.;
const TRACK: u32 = 0xe8ebef;
const BAR: u32 = 0x9db2e6;

/// What is known about the host of one session.
#[derive(Default)]
pub(crate) struct Vitals {
    metrics: Option<Box<Metrics>>,
    /// Why the latest reading failed.
    problem: Option<String>,
    cpu: VecDeque<f32>,
    /// Lines received in each of the last seconds.
    rate: VecDeque<u64>,
    received: u64,
}

fn push<T>(values: &mut VecDeque<T>, value: T) {
    if values.len() == SPAN {
        values.pop_front();
    }
    values.push_back(value);
}

impl Vitals {
    pub(crate) fn read(&mut self, reading: Result<Box<Metrics>, String>) {
        match reading {
            Ok(metrics) => {
                if let Some(cpu) = metrics.cpu {
                    push(&mut self.cpu, cpu);
                }
                self.metrics = Some(metrics);
                self.problem = None;
            }
            Err(problem) => {
                self.metrics = None;
                self.cpu.clear();
                self.problem = Some(problem);
            }
        }
    }

    /// Closes a second of output. `true` when the chart of it changed.
    pub(crate) fn tick(&mut self, received: u64) -> bool {
        let quiet = self.rate.iter().all(|&lines| lines == 0);
        let lines = received.saturating_sub(self.received);
        self.received = received;
        push(&mut self.rate, lines);
        !quiet || lines > 0
    }

    fn speed(&self) -> u64 {
        self.rate.back().copied().unwrap_or_default()
    }

    /// Each of the last seconds against the busiest of them.
    fn rate_shares(&self) -> impl Iterator<Item = f32> {
        let peak = self.rate.iter().copied().max().unwrap_or_default().max(1);
        self.rate
            .iter()
            .map(move |&lines| lines as f32 / peak as f32)
    }
}

impl Workspace {
    /// The header the user chose, or nothing when it is hidden.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn host_header(
        &self,
        host: &Host,
        vitals: &Vitals,
        lines: Option<usize>,
        ended: bool,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (full, next, icon, label) = match self.appearance.header {
            Header::Hidden => return None,
            Header::Full => (true, Header::Strip, icons::CHEVRON_UP, "Plegar la cabecera"),
            Header::Strip => (
                false,
                Header::Full,
                icons::CHEVRON_DOWN,
                "Desplegar la cabecera",
            ),
        };
        let toggle = icon_button(
            "host-header-toggle",
            icon,
            label,
            if full { 26. } else { 22. },
            SURFACE,
            motion,
            window,
            cx,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.set_header(next, cx);
            this.focus_active_session(window, cx);
        }));
        let bar = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .pl(px(14.))
            .pr(px(10.))
            .border_b_1()
            .border_color(rgb(LINE))
            .bg(rgb(SURFACE));
        let metrics = vitals.metrics.as_deref();
        let cpu = metrics.and_then(|metrics| metrics.cpu);
        let memory = metrics.map(|metrics| metrics.memory);
        let disk = metrics.and_then(|metrics| metrics.disks.first());
        let output = lines.map_or_else(|| "Pantalla completa".into(), |n| format!("{n} líneas"));
        let speed = format!("+{}/s", vitals.speed());

        if !full {
            let item = |label: &str, fraction: Option<f32>| {
                let value = fraction.map_or_else(|| "—".into(), percent);
                let tone = fraction.map(level).filter(|&tone| tone != Tone::Ok);
                text(format!("{label} {value}"))
                    .flex_shrink_0()
                    .when_some(tone, |item, tone| {
                        item.text_color(rgb(tone.ink()))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
            };
            let strong = |value: String| {
                text(value)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK))
            };
            let mut bar = bar
                .h(px(30.))
                .gap_3()
                .text_size(px(11.5))
                .text_color(rgb(INK2))
                .child(strong(host.name.clone()).min_w_0().truncate());
            // CPU load is not a fill level, so it never turns amber.
            bar = bar
                .child(
                    text(format!("CPU {}", cpu.map_or_else(|| "—".into(), percent)))
                        .flex_shrink_0(),
                )
                .child(item("Memoria", memory.map(|memory| memory.fraction())))
                .child(item("Disco", disk.map(|disk| disk.fraction())))
                .child(strong(format!("{output} · {speed}")).flex_shrink_0());
            if let Some(problem) = &vitals.problem {
                bar = bar.child(
                    text(problem.clone())
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(WARN)),
                );
            }
            return Some(bar.child(div().flex_1()).child(toggle));
        }

        let system = host
            .os
            .as_deref()
            .and_then(system::lookup)
            .map_or("Sistema sin identificar", |system| system.label);
        let detail = match (&vitals.problem, metrics) {
            _ if ended => format!("{system} · últimas lecturas"),
            (Some(problem), _) => problem.clone(),
            (None, Some(metrics)) => format!(
                "{system} · {} núcleos · encendido hace {}",
                metrics.cores,
                duration(metrics.uptime)
            ),
            (None, None) => format!("{system} · leyendo el estado…"),
        };
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(host_tile(host.os.as_deref(), 34.))
            .child(
                div()
                    .min_w_0()
                    .child(
                        text(host.name.clone())
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(detail)
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(if vitals.problem.is_some() { WARN } else { INK2 })),
                    ),
            );
        let cpu_card = tile_card(112., Tone::Ok)
            .child(card_title(
                "CPU",
                cpu.map_or_else(|| "—".into(), percent),
                Tone::Ok,
            ))
            .child(chart(vitals.cpu.iter().copied(), BAR));
        let usage_card = |title: &'static str, fraction: Option<f32>, detail: String| {
            let tone = fraction.map_or(Tone::Ok, level);
            tile_card(112., tone)
                .child(card_title(
                    title,
                    fraction.map_or_else(|| "—".into(), percent),
                    tone,
                ))
                .child(text(detail).truncate().text_size(px(10.5)))
                .child(
                    div()
                        .mt_auto()
                        .h(px(5.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(TRACK))
                        .children(fraction.map(|fraction| {
                            div()
                                .h_full()
                                .w(relative(fraction.clamp(0., 1.)))
                                .bg(rgb(tone.dot()))
                        })),
                )
        };
        let amount = |used: u64, total: u64| format!("{} de {}", size(used), size(total));
        let lines_card = tile_card(150., Tone::Ok)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_1()
                    .text_size(px(11.))
                    .child(
                        text(output)
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK)),
                    )
                    .child(text(speed).flex_shrink_0()),
            )
            .child(chart(vitals.rate_shares(), ACCENT));
        Some(
            bar.h(px(76.))
                .gap_2()
                .child(name)
                .child(cpu_card)
                .child(usage_card(
                    "Memoria",
                    memory.map(|memory| memory.fraction()),
                    memory.map_or_else(String::new, |memory| amount(memory.used, memory.total)),
                ))
                .child(usage_card(
                    "Disco /",
                    disk.map(|disk| disk.fraction()),
                    disk.map_or_else(String::new, |disk| amount(disk.used, disk.total)),
                ))
                .child(lines_card)
                .child(toggle),
        )
    }
}

/// One boxed figure of the full header, tinted when it needs attention.
fn tile_card(width: f32, tone: Tone) -> Div {
    let calm = tone == Tone::Ok;
    div()
        .w(px(width))
        .h(px(58.))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .px_2()
        .py(px(5.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(if calm { LINE } else { tone.line() }))
        .bg(rgb(if calm { SURFACE } else { tone.tint() }))
        .text_color(rgb(INK2))
}

fn card_title(title: &'static str, value: String, tone: Tone) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(11.))
        .child(title)
        .child(
            text(value)
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if tone == Tone::Ok { INK } else { tone.ink() })),
        )
}

/// Bars from oldest to newest, each a share of the height, filling from the right.
fn chart(shares: impl Iterator<Item = f32>, newest: u32) -> Div {
    let mut shares = shares.peekable();
    let mut chart = div()
        .mt_auto()
        .h(px(CHART))
        .flex()
        .items_end()
        .justify_end()
        .gap(px(1.));
    while let Some(share) = shares.next() {
        let color = if shares.peek().is_none() { newest } else { BAR };
        chart = chart.child(
            div()
                .w(px(2.))
                .h(px((share.clamp(0., 1.) * CHART).max(2.)))
                .bg(rgb(color)),
        );
    }
    chart
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_output_rate_and_rests_once_it_is_quiet() {
        let mut vitals = Vitals::default();
        assert!(!vitals.tick(0));
        assert!(vitals.tick(40));
        assert_eq!(vitals.speed(), 40);
        assert!(vitals.tick(50));
        assert_eq!(vitals.rate_shares().collect::<Vec<_>>(), [0., 1., 0.25]);
        // The bars keep moving until the last busy second leaves the chart.
        for _ in 0..SPAN {
            assert!(vitals.tick(50));
        }
        assert!(!vitals.tick(50));
    }
}
