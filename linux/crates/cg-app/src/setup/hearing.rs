//! Who turns speech into text: a voice model on this computer, a speech service or Superwhisper.

use super::voices::{Choice as Voice, SUPERWHISPER};
use super::{Job, Message, Setup};
use cg_core::assistant::Page;
use cg_speech::models::CATALOG;
use cg_speech::services::{OTHER, Service};
use cg_speech::superwhisper::Mode;
use cg_ui::setup::{Download, SetupOrder, VoiceChoice, VoiceKind, VoiceService};
use std::time::Duration;

/// How often to look at Superwhisper's mode while it is shown.
const MODE_PAUSE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Hearing {
    /// Whether the chosen speech service is connected.
    service_ready: bool,
    superwhisper_mode: Option<Mode>,
    download: Job,
    /// Checks or connects the chosen speech service.
    service: Job,
    mode: Job,
}

pub(super) enum News {
    /// The numbers tell which download, check or connection it belongs to.
    Arrived(u64, f32),
    Downloaded(u64, Result<(), String>),
    VoiceChecked(u64, Result<bool, String>),
    /// The service, and the model the user wants there.
    VoiceConnected(u64, Service, String, Result<(), String>),
    /// The id of the service.
    VoiceDisconnected(&'static str, Result<(), String>),
    SuperwhisperMode(u64, Option<Mode>),
}

impl From<News> for Message {
    fn from(news: News) -> Self {
        Self::Voices(news)
    }
}

impl Setup {
    pub(super) fn obey_voices(&mut self, order: SetupOrder) {
        match order {
            SetupOrder::UseVoice(id) => {
                // The menu also takes the voice that is chosen already.
                if id != self.voice().id() {
                    self.cancel_download();
                }
                self.parts.settings.change(|settings| settings.voice = Some(id.into()));
                self.hearing.service_ready = false;
                self.select_voice();
            }
            SetupOrder::UseVoiceModel(model) => {
                self.change_voice_model(self.voice().id(), &model);
                self.select_voice();
            }
            SetupOrder::ConnectVoice { address, model, key } => self.connect_voice(&address, model, key),
            SetupOrder::DisconnectVoice => self.disconnect_voice(),
            SetupOrder::Download => self.download(),
            SetupOrder::CancelDownload => self.cancel_download(),
            _ => unreachable!("`Setup::obey` sends only what is handled here"),
        }
    }

    pub(super) fn voices_news(&mut self, news: News) {
        match news {
            News::Arrived(number, share) if self.hearing.download.is_current(number) => {
                self.view.download = Download::Running(share)
            }
            News::Downloaded(number, result) if self.hearing.download.is_current(number) => {
                if result.is_ok() {
                    self.first_run_goes_on();
                }
                self.view.download = result.map_or_else(Download::Failed, |()| Download::None);
                self.list_voices();
            }
            News::VoiceChecked(number, result) if self.hearing.service.is_current(number) => {
                self.view.voice_connecting = false;
                self.hearing.service_ready = result == Ok(true);
                self.view.voice_problem = result.err();
                self.list_voices();
            }
            News::VoiceConnected(number, service, model, result) if self.hearing.service.is_current(number) => match result {
                Ok(()) => {
                    if service.id == OTHER {
                        self.parts.settings.change(|settings| settings.voice_address = Some(service.address));
                    }
                    self.change_voice_model(service.id, &model);
                    self.first_run_goes_on();
                    self.select_voice();
                }
                Err(problem) => {
                    self.view.voice_connecting = false;
                    self.view.voice_problem = Some(problem);
                }
            },
            // The user may have gone on to another one, or to a new address.
            News::VoiceDisconnected(id, Ok(())) => {
                if id != OTHER && id == self.voice().id() {
                    self.select_voice();
                }
            }
            News::VoiceDisconnected(_, Err(problem)) => self.view.voice_problem = Some(problem),
            News::SuperwhisperMode(number, mode) if self.hearing.mode.is_current(number) => {
                self.hearing.superwhisper_mode = mode;
                self.list_voices();
            }
            // Replaced or cancelled.
            News::Arrived(..)
            | News::Downloaded(..)
            | News::VoiceChecked(..)
            | News::VoiceConnected(..)
            | News::SuperwhisperMode(..) => {}
        }
    }

    fn voice(&self) -> Voice {
        Voice::of(&self.parts.settings.get())
    }

