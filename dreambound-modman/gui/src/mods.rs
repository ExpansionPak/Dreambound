use iced::widget::{button, checkbox, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Subscription, Task, Theme, event, time, window};
use modman_core::remote::{self, Check, Remote};
use modman_core::{Fingerprint, ModInfo, Mods as ModList, Paths, fingerprint};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum Msg {
    Poll,
    Refresh,
    Open(PathBuf),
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
    ShowGet(bool),
    CheckUpdates,
    Checked(Check),
    UpdateAll,
    UpdateOne(String),
    Get(Remote),
    Done(Result<Vec<String>, String>),
    RepoInput(String),
    AddRepo,
    RemoveRepo(String),
}

pub struct Mods {
    paths: Paths,
    mods: Vec<ModInfo>,
    selected: Option<String>,
    status: String,
    new_id: String,
    new_code: bool,
    confirm_remove: bool,
    stamp: Fingerprint,
    check: Check,
    busy: Option<String>,
    show_get: bool,
    repo_input: String,
}

impl Mods {
    pub fn new(paths: Paths) -> Self {
        let mut app = Self {
            paths,
            mods: Vec::new(),
            selected: None,
            status: String::new(),
            new_id: String::new(),
            new_code: false,
            confirm_remove: false,
            stamp: Vec::new(),
            check: Check::default(),
            busy: None,
            show_get: false,
            repo_input: String::new(),
        };
        app.reload();
        app
    }

    pub fn updates(&self) -> usize {
        self.check.updates.len()
    }

    // stock mods are offered by the wizard, here just follow the repo
    pub fn startup(&mut self) -> Task<crate::Message> {
        let _ = remote::seed(&self.paths.mods_dir);
        self.start_check()
    }

    fn start_check(&mut self) -> Task<crate::Message> {
        let dir = self.paths.mods_dir.clone();
        Task::perform(blocking(move || remote::check(&dir)), |c| crate::Message::Mods(Msg::Checked(c)))
    }

    fn run(&mut self, label: &str, job: impl FnOnce() -> anyhow::Result<Vec<String>> + Send + 'static) -> Task<crate::Message> {
        self.busy = Some(label.to_string());
        Task::perform(blocking(move || job().map_err(|e| format!("{e:#}"))), |r| crate::Message::Mods(Msg::Done(r)))
    }

    pub fn enabled(&self) -> usize {
        self.mods.iter().filter(|m| m.enabled).count()
    }

    pub fn reload(&mut self) {
        self.stamp = fingerprint(&self.paths.mods_dir);
        match ModList::open(&self.paths.mods_dir) {
            Ok(m) => self.mods = m.infos(),
            Err(e) => self.status = format!("{e:#}"),
        }
        if self.selected.as_ref().is_some_and(|id| !self.mods.iter().any(|m| &m.id == id)) {
            self.selected = None;
        }
    }

    fn change<T>(&mut self, f: impl FnOnce(&mut ModList) -> anyhow::Result<T>) -> Option<T> {
        let result = ModList::open(&self.paths.mods_dir).and_then(|mut m| {
            let value = f(&mut m)?;
            m.save()?;
            Ok(value)
        });
        self.reload();
        result.map_err(|e| self.status = format!("{e:#}")).ok()
    }

