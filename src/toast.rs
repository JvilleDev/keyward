//! Notices floating over the content: confirmations, and failures no form can show.
use std::time::Duration;

use gpui::{Context, Div, FontWeight, SharedString, Window, div, prelude::*, px, relative, rgb};

use crate::{
    icons,
    motion::{MotionFrame, Rise},
    theme::*,
    widgets::{Kind, button, glyph, icon_button, paragraph, pop_shadow, text},
    workspace::{Alert, Workspace},
};

/// How long a confirmation stays up.
const LIFETIME: Duration = Duration::from_secs(4);
const EXIT_TIME: Duration = Duration::from_millis(200);

/// A confirmation of something that just happened.
pub(crate) struct Toast {
    message: SharedString,
    /// Tells a newer toast apart from the one a timer was started for.
    serial: u64,
    leaving: bool,
}

/// The floating card: a round icon and whatever it has to say.
fn card(tone: Tone) -> Div {
    div()
        .occlude()
        .max_w(px(440.))
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(10.))
        .pr_2()
        .py_2()
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(if tone == Tone::Danger {
            DANGER_LINE
        } else {
            LINE
        }))
        .bg(rgb(SURFACE))
        .shadow(pop_shadow())
        .child(
            div()
                .size(px(24.))
                .flex_shrink_0()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(tone.tint()))
                .child(glyph(
                    if tone == Tone::Danger {
                        icons::ALERT
                    } else {
                        icons::CHECK
                    },
                    14.,
                    tone.ink(),
                )),
        )
}

fn title(message: impl Into<SharedString>) -> Div {
    text(message)
        .line_height(relative(1.35))
        .font_weight(FontWeight::MEDIUM)
}

impl Workspace {
    /// Shows a confirmation that goes away on its own.
    pub(crate) fn announce(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast_serial += 1;
        let serial = self.toast_serial;
        self.toast = Some(Toast {
            message: message.into(),
            serial,
            leaving: false,
        });
        cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(LIFETIME).await;
            let _ = workspace.update(cx, |this, cx| this.dismiss_toast(serial, cx));
        })
        .detach();
        cx.notify();
    }

    /// Fades the toast out and then forgets it, unless a newer one took its place.
    fn dismiss_toast(&mut self, serial: u64, cx: &mut Context<Self>) {
        let Some(toast) = self
            .toast
            .as_mut()
            .filter(|toast| toast.serial == serial && !toast.leaving)
        else {
            return;
        };
        toast.leaving = true;
        cx.notify();
        cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(EXIT_TIME).await;
            let _ = workspace.update(cx, |this, cx| {
                if this
                    .toast
                    .as_ref()
                    .is_some_and(|toast| toast.serial == serial)
                {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Notices floating over the bottom of the content, clear of both side panels.
    pub(crate) fn render_toasts(
        &self,
        left: f32,
        right: f32,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut stack = div()
            .absolute()
            .left(px(left))
            .right(px(right))
            .bottom(px(44.))
            .px_4()
            .flex()
            .flex_col()
            .items_center()
            .gap_2();
        if let Some(Alert {
            title: heading,
            detail,
            host,
        }) = &self.alert
        {
            let key = SharedString::from(format!("toast-error-{heading}-{detail}"));
            let shown = motion.enter(key, window, cx);
            let mut body = card(Tone::Danger).rise(shown).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(title(heading.clone()).font_weight(FontWeight::SEMIBOLD))
                    .child(paragraph(detail.clone())),
            );
            if let Some(id) = *host {
                body = body.child(
                    button("alert-edit-host", "Editar host", Kind::Secondary)
                        .small()
                        .run(motion, window, cx, move |this, window, cx| {
                            this.alert = None;
                            this.reveal_host(id, cx);
                            if this.selected == Some(id) {
                                this.edit_host(window, cx);
                            }
                        }),
                );
            }
            stack = stack.child(
                body.child(
                    icon_button(
                        "close-error",
                        icons::WINDOW_CLOSE,
                        "Cerrar aviso",
                        24.,
                        SURFACE,
                        motion,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.alert = None;
                        cx.notify();
                    })),
                ),
            );
        }
        if let Some(toast) = &self.toast {
            let serial = toast.serial;
            let target = if toast.leaving { 0. } else { 1. };
            let shown = motion.tween(
                ("toast", serial),
                0.,
                target,
                EXIT_TIME,
                Duration::ZERO,
                window,
                cx,
            );
            stack = stack.child(
                card(Tone::Ok)
                    .rise(shown)
                    .child(title(toast.message.clone()).flex_1().min_w_0())
                    .child(
                        icon_button(
                            "close-toast",
                            icons::WINDOW_CLOSE,
                            "Cerrar aviso",
                            24.,
                            SURFACE,
                            motion,
                            window,
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.dismiss_toast(serial, cx)),
                        ),
                    ),
            );
        }
        stack
    }
}
