// the launcher's look, built from the game's own menu textures (file select header/footer,
// pause menu windows, stars) so it matches the in-game menus. window is a fixed 1280x720 (16:9),
// laid out from DX's reference.

use iced::widget::image::Handle;
use iced::widget::{button, container, image, pin, row, space, stack, text, text_input};
use iced::{Background, Border, Color, Element, Font, Length, Shadow, Theme, border};
use std::sync::LazyLock;
use std::time::Instant;

pub const WIDTH: f32 = 1280.0;
pub const HEIGHT: f32 = 720.0;

// weights have to match the files or the text falls back to the system font
pub const POP: Font = Font { weight: iced::font::Weight::ExtraBold, ..Font::with_name("FOT-PopHappiness Std EB") };
pub const SKIP: Font = Font { weight: iced::font::Weight::Bold, ..Font::with_name("FOT-Skip Std B") };
pub const FONTS: [&[u8]; 2] = [include_bytes!("../assets/pop.otf"), include_bytes!("../assets/skip.otf")];

pub const BROWN: Color = rgb(0x4a, 0x35, 0x10);
pub const GOLD_TEXT: Color = rgb(0x9a, 0x6c, 0x06);
pub const TITLE: Color = rgb(0x9a, 0x72, 0x08);
pub const BAND_TEXT: Color = rgb(0x7a, 0x4f, 0x02);
pub const MUTED: Color = rgb(0x7a, 0x60, 0x30);
pub const BLUE: Color = rgb(0x0f, 0x7b, 0xb8);
pub const BLUE_HI: Color = rgb(0x1c, 0x8f, 0xcf);
pub const SKY: Color = rgb(0x1f, 0x9c, 0xdd);
pub const GOLD: Color = rgb(0xf0, 0xb5, 0x2d);
pub const RED: Color = rgb(0xc9, 0x36, 0x36);
pub const CREAM: Color = rgb(0xff, 0xf8, 0xd6);
pub const ROW_EDGE: Color = rgb(0x34, 0xbd, 0xee);
pub const PILL: Color = rgb(0x5b, 0x46, 0x26);

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

macro_rules! tex {
    ($name:ident, $file:literal) => {
        pub static $name: LazyLock<Handle> = LazyLock::new(|| Handle::from_bytes(include_bytes!(concat!("../assets/", $file)).as_slice()));
    };
}

tex!(BG, "bg.png");
tex!(HEADER, "header.png");
tex!(FOOTER, "footer.png");
tex!(STAR, "star.png");
tex!(STAR_ON, "star_on.png");
tex!(STAR_OFF, "star_off.png");
tex!(ARROW_L, "arrow.png");
tex!(ARROW_R, "arrow_right.png");
tex!(ICON_PLAY, "icon_play.png");
tex!(PAD_XBOX, "pad_xbox.png");
tex!(PAD_DUALSENSE, "pad_dualsense.png");
tex!(PANEL_HOME, "panel_home.png");
tex!(PANEL_MODS, "panel_mods.png");
tex!(PANEL_WIDE, "panel_wide.png");
tex!(PANEL_BIND, "panel_bind.png");
tex!(PANEL_PAD, "panel_pad.png");
tex!(PANEL_SETTINGS, "panel_settings.png");
tex!(PANEL_SETUP, "panel_setup.png");
tex!(PANEL_DIALOG, "panel_dialog.png");
tex!(PANEL_UPDATE, "panel_update.png");
tex!(LABEL_PLAY, "label_play.png");
tex!(LABEL_MODS, "label_mods.png");
tex!(LABEL_SETTINGS, "label_settings.png");
tex!(CURSOR, "cursor.png");
tex!(BANNER, "banner.png");

pub fn theme() -> Theme {
    Theme::custom(
        "Dreambound",
        iced::theme::Palette {
            background: CREAM,
            text: BROWN,
            primary: SKY,
            success: rgb(0x4a, 0xa5, 0x2c),
            warning: rgb(0xc4, 0x8a, 0x00),
            danger: RED,
        },
    )
}

// ---------- placement

/// a texture drawn at its size in the window
pub fn tex<'a, M: 'a>(h: &LazyLock<Handle>, w: f32, hgt: f32) -> iced::widget::Image<Handle> {
    image((**h).clone()).width(w).height(hgt).content_fit(iced::ContentFit::Fill)
}