    pub fn update(&mut self, message: Msg) -> Task<crate::Message> {
        match message {
            Msg::ShowGet(on) => self.show_get = on,
            Msg::CheckUpdates => {
                self.busy = Some("Checking...".into());
                return self.start_check();
            }
            Msg::Checked(check) => {
                if self.busy.as_deref() == Some("Checking...") {
                    self.busy = None;
                }
                self.check = check;
            }
            Msg::UpdateAll if self.busy.is_none() => {
                let dir = self.paths.mods_dir.clone();
                let updates = self.check.updates.clone();
                return self.run("Updating...", move || {
                    updates.iter().map(|u| remote::install(&dir, &u.remote)).collect()
                });
            }
            Msg::UpdateOne(id) if self.busy.is_none() => {
                let Some(u) = self.check.updates.iter().find(|u| u.id == id).cloned() else { return Task::none() };
                let dir = self.paths.mods_dir.clone();
                return self.run("Updating...", move || remote::install(&dir, &u.remote).map(|id| vec![id]));
            }
            Msg::Get(r) if self.busy.is_none() => {
                let dir = self.paths.mods_dir.clone();
                return self.run("Installing...", move || remote::install(&dir, &r).map(|id| vec![id]));
            }
            Msg::UpdateAll | Msg::UpdateOne(_) | Msg::Get(_) => {}
            Msg::Done(result) => {
                self.busy = None;
                self.status = match result {
                    Ok(ids) if ids.is_empty() => "Nothing to install.".into(),
                    Ok(ids) => format!("Installed {}", ids.join(", ")),
                    Err(e) => e,
                };
                self.reload();
                return self.start_check();
            }
            Msg::RepoInput(s) => self.repo_input = s,
            Msg::AddRepo => {
                match remote::add_repo(&self.paths.mods_dir, &self.repo_input) {
                    Ok(repo) => {
                        self.status = format!("Added {repo}");
                        self.repo_input.clear();
                        return self.start_check();
                    }
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
            Msg::RemoveRepo(repo) => {
                match remote::remove_repo(&self.paths.mods_dir, &repo) {
                    Ok(()) => {
                        self.status = format!("Removed {repo}");
                        return self.start_check();
                    }
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
            Msg::Poll => {
                if fingerprint(&self.paths.mods_dir) != self.stamp {
                    self.reload();
                }
            }
            Msg::Refresh => self.reload(),
            Msg::Open(path) => {
                let _ = std::fs::create_dir_all(&path);
                open_path(&path);
            }
            Msg::Select(id) => {
                self.selected = Some(id);
                self.confirm_remove = false;
            }
            Msg::Toggle(id, on) => {
                if self.change(|m| m.set_enabled(&id, on)).is_some() {
                    self.status = format!("{} {id}", if on { "enabled" } else { "disabled" });
                }
            }
            Msg::Move(id, to) => {
                if self.change(|m| m.move_to(&id, to)).is_some() {
                    self.status = format!("moved {id}");
                }
            }
            Msg::Remove(_) if !self.confirm_remove => self.confirm_remove = true,
            Msg::Remove(id) => {
                self.confirm_remove = false;
                if self.change(|m| m.remove(&id)).is_some() {
                    self.status = format!("removed {id}");
                }
            }
            Msg::PickZip => {
                let pick = rfd::AsyncFileDialog::new().add_filter("zip", &["zip"]).pick_file();
                return Task::perform(pick, |f| crate::Message::Mods(Msg::Install(f.map(|f| f.path().to_path_buf()))));
            }
            Msg::PickFolder => {
                let pick = rfd::AsyncFileDialog::new().pick_folder();
                return Task::perform(pick, |f| crate::Message::Mods(Msg::Install(f.map(|f| f.path().to_path_buf()))));
            }
            Msg::Install(None) => {}
            Msg::Install(Some(path)) => {
                if let Some(id) = self.change(|m| m.install(&path, true, false)) {
                    self.status = format!("installed {id}");
                    self.selected = Some(id);
                }
            }
            Msg::NewId(id) => self.new_id = id,
            Msg::NewCode(on) => self.new_code = on,
            Msg::Create => {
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

    pub fn subscription(&self) -> Subscription<crate::Message> {
        let poll = time::every(Duration::from_secs(1)).map(|_| crate::Message::Mods(Msg::Poll));
        let drops = event::listen_with(|e, _, _| match e {
            iced::Event::Window(window::Event::FileDropped(path)) => Some(crate::Message::Mods(Msg::Install(Some(path)))),
            _ => None,
        });
        Subscription::batch([poll, drops])
    }

    pub fn view(&self) -> Element<'_, crate::Message> {
        self.inner().map(crate::Message::Mods)
    }

    fn inner(&self) -> Element<'_, Msg> {
        let get_style: fn(&Theme, button::Status) -> button::Style = if self.show_get { button::primary } else { button::secondary };
        let top = row![
            text(self.paths.mods_dir.display().to_string()).style(text::secondary),
            space::horizontal(),
            button("Get mods").style(get_style).on_press(Msg::ShowGet(!self.show_get)),
            button("Refresh").style(button::secondary).on_press(Msg::Refresh),
            button("Open folder").style(button::secondary).on_press(Msg::Open(self.paths.mods_dir.clone())),
        ]
        .spacing(8)
        .align_y(Center);

        let body: Element<'_, Msg> = if self.show_get {
            container(self.get_view()).height(Fill).into()
        } else {
            row![
                container(self.list()).width(360),
                rule::vertical(1),
                container(self.details()).width(Fill).padding([0, 12]),
            ]
            .height(Fill)
            .into()
        };

        let creatable = !self.new_id.trim().is_empty();
        let bottom = row![
            button("Install zip").style(button::secondary).on_press(Msg::PickZip),
            button("Install folder").style(button::secondary).on_press(Msg::PickFolder),
            space::horizontal(),
            text_input("new mod id", &self.new_id).on_input(Msg::NewId).on_submit(Msg::Create).width(180),
            checkbox(self.new_code).label("code").on_toggle(Msg::NewCode),
            button("Create").on_press_maybe(creatable.then_some(Msg::Create)),
        ]
        .spacing(8)
        .align_y(Center);

        let mut page = column![top].spacing(10);
        if !self.check.updates.is_empty() {
            let list: Vec<String> =
                self.check.updates.iter().map(|u| format!("{} {} -> {}", u.name, u.from, u.remote.version)).collect();
            page = page.push(
                row![
                    text(format!("Mod updates available: {}", list.join(", "))).width(Fill),
                    button("Update all").on_press_maybe(self.busy.is_none().then_some(Msg::UpdateAll)),
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        let status = self.busy.as_deref().unwrap_or(self.status.as_str());
        page.push(column![
            rule::horizontal(1),
            body,
            rule::horizontal(1),
            bottom,
            text(status).size(13).style(text::secondary),
        ]
        .spacing(10))
        .padding(12)
        .into()
    }

    fn get_view(&self) -> Element<'_, Msg> {
        let mut col = column![text("Repos").size(18)].spacing(8);
        for repo in remote::repos(&self.paths.mods_dir) {
            col = col.push(
                row![
                    text(repo.clone()).width(Fill),
                    button("Remove").style(button::secondary).on_press(Msg::RemoveRepo(repo)),
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        let addable = !self.repo_input.trim().is_empty();
        col = col.push(
            row![
                text_input("github.com/owner/repo", &self.repo_input).on_input(Msg::RepoInput).on_submit(Msg::AddRepo),
                button("Add").on_press_maybe(addable.then_some(Msg::AddRepo)),
                button("Check for updates").style(button::secondary).on_press_maybe(self.busy.is_none().then_some(Msg::CheckUpdates)),
            ]
            .spacing(8)
            .align_y(Center),
        );
        for e in &self.check.errors {
            col = col.push(text(e.as_str()).style(text::danger));
        }
        col = col.push(space().height(8)).push(text("Not installed").size(18));
        if self.check.available.is_empty() {
            col = col.push(text("Nothing new.").style(text::secondary));
        }
        for r in &self.check.available {
            let mut info = column![text(format!("{} {}", r.name, r.version))].spacing(2);
            if !r.description.is_empty() {
                info = info.push(text(r.description.as_str()).size(13));
            }
            info = info.push(text(r.repo.as_str()).size(12).style(text::secondary));
            col = col.push(
                row![
                    info.width(Fill),
                    button("Install").on_press_maybe(self.busy.is_none().then(|| Msg::Get(r.clone()))),
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        scrollable(col).into()
    }

    fn list(&self) -> Element<'_, Msg> {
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
                    checkbox(m.enabled).on_toggle(move |on| Msg::Toggle(toggle_id.clone(), on)),
                    button(text(label.trim_end().to_string())).width(Fill).style(style).on_press(Msg::Select(id.clone())),
                    button("↑").style(button::text).on_press_maybe((m.position > 0).then(|| Msg::Move(id.clone(), m.position - 1))),
                    button("↓").style(button::text).on_press_maybe((m.position + 1 < count).then(|| Msg::Move(id.clone(), m.position + 1))),
                ]
                .spacing(4)
                .align_y(Center),
            );
        }
        scrollable(list).into()
    }

    fn details(&self) -> Element<'_, Msg> {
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
        let parts: Vec<&str> = [(m.has_files, "files"), (m.has_textures, "textures"), (m.has_code, "code")].iter().filter(|p| p.0).map(|p| p.1).collect();
        if !parts.is_empty() {
            col = col.push(text(format!("has {}", parts.join(" + "))));
        }
        for p in &m.problems {
            col = col.push(text(p.as_str()).style(text::danger));
        }
        for w in &m.warnings {
            col = col.push(text(w.as_str()).style(text::warning));
        }
        if let Some(u) = self.check.updates.iter().find(|u| u.id == m.id) {
            col = col.push(
                button(text(format!("Update to {}", u.remote.version)))
                    .on_press_maybe(self.busy.is_none().then(|| Msg::UpdateOne(m.id.clone()))),
            );
        }
        let remove = if self.confirm_remove { "Confirm" } else { "Remove" };
        col.push(space().height(8))
            .push(
                row![
                    button("Open").style(button::secondary).on_press(Msg::Open(m.folder.clone())),
                    button(remove).style(button::danger).on_press(Msg::Remove(m.id.clone())),
                ]
                .spacing(8),
            )
            .into()
    }
}

pub async fn blocking<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(job).await.expect("worker panicked")
}

pub fn open_path(path: &Path) {
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(path).spawn();
}
