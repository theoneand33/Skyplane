//! The WebRTC connection: a video of the screen to the service, and a data channel both ways.

use super::events::{self, Event};
use bytes::Bytes;
use rtc::data_channel::RTCDataChannelInit;
use rtc::media::Sample;
use rtc::media_stream::MediaStreamTrack;
use rtc::peer_connection::configuration::media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS};
use rtc::rtp_transceiver::rtp_sender::{
    RTCPFeedback, RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind,
};
use rtc::rtp_transceiver::{PayloadType, RTCRtpTransceiverDirection, RTCRtpTransceiverInit};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use webrtc::data_channel::{DataChannel, DataChannelEvent};
use webrtc::media_stream::track_local::TrackLocal;
use webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample;
use webrtc::media_stream::track_remote::TrackRemote;
use webrtc::peer_connection::{
    MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState, RTCPeerConnectionState,
    RTCSessionDescription, Registry, register_default_interceptors,
};
use webrtc::rtp_transceiver::RtpSender;

/// There is no later chance to name more addresses.
const GATHER_LIMIT: Duration = Duration::from_secs(2);
const CLOSE_LIMIT: Duration = Duration::from_secs(1);
/// The most bytes one event may have.
const MAX_EVENT: usize = 64 * 1024;
const AUDIO: PayloadType = 111;
const VIDEO: PayloadType = 102;

#[derive(Debug, thiserror::Error)]
#[error("The connection failed")]
pub struct Broken;

impl From<webrtc::error::Error> for Broken {
    fn from(_: webrtc::error::Error) -> Self {
        // What it says can hold the addresses of the user's computer.
        Self
    }
}

type Connection = Arc<dyn PeerConnection>;

/// Dropping it says goodbye to the service and ends the connection.
pub struct Peer {
    connection: Connection,
    channel: Arc<dyn DataChannel>,
    is_over: watch::Receiver<bool>,
}

struct Handler {
    gathering: watch::Sender<RTCIceGatheringState>,
    events: mpsc::UnboundedSender<Event>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        self.gathering.send_replace(state);
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if let RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed = state {
            let _ = self.events.send(Event::Closed);
        }
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        // Skyplane shows what Skydive says, and does not play it. Unread sound would pile up.
        tokio::spawn(async move { while track.poll().await.is_some() {} });
    }
}

impl Peer {
    /// A connection that waits for the service's side, with the track for the video and the description to send. Events
    /// are kept from the beginning: the first one can come before [`Self::accept`] returns.
    pub async fn offer() -> Result<(Self, Track, mpsc::UnboundedReceiver<Event>, String), Broken> {
        let (events, inbox) = mpsc::unbounded_channel();
        let (gathering, mut gathered) = watch::channel(RTCIceGatheringState::New);
        let connection = connect(Arc::new(Handler { gathering, events: events.clone() })).await?;
        Track::add(&connection, opus(), RTCRtpTransceiverDirection::Sendrecv).await?;
        let video = Track::add(&connection, h264(), RTCRtpTransceiverDirection::Sendonly).await?;
        // The service does not announce the channel.
        let init = RTCDataChannelInit { negotiated: Some(0), ordered: true, ..Default::default() };
        let channel = connection.create_data_channel("", Some(init)).await?;
        let (over, is_over) = watch::channel(false);
        tokio::spawn(forward(channel.clone(), events, over));
        let peer = Self { connection, channel, is_over };

        let offer = peer.connection.create_offer(None).await?;
        peer.connection.set_local_description(offer).await?;
        let _ = timeout(GATHER_LIMIT, gathered.wait_for(|state| *state == RTCIceGatheringState::Complete)).await;
        let sdp = peer.connection.local_description().await.ok_or(Broken)?.sdp;
        Ok((peer, video, inbox, sdp))
    }

    pub async fn accept(&self, sdp: String) -> Result<(), Broken> {
        if !takes_video(&sdp) {
            return Err(Broken);
        }
        Ok(self.connection.set_remote_description(RTCSessionDescription::answer(sdp)?).await?)
    }

    pub async fn send(&self, event: &Value) -> Result<(), Broken> {
        let text = event.to_string();
        if text.len() > MAX_EVENT {
            return Err(Broken);
        }
        Ok(self.channel.send_text(&text).await?)
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        // Without a runtime the program is ending, and the service notices that by itself.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let (connection, channel, mut is_over) = (self.connection.clone(), self.channel.clone(), self.is_over.clone());
        runtime.spawn(async move {
            let goodbye = async {
                if !*is_over.borrow() && channel.send_text(&events::close().to_string()).await.is_ok() {
                    let _ = is_over.wait_for(|is_over| *is_over).await;
                }
            };
            let _ = timeout(CLOSE_LIMIT, goodbye).await;
            let _ = connection.close().await;
        });
    }
}

