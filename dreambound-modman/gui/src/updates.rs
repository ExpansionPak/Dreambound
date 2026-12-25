use crate::mods::blocking;
use crate::skin::{self, Tone, pop, skip};
use iced::widget::{column, container, opaque, progress_bar, row, scrollable, space, stack};
use iced::{Center, Color, Element, Fill, Task};
use modman_core::install::{Install, Progress, is_canceled};
use modman_core::update::{self, Available, Channel, Status};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const WARN_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub enum Msg {
    Check,
    Checked(Channel, Result<Status, String>),
    SetChannel(Channel),
    ConfirmBleeding,
    CancelBleeding,
    Show,
    Hide,
    Install,
    Installed(Result<PathBuf, String>),
    Cancel,
    Restart,
}

enum State {
    Checking,
    Checked(Status),
    Failed(String),
    Downloading(Available),
    Done(Available, PathBuf),
}

pub struct Updates {
    install: Install,
    channel: Channel,
    state: State,
    progress: Arc<Progress>,
    popup: bool,
    warned_at: Option<Instant>,
}

impl Updates {
    pub fn new(install: Install) -> Self {
        update::clean_up(&install);
        let channel = update::channel(&install);
        Self {
            install,
            channel,
            state: State::Checking,
            progress: Arc::new(Progress::default()),
            popup: false,
            warned_at: None,
        }
    }

