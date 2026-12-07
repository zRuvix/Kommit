use std::sync::LazyLock;

use kommit_core::Avatar;
use rune::{Beat, El, LoopSpec, Pixels, Sequence, el};

use crate::theme::{AMBER, BG, BLUE, MINT, color};

const LIME: &str = "#BFFF00";
const ORANGE: &str = "#FF6900";
const PINK: &str = "#FF4598";

pub(crate) const COLORS: [(&str, &str); 6] = [
    ("Lime", LIME),
    ("Cyan", BLUE),
    ("Orange", ORANGE),
    ("Green", MINT),
    ("Pink", PINK),
    ("Yellow", AMBER),
];

pub(crate) const SHAPES: [(&str, &str); 6] = [
    ("Ripple", "circle"),
    ("Drift", "pebble"),
    ("Puff", "squircle"),
    ("Wisp", "ghost"),
    ("Drop", "droplet"),
    ("Bloom", "gem"),
];

static SHELLS: LazyLock<[Pixels; SHAPES.len()]> = LazyLock::new(|| {
    [
        include_bytes!(concat!(env!("OUT_DIR"), "/blob-circle.png")).as_slice(),
        include_bytes!(concat!(env!("OUT_DIR"), "/blob-pebble.png")).as_slice(),
        include_bytes!(concat!(env!("OUT_DIR"), "/blob-squircle.png")).as_slice(),
        include_bytes!(concat!(env!("OUT_DIR"), "/blob-ghost.png")).as_slice(),
        include_bytes!(concat!(env!("OUT_DIR"), "/blob-droplet.png")).as_slice(),
        include_bytes!(concat!(env!("OUT_DIR"), "/blob-gem.png")).as_slice(),
    ]
    .map(|bytes| {
        let png = rune::image::png_rgba8(bytes).expect("valid generated avatar mask");
        let (width, height) = png.dimensions();
        Pixels::from_rgba(width, height, png.into_raw())
    })
});

pub(crate) fn new_look(index: usize) -> Avatar {
    Avatar {
        shape: SHAPES[index % SHAPES.len()].1.into(),
        color: COLORS[index % COLORS.len()].1.into(),
    }
}

pub(crate) fn modern_look(mut look: Avatar) -> Avatar {
    let replacement = match look.color.to_ascii_uppercase().as_str() {
        "#B8E07A" | "#D8F680" => Some(LIME),
        "#A9A1F5" | "#8EC5FF" | "#9AD7E8" | "#90CEFF" => Some(BLUE),
        "#F7A88B" | "#FF926E" => Some(ORANGE),
        "#7FD8BE" | "#86E9A9" => Some(MINT),
        "#F49AC1" | "#D4B3FF" | "#F8A6CE" => Some(PINK),
        "#F5C451" | "#FFB86B" | "#FFC478" => Some(AMBER),
        _ => None,
    };
    if let Some(color) = replacement {
        look.color = color.into();
    }
    look.shape = match look.shape.as_str() {
        "cat" | "bear" | "bunny" | "cloud" => "ghost",
        "flower" | "clover" | "star" | "heart" => "gem",
        "amoeba" | "leaf" => "pebble",
        _ => return look,
    }
    .into();
    look
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Face {
    Ready,
    Working,
    Paused,
    Failed,
}

pub(crate) fn avatar(look: &Avatar, size: f32, face: Face, animate: bool) -> El {
    let shape = SHAPES
        .iter()
        .position(|&(_, key)| look.shape == key)
        .unwrap_or_default();
    let shell = el()
        .size(size, size)
        .pixels(&SHELLS[shape])
        .pixels_tint(color(&look.color));
    let (left_eye, right_eye, mouth_width, mouth_height) = match face {
        Face::Ready => (0.14, 0.16, 0.14, 0.065),
        Face::Working => (0.12, 0.12, 0.11, 0.046),
        Face::Paused => (0.037, 0.037, 0.073, 0.057),
        Face::Failed => (0.16, 0.13, 0.09, 0.105),
    };
    let eye = |key, x, height| {
        let mut node = el()
            .key(key)
            .size(size * 0.082, size * height)
            .radius(size * 0.05)
            .fill(color(BG))
            .absolute(size * x, size * (0.50 - height / 2.0));
        if animate && face == Face::Ready {
            node = node.looping(LoopSpec::sequence(Sequence::new(BLINK).release()));
        }
        node
    };
    let mouth = el()
        .size(size * mouth_width, size * mouth_height)
        .absolute(size * (0.5 - mouth_width / 2.0), size * 0.62)
        .corners(if face == Face::Ready {
            [size * 0.012, size * 0.012, size * 0.07, size * 0.07]
        } else {
            [size * 0.05; 4]
        })
        .fill(color(BG));
    let mut expression = el()
        .key("blob-expression")
        .size(size, size)
        .absolute(0.0, 0.0)
        .child(eye("left-eye", 0.33, left_eye))
        .child(eye("right-eye", 0.59, right_eye))
        .child(mouth);
    let mut body = el().key("blob-body").size(size, size).center();
    if animate && face == Face::Working {
        expression = expression.looping(LoopSpec::sequence(Sequence::new(SCAN).repeating()));
        body = body
            .origin(0.5, 0.82)
            .looping(LoopSpec::sequence(Sequence::new(WORK).repeating()));
    }
    el().size(size, size)
        .shrink_by(0.0)
        .center()
        .child(body.child(shell).child(expression))
}

pub(crate) fn preview(look: &Avatar, face: Face) -> El {
    avatar(look, 111.0, face, true)
        .key(format!("preview-{}-{}", look.shape, look.color))
        .origin(0.5, 0.82)
        .looping(LoopSpec::sequence(Sequence::new(POP).release()))
}

const BLINK: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(0.78),
    Beat::new(0.85).scale(0.26),
    Beat::new(0.97),
];

const POP: &[Beat] = &[
    Beat::new(0.0).scale(0.80).translate(0.0, 5.0),
    Beat::new(0.16).scale(1.075).translate(0.0, -3.0),
    Beat::new(0.29).scale(0.97),
    Beat::new(0.45),
];

const WORK: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(0.23).scale(0.92),
    Beat::new(0.52).scale(1.05).translate(0.0, -4.0),
    Beat::new(0.83),
    Beat::new(1.02).scale(0.97),
    Beat::new(1.24),
    Beat::new(2.70),
];

const SCAN: &[Beat] = &[
    Beat::new(0.0),
    Beat::new(0.60).translate(2.0, -1.0),
    Beat::new(1.16).translate(2.0, -1.0),
    Beat::new(1.68).translate(-2.0, 0.0),
    Beat::new(2.20).translate(-2.0, 0.0),
    Beat::new(2.70),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_palettes_upgrade_but_custom_colors_keep_their_exact_value() {
        let old = Avatar {
            shape: "clover".into(),
            color: "#f7a88b".into(),
        };
        assert_eq!(
            modern_look(old),
            Avatar {
                shape: "gem".into(),
                color: ORANGE.into()
            }
        );

        let custom = Avatar {
            shape: "droplet".into(),
            color: "#cf2013".into(),
        };
        assert_eq!(modern_look(custom.clone()), custom);
    }
}
