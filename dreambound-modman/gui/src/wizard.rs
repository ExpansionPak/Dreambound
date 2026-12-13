use crate::Message;
use iced::animation::Easing;
use iced::widget::{button, checkbox, column, container, progress_bar, row, rule, space, text, text_input};
use iced::{Animation, Center, Element, Fill, Padding, Task, Theme};
use modman_core::install::{self, DiscInfo, Install, Progress, human_size};
use modman_core::remote::{self, Remote};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Location,
    Disc,
    Mods,
    Installing,
    Done,
}

const STEPS: [(Step, &str); 5] = [
    (Step::Location, "Location"),
    (Step::Disc, "Disc"),
    (Step::Mods, "Mods"),
    (Step::Installing, "Install"),
    (Step::Done, "Done"),
];

#[derive(Debug, Clone)]
pub enum Msg {
    Location(String),
    Browse,
    Browsed(Option<PathBuf>),
    Shortcut(bool),
    Next,
    Back,
    PickImage,
    PickFolder,
    Picked(Option<(PathBuf, bool)>),
    Inspected(Result<DiscInfo, String>),
    Install,
    StockFetched(Result<Vec<Remote>, String>),
    StockToggle(bool),
    Cancel,
    Play,
    Finish,
}

pub enum Outcome {
    Main(Install),
    Play(Install),
    Abort,
}

struct Job {
    copy: Arc<Progress>,
    extract: Arc<Progress>,
    stage: Arc<AtomicU8>,
    result: Arc<Mutex<Option<Result<(), String>>>>,
    warning: Arc<Mutex<Option<String>>>,
    copies: bool,
    extracts: bool,
    mods: bool,
}

pub struct Wizard {
    step: Step,
    slide: Animation<bool>,
    location: String,
    shortcut: bool,
    disc: Option<DiscInfo>,
    reading: bool,
    error: Option<String>,
    existing: Option<Install>,
    can_abort: bool,
    job: Option<Job>,
    shown: [f32; 2],
    warning: Option<String>,
    outcome: Option<Outcome>,
    stock: Option<Result<Vec<Remote>, String>>,
    stock_install: bool,
}

fn slide_in() -> Animation<bool> {
    Animation::new(false).duration(Duration::from_millis(260)).easing(Easing::EaseOutCubic).go(true, Instant::now())
}

impl Wizard {
    pub fn fresh() -> Self {
        Self {
            step: Step::Location,
            slide: slide_in(),
            location: install::default_install_dir().display().to_string(),
            shortcut: !cfg!(target_os = "macos"),
            disc: None,
            reading: false,
            error: None,
            existing: None,
            can_abort: false,
            job: None,
            shown: [0.0; 2],
            warning: None,
            outcome: None,
            stock: None,
            stock_install: true,
        }
    }

    pub fn disc_only(existing: Install, can_abort: bool) -> Self {
        Self { step: Step::Disc, location: existing.root.display().to_string(), existing: Some(existing), can_abort, ..Self::fresh() }
    }

    pub fn take_outcome(&mut self) -> Option<Outcome> {
        self.outcome.take()
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.slide.is_animating(now) || self.job.is_some() || self.reading || (self.step == Step::Mods && self.stock.is_none())
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.error = None;
        self.slide = slide_in();
    }

    // asked once per mods folder
    fn asks_mods(&self) -> bool {
        !remote::seeded(&self.target().mods_dir())
    }

    fn target(&self) -> Install {
        self.existing.clone().unwrap_or_else(|| Install::new(PathBuf::from(self.location.trim())))
    }