    pub fn channel(&self) -> Channel {
        self.channel
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Downloading(_))
    }

    pub fn check(&mut self) -> Task<crate::Message> {
        self.state = State::Checking;
        let (install, channel) = (self.install.clone(), self.channel);
        Task::perform(blocking(move || update::check(&install, channel).map_err(|e| format!("{e:#}"))), move |r| {
            crate::Message::Updates(Msg::Checked(channel, r))
        })
    }

    fn switch(&mut self, channel: Channel) -> Task<crate::Message> {
        self.channel = channel;
        if let Err(e) = update::set_channel(&self.install, channel) {
            self.state = State::Failed(format!("couldn't save: {e:#}"));
            return Task::none();
        }
        self.check()
    }

    pub fn update(&mut self, msg: Msg) -> Task<crate::Message> {
        match msg {
            Msg::Check => {
                if !self.busy() {
                    return self.check();
                }
            }
            Msg::Checked(channel, result) => {
                if channel == self.channel && matches!(self.state, State::Checking) {
                    self.state = match result {
                        Ok(s) => {
                            self.popup = matches!(s, Status::Update(_));
                            State::Checked(s)
                        }
                        Err(e) => State::Failed(e),
                    };
                }
            }
            Msg::SetChannel(channel) => {
                if self.busy() || channel == self.channel {
                    return Task::none();
                }
                if channel == Channel::BleedingEdge {
                    self.warned_at = Some(Instant::now());
                    return Task::none();
                }
                return self.switch(channel);
            }
            Msg::ConfirmBleeding => {
                if self.warned_at.is_some_and(|t| t.elapsed() >= WARN_DELAY) {
                    self.warned_at = None;
                    return self.switch(Channel::BleedingEdge);
                }
            }
            Msg::CancelBleeding => self.warned_at = None,
            Msg::Show => self.popup = true,
            Msg::Hide => {
                if !self.busy() {
                    self.popup = false;
                }
            }
            Msg::Install => {
                let State::Checked(Status::Update(available)) = &self.state else { return Task::none() };
                let available = available.clone();
                self.progress = Arc::new(Progress::default());
                self.state = State::Downloading(available.clone());
                self.popup = true;
                let (install, progress) = (self.install.clone(), self.progress.clone());
                return Task::perform(
                    blocking(move || {
                        update::apply(&install, &available, &progress)
                            .map_err(|e| if is_canceled(&e) { String::new() } else { format!("{e:#}") })
                    }),
                    |r| crate::Message::Updates(Msg::Installed(r)),
                );
            }
            Msg::Installed(result) => {
                let State::Downloading(available) = &self.state else { return Task::none() };
                self.state = match result {
                    Ok(launcher) => State::Done(available.clone(), launcher),
                    Err(e) if e.is_empty() => State::Checked(Status::Update(available.clone())),
                    Err(e) => State::Failed(format!("update failed: {e}")),
                };
            }
            Msg::Cancel => self.progress.cancel.store(true, Ordering::Relaxed),
            Msg::Restart => {
                if let State::Done(_, launcher) = &self.state {
                    let args: Vec<String> = std::env::args().skip(1).collect();
                    if std::process::Command::new(launcher).args(args).spawn().is_ok() {
                        return iced::exit();
                    }
                    self.state = State::Failed("couldn't restart the launcher, start it again by hand".into());
                }
            }
        }
        Task::none()
    }

    fn installed(&self) -> String {
        match update::installed_sha(&self.install) {
            Some(sha) => format!("Build {}", update::short(&sha)),
            None => "Unknown build".into(),
        }
    }

    pub fn line(&self) -> (String, Element<'static, crate::Message>) {
        let action = |label: &'static str, msg: Msg| -> Element<'static, crate::Message> {
            skin::small(label, Tone::Blue, Some(crate::Message::Updates(msg))).into()
        };
        match &self.state {
            State::Checking => (format!("{}, checking for updates...", self.installed()), action("Check", Msg::Check)),
            State::Failed(e) => (format!("{}, {e}", self.installed()), action("Retry", Msg::Check)),
            State::Checked(Status::UpToDate(a)) => (format!("{}, up to date", a.label), action("Check", Msg::Check)),
            State::Checked(Status::Update(a)) => (format!("{}, {} available", self.installed(), a.label), action("View", Msg::Show)),
            State::Downloading(a) => (format!("Downloading {}...", a.label), action("View", Msg::Show)),
            State::Done(a, _) => (format!("Updated to {}, restart to finish", a.label), action("Restart", Msg::Restart)),
        }
    }

    pub fn modal(&self, now: Instant) -> Option<Element<'static, crate::Message>> {
        if let Some(at) = self.warned_at {
            return Some(self.warning(now.max(at) - at));
        }
        if !self.popup {
            return None;
        }
        let msg = |m: Msg| Some(crate::Message::Updates(m));
        let buttons = |items: Vec<Element<'static, crate::Message>>| -> Element<'static, crate::Message> {
            container(row(items).spacing(12)).center_x(Fill).into()
        };
        let (title, body): (&'static str, Element<'static, crate::Message>) = match &self.state {
            State::Checked(Status::Update(a)) => (
                "Update available",
                column![
                    row![
                        tag(self.installed(), Color::from_rgb8(0xe9, 0xe2, 0xcc), skin::BROWN),
                        pop("→", 17.0, Color::from_rgb8(0xc4, 0x8a, 0x00)),
                        tag(a.label.clone(), skin::BLUE, Color::WHITE),
                        skip(a.channel.to_string(), 13.0, skin::MUTED),
                    ]
                    .spacing(10)
                    .align_y(Center),
                    notes(a),
                    buttons(vec![
                        skin::small("Later", Tone::Blue, msg(Msg::Hide)).into(),
                        skin::small("Update now", Tone::Gold, msg(Msg::Install)).into(),
                    ]),
                ]
                .spacing(10)
                .align_x(Center)
                .into(),
            ),
            State::Downloading(a) => (
                "Updating",
                column![
                    pop(format!("Updating to {}", a.label), 20.0, skin::BROWN),
                    progress_bar(0.0..=1.0, self.progress.fraction()).girth(12).style(skin::progress),
                    buttons(vec![skin::small("Cancel", Tone::Blue, msg(Msg::Cancel)).into()]),
                ]
                .spacing(16)
                .align_x(Center)
                .into(),
            ),
            State::Done(a, _) => (
                "Updated",
                column![
                    pop(format!("Updated to {}", a.label), 20.0, skin::BROWN),
                    skip("Restart the launcher to finish.", 16.0, skin::MUTED),
                    buttons(vec![
                        skin::small("Later", Tone::Blue, msg(Msg::Hide)).into(),
                        skin::small("Restart", Tone::Gold, msg(Msg::Restart)).into(),
                    ]),
                ]
                .spacing(16)
                .align_x(Center)
                .into(),
            ),
            State::Failed(e) => (
                "Update failed",
                column![skip(e.clone(), 14.0, skin::RED), buttons(vec![skin::small("Close", Tone::Blue, msg(Msg::Hide)).into()])]
                    .spacing(16)
                    .align_x(Center)
                    .into(),
            ),
            State::Checking | State::Checked(Status::UpToDate(_)) => return None,
        };
        Some(dialog(title, matches!(self.state, State::Checked(_)), body))
    }

    fn warning(&self, shown: Duration) -> Element<'static, crate::Message> {
        let left = WARN_DELAY.saturating_sub(shown);
        let label = if left.is_zero() { "Switch to Bleeding edge".to_string() } else { format!("Wait {}s", left.as_secs() + 1) };
        dialog(
            "Bleeding edge builds",
            false,
            column![
                skip(
                    "These come straight from CI on every change, nobody has played them yet, \
                     so they can crash, break mods, and mess up or wipe your settings and saves. \
                     Back up your UserData folder before updating.",
                    15.0,
                    skin::BROWN
                ),
                skip("Switch back to Stable any time, the next stable release will replace it.", 14.0, skin::MUTED),
                container(
                    row![
                        skin::small("Cancel", Tone::Blue, Some(crate::Message::Updates(Msg::CancelBleeding))),
                        skin::small(label, Tone::Red, left.is_zero().then_some(crate::Message::Updates(Msg::ConfirmBleeding))),
                    ]
                    .spacing(12)
                )
                .center_x(Fill),
            ]
            .spacing(14)
            .into(),
        )
    }
}

