#![cfg_attr(windows, windows_subsystem = "windows")]

mod controls;
mod gamepad;
mod headless;
mod music;
mod pads;
mod mods;
mod skin;
mod updates;
mod wizard;

use iced::widget::{button, column, container, mouse_area, row, scrollable, space, stack, text_input};
use modman_core::update::Channel;
use iced::{Center, Color, Element, Fill, Subscription, Task, Theme, window};
use skin::{Frame, Tone, at, boxed, pop, skip};
use modman_core::Paths;
use modman_core::install::{self, Install};
use std::path::PathBuf;
use std::process::Child;
use std::time::{Duration, Instant};
use wizard::{Outcome, Wizard};

fn main() -> iced::Result {
    // no opengl, old drivers say yes and then draw nothing. without vulkan or dx12 the cpu draws it
    if std::env::var_os("WGPU_BACKEND").is_none() {
        // nothing else is running yet
        unsafe { std::env::set_var("WGPU_BACKEND", "vulkan,dx12,metal") };
    }
    let mut install_arg = None;
    let (mut prepare, mut play, mut image, mut without) = (false, false, None, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--install" => install_arg = args.next().map(PathBuf::from),
            // for ci/build-inner.sh
            "--fetch-stock-mods" => std::process::exit(headless::fetch_stock_mods(&PathBuf::from(args.next().unwrap_or_default()))),
            // for launchers: set up the disc or start the game, without our window
            "--prepare" => prepare = true,
            "--play" => play = true,
            "--game" => image = args.next().map(PathBuf::from),
            a => match a.strip_prefix("--without-mod=") {
                Some(id) => without.push(id.to_string()),
                None => image = a.strip_prefix("--game=").map(PathBuf::from).or(image),
            },
        }
    }
    let found = install::find_install(install_arg);
    if prepare {
        std::process::exit(headless::prepare(found.as_ref(), image.as_deref()));
    }
    if play {
        std::process::exit(headless::play(found.as_ref(), &without));
    }
    let mut app = iced::application(move || App::boot(found.clone()), App::update, App::view)
        .title("Dreambound")
        .theme(|_: &App| skin::theme())
        .default_font(skin::SKIP);
    for font in skin::FONTS {
        app = app.font(font);
    }
    let result = app.window(window::Settings {
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: "dreambound".to_owned(),
                ..Default::default()
            },
            // the same as Quit then, see leave
            exit_on_close_request: !install::by_launcher(),
            ..Default::default()
        })
        .subscription(App::subscription)
        .window_size((skin::WIDTH, skin::HEIGHT))
        .resizable(false)
        .run();
    if result.is_ok() && install::by_launcher() {
        // it watches us, not the game
        let code = modman_core::session::finish();
        modman_core::remote::last_install();
        std::process::exit(code);
    }
    result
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
    Quit,
    Point(usize),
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
    SetMusic(bool),
    SetOnlineName(String),
    GameClosed(i32),
}

struct App {
    install: Option<Install>,
    wizard: Option<Wizard>,
    tab: Tab,
    pointed: usize,
    mods: Option<mods::Mods>,
    updates: Option<updates::Updates>,
    controls: controls::Controls,
    now: Instant,
    status: String,
    settings_error: String,
    music: bool,
    // None: no netplay mod
    online_name: Option<String>,
    // Play was pressed while the stock mods still update
    play_next: bool,
    game: Option<Child>,
    // the same when RecompLauncher started us, see session::start
    in_session: bool,
    game_checked: Instant,
    // not empty: the game can't run on this cpu
    missing_cpu: Vec<&'static str>,
}