    pub fn tick(&mut self) {
        let Some(job) = &self.job else { return };
        let targets = [job.copy.fraction(), job.extract.fraction()];
        for (shown, target) in self.shown.iter_mut().zip(targets) {
            *shown += (target - *shown) * 0.18;
            if (target - *shown).abs() < 0.001 {
                *shown = target;
            }
        }
        let done = job.result.lock().ok().and_then(|mut r| r.take());
        if let Some(result) = done {
            let warning = job.warning.lock().ok().and_then(|mut w| w.take());
            self.job = None;
            match result {
                Ok(()) => {
                    self.warning = warning;
                    self.go(Step::Done);
                }
                Err(e) => {
                    self.go(Step::Disc);
                    self.error = Some(e);
                }
            }
        }
    }

    pub fn update(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Location(s) => {
                self.location = s;
                self.error = None;
            }
            Msg::Browse => {
                let pick = rfd::AsyncFileDialog::new().set_title("Install location").pick_folder();
                return Task::perform(pick, |f| Message::Wizard(Msg::Browsed(f.map(|f| f.path().to_path_buf()))));
            }
            Msg::Browsed(Some(dir)) => {
                let dir = if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("dreambound")) { dir } else { dir.join("Dreambound") };
                self.location = dir.display().to_string();
                self.error = None;
            }
            Msg::Browsed(None) => {}
            Msg::Shortcut(on) => self.shortcut = on,
            Msg::Next => {
                let target = self.target();
                if let Err(e) = install::check_install_dir(&target.root) {
                    self.error = Some(e.to_string());
                } else if install::payload_dir().is_none() && !target.is_installed() {
                    self.error =
                        Some("The game files aren't next to the launcher. Extract the whole zip and run Dreambound from there.".into());
                } else {
                    self.go(Step::Disc);
                }
            }
            Msg::Back => match self.step {
                Step::Mods => self.go(Step::Disc),
                Step::Disc if self.existing.is_none() => self.go(Step::Location),
                Step::Disc if self.can_abort => self.outcome = Some(Outcome::Abort),
                _ => {}
            },
            Msg::PickImage => {
                let pick = rfd::AsyncFileDialog::new()
                    .set_title("Disc image")
                    .add_filter("Wii disc image", install::DISC_EXTENSIONS)
                    .pick_file();
                return Task::perform(pick, |f| Message::Wizard(Msg::Picked(f.map(|f| (f.path().to_path_buf(), false)))));
            }
            Msg::PickFolder => {
                let pick = rfd::AsyncFileDialog::new().set_title("Extracted disc folder").pick_folder();
                return Task::perform(pick, |f| Message::Wizard(Msg::Picked(f.map(|f| (f.path().to_path_buf(), true)))));
            }
            Msg::Picked(None) => {}
            Msg::Picked(Some((path, folder))) => {
                self.disc = None;
                self.error = None;
                self.reading = true;
                return Task::perform(
                    blocking(move || {
                        let r = if folder { install::inspect_extracted(&path) } else { install::inspect_disc(&path) };
                        r.map_err(|e| e.to_string())
                    }),
                    |r| Message::Wizard(Msg::Inspected(r)),
                );
            }
            Msg::Inspected(r) => {
                self.reading = false;
                match r {
                    Ok(info) => self.disc = Some(info),
                    Err(e) => self.error = Some(e),
                }
            }
            Msg::Install => {
                if self.step == Step::Disc && self.asks_mods() {
                    self.go(Step::Mods);
                    if self.stock.as_ref().is_none_or(|s| s.is_err()) {
                        self.stock = None;
                        return Task::perform(
                            blocking(|| remote::fetch(remote::STOCK_REPO).map_err(|e| format!("{e:#}"))),
                            |r| Message::Wizard(Msg::StockFetched(r)),
                        );
                    }
                } else if let Some(disc) = self.disc.clone() {
                    self.start(disc);
                }
            }
            Msg::StockFetched(r) => self.stock = Some(r),
            Msg::StockToggle(on) => self.stock_install = on,
            Msg::Cancel => {
                if let Some(job) = &self.job {
                    job.copy.cancel.store(true, Ordering::Relaxed);
                    job.extract.cancel.store(true, Ordering::Relaxed);
                }
            }
            Msg::Play => self.outcome = Some(Outcome::Play(self.target())),
            Msg::Finish => self.outcome = Some(Outcome::Main(self.target())),
        }
        Task::none()
    }

    fn start(&mut self, disc: DiscInfo) {
        let install = self.target();
        let payload = install::payload_dir();
        let copies = self.existing.is_none() && payload.is_some();
        let extracts = !disc.extracted;
        let job = Job {
            copy: Arc::default(),
            extract: Arc::default(),
            stage: Arc::default(),
            result: Arc::default(),
            warning: Arc::default(),
            copies,
            extracts,
            mods: self.step == Step::Mods && self.stock_install && matches!(&self.stock, Some(Ok(l)) if !l.is_empty()),
        };
        let (copy, extract, stage, result, warning) =
            (job.copy.clone(), job.extract.clone(), job.stage.clone(), job.result.clone(), job.warning.clone());
        let shortcut = self.shortcut && self.existing.is_none();
        let asked = self.step == Step::Mods;
        let stock = match &self.stock {
            Some(Ok(list)) if asked && self.stock_install => list.clone(),
            _ => Vec::new(),
        };
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<()> {
                if copies && let Some(payload) = &payload {
                    install::copy_payload(payload, &install, &copy)?;
                }
                stage.store(1, Ordering::Relaxed);
                let data = if disc.extracted {
                    disc.path.clone()
                } else {
                    let out = install.default_data_dir();
                    if let Err(e) = install::extract_disc(&disc.path, &out, &extract) {
                        let _ = std::fs::remove_dir_all(&out);
                        return Err(e);
                    }
                    out
                };
                install.set_dvd_root(&data)?;
                install::remember(&install)?;
                if shortcut && let Err(e) = install::add_shortcut(&install) {
                    *warning.lock().unwrap() = Some(format!("Couldn't add the shortcut: {e:#}"));
                }
                stage.store(2, Ordering::Relaxed);
                if asked {
                    let dir = install.mods_dir();
                    let got = remote::seed(&dir).and_then(|()| stock.iter().try_for_each(|r| remote::install(&dir, r).map(|_| ())));
                    if let Err(e) = got {
                        *warning.lock().unwrap() =
                            Some(format!("Couldn't install the stock mods: {e:#}. You can get them from Mods > Get mods."));
                    }
                }
                Ok(())
            };
            let r = run().map_err(|e| if install::is_canceled(&e) { "Canceled.".to_string() } else { format!("{e:#}") });
            *result.lock().unwrap() = Some(r);
        });
        self.shown = [0.0; 2];
        self.job = Some(job);
        self.go(Step::Installing);
    }

    pub fn view(&self, now: Instant) -> Element<'_, Message> {
        let offset = self.slide.interpolate(36.0, 0.0, now);
        let page = match self.step {
            Step::Location => self.location_page(),
            Step::Disc => self.disc_page(),
            Step::Mods => self.mods_page(),
            Step::Installing => self.installing_page(),
            Step::Done => self.done_page(),
        };
        let mut body = column![].spacing(10);
        if let Some(e) = &self.error {
            body = body.push(text(e.as_str()).style(text::danger));
        }
        column![
            self.steps(),
            rule::horizontal(1),
            container(column![page, body].spacing(14)).padding(Padding { left: offset, ..Padding::ZERO }).height(Fill),
            self.buttons(),
        ]
        .spacing(16)
        .padding(24)
        .into()
    }

    fn steps(&self) -> Element<'_, Message> {
        let shown: Vec<_> = STEPS.iter().filter(|(s, _)| self.existing.is_none() || *s != Step::Location).collect();
        let mut r = row![].spacing(10).align_y(Center);
        for (i, (step, name)) in shown.iter().enumerate() {
            if i > 0 {
                r = r.push(container(rule::horizontal(1)).width(36));
            }
            let mark = if *step < self.step || self.step == Step::Done { "✓".to_string() } else { (i + 1).to_string() };
            let active = *step == self.step;
            let done = *step < self.step || self.step == Step::Done;
            let dot = container(text(mark).size(13).align_x(Center))
                .width(24)
                .height(24)
                .center_x(24)
                .center_y(24)
                .style(move |theme: &Theme| {
                    let p = theme.extended_palette();
                    let (bg, fg) = if active || done {
                        (p.primary.base.color, p.primary.base.text)
                    } else {
                        (p.background.weak.color, p.background.weak.text)
                    };
                    container::Style::default().background(bg).color(fg).border(iced::border::rounded(12))
                });
            let label = text(*name).style(if active { text::default } else { text::secondary });
            r = r.push(row![dot, label].spacing(6).align_y(Center));
        }
        r.into()
    }

    fn location_page(&self) -> Element<'_, Message> {
        let mut col = column![
            text("Install location").size(26),
            row![
                text_input("", &self.location).on_input(|s| Message::Wizard(Msg::Location(s))).on_submit(Message::Wizard(Msg::Next)),
                button("Browse").style(button::secondary).on_press(Message::Wizard(Msg::Browse)),
            ]
            .spacing(8),
        ]
        .spacing(12);
        if !cfg!(target_os = "macos") {
            let label = if cfg!(windows) { "Add to the Start menu" } else { "Add to the app menu" };
            col = col.push(checkbox(self.shortcut).label(label).on_toggle(|b| Message::Wizard(Msg::Shortcut(b))));
        }
        col.into()
    }

    fn disc_page(&self) -> Element<'_, Message> {
        let mut col = column![
            text("Disc image").size(26),
            text("Pick your Kirby's Return to Dream Land disc image. It has to be the US version (SUKE01).").style(text::secondary),
            text("Supported: ISO, WBFS, RVZ, WIA, CISO, GCZ").size(13).style(text::secondary),
            row![
                button("Choose image").on_press_maybe((!self.reading).then_some(Message::Wizard(Msg::PickImage))),
                button("Use an extracted folder")
                    .style(button::secondary)
                    .on_press_maybe((!self.reading).then_some(Message::Wizard(Msg::PickFolder))),
            ]
            .spacing(8),
        ]
        .spacing(12);
        if self.reading {
            col = col.push(text("Reading the disc...").style(text::secondary));
        }
        if let Some(d) = &self.disc {
            let detail = if d.extracted {
                format!("{} · extracted folder", d.id)
            } else {
                format!("{} · {} to extract", d.id, human_size(d.data_size))
            };
            col = col.push(
                container(
                    column![
                        text("Kirby's Return to Dream Land").size(18),
                        text(detail).size(13).style(text::secondary),
                        text(d.path.display().to_string()).size(12).style(text::secondary),
                    ]
                    .spacing(4),
                )
                .padding(12)
                .width(Fill)
                .style(container::rounded_box),
            );
        }
        col.into()
    }

    fn installing_page(&self) -> Element<'_, Message> {
        let mut col = column![text(if self.existing.is_some() { "Extracting disc" } else { "Installing" }).size(26)].spacing(14);
        let Some(job) = &self.job else { return col.into() };
        let stage = job.stage.load(Ordering::Relaxed);
        let bar = |label: &'static str, shown: f32, p: &Progress, active: bool, finished: bool| {
            let done = p.done.load(Ordering::Relaxed);
            let total = p.total.load(Ordering::Relaxed);
            let detail = if finished {
                "Done".to_string()
            } else if active && total > 0 {
                format!("{} / {}", human_size(done), human_size(total))
            } else if active {
                "Starting".to_string()
            } else {
                "Waiting".to_string()
            };
            let current = if active && !finished { p.current.lock().map(|c| c.clone()).unwrap_or_default() } else { String::new() };
            column![
                row![text(label), space::horizontal(), text(detail).size(13).style(text::secondary)],
                progress_bar(0.0..=1.0, if finished { 1.0 } else { shown }).girth(10),
                text(current).size(12).style(text::secondary),
            ]
            .spacing(6)
        };
        if job.copies {
            col = col.push(bar("Copying game files", self.shown[0], &job.copy, stage == 0, stage > 0));
        }
        if job.extracts {
            col = col.push(bar("Extracting disc", self.shown[1], &job.extract, stage == 1, stage > 1));
        } else {
            col = col.push(text("Using the extracted folder you picked.").style(text::secondary));
        }
        if job.mods {
            let detail = if stage > 1 { "Downloading" } else { "Waiting" };
            col = col.push(row![text("Installing stock mods"), space::horizontal(), text(detail).size(13).style(text::secondary)]);
        }
        col.into()
    }

    fn mods_page(&self) -> Element<'_, Message> {
        let mut col = column![text("Mods").size(26), text("Do you want to install the Dreambound stock mods?")].spacing(12);
        match &self.stock {
            None => col = col.push(text("Checking the mod repo...").style(text::secondary)),
            Some(Err(_)) => {
                col = col.push(
                    text("Couldn't reach the mod repo. You can get the mods later from Mods > Get mods.").style(text::warning),
                )
            }
            Some(Ok(list)) => {
                col = col.push(
                    checkbox(self.stock_install).label("Install the stock mods").on_toggle(|b| Message::Wizard(Msg::StockToggle(b))),
                );
                let mut mods = column![].spacing(8);
                for r in list {
                    let mut info = column![text(format!("{} {}", r.name, r.version))].spacing(2);
                    if !r.description.is_empty() {
                        info = info.push(text(r.description.as_str()).size(13).style(text::secondary));
                    }
                    mods = mods.push(info);
                }
                col = col.push(container(mods).padding(12).width(Fill).style(container::rounded_box));
            }
        }
        col.into()
    }

    fn done_page(&self) -> Element<'_, Message> {
        let line = match &self.existing {
            Some(_) => "The disc is set up.".to_string(),
            None => format!("Dreambound is installed in {}.", self.location.trim()),
        };
        let mut col = column![text("Done").size(26), text(line)].spacing(12);
        if let Some(w) = &self.warning {
            col = col.push(text(w.as_str()).style(text::warning));
        }
        col.into()
    }

    fn buttons(&self) -> Element<'_, Message> {
        let w = |m| Message::Wizard(m);
        let mut r = row![].spacing(8).align_y(Center);
        let back = |enabled: bool| button("Back").style(button::secondary).on_press_maybe(enabled.then_some(w(Msg::Back)));
        match self.step {
            Step::Location => {
                r = r.push(space::horizontal()).push(button("Next").on_press(w(Msg::Next)));
            }
            Step::Disc => {
                let can_back = self.existing.is_none() || self.can_abort;
                if can_back {
                    r = r.push(back(!self.reading));
                }
                let ready = self.disc.is_some() && !self.reading;
                let label = if self.asks_mods() {
                    "Next"
                } else if self.existing.is_some() {
                    "Set up disc"
                } else {
                    "Install"
                };
                r = r.push(space::horizontal()).push(button(label).on_press_maybe(ready.then_some(w(Msg::Install))));
            }
            Step::Mods => {
                let label = if self.existing.is_some() { "Set up disc" } else { "Install" };
                r = r
                    .push(back(true))
                    .push(space::horizontal())
                    .push(button(label).on_press_maybe(self.stock.is_some().then_some(w(Msg::Install))));
            }
            Step::Installing => {
                r = r.push(space::horizontal()).push(button("Cancel").style(button::secondary).on_press(w(Msg::Cancel)));
            }
            Step::Done => {
                r = r
                    .push(space::horizontal())
                    .push(button("Continue").style(button::secondary).on_press(w(Msg::Finish)))
                    .push(button("Play").on_press(w(Msg::Play)));
            }
        }
        r.into()
    }
}

fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> impl Future<Output = T> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    async move { rx.await.expect("worker thread died") }
}
