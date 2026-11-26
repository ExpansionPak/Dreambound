// modman gui

use iced::widget::{button, checkbox, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Subscription, Task, Theme, event, time, window};
use modman_core::{Fingerprint, ModInfo, Mods, Paths, find_paths, fingerprint, launch};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn main() -> iced::Result {
    let (mut mods_dir, mut game_dir) = (None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mods-dir" => mods_dir = args.next().map(PathBuf::from),
            "--game-dir" => game_dir = args.next().map(PathBuf::from),
            _ => {}
        }
    }
    let paths = find_paths(mods_dir, game_dir);
    iced::application(move || App::new(paths.clone()), App::update, App::view)
        .title("dreambound-modman")
        .subscription(App::subscription)
        .window_size((860.0, 540.0))
        .run()
}

#[derive(Debug, Clone)]
enum Message {
    Poll,
    Refresh,
    Open(PathBuf),
    Launch,
    Select(String),
    Toggle(String, bool),
    Move(String, usize),
    Remove(String),
    PickZip,
    PickFolder,
    Install(Option<PathBuf>),
    NewId(String),
    NewCode(bool),
    Create,
}

struct App {
    paths: Paths,
    mods: Vec<ModInfo>,
    selected: Option<String>,
    status: String,
    new_id: String,
    new_code: bool,
    confirm_remove: bool,
    stamp: Fingerprint,
}

impl App {
    fn new(paths: Paths) -> Self {
        let mut app = Self {
            paths,
            mods: Vec::new(),
            selected: None,
            status: String::new(),
            new_id: String::new(),
            new_code: false,
            confirm_remove: false,
            stamp: Vec::new(),
        };
        app.reload();
        app
    }

    fn reload(&mut self) {
        self.stamp = fingerprint(&self.paths.mods_dir);
        match Mods::open(&self.paths.mods_dir) {
            Ok(m) => self.mods = m.infos(),
            Err(e) => self.status = format!("{e:#}"),
        }
        if self.selected.as_ref().is_some_and(|id| !self.mods.iter().any(|m| &m.id == id)) {
            self.selected = None;
        }
    }

    // apply, save, reload
    fn change<T>(&mut self, f: impl FnOnce(&mut Mods) -> anyhow::Result<T>) -> Option<T> {
        let result = Mods::open(&self.paths.mods_dir).and_then(|mut m| {
            let value = f(&mut m)?;
            m.save()?;
            Ok(value)
        });
        self.reload();
        result.map_err(|e| self.status = format!("{e:#}")).ok()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Poll => {
                if fingerprint(&self.paths.mods_dir) != self.stamp {
                    self.reload();
                }
            }
            Message::Refresh => self.reload(),
            Message::Open(path) => {
                let _ = std::fs::create_dir_all(&path);
                open_path(&path);
            }
            Message::Launch => {
                self.status = match launch(&self.paths) {
                    Ok(pid) => format!("started pid {pid}"),
                    Err(e) => format!("{e:#}"),
                }
            }
            Message::Select(id) => {
                self.selected = Some(id);
                self.confirm_remove = false;
            }
            Message::Toggle(id, on) => {
                if self.change(|m| m.set_enabled(&id, on)).is_some() {
                    self.status = format!("{} {id}", if on { "enabled" } else { "disabled" });
                }
            }
            Message::Move(id, to) => {
                if self.change(|m| m.move_to(&id, to)).is_some() {
                    self.status = format!("moved {id}");
                }
            }
            Message::Remove(_) if !self.confirm_remove => self.confirm_remove = true,
            Message::Remove(id) => {
                self.confirm_remove = false;
                if self.change(|m| m.remove(&id)).is_some() {
                    self.status = format!("removed {id}");
                }
            }
            Message::PickZip => {
                let pick = rfd::AsyncFileDialog::new().add_filter("zip", &["zip"]).pick_file();
                return Task::perform(pick, |f| Message::Install(f.map(|f| f.path().to_path_buf())));
            }
            Message::PickFolder => {
                let pick = rfd::AsyncFileDialog::new().pick_folder();
                return Task::perform(pick, |f| Message::Install(f.map(|f| f.path().to_path_buf())));
            }
            Message::Install(None) => {}
            Message::Install(Some(path)) => {
                if let Some(id) = self.change(|m| m.install(&path, true, false)) {
                    self.status = format!("installed {id}");
                    self.selected = Some(id);
                }
            }
            Message::NewId(id) => self.new_id = id,
            Message::NewCode(on) => self.new_code = on,
            Message::Create => {
                let id = self.new_id.trim().to_string();
                let code = self.new_code;
                if !id.is_empty() && self.change(|m| m.create(&id, None, code)).is_some() {
                    self.status = format!("made {id}");
                    self.selected = Some(id);
                    self.new_id.clear();
                }
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let poll = time::every(Duration::from_secs(1)).map(|_| Message::Poll);
        let drops = event::listen_with(|e, _, _| match e {
            iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::Install(Some(path))),
            _ => None,
        });
        Subscription::batch([poll, drops])
    }

