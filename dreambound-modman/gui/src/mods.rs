use crate::skin::{self, Tone, at, boxed, pop, skip};
use iced::widget::{button, column, container, row, scrollable, space, stack, text, text_input};
use iced::{Center, Color, Element, Fill, Subscription, Task, event, time, window};
use modman_core::install;
use modman_core::remote::{self, Check, Remote};
use modman_core::{CodeMod, Fingerprint, ModInfo, Mods as ModList, Paths, fingerprint};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// what gets installed after a yes
#[derive(Debug, Clone)]
pub enum Pick {
    Page(Remote),
    File(PathBuf),
}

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
    StockUpdated(String),
    UpdateAll,
    UpdateOne(String),
    Get(Remote),
    Risky(Pick, CodeMod),
    GetAnyway(bool),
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
    updating_stock: bool,
    show_get: bool,
    repo_input: String,
    risky: Option<(Pick, CodeMod)>,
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
            updating_stock: false,
            risky: None,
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

    /// RecompLauncher players get new versions of our own mods without asking, before the game starts
    pub fn update_stock(&mut self) -> Task<crate::Message> {
        let _ = remote::seed(&self.paths.mods_dir);
        self.busy = Some("Updating the stock mods...".into());
        self.updating_stock = true;
        let dir = self.paths.mods_dir.clone();
        let job = move || {
            let mut said = Vec::new();
            remote::update_stock(&dir, |text| {
                crate::headless::line(&text);
                said.push(text);
            });
            said.join(". ")
        };
        Task::perform(detached(job), |s| crate::Message::Mods(Msg::StockUpdated(s)))
    }

    pub fn updating_stock(&self) -> bool {
        self.updating_stock
    }

    fn start_check(&mut self) -> Task<crate::Message> {
        let dir = self.paths.mods_dir.clone();
        let job = move || remote::check(&dir);
        let done = |c| crate::Message::Mods(Msg::Checked(c));
        if install::by_launcher() { Task::perform(detached(job), done) } else { Task::perform(blocking(job), done) }
    }

    fn run(&mut self, label: &str, job: impl FnOnce() -> anyhow::Result<Vec<String>> + Send + 'static) -> Task<crate::Message> {
        self.busy = Some(label.to_string());
        Task::perform(blocking(move || job().map_err(|e| format!("{e:#}"))), |r| crate::Message::Mods(Msg::Done(r)))
    }

    fn get(&mut self, label: &str, r: Remote, code_ok: bool) -> Task<crate::Message> {
        self.busy = Some(label.to_string());
        let dir = self.paths.mods_dir.clone();
        let job = move || match remote::install(&dir, &r, code_ok) {
            Ok(id) => Msg::Done(Ok(vec![id])),
            Err(e) => match e.downcast_ref::<CodeMod>() {
                Some(c) => Msg::Risky(Pick::Page(r), c.clone()),
                None => Msg::Done(Err(format!("{e:#}"))),
            },
        };
        Task::perform(blocking(job), crate::Message::Mods)
    }

    fn install_file(&mut self, path: PathBuf, code_ok: bool) {
        let result = ModList::open(&self.paths.mods_dir).and_then(|mut m| {
            let id = m.install(&path, true, false, code_ok)?;
            m.save()?;
            Ok(id)
        });
        self.reload();
        match result {
            Ok(id) => {
                self.status = format!("installed {id}");
                self.selected = Some(id);
            }
            Err(e) => match e.downcast_ref::<CodeMod>() {
                Some(c) => self.risky = Some((Pick::File(path), c.clone())),
                None => self.status = format!("{e:#}"),
            },
        }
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
            Msg::StockUpdated(said) => {
                self.busy = None;
                self.updating_stock = false;
                self.status = said;
                self.reload();
                return self.start_check();
            }
            Msg::UpdateAll if self.busy.is_none() => {
                let dir = self.paths.mods_dir.clone();
                // other pages ask one by one
                let updates: Vec<_> = self.check.updates.iter().filter(|u| u.remote.official()).cloned().collect();
                if updates.is_empty() {
                    self.status = "These aren't from us, update them one by one.".into();
                    return Task::none();
                }
                return self.run("Updating...", move || {
                    updates.iter().map(|u| remote::install(&dir, &u.remote, false)).collect()
                });
            }
            Msg::UpdateOne(id) if self.busy.is_none() => {
                let Some(u) = self.check.updates.iter().find(|u| u.id == id).cloned() else { return Task::none() };
                return self.get("Updating...", u.remote, false);
            }
            Msg::Get(r) if self.busy.is_none() => return self.get("Installing...", r, false),
            Msg::Risky(pick, code) => {
                self.busy = None;
                self.risky = Some((pick, code));
            }
            Msg::GetAnyway(yes) => match self.risky.take() {
                Some((Pick::Page(r), _)) if yes => return self.get("Installing...", r, true),
                Some((Pick::File(path), _)) if yes => self.install_file(path, true),
                _ => {}
            },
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
                // one question at a time
                if self.risky.is_none() {
                    self.install_file(path, false);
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
        // the toolbar moves up a little to make room for the updates banner
        let banner = !self.check.updates.is_empty();
        let mut layers: Vec<Element<'_, Msg>> = vec![skin::strip(
            328.0,
            if banner { 160.0 } else { 184.0 },
            924.0,
            row![
                skip(self.paths.mods_dir.display().to_string(), 14.0, skin::BROWN).width(Fill),
                skin::small(if self.show_get { "Installed" } else { "Get mods" }, Tone::Gold, Some(Msg::ShowGet(!self.show_get))),
                skin::small("Refresh", Tone::Blue, Some(Msg::Refresh)),
                skin::small("Open folder", Tone::Blue, Some(Msg::Open(self.paths.mods_dir.clone()))),
            ]
            .spacing(8)
            .align_y(Center),
        )];
        if banner {
            let list: Vec<String> =
                self.check.updates.iter().map(|u| format!("{} {} → {}", u.name, u.from, u.remote.version)).collect();
            layers.push(at(308.0, 184.0, skin::tex::<Msg>(&skin::BANNER, 948.0, 50.0)));
            layers.push(skin::strip(
                330.0,
                209.0,
                904.0,
                row![
                    pop(format!("Mod updates available: {}", list.join(", ")), 16.0, Color::from_rgb8(0x5a, 0x3a, 0x00)).width(Fill),
                    skin::small("Update all", Tone::Blue, self.busy.is_none().then_some(Msg::UpdateAll)),
                ]
                .spacing(8)
                .align_y(Center),
            ));
        }
        let (y, h) = (236.0, 380.0);
        if let Some((_, code)) = &self.risky {
            layers.push(skin::window(&skin::PANEL_WIDE, 22.0, y, 1236.0, h, pop("Code mod", 24.0, skin::BAND_TEXT).into()));
            layers.push(skin::inside(22.0, y, 1236.0, h, self.risky_view(code)));
        } else if self.show_get {
            layers.push(skin::window(&skin::PANEL_WIDE, 22.0, y, 1236.0, h, pop("Get mods", 24.0, skin::BAND_TEXT).into()));
            layers.push(skin::inside(22.0, y, 1236.0, h, self.get_view()));
        } else if self.mods.is_empty() {
            layers.push(skin::window(&skin::PANEL_WIDE, 22.0, y, 1236.0, h, pop("Mods", 24.0, skin::BAND_TEXT).into()));
            layers.push(skin::inside(
                22.0,
                y,
                1236.0,
                h,
                container(
                    column![
                        skin::star::<Msg>(false, 72.0),
                        pop("No mods yet", 26.0, skin::BROWN),
                        skip("Get some from a repo, or install a zip or folder below.", 16.0, skin::MUTED),
                        skin::small("Get mods", Tone::Gold, Some(Msg::ShowGet(true))),
                    ]
                    .spacing(12)
                    .align_x(Center),
                )
                .center(Fill),
            ));
        } else {
            layers.push(boxed(22.0, y + 3.0, 610.0, h - 7.0, self.list()));
            let title: Element<'_, Msg> = match self.selected.as_ref().and_then(|id| self.mods.iter().find(|m| &m.id == id)) {
                Some(m) => row![pop(m.display_name(), 24.0, skin::BAND_TEXT), skip(m.version(), 16.0, skin::BAND_TEXT)]
                    .spacing(8)
                    .align_y(Center)
                    .into(),
                None => pop("Details", 24.0, skin::BAND_TEXT).into(),
            };
            layers.push(skin::window(&skin::PANEL_MODS, 638.0, y, 620.0, h, title));
            layers.push(skin::inside(638.0, y, 620.0, h, self.details()));
        }
        let status = self.busy.as_deref().unwrap_or(self.status.as_str());
        layers.push(skin::strip(30.0, 638.0, 840.0, skip(status, 14.0, skin::BROWN)));
        let creatable = !self.new_id.trim().is_empty();
        layers.push(skin::foot(
            row![
                skin::small("Install zip", Tone::Gold, Some(Msg::PickZip)),
                skin::small("Install folder", Tone::Gold, Some(Msg::PickFolder)),
                text_input("new mod id", &self.new_id)
                    .on_input(Msg::NewId)
                    .on_submit(Msg::Create)
                    .width(170)
                    .padding([5, 12])
                    .size(14)
                    .style(skin::field),
                button(row![skin::star::<Msg>(self.new_code, 22.0), pop("Code", 15.0, skin::BROWN)].spacing(4).align_y(Center))
                    .padding(2)
                    .style(skin::clear)
                    .on_press(Msg::NewCode(!self.new_code)),
                skin::small("Create", Tone::Blue, creatable.then_some(Msg::Create)),
            ]
            .spacing(8)
            .align_y(Center),
        ));
        stack(layers).into()
    }

    fn risky_view(&self, code: &CodeMod) -> Element<'_, Msg> {
        let [title, from, what, unchecked] = code.warning();
        column![
            pop(title, 30.0, skin::RED),
            skip(from, 16.0, skin::BROWN),
            skip(what, 16.0, skin::BROWN),
            skip(unchecked, 16.0, skin::BROWN),
            row![
                skin::small("No, don't install it", Tone::Gold, Some(Msg::GetAnyway(false))),
                skin::small("Yes, I trust this person", Tone::Red, self.busy.is_none().then_some(Msg::GetAnyway(true))),
            ]
            .spacing(12),
        ]
        .spacing(14)
        .into()
    }

    fn get_view(&self) -> Element<'_, Msg> {
        let mut col = column![pop("Repos", 18.0, skin::GOLD_TEXT)].spacing(8);
        for repo in remote::repos(&self.paths.mods_dir) {
            col = col.push(
                row![skip(repo.clone(), 14.5, skin::BROWN).width(Fill), skin::small("Remove", Tone::Red, Some(Msg::RemoveRepo(repo)))]
                    .spacing(8)
                    .align_y(Center),
            );
        }
        let addable = !self.repo_input.trim().is_empty();
        col = col.push(
            row![
                text_input("github.com/owner/repo", &self.repo_input)
                    .on_input(Msg::RepoInput)
                    .on_submit(Msg::AddRepo)
                    .padding([5, 12])
                    .size(14)
                    .style(skin::field),
                skin::small("Add", Tone::Gold, addable.then_some(Msg::AddRepo)),
                skin::small("Check for updates", Tone::Blue, self.busy.is_none().then_some(Msg::CheckUpdates)),
            ]
            .spacing(8)
            .align_y(Center),
        );
        for e in &self.check.errors {
            col = col.push(skip(e.as_str(), 14.5, skin::RED));
        }
        col = col.push(space().height(4)).push(pop("Not installed", 18.0, skin::GOLD_TEXT));
        if self.check.available.is_empty() {
            col = col.push(skip("Nothing new.", 14.5, skin::MUTED));
        }
        for r in &self.check.available {
            let mut info = column![pop(format!("{} {}", r.name, r.version), 17.0, skin::BROWN)].spacing(2);
            if !r.description.is_empty() {
                info = info.push(skip(r.description.as_str(), 14.5, skin::BROWN));
            }
            info = info.push(skip(r.repo.as_str(), 13.0, skin::MUTED));
            col = col.push(
                container(
                    row![info.width(Fill), skin::small("Install", Tone::Blue, self.busy.is_none().then(|| Msg::Get(r.clone())))]
                        .spacing(8)
                        .align_y(Center),
                )
                .padding([6, 10])
                .style(skin::note),
            );
        }
        scrollable(col.padding(iced::Padding { right: 12.0, ..Default::default() })).into()
    }

    fn list(&self) -> Element<'_, Msg> {
        let count = self.mods.len();
        let mut list = column![].spacing(8).padding(iced::Padding { top: 2.0, bottom: 4.0, left: 6.0, right: 14.0 });
        let nudge = |label: &'static str, msg: Option<Msg>| {
            button(container(text(label).size(12).line_height(1.0).color(Color::WHITE)).center(24)).padding(0).on_press_maybe(msg).style(|_, status| {
                skin::solid(
                    Color::from_rgba8(0xff, 0xff, 0xff, 0.22),
                    Color::from_rgba8(0xff, 0xff, 0xff, 0.4),
                    Color::TRANSPARENT,
                    12.0,
                    0.0,
                    status,
                )
            })
        };
        for m in &self.mods {
            let id = m.id.clone();
            let selected = self.selected.as_ref() == Some(&m.id);
            let toggle_id = id.clone();
            let star = button(skin::star::<Msg>(m.enabled, 32.0))
                .padding(0)
                .style(skin::clear)
                .on_press(Msg::Toggle(toggle_id, !m.enabled));
            let mut name = row![
                pop(format!("{}.", m.position + 1), 15.0, Color::from_rgba8(0xff, 0xff, 0xff, 0.8)),
                pop(m.display_name(), 18.0, Color::WHITE),
                skip(m.version(), 14.0, Color::from_rgba8(0xff, 0xff, 0xff, 0.85)),
            ]
            .spacing(6)
            .align_y(Center)
            .width(Fill);
            if self.check.updates.iter().any(|u| u.id == m.id) {
                name = name.push(skin::chip::<Msg>("Update".into(), skin::GOLD));
            }
            let mark = m.mark();
            if !mark.is_empty() {
                name = name.push(pop(mark, 13.0, Color::WHITE));
            }
            list = list.push(
                button(
                    row![
                        star,
                        name,
                        nudge("▲", (m.position > 0).then(|| Msg::Move(id.clone(), m.position - 1))),
                        nudge("▼", (m.position + 1 < count).then(|| Msg::Move(id.clone(), m.position + 1))),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .width(Fill)
                .height(44)
                .padding([4, 12])
                .style(skin::list_pill(selected, !m.enabled))
                .on_press(Msg::Select(id.clone())),
            );
        }
        scrollable(list).into()
    }

    fn details(&self) -> Element<'_, Msg> {
        let Some(m) = self.selected.as_ref().and_then(|id| self.mods.iter().find(|m| &m.id == id)) else {
            return container(skip("Pick a mod on the left to see it here.", 16.0, skin::MUTED)).center(Fill).into();
        };
        let mut col = column![skip(m.id.as_str(), 13.0, skin::MUTED)].spacing(7);
        if let Some(man) = &m.manifest {
            if let Some(d) = &man.description {
                col = col.push(skip(d.as_str(), 15.5, skin::BROWN));
            }
            for (label, list) in [("By", &man.authors), ("Needs", &man.depends), ("Conflicts with", &man.conflicts)] {
                if !list.is_empty() {
                    col = col.push(row![pop(label, 14.5, skin::GOLD_TEXT), skip(list.join(", "), 14.5, skin::BROWN)].spacing(6).align_y(Center));
                }
            }
        }
        let parts: Vec<&str> = [(m.has_files, "files"), (m.has_textures, "textures"), (m.has_code, "code")].iter().filter(|p| p.0).map(|p| p.1).collect();
        if !parts.is_empty() {
            col = col.push(row![pop("Has", 14.5, skin::GOLD_TEXT), skip(parts.join(" + "), 14.5, skin::BROWN)].spacing(6).align_y(Center));
        }
        for p in &m.problems {
            col = col.push(skip(p.as_str(), 14.5, skin::RED));
        }
        for w in &m.warnings {
            col = col.push(skip(w.as_str(), 14.5, Color::from_rgb8(0xa0, 0x6a, 0x00)));
        }
        if let Some(u) = self.check.updates.iter().find(|u| u.id == m.id) {
            col = col.push(
                container(
                    row![
                        skin::star::<Msg>(true, 26.0),
                        skip(format!("Version {} is ready.", u.remote.version), 14.5, skin::BROWN).width(Fill),
                        skin::small(format!("Update to {}", u.remote.version), Tone::Blue, self.busy.is_none().then(|| Msg::UpdateOne(m.id.clone()))),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .padding([6, 10])
                .style(skin::note),
            );
        }
        let remove = if self.confirm_remove { "Confirm remove" } else { "Remove" };
        let col = col.push(
            row![
                skin::small("Open", Tone::Blue, Some(Msg::Open(m.folder.clone()))),
                skin::small(remove, Tone::Red, Some(Msg::Remove(m.id.clone()))),
            ]
            .spacing(8),
        );
        scrollable(col).width(Fill).into()
    }
}

pub async fn blocking<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(job).await.expect("worker panicked")
}

// the window waits for the blocking ones when it closes, up to a minute with a bad connection.
// RecompLauncher would show the game as running until then
async fn detached<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, done) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(job());
    });
    done.await.expect("worker panicked")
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
