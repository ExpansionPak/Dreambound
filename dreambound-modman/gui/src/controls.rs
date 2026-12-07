use crate::gamepad::{self, Device};
use iced::widget::{button, column, container, row, rule, scrollable, space, text};
use iced::{Center, Color, Element, Fill, Theme};
use modman_core::pad::{self, NATIVE_INVALID, PAD_L, PAD_R, Profile, profile_path};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const ROWS: &[(&str, u32)] = &[
    ("Jump (2)", pad::PAD_A),
    ("Attack (1)", pad::PAD_B),
    ("Shake", pad::PAD_X),
    ("Minus", pad::PAD_Y),
    ("A", PAD_L),
    ("A, 2nd button", PAD_R),
    ("Pause (+)", pad::PAD_START),
    ("Up", pad::PAD_UP),
    ("Down", pad::PAD_DOWN),
    ("Left", pad::PAD_LEFT),
    ("Right", pad::PAD_RIGHT),
];

const FLASH: Duration = Duration::from_millis(450);

#[derive(Debug, Clone)]
pub enum Msg {
    Pad(gamepad::Event),
    Select(u32),
    Capture(u32),
    Cancel,
    Reset,
}

pub struct Controls {
    user_data: PathBuf,
    devices: Vec<Device>,
    selected: Option<u32>,
    profile: Option<Profile>,
    capture: Option<u32>,
    capture_at: Instant,
    flash: Option<(u32, Instant)>,
    status: String,
    failed: Option<String>,
    reselect: Option<(String, u16, u16)>,
}

impl Controls {
    pub fn new(user_data: PathBuf) -> Self {
        Self {
            user_data,
            devices: Vec::new(),
            selected: None,
            profile: None,
            capture: None,
            capture_at: Instant::now(),
            flash: None,
            status: String::new(),
            failed: None,
            reselect: None,
        }
    }

    pub fn set_user_data(&mut self, user_data: PathBuf) {
        self.user_data = user_data;
        self.load();
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.capture.is_some() || self.flash.is_some_and(|(_, t)| now.duration_since(t) < FLASH)
    }

    fn device(&self) -> Option<&Device> {
        self.selected.and_then(|id| self.devices.iter().find(|d| d.id == id))
    }

    fn path(&self) -> Option<PathBuf> {
        self.device().map(|d| profile_path(&self.user_data, &d.name, d.vid, d.pid))
    }

    fn load(&mut self) {
        self.capture = None;
        self.profile = None;
        let Some(d) = self.device().cloned() else { return };
        let path = profile_path(&self.user_data, &d.name, d.vid, d.pid);
        self.profile = if path.is_file() {
            match Profile::load(&path) {
                Ok(p) => Some(p),
                Err(e) => {
                    self.status = format!("Can't edit this controller here ({e}).");
                    None
                }
            }
        } else {
            Some(Profile::new(d.kind))
        };
    }

    fn save(&mut self) {
        let (Some(p), Some(path)) = (self.profile.as_ref(), self.path()) else { return };
        self.status = match p.save(&path) {
            Ok(()) => "Saved.".into(),
            Err(e) => format!("Couldn't save: {e:#}"),
        };
    }

    pub fn update(&mut self, msg: Msg, now: Instant) {
        match msg {
            Msg::Pad(gamepad::Event::Started) => {
                self.reselect = self.device().map(|d| (d.name.clone(), d.vid, d.pid)).or(self.reselect.take());
                self.devices.clear();
                self.selected = None;
                self.capture = None;
            }
            Msg::Pad(gamepad::Event::Added(d)) => {
                let id = d.id;
                let wanted = self.reselect.as_ref().is_some_and(|(n, v, p)| *n == d.name && *v == d.vid && *p == d.pid);
                self.devices.retain(|x| x.id != id);
                self.devices.push(d);
                if wanted {
                    self.reselect = None;
                    self.selected = Some(id);
                    self.load();
                } else if self.selected.is_none() {
                    self.selected = Some(id);
                    self.load();
                }
            }
            Msg::Pad(gamepad::Event::Removed(id)) => {
                self.devices.retain(|x| x.id != id);
                if self.selected == Some(id) {
                    self.selected = self.devices.first().map(|d| d.id);
                    self.load();
                }
            }
            Msg::Pad(gamepad::Event::Failed(e)) => self.failed = Some(e),
            Msg::Pad(gamepad::Event::Button(id, native)) => {
                if self.selected != Some(id) {
                    return;
                }
                let Some(p) = self.profile.as_mut() else { return };
                match self.capture.take() {
                    Some(target) => {
                        let old = p.native(target);
                        if let Some(&(_, other)) = ROWS.iter().find(|(_, pb)| *pb != target && p.native(*pb) == native) {
                            p.set(other, old);
                        }
                        p.set(target, native);
                        self.flash = Some((target, now));
                        self.save();
                    }
                    None => {
                        if let Some(&(_, pb)) = ROWS.iter().find(|(_, pb)| p.native(*pb) == native) {
                            self.flash = Some((pb, now));
                        }
                    }
                }
            }
            Msg::Select(id) => {
                self.selected = Some(id);
                self.status.clear();
                self.load();
            }
            Msg::Capture(target) => {
                self.capture = Some(target);
                self.capture_at = now;
                self.status.clear();
            }
            Msg::Cancel => self.capture = None,
            Msg::Reset => {
                if let Some(d) = self.device() {
                    self.profile = Some(Profile::new(d.kind));
                    self.capture = None;
                    self.save();
                }
            }
        }
    }

