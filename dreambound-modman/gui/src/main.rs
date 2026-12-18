#![cfg_attr(windows, windows_subsystem = "windows")]

mod controls;
mod gamepad;
mod mods;
mod updates;
mod wizard;

use iced::widget::{button, checkbox, column, container, pick_list, row, rule, space, stack, text};
use modman_core::update::Channel;
use iced::{Center, Element, Fill, Subscription, Task, Theme, window};
use modman_core::Paths;
use modman_core::install::{self, Install};
use std::path::PathBuf;
use std::time::Instant;
use wizard::{Outcome, Wizard};

fn main() -> iced::Result {
    let mut install_arg = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--install" {
            install_arg = args.next().map(PathBuf::from);
        }
    }
    let found = install::find_install(install_arg);
    iced::application(move || App::boot(found.clone()), App::update, App::view)
        .title("Dreambound")
        .window(window::Settings {
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: "dreambound".to_owned(),
                ..Default::default()
            },
            ..Default::default()
        })
        .subscription(App::subscription)
        .window_size((900.0, 600.0))
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Play,
    Mods,
    Controls,
    Settings,
}

#[derive(Debug, Clone)]
pub enum Message {
    Frame(Instant),
    Wizard(wizard::Msg),
    Mods(mods::Msg),
    Updates(updates::Msg),
    Controls(controls::Msg),
    Tab(Tab),
    Play,
    Open(PathBuf),
    ChangeDisc,
    SetVideo(&'static str, &'static str),
    SetScale(f64),
    SetPrecompile(bool),
    SetBackgroundInput(bool),
    SetF10Menu(bool),
    SetDiscord(bool),
    SetRecordInputs(bool),
    SetDebugOptions(bool),
}

struct App {
    install: Option<Install>,
    wizard: Option<Wizard>,
    tab: Tab,
    mods: Option<mods::Mods>,
    updates: Option<updates::Updates>,
    controls: controls::Controls,
    now: Instant,
    status: String,
    settings_error: String,
}

impl App {
    fn boot(found: Option<Install>) -> (Self, Task<Message>) {
        let mut app = Self::new(found);
        let task = if app.wizard.is_none() { app.startup() } else { Task::none() };
        (app, task)
    }

    fn new(found: Option<Install>) -> Self {
        let wizard = match &found {
            None => Some(Wizard::fresh()),
            Some(i) if !i.disc_ready() => Some(Wizard::disc_only(i.clone(), false)),
            Some(_) => None,
        };
        let mut app = Self {
            install: None,
            wizard,
            tab: Tab::Play,
            mods: None,
            updates: None,
            controls: controls::Controls::new(PathBuf::new()),
            now: Instant::now(),
            status: String::new(),
            settings_error: String::new(),
        };
        if let Some(i) = found {
            app.set_install(i);
        }
        app
    }

    fn set_install(&mut self, install: Install) {
        self.mods = Some(mods::Mods::new(Paths::for_install(&install)));
        self.updates = Some(updates::Updates::new(install.clone()));
        self.controls.set_user_data(install.user_data());
        self.install = Some(install);
    }

    fn startup(&mut self) -> Task<Message> {
        let mods = self.mods.as_mut().map(|m| m.startup()).unwrap_or_else(Task::none);
        let updates = self.updates.as_mut().map(|u| u.check()).unwrap_or_else(Task::none);
        Task::batch([mods, updates])
    }

