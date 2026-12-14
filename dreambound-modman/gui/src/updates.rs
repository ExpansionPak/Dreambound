use crate::mods::blocking;
use iced::widget::{button, center, column, container, opaque, progress_bar, row, scrollable, space, text};
use iced::{Color, Element, Fill, Task};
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

    pub fn animating(&self) -> bool {
        self.busy() || self.warned_at.is_some_and(|t| t.elapsed() < WARN_DELAY + Duration::from_millis(100))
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
            button(label).style(button::secondary).on_press(crate::Message::Updates(msg)).into()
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
        let msg = |m: Msg| crate::Message::Updates(m);
        let primary = |label: String, m: Option<Msg>| button(text(label)).on_press_maybe(m.map(msg));
        let secondary = |label: &'static str, m: Msg| button(label).style(button::secondary).on_press(msg(m));
        let body: Element<'static, crate::Message> = match &self.state {
            State::Checked(Status::Update(a)) => column![
                text("Update available").size(20),
                text(format!("{} -> {} ({})", self.installed(), a.label, a.channel)),
                notes(a),
                row![space::horizontal(), secondary("Later", Msg::Hide), primary("Update".into(), Some(Msg::Install))].spacing(8),
            ]
            .spacing(12)
            .into(),
            State::Downloading(a) => column![
                text(format!("Updating to {}", a.label)).size(20),
                progress_bar(0.0..=1.0, self.progress.fraction()).girth(10),
                row![space::horizontal(), secondary("Cancel", Msg::Cancel)],
            ]
            .spacing(12)
            .into(),
            State::Done(a, _) => column![
                text(format!("Updated to {}", a.label)).size(20),
                text("Restart the launcher to finish.").style(text::secondary),
                row![space::horizontal(), secondary("Later", Msg::Hide), primary("Restart".into(), Some(Msg::Restart))].spacing(8),
            ]
            .spacing(12)
            .into(),
            State::Failed(e) => column![
                text("Update failed").size(20),
                text(e.clone()).style(text::danger),
                row![space::horizontal(), secondary("Close", Msg::Hide)],
            ]
            .spacing(12)
            .into(),
            State::Checking | State::Checked(Status::UpToDate(_)) => return None,
        };
        Some(dialog(body))
    }

    fn warning(&self, shown: Duration) -> Element<'static, crate::Message> {
        let left = WARN_DELAY.saturating_sub(shown);
        let label = if left.is_zero() { "Switch to Bleeding edge".to_string() } else { format!("Wait {}s", left.as_secs() + 1) };
        let ok = button(text(label)).style(button::danger).on_press_maybe(left.is_zero().then_some(crate::Message::Updates(Msg::ConfirmBleeding)));
        dialog(
            column![
                text("Bleeding edge builds").size(20),
                text(
                    "These come straight from CI on every change, nobody has played them yet, \
                     so they can crash, break mods, and mess up or wipe your settings and saves. \
                     Back up your UserData folder before updating."
                ),
                text("Switch back to Stable any time, the next stable release will replace it.").style(text::secondary),
                row![
                    space::horizontal(),
                    button("Cancel").style(button::secondary).on_press(crate::Message::Updates(Msg::CancelBleeding)),
                    ok,
                ]
                .spacing(8),
            ]
            .spacing(12)
            .into(),
        )
    }
}

fn notes(a: &Available) -> Element<'static, crate::Message> {
    let body: Element<'static, crate::Message> = match (a.channel, a.notes.is_empty()) {
        (_, true) => text("No release notes.").style(text::secondary).into(),
        (Channel::BleedingEdge, false) => text(format!("Commit {}", a.notes)).into(),
        _ => scrollable(text(a.notes.clone())).height(180).into(),
    };
    container(body).padding(8).width(Fill).style(container::bordered_box).into()
}

fn dialog(body: Element<'static, crate::Message>) -> Element<'static, crate::Message> {
    let card = container(body).padding(20).max_width(520).style(|theme: &iced::Theme| {
        let p = theme.extended_palette();
        container::Style::default().background(p.background.base.color).border(iced::Border {
            color: p.background.strong.color,
            width: 1.0,
            radius: 8.0.into(),
        })
    });
    opaque(center(opaque(card)).style(|_| container::Style::default().background(Color::from_rgba(0.0, 0.0, 0.0, 0.6))))
}
