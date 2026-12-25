//! Looks for new versions, now and then or when the user asks, and tells what became of it.

use super::{Message, Setup};
use crate::updates::{Release, Way};
use cg_ui::setup::Update;
use semver::Version;
use std::time::Duration;

/// How often to look for a new version.
const PAUSE: Duration = Duration::from_hours(6);

/// What the search for a new version has to tell.
pub enum News {
    Progress(Update),
    /// The newest version that is out, before it is downloaded.
    Found(Version),
    /// It is out, but the user has to install it by hand.
    Out(Version),
    Downloaded(Version),
    Installed(Result<(), String>),
}

impl Setup {
    pub(super) fn turn_updates(&mut self, is_on: bool) {
        self.parts.settings.change(|settings| settings.automatic_updates = is_on);
        self.view.automatic_updates = is_on;
        if is_on {
            self.follow_updates();
        } else {
            self.stop_updates();
        }
    }

    /// Looks for new versions from now on, if the user wants that.
    pub(super) fn follow_updates(&mut self) {
        if self.view.automatic_updates {
            self.look_after(Duration::ZERO, false);
        }
    }

    pub(super) fn look_for_updates(&mut self) {
        if !self.view.update.is_installing() {
            self.view.update = Update::Checking;
            self.look_after(Duration::ZERO, true);
        }
    }

    /// `asked` if the user is waiting for the answer. Nobody else has to know that GitHub cannot be reached.
    fn look_after(&mut self, pause: Duration, asked: bool) {
        if self.view.update.is_installing() {
            return;
        }
        let previous = self.updates.stop();
        let (number, updates, messages) = (self.updates.number, self.parts.updates.clone(), self.messages.clone());
        let repeats = self.view.automatic_updates;
        self.updates.task = Some(tokio::spawn(async move {
            // Two at once would write to the same file.
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let tell = |news| messages.send(Message::Update(number, news)).is_ok();
            let mut is_awaited = asked;
            tokio::time::sleep(pause).await;
            loop {
                let looked = async {
                    let Some(release) = updates.find().await? else { return Ok(News::Progress(Update::Latest)) };
                    if updates.way() == Way::ByHand {
                        return Ok(News::Out(release.version));
                    }
                    let _ = messages.send(Message::Update(number, News::Found(release.version.clone())));
                    let (arrived, version) = (messages.clone(), release.version.to_string());
                    let progress = Box::new(move |share| {
                        let update = Update::Arriving { version: version.clone(), share };
                        let _ = arrived.send(Message::Update(number, News::Progress(update)));
                    });
                    updates.download(&release, progress).await?;
                    let Release { version, .. } = release;
                    Ok::<_, String>(News::Downloaded(version))
                };
                let news = match looked.await {
                    Ok(news) => news,
                    Err(problem) if is_awaited => News::Progress(Update::Failed(problem)),
                    Err(problem) => {
                        eprintln!("No update: {problem}");
                        News::Progress(Update::Unknown)
                    }
                };
                if !tell(news) || !repeats {
                    return;
                }
                is_awaited = false;
                tokio::time::sleep(PAUSE).await;
            }
        }));
    }

    fn stop_updates(&mut self) {
        // The end of the installation still has to be heard of.
        if self.view.update.is_installing() {
            return;
        }
        if matches!(self.view.update, Update::Checking | Update::Arriving { .. }) {
            self.view.update = Update::Unknown;
        }
        // The next search waits for the end of this one.
        self.updates.number += 1;
        if let Some(task) = &self.updates.task {
            task.abort();
        }
    }

    pub(super) fn install_update(&mut self) {
        let (Update::Ready { version, .. }, Some(release)) = (&self.view.update, self.downloaded.clone()) else { return };
        self.view.update = Update::Installing(version.clone());
        // It would remove the download for a newer one.
        let search = self.updates.stop();
        let (number, updates, messages) = (self.updates.number, self.parts.updates.clone(), self.messages.clone());
        // Not a job: half an installation is worse than one that nobody waits for.
        tokio::spawn(async move {
            if let Some(search) = search {
                let _ = search.await;
            }
            let _ = messages.send(Message::Update(number, News::Installed(updates.install(&release).await)));
        });
    }

    pub(super) fn updated(&mut self, news: News) {
        match news {
            // What has arrived stays ready when a later search finds nothing out.
            News::Progress(Update::Unknown) if self.downloaded.is_some() => self.show_downloaded(),
            News::Progress(update) => {
                if update == Update::Latest {
                    self.downloaded = None;
                }
                self.view.update = update;
            }
            // A higher one was taken back.
            News::Found(version) => self.downloaded = self.downloaded.take().filter(|downloaded| *downloaded <= version),
            News::Out(version) => {
                self.announce(&version, "Update it the way you installed it.");
                self.view.update = Update::Out(version.to_string());
            }
            News::Downloaded(version) => {
                if self.parts.updates.way() != Way::ByItself {
                    self.announce(&version, "Install it in Settings → General.");
                }
                self.downloaded = Some(version);
                self.show_downloaded();
            }
            News::Installed(Ok(())) => self.is_replaced = true,
            News::Installed(Err(problem)) => {
                self.view.update = Update::Failed(problem);
                if self.view.automatic_updates {
                    // Not at once, so that the user can read the problem.
                    self.look_after(PAUSE, false);
                }
            }
        }
    }

    fn show_downloaded(&mut self) {
        let Some(version) = &self.downloaded else { return };
        let note = match self.parts.updates.way() {
            Way::Asking(note) => Some(note),
            Way::ByItself | Way::ByHand => None,
        };
        self.view.update = Update::Ready { version: version.to_string(), note };
    }

    /// Once for each version, also after a restart.
    fn announce(&mut self, version: &Version, how: &str) {
        let version = version.to_string();
        if self.parts.settings.get().announced_update.as_ref() != Some(&version) {
            (self.parts.notify)(format!("Skyplane {version} is out. {how}"));
            self.parts.settings.change(|settings| settings.announced_update = Some(version));
        }
    }
}
