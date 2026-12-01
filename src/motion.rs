//! Shared interaction feedback for the native workspace controls.
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, BoxShadow, Div, ElementId, FocusHandle, KeyBinding, MouseButton, Rgba, Stateful, Window,
    actions, div, point, prelude::*, px, rgb,
};

actions!(keyward_motion, [ActivateControl]);

const PRESS_TIME: Duration = Duration::from_millis(85);
const TRANSITION_TIME: Duration = Duration::from_millis(150);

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
        let t = 1. - (1. - progress).powi(3);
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
            .focus(|style| style.border_color(rgb(0x6f7d94)))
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