    fn play(&mut self) {
        let Some(install) = &self.install else { return };
        if !install.disc_ready() {
            self.status = "The disc isn't set up yet.".into();
            return;
        }
        self.status = match modman_core::launch(&Paths::for_install(install)) {
            Ok(_) => "Game started.".into(),
            Err(e) => format!("Couldn't start the game: {e:#}"),
        };
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Frame(now) => {
                self.now = now;
                if let Some(w) = &mut self.wizard {
                    w.tick();
                }
            }
            Message::Wizard(msg) => {
                let Some(w) = &mut self.wizard else { return Task::none() };
                let task = w.update(msg);
                match w.take_outcome() {
                    Some(Outcome::Main(i)) => {
                        self.wizard = None;
                        self.set_install(i);
                        return self.startup();
                    }
                    Some(Outcome::Play(i)) => {
                        self.wizard = None;
                        self.set_install(i);
                        let task = self.startup();
                        self.play();
                        return task;
                    }
                    Some(Outcome::Abort) => {
                        self.wizard = None;
                        return self.startup();
                    }
                    None => {}
                }
                self.now = Instant::now();
                return task;
            }
            Message::Mods(msg) => {
                if let Some(m) = &mut self.mods {
                    return m.update(msg);
                }
            }
            Message::Updates(msg) => {
                if let Some(u) = &mut self.updates {
                    return u.update(msg);
                }
            }
            Message::Controls(msg) => self.controls.update(msg, Instant::now()),
            Message::Tab(tab) => {
                self.tab = tab;
                if tab == Tab::Mods
                    && let Some(m) = &mut self.mods
                {
                    m.reload();
                }
            }
            Message::Play => self.play(),
            Message::Open(path) => mods::open_path(&path),
            Message::SetVideo(key, value) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_video(key, value) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetScale(scale) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_video_float("resolution_multiplier", scale) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetPrecompile(on) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_video_bool("precompile_shaders", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetBackgroundInput(on) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_input_bool("background_input", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetRecordInputs(on) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_config_bool("debug", "record_inputs", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetDiscord(on) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_config_bool("discord", "enabled", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetF10Menu(on) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_video_bool("f10_menu", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetDebugOptions(on) => {
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_video_bool("debug_options", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::ChangeDisc => {
                if let Some(i) = &self.install {
                    self.wizard = Some(Wizard::disc_only(i.clone(), true));
                    self.now = Instant::now();
                }
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let now = Instant::now();
        let mut subs = Vec::new();
        let animating = match &self.wizard {
            Some(w) => w.animating(now),
            None => self.tab == Tab::Controls && self.controls.animating(now),
        };
        if animating || self.updates.as_ref().is_some_and(|u| u.animating()) {
            subs.push(window::frames().map(Message::Frame));
        }
        if self.wizard.is_none() {
            match self.tab {
                Tab::Mods => {
                    if let Some(m) = &self.mods {
                        subs.push(m.subscription());
                    }
                }
                Tab::Controls => subs.push(Subscription::run(gamepad::events).map(|e| Message::Controls(controls::Msg::Pad(e)))),
                Tab::Play | Tab::Settings => {}
            }
        }
        Subscription::batch(subs)
    }

    fn view(&self) -> Element<'_, Message> {
        if let Some(w) = &self.wizard {
            return w.view(self.now);
        }
        let tab = |label: &'static str, t: Tab| {
            let style: fn(&Theme, button::Status) -> button::Style = if self.tab == t { button::primary } else { button::text };
            button(label).style(style).on_press(Message::Tab(t))
        };
        let header = row![
            text("Dreambound").size(22),
            space::horizontal(),
            tab("Play", Tab::Play),
            tab("Mods", Tab::Mods),
            tab("Controls", Tab::Controls),
            tab("Settings", Tab::Settings),
        ]
        .spacing(6)
        .align_y(Center);
        let body: Element<'_, Message> = match self.tab {
            Tab::Play => self.play_tab(),
            Tab::Mods => match &self.mods {
                Some(m) => m.view(),
                None => space().into(),
            },
            Tab::Controls => self.controls.view(self.now),
            Tab::Settings => self.settings_tab(),
        };
        let main: Element<'_, Message> = column![header, rule::horizontal(1), container(body).height(Fill)].spacing(12).padding(16).into();
        match self.updates.as_ref().and_then(|u| u.modal(self.now)) {
            Some(modal) => stack![main, modal].into(),
            None => main,
        }
    }

    fn settings_tab(&self) -> Element<'_, Message> {
        let Some(install) = &self.install else { return space().into() };
        let setting = |label: &'static str, key: &'static str, options: &'static [Choice], fallback: &'static str| {
            let current = install.video(key).unwrap_or_else(|| fallback.to_string());
            let selected = options.iter().find(|c| c.value == current).copied();
            row![
                text(label).width(160),
                pick_list(options, selected, move |c: Choice| Message::SetVideo(key, c.value)).width(320),
            ]
            .spacing(12)
            .align_y(Center)
        };
        let scale = install.video_float("resolution_multiplier").unwrap_or(1.0);
        let current_scale = SCALES.iter().find(|c| (c.value - scale).abs() < 0.001).copied();
        column![
            setting("Window title", "window_title", TITLES, "dreambound"),
            setting("Display mode", "display_mode", DISPLAY_MODES, "windowed"),
            setting("Graphics API", "graphics_api", GRAPHICS_APIS, "auto"),
            row![
                text("Internal resolution").width(160),
                pick_list(SCALES, current_scale, |c: Scale| Message::SetScale(c.value)).width(320),
            ]
            .spacing(12)
            .align_y(Center),
            checkbox(install.video_bool("precompile_shaders").unwrap_or(false))
                .label("Compile shaders before the game starts")
                .on_toggle(Message::SetPrecompile),
            checkbox(install.input_bool("background_input").unwrap_or(false))
                .label("Controllers work while the game window isn't focused")
                .on_toggle(Message::SetBackgroundInput),
            checkbox(install.config_bool("discord", "enabled").unwrap_or(true))
                .label("Show what you're playing on Discord")
                .on_toggle(Message::SetDiscord),
            checkbox(install.config_bool("debug", "record_inputs").unwrap_or(true))
                .label("Record inputs so crashes can be replayed")
                .on_toggle(Message::SetRecordInputs),
            checkbox(install.video_bool("f10_menu").or(install.video_bool("debug_options")).unwrap_or(false))
                .label("F10 menu")
                .on_toggle(Message::SetF10Menu),
            checkbox(install.video_bool("debug_options").unwrap_or(false))
                .label("Debug options (F5/F7 savestates, debug overlay)")
                .on_toggle(Message::SetDebugOptions),
            row![
                text("Update channel").width(160),
                pick_list(Channel::ALL, self.updates.as_ref().map(|u| u.channel()), |c| Message::Updates(updates::Msg::SetChannel(c)))
                    .width(320),
            ]
            .spacing(12)
            .align_y(Center),
            text("Stable gets releases, Experimental adds prereleases, Bleeding edge gets every build straight from CI.")
                .size(13)
                .style(text::secondary),
            text("Changes apply the next time the game starts.").size(13).style(text::secondary),
            text(self.settings_error.as_str()).style(text::danger),
        ]
        .spacing(12)
        .into()
    }

    fn play_tab(&self) -> Element<'_, Message> {
        let Some(install) = &self.install else { return space().into() };
        let ready = install.disc_ready();
        let disc = match install.dvd_root() {
            Some(d) if ready => d.display().to_string(),
            Some(d) => format!("{} (missing)", d.display()),
            None => "Not set up".into(),
        };
        let enabled = self.mods.as_ref().map(|m| m.enabled()).unwrap_or(0);
        let updates = self.mods.as_ref().map(|m| m.updates()).unwrap_or(0);
        let mut mods_line = match enabled {
            0 => "None enabled".to_string(),
            1 => "1 enabled".to_string(),
            n => format!("{n} enabled"),
        };
        match updates {
            0 => {}
            1 => mods_line.push_str(", 1 update available"),
            n => mods_line.push_str(&format!(", {n} updates available")),
        }
        let version = self.updates.as_ref().map(|u| u.line());
        let line = |label: &'static str, value: String, action: Element<'static, Message>| {
            row![text(label).width(110).style(text::secondary), text(value).width(Fill), action].spacing(12).align_y(Center)
        };
        let mut col = column![
            space().height(20),
            button(text("Play").size(22)).padding([12, 48]).on_press_maybe(ready.then_some(Message::Play)),
            text(self.status.as_str()).style(text::secondary),
            space().height(Fill),
            line(
                "Install folder",
                install.root.display().to_string(),
                button("Open").style(button::secondary).on_press(Message::Open(install.root.clone())).into()
            ),
            line("Disc", disc, button("Change disc").style(button::secondary).on_press(Message::ChangeDisc).into()),
            line("Mods", mods_line, button("Manage").style(button::secondary).on_press(Message::Tab(Tab::Mods)).into()),
        ];
        if let Some((value, action)) = version {
            col = col.push(line("Version", value, action));
        }
        col.spacing(12).align_x(Center).into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Choice {
    value: &'static str,
    label: &'static str,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label)
    }
}

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

const TITLES: &[Choice] = &[choice("dreambound", "Dreambound"), choice("kirby", "Kirby's Return to Dream Land")];

const DISPLAY_MODES: &[Choice] = &[
    choice("windowed", "Windowed"),
    choice("borderless", "Borderless Fullscreen"),
    choice("exclusive", "Exclusive Fullscreen"),
];

#[cfg(windows)]
const GRAPHICS_APIS: &[Choice] = &[choice("auto", "Auto"), choice("d3d12", "Direct3D 12"), choice("vulkan", "Vulkan")];
#[cfg(target_os = "macos")]
const GRAPHICS_APIS: &[Choice] = &[choice("auto", "Auto"), choice("metal", "Metal")];
#[cfg(not(any(windows, target_os = "macos")))]
const GRAPHICS_APIS: &[Choice] = &[choice("auto", "Auto"), choice("vulkan", "Vulkan")];

#[derive(Debug, Clone, Copy, PartialEq)]
struct Scale {
    value: f64,
    label: &'static str,
}

impl std::fmt::Display for Scale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label)
    }
}

const SCALES: &[Scale] = &[
    Scale { value: 0.0, label: "Match Window" },
    Scale { value: 1.0, label: "Native (640x528)" },
    Scale { value: 1.5, label: "1.5x (960x792)" },
    Scale { value: 2.0, label: "2x (1280x1056)" },
    Scale { value: 3.0, label: "3x (1920x1584)" },
    Scale { value: 4.0, label: "4x (2560x2112)" },
    Scale { value: 6.0, label: "6x (3840x3168)" },
    Scale { value: 8.0, label: "8x (5120x4224)" },
];