async fn forward(channel: Arc<dyn DataChannel>, events: mpsc::UnboundedSender<Event>, over: watch::Sender<bool>) {
    while let Some(event) = channel.poll().await {
        let event = match event {
            DataChannelEvent::OnMessage(message) if message.data.len() <= MAX_EVENT => {
                std::str::from_utf8(&message.data).ok().and_then(Event::parse)
            }
            DataChannelEvent::OnClose => Some(Event::Closed),
            _ => None,
        };
        let is_last = matches!(event, Some(Event::Closed));
        if let Some(event) = event {
            let _ = events.send(event);
        }
        if is_last {
            break;
        }
    }
    over.send_replace(true);
}

async fn connect(handler: Arc<Handler>) -> Result<Connection, Broken> {
    let mut media = MediaEngine::default();
    for (kind, payload_type, rtp_codec) in [(RtpCodecKind::Audio, AUDIO, opus()), (RtpCodecKind::Video, VIDEO, h264())] {
        media.register_codec(RTCRtpCodecParameters { rtp_codec, payload_type }, kind)?;
    }
    let registry = register_default_interceptors(Registry::new(), &mut media)?;
    // No STUN server: the service has a public address, so nobody else has to hear of the connection. TCP is for networks
    // that let no UDP through.
    let everywhere = || vec!["0.0.0.0:0".to_owned(), "[::]:0".to_owned()];
    let connection = PeerConnectionBuilder::new()
        .with_media_engine(media)
        .with_interceptor_registry(registry)
        .with_handler(handler)
        .with_udp_addrs(everywhere())
        .with_tcp_addrs(everywhere())
        .build()
        .await?;
    Ok(Arc::new(connection))
}

fn opus() -> RTCRtpCodec {
    RTCRtpCodec {
        mime_type: MIME_TYPE_OPUS.into(),
        clock_rate: 48_000,
        channels: 2,
        sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
        rtcp_feedback: Vec::new(),
    }
}

fn h264() -> RTCRtpCodec {
    RTCRtpCodec {
        mime_type: MIME_TYPE_H264.into(),
        clock_rate: 90_000,
        channels: 0,
        sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f".into(),
        // The default interceptors add NACK and PLI.
        rtcp_feedback: vec![RTCPFeedback { typ: "ccm".into(), parameter: "fir".into() }],
    }
}

/// Whether the service agreed to get the video as H.264.
fn takes_video(sdp: &str) -> bool {
    let video = sdp.split("\nm=").skip(1).find(|media| media.starts_with("video "));
    video.is_some_and(|video| !video.starts_with("video 0 ") && video.to_ascii_uppercase().contains(" H264/90000"))
}

/// A track that Skyplane sends.
pub struct Track {
    ssrc: u32,
    track: Arc<TrackLocalStaticSample>,
    sender: Arc<dyn RtpSender>,
}

impl Track {
    async fn add(connection: &Connection, codec: RTCRtpCodec, direction: RTCRtpTransceiverDirection) -> Result<Self, Broken> {
        let is_video = codec.mime_type == MIME_TYPE_H264;
        let (kind, id) = if is_video { (RtpCodecKind::Video, "screen") } else { (RtpCodecKind::Audio, "audio") };
        let ssrc = uuid::Uuid::new_v4().as_fields().0;
        let rtp_coding_parameters = RTCRtpCodingParameters { ssrc: Some(ssrc), ..Default::default() };
        let encoding = RTCRtpEncodingParameters { rtp_coding_parameters, codec, ..Default::default() };
        let stream = MediaStreamTrack::new("skyplane".into(), id.into(), id.into(), kind, vec![encoding]);
        let track = Arc::new(TrackLocalStaticSample::new(std::time::Instant::now(), stream)?);
        let init = RTCRtpTransceiverInit { direction, streams: Vec::new(), send_encodings: Vec::new() };
        let transceiver = connection.add_transceiver_from_track(track.clone() as Arc<dyn TrackLocal>, Some(init)).await?;
        let sender = transceiver.sender().await?.ok_or(Broken)?;
        Ok(Self { ssrc, track, sender })
    }

    pub async fn write(&self, data: Bytes, duration: Duration) -> Result<(), Broken> {
        // The service may have chosen another number for the format.
        let codecs = self.sender.get_parameters().await?.rtp_parameters.codecs;
        let payload_type = codecs.first().ok_or(Broken)?.payload_type;
        let sample = Sample { data, duration, ..Sample::new(std::time::Instant::now()) };
        Ok(self.track.write_sample(self.ssrc, payload_type, &sample, &[]).await?)
    }
}