    fn view(&self) -> Element<'_, Message> {
        let top = row![
            text(self.paths.mods_dir.display().to_string()).style(text::secondary),
            space::horizontal(),
            button("Refresh").style(button::secondary).on_press(Message::Refresh),
            button("Open folder").style(button::secondary).on_press(Message::Open(self.paths.mods_dir.clone())),
            button("Launch").on_press_maybe(self.paths.game_exe.is_some().then_some(Message::Launch)),
        ]
        .spacing(8)
        .align_y(Center);

        let body = row![
            container(self.list()).width(360),
            rule::vertical(1),
            container(self.details()).width(Fill).padding([0, 12]),
        ]
        .height(Fill);

        let creatable = !self.new_id.trim().is_empty();
        let bottom = row![
            button("Install zip").style(button::secondary).on_press(Message::PickZip),
            button("Install folder").style(button::secondary).on_press(Message::PickFolder),
            space::horizontal(),
            text_input("new mod id", &self.new_id).on_input(Message::NewId).on_submit(Message::Create).width(180),
            checkbox(self.new_code).label("code").on_toggle(Message::NewCode),
            button("Create").on_press_maybe(creatable.then_some(Message::Create)),
        ]
        .spacing(8)
        .align_y(Center);

        column![
            top,
            rule::horizontal(1),
            body,
            rule::horizontal(1),
            bottom,
            text(self.status.as_str()).size(13).style(text::secondary),
        ]
        .spacing(10)
        .padding(12)
        .into()
    }

    fn list(&self) -> Element<'_, Message> {
        if self.mods.is_empty() {
            return text("no mods").style(text::secondary).into();
        }
        let count = self.mods.len();
        let mut list = column![].spacing(2);
        for m in &self.mods {
            let id = m.id.clone();
            let style: fn(&Theme, button::Status) -> button::Style =
                if self.selected.as_ref() == Some(&m.id) { button::primary } else { button::text };
            let label = format!("{}. {} {} {}", m.position + 1, m.display_name(), m.version(), m.mark());
            let toggle_id = id.clone();
            list = list.push(
                row![
                    checkbox(m.enabled).on_toggle(move |on| Message::Toggle(toggle_id.clone(), on)),
                    button(text(label.trim_end().to_string())).width(Fill).style(style).on_press(Message::Select(id.clone())),
                    button("↑").style(button::text).on_press_maybe((m.position > 0).then(|| Message::Move(id.clone(), m.position - 1))),
                    button("↓").style(button::text).on_press_maybe((m.position + 1 < count).then(|| Message::Move(id.clone(), m.position + 1))),
                ]
                .spacing(4)
                .align_y(Center),
            );
        }
        scrollable(list).into()
    }

    fn details(&self) -> Element<'_, Message> {
        let Some(m) = self.selected.as_ref().and_then(|id| self.mods.iter().find(|m| &m.id == id)) else {
            return space().into();
        };
        let mut col = column![
            text(format!("{} {}", m.display_name(), m.version())).size(22),
            text(m.id.as_str()).style(text::secondary),
        ]
        .spacing(6);
        if let Some(man) = &m.manifest {
            if let Some(d) = &man.description {
                col = col.push(text(d.as_str()));
            }
            for (label, list) in [("by", &man.authors), ("needs", &man.depends), ("conflicts with", &man.conflicts)] {
                if !list.is_empty() {
                    col = col.push(text(format!("{label} {}", list.join(", "))));
                }
            }
        }
        let parts: Vec<&str> = [(m.has_files, "files"), (m.has_code, "code")].iter().filter(|p| p.0).map(|p| p.1).collect();
        if !parts.is_empty() {
            col = col.push(text(format!("has {}", parts.join(" + "))));
        }
        for p in &m.problems {
            col = col.push(text(p.as_str()).style(text::danger));
        }
        for w in &m.warnings {
            col = col.push(text(w.as_str()).style(text::warning));
        }
        let remove = if self.confirm_remove { "Confirm" } else { "Remove" };
        col.push(space().height(8))
            .push(
                row![
                    button("Open").style(button::secondary).on_press(Message::Open(m.folder.clone())),
                    button(remove).style(button::danger).on_press(Message::Remove(m.id.clone())),
                ]
                .spacing(8),
            )
            .into()
    }
}

fn open_path(path: &Path) {
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(path).spawn();
}
