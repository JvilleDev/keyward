//! Shared interaction feedback for the native workspace controls.
use std::{
    cell::Cell,
    rc::Rc,
    sync::LazyLock,
    time::{Duration, Instant},
};

use gpui::{
    App, BoxShadow, Div, ElementId, FocusHandle, KeyBinding, MouseButton, Rgba, Stateful, Window,
    actions, div, point, prelude::*, px, relative, rgb,
};

actions!(keyward_motion, [ActivateControl]);

const PRESS_TIME: Duration = Duration::from_millis(85);
const TRANSITION_TIME: Duration = Duration::from_millis(150);
const ENTER_TIME: Duration = Duration::from_millis(220);
const STAGGER: Duration = Duration::from_millis(28);
/// Later items of a long list appear together instead of keeping the user waiting.
const STAGGER_LIMIT: usize = 10;
/// How far entering content travels.
const RISE: f32 = 7.;
/// Shared start of every loop, so loaders move in step.
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

fn ease_out(progress: f32) -> f32 {
    1. - (1. - progress).powi(3)
}

/// A number moving towards its latest target.
#[derive(Clone, Copy)]
struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Tween {
    fn settled(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            duration: Duration::ZERO,
        }
    }

    /// Restarts from wherever it is now when the target changes.
    fn retarget(self, to: f32, now: Instant, duration: Duration, delay: Duration) -> Self {
        if to == self.to {
            return self;
        }
        Self {
            from: self.sample(now).0,
            to,
            start: now + delay,
            duration,
        }
    }

    /// The value at `now`, and whether it is still moving.
    fn sample(self, now: Instant) -> (f32, bool) {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= self.duration {
            return (self.to, false);
        }
        let t = ease_out(elapsed.as_secs_f32() / self.duration.as_secs_f32());
        (self.from + (self.to - self.from) * t, true)
    }
}

/// Fade and slide for content that has just appeared.
pub(crate) trait Rise: Styled + Sized {
    /// Not for absolutely positioned elements: it makes them relative.
    fn rise(self, progress: f32) -> Self {
        self.opacity(progress)
            .relative()
            .top(px(RISE * (1. - progress)))
    }
}

impl<E: Styled> Rise for E {}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    colors: [u32; 3],
    raised: bool,
}

impl Palette {
    pub(crate) const fn new(idle: u32, hover: u32, pressed: u32) -> Self {
        Self {
            colors: [idle, hover, pressed],
            raised: false,
        }
    }

    pub(crate) const fn raised(mut self) -> Self {
        self.raised = true;
        self
    }

