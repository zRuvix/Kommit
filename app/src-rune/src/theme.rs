use rune::tok::motion;
use rune::{Color, Curve, Easing, El, TextStyle, Transition, Tx, col, el, row, text};

use crate::state::State;

pub(crate) const BG: &str = "#000000";
pub(crate) const RAIL: &str = "#080808";
pub(crate) const PANEL: &str = "#101010";
pub(crate) const RAISED: &str = "#1C1C1C";
pub(crate) const HOVER: &str = "#2B2B2B";
pub(crate) const INK: &str = "#F4F4F4";
pub(crate) const MUTED: &str = "#B7B7B7";
pub(crate) const QUIET: &str = "#999999";
pub(crate) const ACCENT: &str = "#F2F2F2";
pub(crate) const MINT: &str = "#00E676";
pub(crate) const BLUE: &str = "#00E5FF";
pub(crate) const AMBER: &str = "#FFD500";
pub(crate) const CORAL: &str = "#FF6256";

pub(crate) const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
pub(crate) const LABEL: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
pub(crate) const SMALL: TextStyle = TextStyle::new(12.0, 500.0).lh(17.0);
pub(crate) const TEXT_MONO: TextStyle = TextStyle::new(12.0, 500.0).mono().lh(18.0);
pub(crate) const SECTION: TextStyle = TextStyle::new(18.0, 650.0).lh(24.0).tracking(-0.45);
pub(crate) const TITLE: TextStyle = TextStyle::new(34.0, 650.0).lh(42.0).tracking(-1.45);

pub(crate) fn color(value: &str) -> Color {
    rune::color::hex(value).unwrap_or(Color::WHITE)
}

pub(crate) fn line(value: impl Into<String>, style: TextStyle, ink: &str) -> El {
    text(value.into()).font(style).color(color(ink))
}

pub(crate) fn meta(value: impl Into<String>) -> El {
    line(value, SMALL, QUIET)
}

pub(crate) fn heading(value: impl Into<String>) -> El {
    line(value, TITLE, INK).role("heading")
}

pub(crate) fn panel() -> El {
    col().w_full().radius(16.0).fill(color(PANEL))
}

pub(crate) fn dot(size: f32, ink: Color) -> El {
    el().size(size, size)
        .shrink_by(0.0)
        .radius(size / 2.0)
        .fill(ink)
}

pub(crate) fn pill(value: impl Into<String>, ink: &str, background: &str) -> El {
    row()
        .h(25.0)
        .shrink_by(0.0)
        .px(9.0)
        .radius(7.0)
        .center_y()
        .fill(color(background))
        .child(line(value, SMALL, ink))
}

pub(crate) fn interactive(node: El, selected: bool) -> El {
    node.radius(9.0)
        .fill(if selected {
            color(RAISED)
        } else {
            Color::TRANSPARENT
        })
        .hover(color(HOVER))
        .press(color(RAISED))
        .press_scale(0.97)
        .motion(motion::SNAPPY)
        .focusable(true)
        .no_focus_ring()
        .focus_fill(color(HOVER))
}

pub(crate) fn button(key: &str, label: &str, primary: bool, enabled: bool) -> El {
    let background = if primary { ACCENT } else { RAISED };
    let ink = if primary { BG } else { INK };
    let node = row()
        .key(key)
        .role("button")
        .label(label)
        .h(38.0)
        .px(13.0)
        .center()
        .shrink_by(0.0)
        .radius(9.0)
        .fill(color(background))
        .child(line(label, LABEL, ink));
    if enabled {
        node.focusable(true)
            .no_focus_ring()
            .focus_fill(color(if primary { "#D1D1D1" } else { HOVER }))
            .hover(color(if primary { "#DCDCDC" } else { HOVER }))
            .press_scale(0.96)
            .motion(motion::SNAPPY)
    } else {
        node.opacity(0.46).disabled(true)
    }
}

pub(crate) fn action(
    key: &str,
    label: &str,
    primary: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    button(key, label, primary, true).on_press(action)
}

pub(crate) fn toggle(
    key: &str,
    title: &str,
    detail: &str,
    on: bool,
    enabled: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let switch = el()
        .key(format!("{key}-track"))
        .size(40.0, 23.0)
        .shrink_by(0.0)
        .radius(12.0)
        .fill(color(if on { ACCENT } else { "#343434" }))
        .motion(motion::SNAPPY)
        .child(
            dot(17.0, color(if on { BG } else { "#BDBDBD" }))
                .key("knob")
                .absolute(if on { 20.0 } else { 3.0 }, 3.0)
                .motion(motion::SNAPPY),
        );
    let body = row()
        .key(key)
        .w_full()
        .min_h(65.0)
        .px(12.0)
        .py(8.0)
        .gap(16.0)
        .role("switch")
        .label(title)
        .checked(on)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(line(title, LABEL, INK))
                .child(meta(detail).wrap()),
        )
        .child(switch);
    if enabled {
        interactive(body, false).on_press(action)
    } else {
        body.opacity(0.52).disabled(true)
    }
}

pub(crate) fn slide_in(node: El) -> El {
    node.transition(Transition::offset(0.0, 12.0).combined(Transition::opacity()))
        .transition_motion(
            Curve::tween(0.28, Easing::EASE_OUT),
            Curve::tween(0.12, Easing::EASE_OUT),
        )
}

pub(crate) fn copy(tx: &mut Tx, value: String) {
    tx.copy_then(value, |state: &mut State, result, _| match result {
        Ok(()) => {
            state.set_notice("Copied to clipboard.".into(), false);
        }
        Err(error) => {
            state.set_notice(format!("Could not copy to clipboard. {error}"), true);
        }
    });
}