    pub fn view(&self, now: Instant) -> Element<'_, crate::Message> {
        if let Some(e) = &self.failed {
            return text(format!("Controller support didn't start: {e}")).style(text::danger).into();
        }
        if self.devices.is_empty() {
            return column![
                text("No controller connected.").size(18),
                text("Plug one in or turn it on and it'll show up here.").style(text::secondary),
            ]
            .spacing(6)
            .into();
        }

        let mut list = column![].spacing(2);
        for d in &self.devices {
            let style: fn(&Theme, button::Status) -> button::Style =
                if self.selected == Some(d.id) { button::primary } else { button::text };
            list = list.push(
                button(text(d.name.as_str())).width(Fill).style(style).on_press(crate::Message::Controls(Msg::Select(d.id))),
            );
        }

        let right: Element<'_, crate::Message> = match (self.device(), self.profile.as_ref()) {
            (Some(d), Some(p)) => {
                let mut rows = column![].spacing(4);
                for &(label, pb) in ROWS {
                    let native = p.native(pb);
                    let bound = match (pb, native) {
                        (PAD_L, NATIVE_INVALID) => "Left trigger".to_string(),
                        (PAD_R, NATIVE_INVALID) => "Right trigger".to_string(),
                        _ => gamepad::button_name(native, &d.face),
                    };
                    let waiting = self.capture == Some(pb);
                    let value: Element<'_, crate::Message> = if waiting {
                        let t = now.duration_since(self.capture_at).as_secs_f32();
                        let a = 0.55 + 0.45 * (t * 4.0).sin().abs();
                        text("Press a button").color(Color { a, ..Color::from_rgb(0.35, 0.55, 1.0) }).into()
                    } else {
                        text(bound).into()
                    };
                    let action = if waiting {
                        button("Cancel").style(button::secondary).on_press(crate::Message::Controls(Msg::Cancel))
                    } else {
                        button("Change").style(button::secondary).on_press(crate::Message::Controls(Msg::Capture(pb)))
                    };
                    let glow = self
                        .flash
                        .filter(|(f, _)| *f == pb)
                        .map(|(_, at)| 1.0 - (now.duration_since(at).as_secs_f32() / FLASH.as_secs_f32()).min(1.0))
                        .unwrap_or(0.0);
                    rows = rows.push(
                        container(
                            row![text(label).width(150), container(value).width(Fill), action]
                                .spacing(12)
                                .align_y(Center),
                        )
                        .padding([4, 8])
                        .style(move |theme: &Theme| {
                            let mut c = theme.extended_palette().primary.weak.color;
                            c.a = glow * 0.6;
                            container::Style::default().background(c).border(iced::border::rounded(6))
                        }),
                    );
                }
                column![
                    text(d.name.as_str()).size(20),
                    text(format!("{:04X}:{:04X}", d.vid, d.pid)).size(12).style(text::secondary),
                    space().height(6),
                    scrollable(rows).height(Fill),
                    row![
                        text("Changes are saved right away and apply the next time the game starts.").size(13).style(text::secondary),
                        space::horizontal(),
                        button("Reset to default").style(button::danger).on_press(crate::Message::Controls(Msg::Reset)),
                    ]
                    .spacing(8)
                    .align_y(Center),
                    text(self.status.as_str()).size(13).style(text::secondary),
                ]
                .spacing(6)
                .into()
            }
            _ => text(self.status.as_str()).style(text::secondary).into(),
        };

        row![container(scrollable(list)).width(240), rule::vertical(1), container(right).width(Fill).padding([0, 12])]
            .height(Fill)
            .into()
    }
}
