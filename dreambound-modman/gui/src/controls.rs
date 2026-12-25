use crate::gamepad::{self, Device, State};
use crate::pads;
use crate::skin::{self, Tone, at, boxed, pop, skip};
use iced::widget::{button, column, container, row, rule, scrollable, space, stack};
use iced::{Center, Color, Element, Fill, Theme};
use modman_core::install::Install;
use modman_core::pad::{self, LEFT_TRIGGER, PAD_L, PAD_R, Profile, RIGHT_TRIGGER, profile_path};
use std::collections::HashMap;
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
    Clear,
}

pub struct Controls {
    install: Install,
    devices: Vec<Device>,
    live: HashMap<u32, State>,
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
    pub fn new(install: Install) -> Self {
        Self {
            install,
            devices: Vec::new(),
            live: HashMap::new(),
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

    pub fn set_install(&mut self, install: Install) {
        self.install = install;
        self.load();
    }

    fn device(&self) -> Option<&Device> {
        self.selected.and_then(|id| self.devices.iter().find(|d| d.id == id))
    }

    fn path(&self) -> Option<PathBuf> {
        self.device().map(|d| profile_path(&self.install.user_data(), &d.name, d.vid, d.pid))
    }

    fn load(&mut self) {
        self.capture = None;
        self.profile = None;
        let Some(d) = self.device().cloned() else { return };
        let path = profile_path(&self.install.user_data(), &d.name, d.vid, d.pid);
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

    fn bind(&mut self, native: u32, now: Instant) {
        let (Some(p), Some(target)) = (self.profile.as_mut(), self.capture.take()) else { return };
        p.bind(target, native);
        self.flash = Some((target, now));
        self.save();
    }

    pub fn update(&mut self, msg: Msg, now: Instant) {
        match msg {
            Msg::Pad(gamepad::Event::Started) => {
                self.reselect = self.device().map(|d| (d.name.clone(), d.vid, d.pid)).or(self.reselect.take());
                self.devices.clear();
                self.live.clear();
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
                self.live.remove(&id);
                if self.selected == Some(id) {
                    self.selected = self.devices.first().map(|d| d.id);
                    self.load();
                }
            }
            Msg::Pad(gamepad::Event::State(id, state)) => {
                let before = self.live.insert(id, state).unwrap_or_default();
                if self.selected == Some(id) && self.capture.is_some() {
                    // has to be pulled after Change, a held one doesn't count
                    if let Some(t) = [LEFT_TRIGGER, RIGHT_TRIGGER].into_iter().find(|&t| state.held(t) && !before.held(t)) {
                        self.bind(t, now);
                    }
                }
            }
            Msg::Pad(gamepad::Event::Failed(e)) => self.failed = Some(e),
            Msg::Pad(gamepad::Event::Button(id, native)) => {
                if self.selected != Some(id) {
                    return;
                }
                match self.capture {
                    Some(_) => self.bind(native, now),
                    None => {
                        let Some(p) = self.profile.as_ref() else { return };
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
            Msg::Clear => {
                let Some(d) = self.device() else { return };
                let fresh = Profile::new(d.kind);
                self.capture = None;
                if let Err(e) = self.install.drop_controller_mappings() {
                    self.status = format!("Couldn't clear: {e:#}");
                    return;
                }
                self.profile.get_or_insert(fresh).clear();
                self.save();
                if self.status == "Saved." {
                    self.status = "Cleared. Press Change on each one to map it.".into();
                }
            }
        }
    }

    pub fn view(&self, now: Instant) -> Element<'_, crate::Message> {
        let notice = |title: &'static str, line: String, note: Option<&'static str>, red: bool| -> Element<'_, crate::Message> {
            stack![
                skin::window(&skin::PANEL_SETUP, 300.0, 200.0, 680.0, 372.0, pop(title, 24.0, skin::BAND_TEXT).into()),
                skin::inside(
                    300.0,
                    200.0,
                    680.0,
                    372.0,
                    container(
                        column![
                            skin::tex::<crate::Message>(&skin::PAD_XBOX, 230.0, 150.0).content_fit(iced::ContentFit::Contain).opacity(0.55_f32),
                            skip(line, 17.0, if red { skin::RED } else { skin::BROWN }).align_x(Center),
                        ]
                        .push(note.map(|n| skip(n, 15.0, skin::GOLD_TEXT).align_x(Center)))
                        .spacing(16)
                        .align_x(Center)
                    )
                    .center(Fill)
                ),
            ]
            .into()
        };
        if let Some(e) = &self.failed {
            return notice("Controllers", format!("Controller support didn't start: {e}"), None, true);
        }
        if self.devices.is_empty() {
            return notice(
                "No controller",
                "Plug one in or turn it on and it'll show up here.".into(),
                Some("If using a Wii Remote,\nturn on the F10 menu in Settings, then pair it in-game."),
                false,
            );
        }
        let msg = crate::Message::Controls;

        let mut list = column![].spacing(6);
        for d in &self.devices {
            let selected = self.selected == Some(d.id);
            list = list.push(
                button(
                    row![skin::tex::<crate::Message>(picture(d), 44.0, 30.0).content_fit(iced::ContentFit::Contain), pop(d.name.as_str(), 16.0, Color::WHITE)]
                        .spacing(8)
                        .align_y(Center),
                )
                .width(Fill)
                .height(44)
                .padding([5, 14])
                .style(skin::list_pill(selected, false))
                .on_press(msg(Msg::Select(d.id))),
            );
        }
        let mut layers: Vec<Element<'_, crate::Message>> = vec![boxed(28.0, 236.0, 392.0, 100.0, scrollable(list))];
        // what the selected controller is doing right now
        let live = self.selected.and_then(|id| self.live.get(&id)).copied().unwrap_or_default();
        if let Some(d) = self.device() {
            layers.push(at(24.0, 346.0, skin::tex::<crate::Message>(&skin::PANEL_PAD, 400.0, 270.0)));
            layers.push(at(24.0, 346.0, pads::view(d, &live, 400.0, 270.0)));
        }

        let (title, body): (Element<'_, crate::Message>, Element<'_, crate::Message>) = match (self.device(), self.profile.as_ref()) {
            (Some(d), Some(p)) => {
                let bound_of = |pb: u32| {
                    gamepad::button_name(p.effective(pb), &d.face)
                };
                let row_for = |label: &'static str, glyph: &'static str, pb: u32, compact: bool| -> Element<'_, crate::Message> {
                    let waiting = self.capture == Some(pb);
                    let value: Element<'_, crate::Message> = if waiting {
                        let t = now.duration_since(self.capture_at).as_secs_f32();
                        let a = 0.55 + 0.45 * (t * 4.0).sin().abs();
                        pop("Press a button…", 16.0, Color { a, ..skin::BLUE }).into()
                    } else {
                        let b = bound_of(pb);
                        let c = chip_color(&b);
                        skin::chip(b, c)
                    };
                    let action = if waiting {
                        skin::small("Cancel", Tone::Blue, Some(msg(Msg::Cancel)))
                    } else {
                        skin::small("Change", Tone::Blue, Some(msg(Msg::Capture(pb))))
                    };
                    let glow = self
                        .flash
                        .filter(|(f, _)| *f == pb)
                        .map(|(_, at)| 1.0 - (now.duration_since(at).as_secs_f32() / FLASH.as_secs_f32()).min(1.0))
                        .unwrap_or(0.0);
                    // stays lit while the button is held
                    let held = live.held(p.effective(pb));
                    let glow = if held { 1.0 } else { glow };
                    let mark: Element<'_, crate::Message> = if glyph.is_empty() {
                        space().width(26).into()
                    } else {
                        container(pop(glyph, 16.0, Color::WHITE)).center(26).style(|_: &Theme| {
                            container::Style::default().background(skin::PILL).border(iced::border::rounded(13))
                        }).into()
                    };
                    let name_w = if compact { 58.0 } else { 140.0 };
                    let mut r = row![].spacing(10).align_y(Center);
                    if !compact {
                        r = r.push(mark);
                    }
                    r = r.push(pop(label, 16.0, skin::BROWN).width(name_w)).push(container(value).width(Fill)).push(action);
                    container(r)
                        .padding([1, 8])
                        .style(move |_: &Theme| {
                            let mut s = container::Style::default().border(iced::Border {
                                color: if waiting { skin::SKY } else { Color::TRANSPARENT },
                                width: 2.0,
                                radius: 17.0.into(),
                            });
                            if waiting {
                                s = s.background(Color::from_rgb8(0xd6, 0xf0, 0xff));
                            } else if glow > 0.0 {
                                s = s.background(Color::from_rgba8(0x45, 0xb8, 0xee, glow * 0.5));
                            }
                            s
                        })
                        .into()
                };
                let mut rows = column![].spacing(2);
                for (i, &(label, pb)) in ROWS.iter().enumerate().take(7) {
                    rows = rows.push(row_for(short(label), GLYPHS[i], pb, false));
                }
                let dpad: Vec<Element<'_, crate::Message>> = ROWS.iter().skip(7).map(|&(label, pb)| row_for(label, "", pb, true)).collect();
                let mut grid = column![container(pop("D-pad", 16.0, skin::GOLD_TEXT)).padding([2, 8])].spacing(2);
                let mut it = dpad.into_iter();
                while let Some(a) = it.next() {
                    let b: Element<'_, crate::Message> = it.next().unwrap_or_else(|| space().into());
                    grid = grid.push(row![container(a).width(Fill), container(b).width(Fill)].spacing(10));
                }
                (
                    row![pop(d.name.as_str(), 24.0, skin::BAND_TEXT), skip(format!("{:04X}:{:04X}", d.vid, d.pid), 14.0, skin::BAND_TEXT)]
                        .spacing(10)
                        .align_y(Center)
                        .into(),
                    column![rows, rule::horizontal(1), grid].spacing(8).into(),
                )
            }
            _ => (pop("Controls", 24.0, skin::BAND_TEXT).into(), skip(self.status.as_str(), 16.0, skin::BROWN).into()),
        };
        layers.push(skin::window(&skin::PANEL_BIND, 442.0, 148.0, 816.0, 468.0, title));
        layers.push(skin::inside(442.0, 148.0, 816.0, 468.0, container(body).center_y(Fill)));
        layers.push(skin::foot(
            row![
                skin::small("Reset to default", Tone::Red, self.device().map(|_| msg(Msg::Reset))),
                skin::small("Clear Mappings", Tone::Red, self.profile.as_ref().map(|_| msg(Msg::Clear))),
                skip(if self.status.is_empty() { "Changes apply the next time the game starts." } else { self.status.as_str() }, 15.0, skin::BROWN),
            ]
            .spacing(10)
            .align_y(Center),
        ));
        stack(layers).into()
    }
}

// the original game's button for each action, shown as a little brown badge
const GLYPHS: [&str; 7] = ["2", "1", "", "−", "A", "A", "+"];

fn short(label: &'static str) -> &'static str {
    label.split(" (").next().unwrap_or(label)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Xbox,
    PlayStation,
}

/// which controller picture fits; anything unknown gets the Xbox one
pub fn family(d: &Device) -> Family {
    let n = d.name.to_ascii_lowercase();
    if d.vid == 0x054c || n.contains("dualsense") || n.contains("dualshock") || n.contains("ps4") || n.contains("ps5") {
        Family::PlayStation
    } else {
        Family::Xbox
    }
}

fn picture(d: &Device) -> &'static std::sync::LazyLock<iced::widget::image::Handle> {
    match family(d) {
        Family::PlayStation => &skin::PAD_DUALSENSE,
        Family::Xbox => &skin::PAD_XBOX,
    }
}

fn chip_color(name: &str) -> Color {
    match name {
        "A" => Color::from_rgb8(0x4a, 0xa5, 0x2c),
        "B" | "Circle" => Color::from_rgb8(0xd2, 0x3b, 0x3b),
        "X" | "Cross" => Color::from_rgb8(0x2d, 0x7f, 0xe0),
        "Y" => Color::from_rgb8(0xc9, 0x96, 0x08),
        "Triangle" => Color::from_rgb8(0x2a, 0x9d, 0x7a),
        "Square" => Color::from_rgb8(0xc8, 0x5a, 0xa8),
        "Not set" | "Off" => Color::from_rgb8(0xa0, 0xa0, 0xa0),
        _ => Color::from_rgb8(0x6b, 0x6b, 0x6b),
    }
}