// main stays with the game after this, and windows only takes a window away while its thread still runs.
// so it's hidden first
fn leave() -> Task<Message> {
    if !install::by_launcher() {
        return iced::exit();
    }
    window::latest().and_then(|id| window::set_mode(id, window::Mode::Hidden)).chain(iced::exit())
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
            pointed: 0,
            mods: None,
            updates: None,
            controls: controls::Controls::new(Install::new("")),
            now: Instant::now(),
            status: String::new(),
            settings_error: String::new(),
            music: true,
            online_name: None,
            play_next: false,
            game: None,
            in_session: false,
            game_checked: Instant::now(),
            missing_cpu: modman_core::missing_cpu_features(),
        };
        if let Some(i) = found {
            app.set_install(i);
        }
        music::set_playing(app.music);
        app
    }

    fn set_install(&mut self, install: Install) {
        self.mods = Some(mods::Mods::new(Paths::for_install(&install)));
        self.updates = (!install::by_launcher()).then(|| updates::Updates::new(install.clone()));
        self.controls.set_install(install.clone());
        self.music = install.config_bool("launcher", "music").unwrap_or(true);
        self.install = Some(install);
    }

    fn startup(&mut self) -> Task<Message> {
        let start = if install::by_launcher() && !self.in_session { mods::Mods::update_stock } else { mods::Mods::startup };
        let mods = self.mods.as_mut().map(start).unwrap_or_else(Task::none);
        let updates = self.updates.as_mut().map(|u| u.check()).unwrap_or_else(Task::none);
        Task::batch([mods, updates])
    }

    // off while the game is open, back once it closes
    fn tick_music(&mut self) {
        if self.game.is_some() && self.game_checked.elapsed() > Duration::from_millis(500) {
            self.game_checked = Instant::now();
            let ours = self.game.as_mut().is_some_and(|g| matches!(g.try_wait(), Ok(None)));
            // an online match runs in a new process
            let restarted = || self.install.as_ref().is_some_and(|i| modman_core::game_running(&Paths::for_install(i)));
            if !ours && !restarted() {
                self.game = None;
            }
        }
        music::set_playing(self.music && self.game.is_none() && !self.in_session);
    }

    fn play(&mut self) -> Task<Message> {
        let Some(install) = &self.install else { return Task::none() };
        if !install.disc_ready() {
            self.status = "The disc isn't set up yet.".into();
            return Task::none();
        }
        if self.mods.as_ref().is_some_and(|m| m.updating_stock()) {
            self.status = "Updating the mods first...".into();
            self.play_next = true;
            return Task::none();
        }
        if install::by_launcher() {
            return self.play_in_session(Paths::for_install(install));
        }
        self.status = match modman_core::launch_child(&Paths::for_install(install)) {
            Ok(child) => {
                self.game = Some(child);
                "Game started.".into()
            }
            Err(e) => format!("Couldn't start the game: {e:#}"),
        };
        Task::none()
    }

    fn play_in_session(&mut self, paths: Paths) -> Task<Message> {
        if self.in_session {
            return Task::none();
        }
        let (send, closed) = iced::futures::channel::oneshot::channel();
        if let Err(e) = modman_core::session::start(&paths, move |code| { let _ = send.send(code); }) {
            self.status = format!("Couldn't start the game: {e:#}");
            return Task::none();
        }
        self.in_session = true;
        self.status = "Game started.".into();
        Task::perform(closed, |code| Message::GameClosed(code.unwrap_or(1)))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Frame(now) => {
                self.now = now;
                self.tick_music();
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
                        return Task::batch([self.startup(), self.play()]);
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
                    let task = m.update(msg);
                    if self.play_next && !m.updating_stock() {
                        self.play_next = false;
                        return Task::batch([task, self.play()]);
                    }
                    return task;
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
                if tab == Tab::Settings {
                    self.online_name = self.install.as_ref().and_then(|i| modman_core::online_name(&i.mods_dir()));
                }
                if tab == Tab::Mods
                    && let Some(m) = &mut self.mods
                {
                    m.reload();
                }
            }
            Message::Play => return self.play(),
            Message::GameClosed(code) => {
                self.in_session = false;
                self.status = String::new();
                if code != 0 {
                    // it crashed, main passes the code on and RecompLauncher shows what happened
                    return leave();
                }
            }
            Message::Quit => return leave(),
            Message::Point(i) => self.pointed = i,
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
            Message::SetMusic(on) => {
                self.music = on;
                if let Some(i) = &self.install {
                    self.settings_error = match i.set_config_bool("launcher", "music", on) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
            }
            Message::SetOnlineName(name) => {
                let name = modman_core::clean_online_name(&name);
                if let Some(i) = &self.install {
                    self.settings_error = match modman_core::set_online_name(&i.mods_dir(), &name) {
                        Ok(()) => String::new(),
                        Err(e) => format!("Couldn't save: {e:#}"),
                    };
                }
                self.online_name = Some(name);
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
        // the background stars move all the time, so redraw every frame
        let mut subs = vec![window::frames().map(Message::Frame)];
        if install::by_launcher() {
            subs.push(window::close_requests().map(|_| Message::Quit));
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
        // before setup, nobody should pick a disc and wait for a game that can't start
        if !self.missing_cpu.is_empty() {
            let main = match &self.wizard {
                Some(w) => w.view(self.now),
                None => self.home(),
            };
            return stack![main, self.cpu_warning()].into();
        }
        if let Some(w) = &self.wizard {
            return w.view(self.now);
        }
        let back = || Some(skin::pill("1", "Back", Some(Message::Tab(Tab::Play))).into());
        let main = match self.tab {
            Tab::Play => self.home(),
            Tab::Mods => skin::frame(Frame {
                title: "Mods",
                content: self.mods.as_ref().map(|m| m.view()).unwrap_or_else(|| space().into()),
                right: back(),
            }),
            Tab::Controls => skin::frame(Frame {
                title: "Controls",
                content: self.controls.view(self.now),
                right: Some(skin::pill("1", "Back", Some(Message::Tab(Tab::Settings))).into()),
            }),
            Tab::Settings => skin::frame(Frame { title: "Settings", content: self.settings_tab(), right: back() }),
        };
        match self.updates.as_ref().and_then(|u| u.modal(self.now)) {
            Some(modal) => stack![main, modal].into(),
            None => main,
        }
    }

    fn cpu_warning(&self) -> Element<'static, Message> {
        updates::dialog(
            "Unsupported processor",
            false,
            column![
                skip("Dreambound can't run on this computer's processor.", 16.0, skin::RED),
                skip(
                    "It needs one with AVX2 (x86-64-v3): Intel Core 4th gen (2013) or newer, or AMD Ryzen. \
                     Some Pentium and Celeron chips don't have it, even newer ones.",
                    15.0,
                    skin::BROWN
                ),
                skip(format!("Missing here: {}", self.missing_cpu.join(", ")), 13.0, skin::MUTED),
                container(skin::small("Quit", Tone::Gold, Some(Message::Quit))).center_x(Fill),
            ]
            .spacing(14)
            .into(),
        )
    }

    // home: the file-select style menu rows plus the game info window
    fn home(&self) -> Element<'_, Message> {
        let Some(install) = &self.install else { return skin::frame(Frame { title: "Dreambound", content: space().into(), right: None }) };
        let ready = install.disc_ready();
        // the rows, status line and cursor sit where DX's layout reference has them: (x, y, w, h)
        const ROWS: [(f32, f32, f32, f32); 3] = [(73.0, 309.0, 511.0, 110.0), (73.0, 434.0, 446.0, 96.0), (73.0, 545.0, 446.0, 96.0)];
        let rows = [
            (&skin::LABEL_PLAY, (121.0, 67.0), ready.then_some(Message::Play)),
            (&skin::LABEL_MODS, (134.0, 60.0), Some(Message::Tab(Tab::Mods))),
            (&skin::LABEL_SETTINGS, (191.0, 60.0), Some(Message::Tab(Tab::Settings))),
        ];
        let mut layers: Vec<Element<'_, Message>> = Vec::new();
        for (i, ((label, size, msg), (x, y, w, h))) in rows.into_iter().zip(ROWS).enumerate() {
            layers.push(at(x, y, mouse_area(skin::row_pill(label, size, w, h, msg)).on_enter(Message::Point(i))));
        }
        // the cursor points at the row the mouse was last on
        let (_, y, _, h) = ROWS[self.pointed.min(2)];
        layers.push(at(21.0, y + h / 2.0 - 30.0, skin::tex::<Message>(&skin::CURSOR, 38.0, 60.0)));
        let status = if self.status.is_empty() { if ready { "Ready to play." } else { "The disc isn't set up yet." } } else { self.status.as_str() };
        layers.push(boxed(113.0, 259.0, 431.0, 40.0, skin::status_pill(status)));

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
            1 => mods_line.push_str(" · 1 update available"),
            n => mods_line.push_str(&format!(" · {n} updates available")),
        }
        let item = |label: &'static str, value: String, action: Element<'static, Message>| -> Element<'static, Message> {
            column![
                row![pop(label, 15.0, skin::GOLD_TEXT), space::horizontal(), action].align_y(Center),
                skip(value, 13.0, skin::BROWN),
            ]
            .spacing(1)
            .into()
        };
        let mut info = column![
            item("Install folder", install.root.display().to_string(), skin::small("Open", Tone::Blue, Some(Message::Open(install.root.clone()))).into()),
            item("Disc", disc, skin::small("Change disc", Tone::Blue, Some(Message::ChangeDisc)).into()),
            item("Mods", mods_line, skin::small("Manage", Tone::Blue, Some(Message::Tab(Tab::Mods))).into()),
        ]
        .spacing(8);
        if let Some((value, action)) = self.updates.as_ref().map(|u| u.line()) {
            info = info.push(item("Version", value, action));
        }
        // the texture has 4px of clear margin, so this puts the visible window on the reference's box
        let (x, y, w, h) = (894.0, 264.0, 343.0, 340.0);
        layers.push(skin::window(&skin::PANEL_HOME, x, y, w, h, pop("Game info", 24.0, skin::BAND_TEXT).into()));
        // long version/update messages scroll instead of running out of the window (wheel only, no bar)
        let bar = scrollable::Scrollbar::new().width(0).scroller_width(0);
        layers.push(boxed(x + 32.0, y + 78.0, w - 64.0, h - 98.0, scrollable(info).direction(scrollable::Direction::Vertical(bar))));
        skin::frame(Frame {
            title: "Dreambound",
            content: stack(layers).into(),
            right: Some(skin::plain_pill("Quit", Some(Message::Quit)).into()),
        })
    }

    fn settings_tab(&self) -> Element<'_, Message> {
        let Some(install) = &self.install else { return space().into() };
        let picker = |label: &'static str, value: String, prev: Message, next: Message| -> Element<'static, Message> {
            let arrow = |h: &'static std::sync::LazyLock<iced::widget::image::Handle>, m: Message| {
                button(skin::tex::<Message>(h, 32.0, 32.0)).padding(2).style(skin::clear).on_press(m)
            };
            column![
                container(pop(label, 15.0, skin::GOLD_TEXT)).center_x(Fill),
                row![
                    arrow(&skin::ARROW_L, prev),
                    container(pop(value, 19.0, Color::WHITE)).center_x(Fill).center_y(38).style(|_: &Theme| {
                        container::Style::default()
                            .background(skin::BLUE)
                            .border(iced::Border { color: Color::WHITE, width: 3.0, radius: 19.0.into() })
                    }),
                    arrow(&skin::ARROW_R, next),
                ]
                .spacing(4)
                .align_y(Center),
            ]
            .spacing(4)
            .into()
        };
        let video = |key: &'static str, options: &'static [Choice], fallback: &'static str| -> Element<'static, Message> {
            let current = install.video(key).unwrap_or_else(|| fallback.to_string());
            let i = options.iter().position(|c| c.value == current).unwrap_or(0);
            let n = options.len();
            let label = match key {
                "window_title" => "Window title",
                "display_mode" => "Display mode",
                _ => "Graphics API",
            };
            picker(
                label,
                options[i].label.to_string(),
                Message::SetVideo(key, options[(i + n - 1) % n].value),
                Message::SetVideo(key, options[(i + 1) % n].value),
            )
        };
        let scale = install.video_float("resolution_multiplier").unwrap_or(1.0);
        let si = SCALES.iter().position(|c| (c.value - scale).abs() < 0.001).unwrap_or(1);
        let sn = SCALES.len();
        let display = column![
            video("window_title", TITLES, "dreambound"),
            video("display_mode", DISPLAY_MODES, "windowed"),
            video("graphics_api", GRAPHICS_APIS, "auto"),
            picker(
                "Internal resolution",
                SCALES[si].label.to_string(),
                Message::SetScale(SCALES[(si + sn - 1) % sn].value),
                Message::SetScale(SCALES[(si + 1) % sn].value)
            ),
        ]
        .spacing(14);

        let toggle = |label: &'static str, sub: &'static str, on: bool, msg: fn(bool) -> Message| -> Element<'static, Message> {
            let mut words = column![pop(label, 17.0, skin::BROWN)];
            if !sub.is_empty() {
                words = words.push(skip(sub, 13.0, skin::MUTED));
            }
            let state = pop(if on { "On" } else { "Off" }, 16.0, if on { Color::from_rgb8(0xc4, 0x8a, 0x00) } else { Color::from_rgb8(0x8a, 0x8a, 0x8a) });
            button(container(row![skin::star::<Message>(on, 34.0), words.width(Fill), state].spacing(12).align_y(Center)).center_y(Fill))
                .width(Fill)
                .height(36)
                .padding([0, 16])
                .on_press(msg(!on))
                .style(move |_, status| {
                    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                    let bg = if on { Color::from_rgb8(0xff, 0xf3, 0xc4) } else { Color::from_rgba8(0xff, 0xff, 0xff, 0.6) };
                    button::Style {
                        background: Some(iced::Background::Color(bg)),
                        text_color: skin::BROWN,
                        border: iced::Border {
                            color: if hovered || on { Color::from_rgb8(0xf2, 0xc9, 0x4c) } else { Color::from_rgb8(0xe8, 0xdc, 0xb0) },
                            width: 2.0,
                            radius: 25.0.into(),
                        },
                        shadow: Default::default(),
                        snap: true,
                    }
                })
                .into()
        };
        let options = column![
            toggle("Launcher music", "Changes right away", self.music, Message::SetMusic),
            toggle("Compile shaders first", "Only the first time", install.video_bool("precompile_shaders").unwrap_or(false), Message::SetPrecompile),
            toggle("Background input", "Controllers work in the background", install.input_bool("background_input").unwrap_or(false), Message::SetBackgroundInput),
            toggle("Discord status", "Show what you're playing", install.config_bool("discord", "enabled").unwrap_or(true), Message::SetDiscord),
            toggle("Record inputs", "So crashes can be replayed", install.config_bool("debug", "record_inputs").unwrap_or(true), Message::SetRecordInputs),
            toggle("F10 menu", "", install.video_bool("f10_menu").or(install.video_bool("debug_options")).unwrap_or(false), Message::SetF10Menu),
            toggle("Debug options", "F5 / F7 savestates, debug overlay", install.video_bool("debug_options").unwrap_or(false), Message::SetDebugOptions),
        ]
        .spacing(4);

        let current = self.updates.as_ref().map(|u| u.channel());
        let mut channels = row![].spacing(4);
        for c in Channel::ALL {
            let tone = if Some(c) == current { Tone::Gold } else { Tone::Ghost };
            channels = channels.push(skin::small(c.to_string(), tone, Some(Message::Updates(updates::Msg::SetChannel(c)))));
        }
        let channels: Element<'_, Message> = match current {
            Some(_) => row![
                pop("Update channel", 17.0, skin::BAND_TEXT),
                container(channels).padding(4).style(|_: &Theme| container::Style::default()
                    .background(Color::from_rgba8(0xff, 0xff, 0xff, 0.75))
                    .border(iced::Border { color: Color::from_rgb8(0xf2, 0xc9, 0x4c), width: 2.0, radius: 19.0.into() })),
            ]
            .spacing(12)
            .align_y(Center)
            .into(),
            None => pop("RecompLauncher keeps this up to date", 17.0, skin::BAND_TEXT).into(),
        };
        let mut foot = row![skin::star::<Message>(true, 24.0), skip("Changes apply the next time the game starts.", 14.0, skin::BROWN)]
            .spacing(8)
            .align_y(Center);
        if !self.settings_error.is_empty() {
            foot = foot.push(skip(self.settings_error.as_str(), 13.0, skin::RED));
        }
        let online: Element<'_, Message> = match &self.online_name {
            Some(name) => row![
                pop("Online name", 17.0, skin::BAND_TEXT),
                text_input("Dreambound Player", name)
                    .on_input(Message::SetOnlineName)
                    .width(Fill)
                    .padding([5, 12])
                    .size(15)
                    .style(skin::field),
            ]
            .spacing(8)
            .align_y(Center)
            .width(Fill)
            .into(),
            None => space::horizontal().into(),
        };
        stack![
            skin::strip(
                328.0,
                184.0,
                924.0,
                row![
                    channels,
                    // takes what is left, the button keeps its size
                    online,
                    // controls moved off Home in DX's layout, so they're reached from here
                    skin::small("Controls", skin::Tone::Gold, Some(Message::Tab(Tab::Controls))),
                ]
                .spacing(12)
                .align_y(Center)
            ),
            skin::window(&skin::PANEL_SETTINGS, 24.0, 232.0, 612.0, 384.0, pop("Display", 24.0, skin::BAND_TEXT).into()),
            skin::inside(24.0, 232.0, 612.0, 384.0, display),
            skin::window(&skin::PANEL_SETTINGS, 644.0, 232.0, 612.0, 384.0, pop("Options", 24.0, skin::BAND_TEXT).into()),
            skin::inside(644.0, 232.0, 612.0, 384.0, options),
            skin::foot(foot),
        ]
        .into()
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