/// put something at a fixed spot in the 1280x720 window
pub fn at<'a, M: 'a>(x: f32, y: f32, e: impl Into<Element<'a, M>>) -> Element<'a, M> {
    pin(e).x(x).y(y).into()
}

/// a box of a fixed size at a fixed spot
pub fn boxed<'a, M: 'a>(x: f32, y: f32, w: f32, h: f32, e: impl Into<Element<'a, M>>) -> Element<'a, M> {
    pin(container(e).width(w).height(h)).x(x).y(y).into()
}

// ---------- text

/// labels and titles. the line box is kept close to the font size (the default 1.3 line height is
/// taller than some of our pills and pushed the words down), and the bundled fonts' ascent/descent are set
/// so that box is centred on the capitals: centring the widget centres what you see
pub fn pop<'a>(s: impl text::IntoFragment<'a>, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(s).font(POP).size(size).line_height(text::LineHeight::Relative(1.1)).color(color)
}

pub fn skip<'a>(s: impl text::IntoFragment<'a>, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(s).font(SKIP).size(size).color(color)
}

// ---------- the screen frame: background, gold header with the Kirby badge, title pill, footer strip

pub struct Frame<'a, M> {
    pub title: &'a str,
    pub content: Element<'a, M>,
    pub right: Option<Element<'a, M>>,
}

pub fn frame<'a, M: 'a>(f: Frame<'a, M>) -> Element<'a, M> {
    // the title pill is 585x53 centred on (643.7, 72); its dots grow toward the title: (offset, diameter)
    const PILL_X: f32 = 643.7;
    const PILL_Y: f32 = 72.0;
    const DOTS: [(f32, f32); 3] = [(268.8, 14.2), (242.6, 18.0), (212.0, 22.8)];
    let mut layers: Vec<Element<'a, M>> = vec![
        tex::<M>(&BG, WIDTH, HEIGHT).into(),
        stars(),
        // header (with the badge and its shadow) and footer are baked at the scale of DX's layout reference
        tex::<M>(&HEADER, WIDTH, 240.0).into(),
        at(0.0, 624.0, tex::<M>(&FOOTER, WIDTH, 96.0)),
        boxed(PILL_X - 190.0, PILL_Y - 27.0, 380.0, 54.0, container(pop(f.title, 42.0, TITLE)).center(Length::Fill)),
    ];
    for (dx, d) in DOTS {
        layers.push(at(PILL_X - dx - d / 2.0, PILL_Y - d / 2.0, dot::<M>(d)));
        layers.push(at(PILL_X + dx - d / 2.0, PILL_Y - d / 2.0, dot::<M>(d)));
    }
    layers.push(f.content);
    if let Some(right) = f.right {
        // same right edge and top as the Quit pill in the reference
        layers.push(boxed(0.0, 655.0, 1238.0, 58.0, container(right).align_right(Length::Fill)));
    }
    container(stack(layers)).width(WIDTH).height(HEIGHT).into()
}

/// one line of controls centred on `cy`, from x to x + w
pub fn strip<'a, M: 'a>(x: f32, cy: f32, w: f32, e: impl Into<Element<'a, M>>) -> Element<'a, M> {
    boxed(x, cy - 24.0, w, 48.0, container(e).center_y(Length::Fill))
}

/// the free part of the footer strip, left of the prompt
pub fn foot<'a, M: 'a>(e: impl Into<Element<'a, M>>) -> Element<'a, M> {
    strip(30.0, 700.0, 860.0, e)
}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

// (x, y, size, speed, spin) for the background stars, which drift down and to the right,
// spinning, and wrap around like the menus in the game
const STARS: [(f32, f32, f32, f32, f32); 10] = [
    (85.3, 276.0, 59.8, 1.0, 0.9),
    (426.6, 72.0, 49.4, 0.8, -0.7),
    (739.4, 360.0, 67.6, 1.1, 0.8),
    (1166.0, 180.0, 65.0, 0.9, -1.0),
    (256.0, 564.0, 52.0, 1.2, 0.7),
    (995.4, 504.0, 57.2, 0.85, -0.8),
    (611.5, 624.0, 44.2, 1.0, 1.1),
    (1251.4, 648.0, 49.4, 1.15, -0.9),
    (881.6, 36.0, 39.0, 0.95, 1.0),
    (142.2, 36.0, 46.8, 1.05, -1.1),
];

fn stars<'a, M: 'a>() -> Element<'a, M> {
    let t = START.elapsed().as_secs_f32();
    let margin = 70.0;
    let (span_x, span_y) = (WIDTH + margin * 2.0, HEIGHT + margin * 2.0);
    let layers: Vec<Element<'a, M>> = STARS
        .iter()
        .map(|&(x0, y0, size, speed, spin)| {
            let x = (x0 + 32.0 * speed * t).rem_euclid(span_x) - margin;
            let y = (y0 + 40.0 * speed * t).rem_euclid(span_y) - margin;
            at(x, y, tex::<M>(&STAR, size, size).rotation(iced::Radians(spin * t)).opacity(0.7_f32))
        })
        .collect();
    container(stack(layers)).width(WIDTH).height(HEIGHT).clip(true).into()
}

fn dot<'a, M: 'a>(d: f32) -> Element<'a, M> {
    container(space())
        .width(d)
        .height(d)
        .style(move |_: &Theme| container::Style::default().background(rgb(0xe3, 0xa5, 0x1d)).border(border::rounded(d / 2.0)))
        .into()
}

