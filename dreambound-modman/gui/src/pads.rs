// the controller picture on the Controls screen, drawn from separate sprites (assets/pads) so its
// sticks move and its buttons light up with the real one. sprite spots are in each picture's own units

use crate::gamepad::{Device, State};
use crate::skin::{self, at, boxed, pop};
use iced::widget::image::Handle;
use iced::widget::{column, container, space, stack};
use iced::{Center, Color, Element, Fill, Theme, border};
use std::sync::LazyLock;

struct Sprite {
    img: LazyLock<Handle>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

macro_rules! sprite {
    ($file:literal, $x:literal, $y:literal, $w:literal, $h:literal) => {
        Sprite {
            img: LazyLock::new(|| Handle::from_bytes(include_bytes!(concat!("../assets/pads/", $file, ".png")).as_slice())),
            x: $x,
            y: $y,
            w: $w,
            h: $h,
        }
    };
}

/// a stick's cap at rest and clicked in
struct Stick {
    up: Sprite,
    down: Sprite,
}

struct Pad {
    size: (f32, f32),
    /// how big it's drawn in the frame
    scale: f32,
    base: Sprite,
    sticks: [Stick; 2],
    /// how far a cap slides at full tilt
    travel: f32,
    triggers: [&'static str; 2],
    /// overlay for each pressed button, by SDL button number
    buttons: &'static [(u32, Sprite)],
}

static XBOX_BUTTONS: [(u32, Sprite); 13] = [
    (0, sprite!("xbox/a", 180.0, 59.0, 19.0, 19.0)),
    (1, sprite!("xbox/b", 196.0, 44.0, 19.0, 19.0)),
    (2, sprite!("xbox/x", 163.0, 43.0, 20.0, 19.0)),
    (3, sprite!("xbox/y", 180.0, 27.0, 19.0, 19.0)),
    (4, sprite!("xbox/view", 103.0, 45.0, 15.0, 14.0)),
    (6, sprite!("xbox/menu", 138.0, 45.0, 14.0, 14.0)),
    (9, sprite!("xbox/lb", 51.0, 11.0, 38.0, 13.0)),
    (10, sprite!("xbox/rb", 167.0, 11.0, 38.0, 13.0)),
    (11, sprite!("xbox/up", 89.0, 74.0, 13.0, 11.0)),
    (12, sprite!("xbox/down", 89.0, 97.0, 13.0, 10.0)),
    (13, sprite!("xbox/left", 80.0, 84.0, 10.0, 13.0)),
    (14, sprite!("xbox/right", 102.0, 84.0, 10.0, 13.0)),
    (15, sprite!("xbox/share", 119.0, 59.0, 17.0, 12.0)),
];

static XBOX: Pad = Pad {
    size: (256.0, 180.0),
    scale: 1.24,
    base: sprite!("xbox/base", 0.0, 0.0, 256.0, 180.0),
    sticks: [
        Stick { up: sprite!("xbox/stick_l", 51.0, 38.0, 29.0, 29.0), down: sprite!("xbox/stick_l_on", 51.0, 38.0, 29.0, 29.0) },
        Stick { up: sprite!("xbox/stick_r", 144.0, 73.0, 31.0, 30.0), down: sprite!("xbox/stick_r_on", 144.0, 73.0, 31.0, 30.0) },
    ],
    travel: 8.6,
    triggers: ["LT", "RT"],
    buttons: &XBOX_BUTTONS,
};

static DUALSENSE_BUTTONS: [(u32, Sprite); 15] = [
    (0, sprite!("dualsense/cross", 200.0, 65.0, 20.0, 20.0)),
    (1, sprite!("dualsense/circle", 215.0, 45.0, 25.0, 25.0)),
    (2, sprite!("dualsense/square", 180.0, 45.0, 20.0, 25.0)),
    (3, sprite!("dualsense/triangle", 200.0, 25.0, 20.0, 25.0)),
    (4, sprite!("dualsense/create", 65.0, 20.0, 15.0, 20.0)),
    (5, sprite!("dualsense/home", 125.0, 80.0, 15.0, 15.0)),
    (6, sprite!("dualsense/options", 185.0, 20.0, 10.0, 20.0)),
    (9, sprite!("dualsense/l1", 30.0, 0.0, 45.0, 25.0)),
    (10, sprite!("dualsense/r1", 185.0, 0.0, 50.0, 25.0)),
    (11, sprite!("dualsense/up", 45.0, 30.0, 20.0, 25.0)),
    (12, sprite!("dualsense/down", 45.0, 55.0, 20.0, 25.0)),
    (13, sprite!("dualsense/left", 30.0, 45.0, 25.0, 20.0)),
    (14, sprite!("dualsense/right", 55.0, 45.0, 25.0, 20.0)),
    (15, sprite!("dualsense/mute", 120.0, 100.0, 20.0, 10.0)),
    (20, sprite!("dualsense/touchpad", 80.0, 5.0, 105.0, 60.0)),
];

static DUALSENSE: Pad = Pad {
    size: (264.0, 180.0),
    scale: 1.2,
    base: sprite!("dualsense/base", 0.0, 0.0, 264.0, 180.0),
    sticks: [
        Stick { up: sprite!("dualsense/stick_l", 75.0, 75.0, 35.0, 35.0), down: sprite!("dualsense/stick_l_on", 75.0, 75.0, 35.0, 35.0) },
        Stick { up: sprite!("dualsense/stick_r", 155.0, 75.0, 35.0, 35.0), down: sprite!("dualsense/stick_r_on", 155.0, 75.0, 35.0, 35.0) },
    ],
    travel: 7.0,
    triggers: ["L2", "R2"],
    buttons: &DUALSENSE_BUTTONS,
};

fn pad_for(d: &Device) -> &'static Pad {
    match crate::controls::family(d) {
        crate::controls::Family::PlayStation => &DUALSENSE,
        crate::controls::Family::Xbox => &XBOX,
    }
}

/// the picture for `d` as `state` has it right now, centred in a w x h box
pub fn view<'a, M: 'a>(d: &Device, state: &State, w: f32, h: f32) -> Element<'a, M> {
    let pad = pad_for(d);
    let k = pad.scale;
    let draw = |s: &Sprite, dx: f32, dy: f32| -> Element<'a, M> { at((s.x + dx) * k, (s.y + dy) * k, skin::tex::<M>(&s.img, s.w * k, s.h * k)) };
    let mut layers = vec![draw(&pad.base, 0.0, 0.0)];
    for (native, s) in pad.buttons {
        if state.held(*native) {
            layers.push(draw(s, 0.0, 0.0));
        }
    }
    for (i, stick) in pad.sticks.iter().enumerate() {
        let (x, y) = state.stick(i);
        let cap = if state.held(7 + i as u32) { &stick.down } else { &stick.up };
        layers.push(draw(cap, x * pad.travel, y * pad.travel));
    }
    let (pw, ph) = (pad.size.0 * k, pad.size.1 * k);
    let mut all: Vec<Element<'a, M>> = vec![boxed((w - pw) / 2.0, (h - ph) / 2.0, pw, ph, stack(layers))];
    // the triggers can't be seen from the front, so they're meters in the top corners
    for (i, name) in pad.triggers.into_iter().enumerate() {
        let x = if i == 0 { 22.0 } else { w - 22.0 - METER.0 - 8.0 };
        all.push(at(x, 24.0, meter(name, state.trigger(i))));
    }
    container(stack(all)).width(w).height(h).into()
}

const METER: (f32, f32) = (20.0, 64.0);

fn meter<'a, M: 'a>(name: &'static str, pull: f32) -> Element<'a, M> {
    let (w, h) = METER;
    let fill = container(space()).width(w - 6.0).height((h - 6.0) * pull).style(|_: &Theme| {
        container::Style::default().background(skin::ROW_EDGE).border(border::rounded(7))
    });
    let tube = container(fill).width(w).height(h).padding(3).align_y(iced::Bottom).style(|_: &Theme| {
        container::Style::default().background(Color::WHITE).border(iced::Border {
            color: Color::from_rgb8(0x7b, 0x7b, 0x7b),
            width: 2.0,
            radius: 10.0.into(),
        })
    });
    let label = container(pop(name, 14.0, skin::BROWN)).center_x(Fill);
    container(column![tube, label].spacing(4).align_x(Center)).width(w + 8.0).into()
}