fn tag(label: String, bg: Color, fg: Color) -> Element<'static, crate::Message> {
    container(pop(label, 17.0, fg))
        .padding([6, 14])
        .style(move |_: &iced::Theme| container::Style::default().background(bg).border(iced::border::rounded(15)))
        .into()
}

fn notes(a: &Available) -> Element<'static, crate::Message> {
    let body: Element<'static, crate::Message> = match (a.channel, a.notes.is_empty()) {
        (_, true) => skip("No release notes.", 13.0, skin::MUTED).into(),
        (Channel::BleedingEdge, false) => skip(format!("Commit {}", a.notes), 13.0, skin::BROWN).into(),
        _ => scrollable(column![pop("What's new", 14.0, skin::GOLD_TEXT), skip(a.notes.clone(), 13.0, skin::BROWN)].spacing(4)).height(150).into(),
    };
    container(body).padding([8, 12]).width(Fill).style(skin::white_box).into()
}

// a pause-menu style window in the middle of a dimmed launcher
pub fn dialog(title: &'static str, tall: bool, body: Element<'static, crate::Message>) -> Element<'static, crate::Message> {
    // release notes need the taller window; everything else is a few lines
    let (panel, h) = if tall { (&skin::PANEL_UPDATE, 384.0) } else { (&skin::PANEL_DIALOG, 320.0) };
    let (x, y, w) = (360.0, (skin::HEIGHT - h) / 2.0, 560.0);
    opaque(
        container(stack![
            container(space()).width(Fill).height(Fill).style(|_| container::Style::default().background(Color::from_rgba8(60, 40, 0, 0.42))),
            skin::window(panel, x, y, w, h, pop(title, 24.0, skin::BAND_TEXT).into()),
            skin::inside(x, y, w, h, container(body).center(Fill)),
        ])
        .width(skin::WIDTH)
        .height(skin::HEIGHT),
    )
}