/// the window texture with its title written in the gold band
pub fn window<'a, M: 'a>(panel: &LazyLock<Handle>, x: f32, y: f32, w: f32, h: f32, title: Element<'a, M>) -> Element<'a, M> {
    stack![
        at(x, y, tex::<M>(panel, w, h)),
        // the gold band runs from 10 to 65 px down the texture
        boxed(x, y + 10.0, w, 55.0, container(title).center(Length::Fill)),
    ]
    .into()
}

/// where content goes inside a window made by `window`
pub fn inside<'a, M: 'a>(x: f32, y: f32, w: f32, h: f32, e: impl Into<Element<'a, M>>) -> Element<'a, M> {
    boxed(x + 38.0, y + 80.0, w - 76.0, h - 106.0, e)
}

// ---------- buttons

fn prompt(_: &Theme, status: button::Status) -> button::Style {
    // half see-through black over the footer's checker, white edge
    let a = match status {
        button::Status::Hovered | button::Status::Pressed => 0.72,
        button::Status::Disabled => 0.25,
        button::Status::Active => 0.5,
    };
    button::Style {
        background: Some(Color { a, ..rgb(0x05, 0x03, 0x00) }.into()),
        text_color: Color::WHITE,
        border: Border { color: Color::WHITE, width: 5.0, radius: 29.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// footer prompt with a button number, like the game's "1 Back"
pub fn pill<'a, M: Clone + 'a>(num: &'a str, label: &'a str, msg: Option<M>) -> button::Button<'a, M> {
    let n = container(pop(num, 24.0, PILL)).center(36).style(|_: &Theme| {
        container::Style::default()
            .background(rgb(0xf6, 0xf6, 0xf6))
            .border(Border { color: rgb(0xc8, 0xc8, 0xc8), width: 2.0, radius: 18.0.into() })
    });
    button(container(row![n, pop(label, 34.0, Color::WHITE)].spacing(16).align_y(iced::Center)).center_y(Length::Fill))
        .padding(iced::Padding { top: 0.0, bottom: 0.0, left: 12.0, right: 28.0 })
        .height(58)
        .on_press_maybe(msg)
        .style(prompt)
}

/// the label-only footer prompt (Quit), 242x58
pub fn plain_pill<'a, M: Clone + 'a>(label: &'a str, msg: Option<M>) -> button::Button<'a, M> {
    button(container(pop(label, 36.5, Color::WHITE)).center(Length::Fill)).width(242).height(58).padding(0).on_press_maybe(msg).style(prompt)
}

/// a Home row: white to pale blue with a sky blue edge and an outlined label
pub fn row_pill<'a, M: Clone + 'a>(label: &LazyLock<Handle>, size: (f32, f32), w: f32, h: f32, msg: Option<M>) -> button::Button<'a, M> {
    let on = msg.is_some();
    let words = tex::<M>(label, size.0, size.1).opacity(if on { 1.0_f32 } else { 0.45 });
    button(container(words).center(Length::Fill)).width(w).height(h).padding(0).on_press_maybe(msg).style(move |_, status| {
        let low = if matches!(status, button::Status::Pressed) { rgb(0xb4, 0xe2, 0xfa) } else { rgb(0xd7, 0xef, 0xff) };
        let fill = iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI)).add_stop(0.0, rgb(0xfe, 0xff, 0xff)).add_stop(1.0, low);
        button::Style {
            background: Some(Background::Gradient(fill.into())),
            text_color: ROW_EDGE,
            border: Border { color: ROW_EDGE, width: 7.0, radius: (h / 2.0).into() },
            shadow: Shadow::default(),
            snap: true,
        }
    })
}

/// the grey line above the Home rows ("Game started.")
pub fn status_pill<'a, M: 'a>(words: &'a str) -> Element<'a, M> {
    // errors can be long: smaller, and up to two lines
    let size = if words.chars().count() <= 32 { 24.0 } else { 14.0 };
    container(pop(words, size, Color::WHITE).align_x(iced::Center))
        .center(Length::Fill)
        .padding([0, 20])
        .clip(true)
        .style(|_: &Theme| container::Style::default().background(rgb(0x4d, 0x4d, 0x4d)).border(border::rounded(20)))
        .into()
}

#[derive(Clone, Copy)]
pub enum Tone {
    Blue,
    Gold,
    Red,
    Ghost,
}

/// small round buttons used inside windows
pub fn small<'a, M: Clone + 'a>(label: impl text::IntoFragment<'a>, tone: Tone, msg: Option<M>) -> button::Button<'a, M> {
    let fg = match tone {
        Tone::Gold | Tone::Ghost => rgb(0x5a, 0x3a, 0x00),
        _ => Color::WHITE,
    };
    button(pop(label, 15.0, fg)).padding([6, 14]).on_press_maybe(msg).style(move |_, status| {
        let (base, hover) = match tone {
            Tone::Blue => (BLUE, BLUE_HI),
            Tone::Gold => (GOLD, rgb(0xf7, 0xc6, 0x4a)),
            Tone::Red => (RED, rgb(0xdb, 0x4a, 0x4a)),
            Tone::Ghost => (Color::TRANSPARENT, Color::from_rgba8(0xf2, 0xb3, 0x16, 0.25)),
        };
        let ghost = matches!(tone, Tone::Ghost);
        let mut s = solid(base, hover, Color::WHITE, 15.0, if ghost { 0.0 } else { 2.0 }, status);
        s.text_color = fg;
        s
    })
}

pub fn solid(base: Color, hover: Color, edge: Color, radius: f32, edge_w: f32, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => hover,
        button::Status::Disabled => Color { a: 0.45, ..base },
        button::Status::Active => base,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: Color::WHITE,
        border: Border { color: edge, width: edge_w, radius: radius.into() },
        // no drop shadow: the software renderer paints it again every frame until it's solid, and the
        // lip under the button makes its label look too high
        shadow: Shadow::default(),
        snap: true,
    }
}

/// a button with no chrome, for clickable pictures
pub fn clear(_: &Theme, _: button::Status) -> button::Style {
    button::Style { background: None, text_color: BROWN, border: Border::default(), shadow: Shadow::default(), snap: true }
}

/// a blue list pill (mods, controllers); `selected` gets the gold edge
pub fn list_pill(selected: bool, dim: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let (base, hover) = if dim { (rgb(0x6e, 0x8e, 0xa8), rgb(0x80, 0xa0, 0xba)) } else { (rgb(0x16, 0x8c, 0xcf), rgb(0x2a, 0x9e, 0xdc)) };
        solid(base, hover, if selected { rgb(0xf2, 0xb3, 0x16) } else { Color::WHITE }, 22.0, 3.0, status)
    }
}

/// gold or silver star, the game's clear mark, used as an on/off switch
pub fn star<'a, M: 'a>(on: bool, size: f32) -> iced::widget::Image<Handle> {
    tex::<M>(if on { &STAR_ON } else { &STAR_OFF }, size, size)
}

/// a round chip showing a controller button
pub fn chip<'a, M: 'a>(label: String, color: Color) -> Element<'a, M> {
    container(pop(label, 15.0, Color::WHITE))
        .padding([6, 11])
        .style(move |_: &Theme| {
            container::Style::default()
                .background(color)
                .border(Border { color: Color::WHITE, width: 2.0, radius: 14.0.into() })
        })
        .into()
}

pub fn field(_: &Theme, status: text_input::Status) -> text_input::Style {
    let edge = match status {
        text_input::Status::Focused { .. } => SKY,
        _ => rgb(0xf2, 0xc9, 0x4c),
    };
    text_input::Style {
        background: Background::Color(Color::WHITE),
        border: Border { color: edge, width: 2.0, radius: 14.0.into() },
        icon: MUTED,
        placeholder: rgb(0xa8, 0x94, 0x68),
        value: BROWN,
        selection: Color::from_rgba8(0x1f, 0x9c, 0xdd, 0.35),
    }
}

/// soft note box inside a window
pub fn note(_: &Theme) -> container::Style {
    container::Style::default()
        .background(rgb(0xff, 0xf3, 0xc4))
        .border(Border { color: rgb(0xf2, 0xc9, 0x4c), width: 2.0, radius: 12.0.into() })
}

pub fn white_box(_: &Theme) -> container::Style {
    container::Style::default()
        .background(Color::WHITE)
        .border(Border { color: rgb(0xf2, 0xc9, 0x4c), width: 2.0, radius: 14.0.into() })
}

pub fn progress(_: &Theme) -> iced::widget::progress_bar::Style {
    iced::widget::progress_bar::Style {
        background: Background::Color(Color::WHITE),
        bar: Background::Color(GOLD),
        border: Border { color: rgb(0xd9, 0x9a, 0x12), width: 2.0, radius: 6.0.into() },
    }
}