    fn tone(self, state: Pointer) -> Tone {
        let step = if state.pressed {
            2
        } else if state.hovered {
            1
        } else {
            0
        };
        Tone {
            fill: rgb(self.colors[step]),
            elevation: if self.raised { [1., 2.8, 0.][step] } else { 0. },
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Pointer {
    hovered: bool,
    pressed: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Tone {
    fill: Rgba,
    elevation: f32,
}

#[derive(Clone, Copy)]
struct Transition {
    from: Tone,
    to: Tone,
    start: Instant,
    duration: Duration,
}

impl Transition {
    fn settled(tone: Tone, now: Instant) -> Self {
        Self {
            from: tone,
            to: tone,
            start: now,
            duration: Duration::ZERO,
        }
    }

    fn sample(self, now: Instant) -> (Tone, bool) {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= self.duration {
            return (self.to, false);
        }
        let progress = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        let t = ease_out(progress);
        let fill = self.from.fill.blend(Rgba {
            a: t,
            ..self.to.fill
        });
        let elevation = self.from.elevation + (self.to.elevation - self.from.elevation) * t;
        (Tone { fill, elevation }, true)
    }
}

struct ControlState {
    pointer: Pointer,
    focus: FocusHandle,
    transition: Cell<Transition>,
}

/// Samples all controls at one instant and requests at most one frame per render.
pub(crate) struct MotionFrame {
    now: Instant,
    immediate: bool,
    animating: Cell<bool>,
}

impl MotionFrame {
    pub(crate) fn new(window: &Window) -> Self {
        Self {
            now: Instant::now(),
            immediate: !window.is_window_active() || reduce_motion(),
            animating: Cell::new(false),
        }
    }

    pub(crate) fn surface(
        &self,
        id: impl Into<ElementId>,
        palette: Palette,
        enabled: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let id = id.into();
        let idle = palette.tone(Pointer::default());
        let state = window.use_keyed_state(id.clone(), cx, |_, cx| ControlState {
            pointer: Pointer::default(),
            focus: cx.focus_handle().tab_stop(true),
            transition: Cell::new(Transition::settled(idle, self.now)),
        });
        let active = enabled && window.is_window_active();
        let local = state.read(cx);
        let pointer = if active {
            local.pointer
        } else {
            Pointer::default()
        };
        let target = palette.tone(pointer);
        let mut transition = local.transition.get();
        if self.immediate || !enabled {
            transition = Transition::settled(target, self.now);
        } else if target != transition.to {
            transition = Transition {
                from: transition.sample(self.now).0,
                to: target,
                start: self.now,
                duration: if pointer.pressed {
                    PRESS_TIME
                } else {
                    TRANSITION_TIME
                },
            };
        }
        local.transition.set(transition);
        let (tone, animating) = transition.sample(self.now);
        self.animating.set(self.animating.get() || animating);

        let mut element = div().id(id).bg(tone.fill);
        if !enabled {
            return element.opacity(0.5);
        }
        if tone.elevation > 0. {
            let shadow = Rgba {
                a: 0.14,
                ..rgb(0x202735)
            };
            element = element.shadow(vec![BoxShadow {
                color: shadow.into(),
                offset: point(px(0.), px(tone.elevation)),
                blur_radius: px(tone.elevation * 2.),
                spread_radius: px(0.),
            }]);
        }
        let hover = state.clone();
        let down = state.clone();
        let release = state.clone();
        element
            .key_context("KeywardControl")
            .track_focus(&local.focus)
            .focus(|style| style.border_color(rgb(crate::theme::ACCENT)))
            .on_hover(move |hovered, _, cx| {
                hover.update(cx, |state, cx| {
                    if state.pointer.hovered != *hovered {
                        state.pointer.hovered = *hovered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down.update(cx, |state, cx| {
                    state.pointer.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                release.update(cx, |state, cx| {
                    if state.pointer.pressed {
                        state.pointer.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                state.update(cx, |state, cx| {
                    if state.pointer.pressed {
                        state.pointer = Pointer::default();
                        cx.notify();
                    }
                });
            })
    }

    /// Moves a value from `initial`, on first appearance, to every new `target`.
    /// The state lasts while it is asked for on every frame.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn tween(
        &self,
        id: impl Into<ElementId>,
        initial: f32,
        target: f32,
        duration: Duration,
        delay: Duration,
        window: &mut Window,
        cx: &mut App,
    ) -> f32 {
        let state = window.use_keyed_state(id.into(), cx, |_, _| {
            Cell::new(Tween::settled(initial, self.now))
        });
        let tween = if self.immediate {
            Tween::settled(target, self.now)
        } else {
            state
                .read(cx)
                .get()
                .retarget(target, self.now, duration, delay)
        };
        state.read(cx).set(tween);
        let (value, animating) = tween.sample(self.now);
        self.animating.set(self.animating.get() || animating);
        value
    }

    /// Progress from 0 to 1 since `id` appeared on screen.
    pub(crate) fn enter(&self, id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> f32 {
        self.enter_nth(id, 0, window, cx)
    }

    /// Like `enter`, for the item at `position` of a list that appears in sequence.
    pub(crate) fn enter_nth(
        &self,
        id: impl Into<ElementId>,
        position: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> f32 {
        let delay = STAGGER * position.min(STAGGER_LIMIT) as u32;
        self.tween(id, 0., 1., ENTER_TIME, delay, window, cx)
    }

    /// Position from 0 to 1 within a repeating cycle, for loaders.
    /// Holds still halfway when motion is off.
    pub(crate) fn cycle(&self, period: Duration) -> f32 {
        if self.immediate {
            return 0.5;
        }
        self.animating.set(true);
        let elapsed = self.now.saturating_duration_since(*EPOCH);
        (elapsed.as_secs_f64() / period.as_secs_f64()).fract() as f32
    }

    /// `pulse` for something that may be waiting, full opacity otherwise.
    pub(crate) fn cycle_if(&self, waiting: bool) -> f32 {
        if waiting { self.pulse() } else { 1. }
    }

    /// A slow breathing opacity for things that are waiting.
    pub(crate) fn pulse(&self) -> f32 {
        let phase = self.cycle(Duration::from_millis(1400));
        0.7 + 0.3 * (phase * std::f32::consts::TAU).cos()
    }

    /// The moving segment of an indeterminate bar, for a clipping, relative track.
    pub(crate) fn sweep(&self, color: u32) -> Div {
        const WIDTH: f32 = 0.35;
        let phase = self.cycle(Duration::from_millis(1200));
        div()
            .absolute()
            .top_0()
            .h_full()
            .left(relative(phase * (1. + WIDTH) - WIDTH))
            .w(relative(WIDTH))
            .rounded_full()
            .bg(rgb(color))
    }

    pub(crate) fn finish(&self, window: &Window) {
        if self.animating.get() {
            window.request_animation_frame();
        }
    }
}

pub(crate) trait Activate {
    fn on_activate(self, action: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self;
}

impl Activate for Stateful<Div> {
    fn on_activate(self, action: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        let action = Rc::new(action);
        let mouse = action.clone();
        self.on_click(move |_, window, cx| mouse(&(), window, cx))
            .on_action(move |_: &ActivateControl, window, cx| action(&(), window, cx))
    }
}

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("KeywardControl");
    cx.bind_keys([
        KeyBinding::new("enter", ActivateControl, context),
        KeyBinding::new("space", ActivateControl, context),
    ]);
}

fn reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    return objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();

    #[cfg(not(target_os = "macos"))]
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tween_waits_for_its_delay_and_retargets_from_the_current_value() {
        let now = Instant::now();
        let delay = Duration::from_millis(50);
        let tween = Tween::settled(0., now).retarget(1., now, ENTER_TIME, delay);
        assert_eq!(tween.sample(now + delay / 2), (0., true));
        let midpoint = now + delay + ENTER_TIME / 2;
        let (current, moving) = tween.sample(midpoint);
        assert!(moving && current > 0. && current < 1.);

        let back = tween.retarget(0., midpoint, ENTER_TIME, Duration::ZERO);
        assert_eq!(back.sample(midpoint).0, current);
        assert_eq!(back.sample(midpoint + ENTER_TIME), (0., false));
        // Asking for the same target again does not restart it.
        let same = back.retarget(0., midpoint + ENTER_TIME, ENTER_TIME, delay);
        assert_eq!(same.start, back.start);
    }

    #[test]
    fn transition_starts_at_the_current_tone_and_stops_on_time() {
        let now = Instant::now();
        let palette = Palette::new(0x343942, 0x4b5565, 0x252b35).raised();
        let idle = palette.tone(Pointer::default());
        let hover = palette.tone(Pointer {
            hovered: true,
            pressed: false,
        });
        let first = Transition {
            from: idle,
            to: hover,
            start: now,
            duration: TRANSITION_TIME,
        };
        let midpoint = now + TRANSITION_TIME / 2;
        let (current, animating) = first.sample(midpoint);
        assert!(animating && current != idle && current != hover);

        let second = Transition {
            from: current,
            to: idle,
            start: midpoint,
            duration: TRANSITION_TIME,
        };
        assert_eq!(second.sample(midpoint).0.fill, current.fill);
        assert_eq!(second.sample(midpoint + TRANSITION_TIME).0.fill, idle.fill);
        assert!(!second.sample(midpoint + TRANSITION_TIME).1);
    }
}
