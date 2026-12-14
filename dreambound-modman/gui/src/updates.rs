use crate::mods::blocking;
use iced::widget::{button, column, container, progress_bar, row, scrollable, text};
use iced::{Center, Element, Fill, Task};
use modman_core::install::{Install, Progress, is_canceled};
use modman_core::update::{self, Available, Channel, Status};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone)]
pub enum Msg {
    Check,
    Checked(Channel, Result<Status, String>),
    SetChannel(Channel),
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
}

impl Updates {
    pub fn new(install: Install) -> Self {
        update::clean_up(&install);
        let channel = update::channel(&install);
        Self { install, channel, state: State::Checking, progress: Arc::new(Progress::default()) }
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
                        Ok(s) => State::Checked(s),
                        Err(e) => State::Failed(e),
                    };
                }
            }
            Msg::SetChannel(channel) => {
                if self.busy() || channel == self.channel {
                    return Task::none();
                }
                self.channel = channel;
                if let Err(e) = update::set_channel(&self.install, channel) {
                    self.state = State::Failed(format!("Couldn't save: {e:#}"));
                    return Task::none();
                }
                return self.check();
            }
            Msg::Install => {
                let State::Checked(Status::Update(available)) = &self.state else { return Task::none() };
                let available = available.clone();
                self.progress = Arc::new(Progress::default());
                self.state = State::Downloading(available.clone());
                let (install, progress) = (self.install.clone(), self.progress.clone());
                return Task::perform(
                    blocking(move || update::apply(&install, &available, &progress).map_err(|e| {
                        if is_canceled(&e) { String::new() } else { format!("{e:#}") }
                    })),
                    |r| crate::Message::Updates(Msg::Installed(r)),
                );
            }
            Msg::Installed(result) => {
                let State::Downloading(available) = &self.state else { return Task::none() };
                self.state = match result {
                    Ok(launcher) => State::Done(available.clone(), launcher),
                    Err(e) if e.is_empty() => State::Checked(Status::Update(available.clone())),
                    Err(e) => State::Failed(format!("Update failed: {e}")),
                };
            }
            Msg::Cancel => self.progress.cancel.store(true, Ordering::Relaxed),
            Msg::Restart => {
                if let State::Done(_, launcher) = &self.state {
                    let args: Vec<String> = std::env::args().skip(1).collect();
                    if std::process::Command::new(launcher).args(args).spawn().is_ok() {
                        return iced::exit();
                    }
                    self.state = State::Failed("Couldn't restart the launcher, start it again by hand.".into());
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

    pub fn view(&self) -> (String, Element<'static, crate::Message>, Option<Element<'static, crate::Message>>) {
        let action = |label: &'static str, msg: Msg| -> Element<'static, crate::Message> {
            button(label).style(button::secondary).on_press(crate::Message::Updates(msg)).into()
        };
        let notes = |a: &Available| -> Option<Element<'static, crate::Message>> {
            if a.notes.is_empty() {
                return None;
            }
            let body: Element<'static, crate::Message> = match a.channel {
                Channel::BleedingEdge => text(format!("Commit {}", a.notes)).size(13).into(),
                _ => scrollable(text(a.notes.clone()).size(13)).height(110).into(),
            };
            Some(container(body).padding(8).width(Fill).style(container::bordered_box).into())
        };
        match &self.state {
            State::Checking => (format!("{}, checking for updates...", self.installed()), action("Check", Msg::Check), None),
            State::Failed(e) => (format!("{} ({e})", self.installed()), action("Retry", Msg::Check), None),
            State::Checked(Status::UpToDate(a)) => (format!("{}, up to date", a.label), action("Check", Msg::Check), None),
            State::Checked(Status::Update(a)) => {
                (format!("{} -> {} ({})", self.installed(), a.label, a.channel), action("Update", Msg::Install), notes(a))
            }
            State::Downloading(a) => {
                let bar = row![
                    text(format!("Updating to {}", a.label)).size(13),
                    progress_bar(0.0..=1.0, self.progress.fraction()).girth(8),
                ]
                .spacing(12)
                .align_y(Center);
                (format!("Downloading {}...", a.label), action("Cancel", Msg::Cancel), Some(column![bar].into()))
            }
            State::Done(a, _) => (format!("Updated to {}, restart to finish", a.label), action("Restart", Msg::Restart), None),
        }
    }
}