    pub(super) fn list_voices(&mut self) {
        let settings = self.parts.settings.get();
        let (chosen, voices) = (self.voice(), &self.parts.voices);
        let models = CATALOG.iter().map(|model| VoiceChoice {
            id: model.id,
            name: model.name.into(),
            kind: VoiceKind::Model { short_name: model.short_name, badge: model.badge, size: model.size_label },
            is_ready: voices.is_installed(model),
            chosen: model.id == chosen.id(),
        });
        let has_superwhisper = voices.has_superwhisper();
        let superwhisper = VoiceChoice {
            id: SUPERWHISPER,
            name: "Superwhisper".into(),
            kind: VoiceKind::Superwhisper { is_cloud: self.hearing.superwhisper_mode.map(|mode| mode == Mode::Cloud) },
            is_ready: has_superwhisper,
            chosen: chosen == Voice::Superwhisper,
        };
        let superwhisper = (has_superwhisper || superwhisper.chosen).then_some(superwhisper);
        let service = |id, name: &str, address: Option<String>, is_own, default: &str| VoiceChoice {
            id,
            name: name.into(),
            kind: VoiceKind::Service(VoiceService {
                address,
                is_own,
                model: settings.voice_models.get(id).map_or(default, String::as_str).into(),
            }),
            is_ready: id == chosen.id() && self.hearing.service_ready,
            chosen: id == chosen.id(),
        };
        let hosted = Service::hosted();
        let hosted =
            hosted.iter().map(|known| service(known.id, &known.name, Some(known.address.clone()), false, known.models[0]));
        let own = service(OTHER, "Other", settings.voice_address.clone(), true, Service::OTHER_MODEL);
        self.view.voices = models.chain(superwhisper).chain(hosted).chain([own]).collect();
    }

    /// Hands speech to the one the settings say from now on.
    fn select_voice(&mut self) {
        self.parts.voices.select(&self.voice());
        self.check_voice();
        self.list_voices();
        self.watch_superwhisper();
    }

    /// Finds out whether the chosen service is connected.
    pub(super) fn check_voice(&mut self) {
        self.hearing.service.stop();
        self.view.voice_problem = None;
        self.view.voice_connecting = matches!(self.voice(), Voice::Service { .. });
        if !self.view.voice_connecting {
            self.hearing.service_ready = false;
            return;
        }
        let (voices, messages) = (self.parts.voices.clone(), self.messages.clone());
        self.hearing.service.start(|number| async move {
            let _ = messages.send(News::VoiceChecked(number, voices.check().await).into());
        });
    }

    /// An empty name stands for the default model.
    fn change_voice_model(&self, service: &str, model: &str) {
        let model = model.trim();
        self.parts.settings.change(|settings| {
            if model.is_empty() {
                settings.voice_models.remove(service);
            } else {
                settings.voice_models.insert(service.into(), model.into());
            }
        });
    }

    fn connect_voice(&mut self, address: &str, model: String, key: String) {
        let service = match self.voice() {
            Voice::Service { service, .. } if service.id != OTHER => Ok(service),
            Voice::Service { .. } | Voice::NoServer => Service::other(address),
            Voice::Local(_) | Voice::Superwhisper => return,
        };
        self.hearing.service.stop();
        let service = match service {
            Ok(service) => service,
            Err(problem) => {
                self.view.voice_connecting = false;
                self.view.voice_problem = Some(problem);
                return;
            }
        };
        self.view.voice_problem = None;
        self.view.voice_connecting = true;
        let (voices, messages) = (self.parts.voices.clone(), self.messages.clone());
        self.hearing.service.start(|number| async move {
            let result = voices.connect(&service, &key).await;
            let _ = messages.send(News::VoiceConnected(number, service, model, result).into());
        });
    }

    fn disconnect_voice(&mut self) {
        let Voice::Service { service, .. } = self.voice() else { return };
        if service.id == OTHER {
            self.parts.settings.change(|settings| settings.voice_address = None);
            self.select_voice();
        }
        let (voices, messages) = (self.parts.voices.clone(), self.messages.clone());
        // Not a job: whatever the user does next, the key has to go.
        tokio::spawn(async move {
            let _ = messages.send(News::VoiceDisconnected(service.id, voices.disconnect(&service).await).into());
        });
    }

    /// Follows Superwhisper's mode while the user can see what it says about their speech.
    pub(super) fn watch_superwhisper(&mut self) {
        self.hearing.mode.stop();
        if self.voice() != Voice::Superwhisper || !matches!(self.page, Some(Page::Access | Page::Welcome)) {
            return;
        }
        let (voices, messages) = (self.parts.voices.clone(), self.messages.clone());
        self.hearing.mode.start(|number| async move {
            while messages.send(News::SuperwhisperMode(number, voices.superwhisper_mode().await).into()).is_ok() {
                tokio::time::sleep(MODE_PAUSE).await;
            }
        });
    }

    fn download(&mut self) {
        let Voice::Local(model) = self.voice() else { return };
        if matches!(self.view.download, Download::Running(_)) {
            return;
        }
        let previous = self.hearing.download.stop();
        self.view.download = Download::Running(0.0);
        let (number, voices, messages) = (self.hearing.download.number, self.parts.voices.clone(), self.messages.clone());
        self.hearing.download.task = Some(tokio::spawn(async move {
            // Two at once would write to the same file.
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let arrived = messages.clone();
            let progress = Box::new(move |share| {
                let _ = arrived.send(News::Arrived(number, share).into());
            });
            let result = voices.download(model, progress).await;
            let _ = messages.send(News::Downloaded(number, result).into());
        }));
    }

    fn cancel_download(&mut self) {
        self.hearing.download.give_up();
        self.view.download = Download::None;
    }
}
