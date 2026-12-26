//! 4dm's browser-free WebRTC mesh transport.
//!
//! Native pairs use three data channels. Browser pairs use an Opus audio
//! track and one state channel. Every datagram goes through the server.
//! The transport never binds UDP sockets or enumerates local addresses.
use mio::{Events, Poll, Token, Waker};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, Event as RtcEvent, IceConnectionState, Input, Output, Rtc,
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    channel::{ChannelConfig, ChannelId, Reliability},
    format::Codec,
    media::{Direction, Frequency, MediaKind, MediaTime, Mid},
    net::{Protocol, Receive},
};

const AUDIO: u8 = 1;
const SCREEN: u8 = 2;
const STATE: u8 = 3;
const CHUNK: usize = 8192;
const MAX_FRAME: usize = 2 * 1024 * 1024;
// Wire identifiers used by existing 0.7 peers, independent of the display name.
const LABELS: [&str; 3] = ["echo/opus", "echo/screen", "echo/state"];

#[derive(Debug)]
pub enum Event {
    Signal(i64, Value),
    Media(i64, u8, Vec<u8>),
    /// Keep the extended RTP counters for loss recovery at the decoder.
    BrowserOpus {
        peer: i64,
        sequence: u64,
        timestamp: u64,
        packet: Vec<u8>,
    },
    Connected(i64, bool),
}
type Roster = BTreeMap<i64, (String, bool)>;
enum Control {
    Roster(Roster),
    Signal(i64, Value),
}
// Membership is a snapshot. Signaling queues scale by active peer rather than
// sharing a fixed number of slots that a burst of offers can exhaust.
#[derive(Default)]
struct Requests {
    closed: bool,
    roster: Option<Roster>,
    signals: BTreeMap<i64, VecDeque<Value>>,
}

#[derive(Default)]
struct Notifications {
    signals: BTreeMap<i64, Value>,
    connected: BTreeMap<i64, bool>,
    state: BTreeMap<i64, Vec<u8>>,
}
type Media = (u8, Arc<Vec<u8>>);

struct Outputs {
    notifications: Arc<Mutex<Notifications>>,
    events: SyncSender<Event>,
    video: SyncSender<Event>,
}
impl Outputs {
    fn emit(&self, event: Event) {
        match event {
            Event::Signal(peer, data) => {
                self.notifications
                    .lock()
                    .unwrap()
                    .signals
                    .insert(peer, data);
            }
            Event::Connected(peer, up) => {
                let mut notifications = self.notifications.lock().unwrap();
                notifications.connected.insert(peer, up);
                if !up {
                    notifications.state.remove(&peer);
                }
            }
            Event::Media(peer, STATE, data) => {
                self.notifications.lock().unwrap().state.insert(peer, data);
            }
            Event::Media(_, SCREEN, _) => {
                let _ = self.video.try_send(event);
            }
            Event::Media(..) | Event::BrowserOpus { .. } => {
                let _ = self.events.try_send(event);
            }
        }
    }
}

/// Network work runs on a dedicated thread. Drop stops that thread.
pub struct Session {
    me: i64,
    roster: Roster,
    control: Arc<Mutex<Requests>>,
    notifications: Arc<Mutex<Notifications>>,
    media: SyncSender<Media>,
    video: SyncSender<Media>,
    events: Receiver<Event>,
    frames: Receiver<Event>,
    wake: Arc<Waker>,
}
impl Session {
    pub fn relayed(me: i64) -> Result<(Self, Relay), String> {
        let (tx, outgoing) = mpsc::sync_channel(256);
        let (incoming, rx) = mpsc::sync_channel(256);
        let io = RelaySockets {
            addr: virtual_address(me),
            tx,
            rx,
        };
        let session = Self::create(me, io).map_err(|e| e.to_string())?;
        let wake = session.wake.clone();
        Ok((
            session,
            Relay {
                incoming,
                outgoing,
                wake,
            },
        ))
    }
    fn create(me: i64, sockets: RelaySockets) -> io::Result<Self> {
        let poll = Poll::new()?;
        let wake = Arc::new(Waker::new(poll.registry(), Token(0))?);
        let control = Arc::new(Mutex::new(Requests::default()));
        let notifications = Arc::new(Mutex::new(Notifications::default()));
        let (media, audio) = mpsc::sync_channel(32);
        let (video, screen) = mpsc::sync_channel(6);
        let (tx, events) = mpsc::sync_channel(192);
        let (vt, frames) = mpsc::sync_channel(6);
        let worker = Worker {
            me,
            ctrl: control.clone(),
            audio,
            screen,
            sockets,
            peers: Default::default(),
            poll,
            out: Outputs {
                notifications: notifications.clone(),
                events: tx,
                video: vt,
            },
            epoch: 0,
        };
        thread::Builder::new()
            .name("4dm WebRTC".into())
            .spawn(move || worker.run())?;
        Ok(Self {
            me,
            roster: Default::default(),
            control,
            notifications,
            media,
            video,
            events,
            frames,
            wake,
        })
    }
    pub fn update_peers(&mut self, peers: &[i64]) {
        self.update_roster(
            peers
                .iter()
                .map(|&id| (id, (String::new(), false)))
                .collect(),
        );
    }
    /// A leave and rejoin can happen between two membership snapshots.
    pub fn update_roster(&mut self, mut ids: Roster) {
        ids.retain(|&id, _| id > 0 && id != self.me);
        if self.roster == ids {
            return;
        }
        let mut pending = self.control.lock().unwrap();
        pending
            .signals
            .retain(|n, _| ids.get(n) == self.roster.get(n));
        pending.roster = Some(ids.clone());
        drop(pending);
        self.roster = ids;
        let _ = self.wake.wake();
    }
    pub fn signal(&mut self, from: i64, data: Value) {
        if !self.roster.contains_key(&from) || !data.is_object() || data.to_string().len() > 65536 {
            return;
        }
        let mut pending = self.control.lock().unwrap();
        let messages = pending.signals.entry(from).or_default();
        if messages.len() == 8 {
            messages.pop_front();
        }
        messages.push_back(data);
        drop(pending);
        let _ = self.wake.wake();
    }
    pub fn send(&mut self, kind: u8, data: Vec<u8>) {
        let limit = match kind {
            AUDIO => 4096,
            SCREEN => MAX_FRAME,
            STATE => 4096,
            _ => return,
        };
        if data.len() > limit {
            return;
        }
        let tx = if kind == SCREEN {
            &self.video
        } else {
            &self.media
        };
        let _ = tx.try_send((kind, Arc::new(data)));
        let _ = self.wake.wake();
    }
    pub fn poll(&mut self) -> Option<Event> {
        let mut notifications = self.notifications.lock().unwrap();
        if let Some((n, up)) = notifications.connected.pop_first() {
            return Some(Event::Connected(n, up));
        }
        while let Some((n, data)) = notifications.signals.pop_first() {
            if self.roster.contains_key(&n) {
                return Some(Event::Signal(n, data));
            }
        }
        while let Some((n, data)) = notifications.state.pop_first() {
            if self.roster.contains_key(&n) {
                return Some(Event::Media(n, STATE, data));
            }
        }
        drop(notifications);
        self.events
            .try_recv()
            .ok()
            .or_else(|| self.frames.try_recv().ok())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // Wake the worker even if both relay queues are idle.
        self.control.lock().unwrap().closed = true;
        let _ = self.wake.wake();
    }
}

type Datagram = (i64, Vec<u8>);
struct RelaySockets {
    addr: SocketAddr,
    tx: SyncSender<Datagram>,
    rx: Receiver<Datagram>,
}
/// The caller provides a duplex tunnel. No local UDP sockets are opened.
pub struct Relay {
    pub incoming: SyncSender<Datagram>,
    pub outgoing: Receiver<Datagram>,
    pub wake: Arc<Waker>,
}
fn virtual_address(id: i64) -> SocketAddr {
    // Only used inside str0m. The tunnel routes by authenticated peer ID.
    let bytes = id.to_be_bytes();
    SocketAddr::from(([10, bytes[4], bytes[5], bytes[6]], 10000 + bytes[7] as u16))
}
impl RelaySockets {
    fn rtc(&self) -> Rtc {
        // The relay delivers over ordered TCP. A missing RTP packet should
        // not hold subsequent speech for the default 15 packets / 1 second.
        let mut rtc = Rtc::builder()
            .set_reordering_size_audio(2)
            .set_reordering_timeout_audio(Some(Duration::from_millis(10)))
            .build(Instant::now());
        rtc.add_local_candidate(Candidate::host(self.addr, "udp").expect("virtual ICE candidate"));
        rtc
    }
}

struct Worker {
    me: i64,
    ctrl: Arc<Mutex<Requests>>,
    audio: Receiver<Media>,
    screen: Receiver<Media>,
    sockets: RelaySockets,
    poll: Poll,
    out: Outputs,
    peers: BTreeMap<i64, Peer>,
    epoch: u64,
}
struct Peer {
    browser: bool,
    generation: String,
    link: Option<Link>,
    retry: Instant,
}
struct BrowserAudio {
    mid: Mid,
    started: Instant,
    samples: u64,
}

struct Link {
    audio: Option<BrowserAudio>,
    rtc: Rtc,
    pending: Option<SdpPendingOffer>,
    seq: u64,
    slots: [Option<ChannelId>; 3],
    up: bool,
    queued: VecDeque<Arc<Vec<u8>>>,
    offset: usize,
    incoming: Vec<u8>,
    next: Instant,
}
impl Link {
    fn new(rtc: Rtc, seq: u64) -> Self {
        Self {
            rtc,
            audio: None,
            pending: None,
            seq,
            slots: [None; 3],
            up: false,
            queued: VecDeque::new(),
            offset: 0,
            incoming: vec![],
            next: Instant::now(),
        }
    }
    fn browser_offer(&mut self) -> Option<Value> {
        let mut api = self.rtc.sdp_api();
        let mid = api.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        api.add_channel(LABELS[2].into());
        let (offer, pending) = api.apply()?;
        self.pending = Some(pending);
        self.audio = Some(BrowserAudio {
            mid,
            started: Instant::now(),
            samples: 0,
        });
        Some(json!({"description":offer,"seq":self.seq}))
    }
    fn offer(&mut self) -> Option<Value> {
        let mut api = self.rtc.sdp_api();
        api.add_channel_with_config(ChannelConfig {
            label: LABELS[0].into(),
            reliability: Reliability::MaxPacketLifetime { lifetime: 60 },
            ..Default::default()
        });
        api.add_channel(LABELS[1].into());
        api.add_channel(LABELS[2].into());
        let (offer, pending) = api.apply()?;
        self.pending = Some(pending);
        Some(json!({"offer":offer,"seq":self.seq}))
    }
    fn send(&mut self, kind: u8, data: &Arc<Vec<u8>>) {
        if !self.up {
            return;
        }
        if let Some(audio) = &mut self.audio {
            // A native mic packet is a tag byte plus one 20 ms Opus frame.
            // Never send system audio or screen data to audio-only peers.
            if kind == AUDIO
                && data.first() == Some(&0)
                && data.len() > 1
                && let Some(writer) = self.rtc.writer(audio.mid)
            {
                let pt = writer
                    .payload_params()
                    .find(|p| p.spec().codec == Codec::Opus)
                    .map(|p| p.pt());
                if let Some(pt) = pt {
                    let now = Instant::now();
                    let elapsed = (now.duration_since(audio.started).as_millis() as u64) * 48;
                    // Keep capture cadence through scheduling jitter, then
                    // advance the RTP clock over a mute or long capture gap.
                    if elapsed > audio.samples + 4800 {
                        audio.samples = elapsed;
                    }
                    let time = MediaTime::new(audio.samples, Frequency::FORTY_EIGHT_KHZ);
                    audio.samples += 960;
                    let _ = writer.write(pt, now, time, &data[1..]);
                }
            }
            if kind == STATE
                && let Some(id) = self.slots[2]
                && let Some(mut channel) = self.rtc.channel(id)
                && let Ok(state) = serde_json::from_slice::<Value>(data)
            {
                let mic = if state["mic"] == true {
                    r#"{"mic":true}"#
                } else {
                    r#"{"mic":false}"#
                };
                let _ = channel.write(true, mic.as_bytes());
            }
            return;
        }
        if kind == SCREEN {
            if self.queued.len() < 8 {
                self.queued.push_back(data.clone());
            }
        } else if let Some(id) = self.slots[kind as usize - 1]
            && let Some(mut ch) = self.rtc.channel(id)
        {
            let _ = ch.write(true, data);
        }
    }
    fn flush_video(&mut self, peer: i64, sockets: &RelaySockets, out: &Outputs) -> bool {
        let Some(channel) = self.slots[1] else {
            return true;
        };
        // Keep only a short prefix of the current frame in SCTP at once. That
        // leaves space for opportunistic Opus and control writes on every wake.
        while let Some(frame) = self.queued.front() {
            let Some(mut ch) = self.rtc.channel(channel) else {
                break;
            };
            if ch.buffered_amount() >= 32 * 1024 {
                break;
            }
            let end = (self.offset + CHUNK).min(frame.len());
            let mut chunk = Vec::with_capacity(1 + end - self.offset);
            chunk.push((end == frame.len()) as u8);
            chunk.extend_from_slice(&frame[self.offset..end]);
            if !matches!(ch.write(true, &chunk), Ok(true)) {
                break;
            }
            if end == frame.len() {
                self.queued.pop_front();
                self.offset = 0;
            } else {
                self.offset = end;
            }
            if !self.drain(peer, sockets, out) {
                return false;
            }
        }
        true
    }

    fn pump(&mut self, peer: i64, batch: &[Media], sockets: &RelaySockets, out: &Outputs) -> bool {
        // Drain negotiation first. str0m timestamps timed SCTP messages using
        // its last input, which may be older than the entire Opus lifetime
        // after an idle period. Advance that clock BEFORE queuing new media.
        // Preserve the initial immediate tick and any timer that woke the
        // worker. Polling after negotiation can report a later deadline.
        let due = self.next;
        if !self.drain(peer, sockets, out) {
            return false;
        }
        let now = Instant::now();
        if (!batch.is_empty() || now >= due.min(self.next))
            && (self.rtc.handle_input(Input::Timeout(now)).is_err()
                || !self.drain(peer, sockets, out))
        {
            return false;
        }
        // Poll to Timeout between writes. Voice and state get a chance to
        // leave before any more fragments enter the SCTP send window.
        for (kind, data) in batch {
            self.send(*kind, data);
            if *kind != SCREEN && !self.drain(peer, sockets, out) {
                return false;
            }
        }
        self.flush_video(peer, sockets, out)
    }
    fn incoming(&mut self, peer: i64, cid: ChannelId, data: Vec<u8>, out: &Outputs) -> bool {
        let Some(i) = self.slots.iter().position(|v| *v == Some(cid)) else {
            return false;
        };
        if i != 1 {
            if data.len() > 4096 {
                return false;
            }
            out.emit(Event::Media(peer, i as u8 + 1, data));
        } else {
            let Some((&end, payload)) = data.split_first() else {
                return false;
            };
            if end > 1
                || payload.len() > CHUNK
                || self.incoming.len() + payload.len() > MAX_FRAME
                || (end == 0 && payload.len() != CHUNK)
            {
                return false;
            }
            self.incoming.extend_from_slice(payload);
            if end == 1 {
                out.emit(Event::Media(
                    peer,
                    SCREEN,
                    std::mem::take(&mut self.incoming),
                ));
            }
        }
        true
    }
    fn drain(&mut self, peer: i64, sockets: &RelaySockets, out: &Outputs) -> bool {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.next = t;
                    return self.rtc.is_alive();
                }
                Ok(Output::Transmit(t)) => {
                    let _ = sockets.tx.try_send((peer, t.contents.to_vec()));
                }
                Ok(Output::Event(e)) => match e {
                    RtcEvent::MediaData(d) => {
                        if self.audio.as_ref().is_some_and(|a| a.mid == d.mid)
                            && d.params.spec().codec == Codec::Opus
                            && (1..4096).contains(&d.data.len())
                        {
                            out.emit(Event::BrowserOpus {
                                peer,
                                sequence: **d.seq_range.start(),
                                timestamp: d.time.rebase(Frequency::FORTY_EIGHT_KHZ).numer(),
                                packet: d.data.to_vec(),
                            });
                        }
                    }
                    RtcEvent::ChannelOpen(cid, label) => {
                        let Some(idx) = LABELS.iter().position(|name| label == *name) else {
                            return false;
                        };
                        if self.audio.is_some() && idx != 2 {
                            return false;
                        }
                        self.slots[idx] = Some(cid);
                        if !self.up
                            && (self.audio.is_some() || self.slots.iter().all(Option::is_some))
                        {
                            self.up = true;
                            out.emit(Event::Connected(peer, true));
                        }
                    }
                    RtcEvent::ChannelData(d) => {
                        if !self.incoming(peer, d.id, d.data, out) {
                            return false;
                        }
                    }
                    RtcEvent::IceConnectionStateChange(IceConnectionState::Disconnected)
                    | RtcEvent::ChannelClose(_)
                    | RtcEvent::Closed => return false,
                    _ => (),
                },
                Err(_) => return false,
            }
        }
    }
}
impl Peer {
    fn disconnect(&mut self, n: i64, out: &Outputs) {
        if let Some(mut link) = self.link.take() {
            if link.up {
                out.emit(Event::Connected(n, false));
            }
            link.rtc.disconnect();
        }
        self.retry = Instant::now() + Duration::from_millis(600);
    }
}
impl Worker {
    fn control(&mut self, cmd: Control) {
        match cmd {
            Control::Roster(ids) => {
                self.peers.retain(|n, p| {
                    if ids
                        .get(n)
                        .is_some_and(|(g, web)| *g == p.generation && *web == p.browser)
                    {
                        true
                    } else {
                        p.disconnect(*n, &self.out);
                        false
                    }
                });
                for (n, (generation, browser)) in ids {
                    self.peers.entry(n).or_insert_with(|| Peer {
                        generation,
                        browser,
                        link: None,
                        retry: Instant::now()
                            + if browser || n > self.me {
                                Duration::ZERO
                            } else {
                                Duration::from_secs(5)
                            },
                    });
                }
            }
            Control::Signal(n, data) => {
                let Some(peer) = self.peers.get_mut(&n) else {
                    return;
                };
                if !peer.browser && n > self.me && data["restart"] == true {
                    peer.disconnect(n, &self.out);
                    return;
                }
                let Some(seq) = data["seq"].as_u64() else {
                    return;
                };
                // The desktop offers to browsers regardless of user ID.
                // Native pairs keep the smaller-ID offerer convention.
                let answer_key = if peer.browser {
                    "description"
                } else {
                    "answer"
                };
                if !peer.browser && n < self.me {
                    let Ok(offer) = serde_json::from_value::<SdpOffer>(data["offer"].clone())
                    else {
                        return;
                    };
                    let mut link = Link::new(self.sockets.rtc(), seq);
                    let Ok(answer) = link.rtc.sdp_api().accept_offer(offer) else {
                        return;
                    };
                    peer.disconnect(n, &self.out);
                    peer.link = Some(link);
                    peer.retry = Instant::now() + Duration::from_secs(14);
                    self.out
                        .emit(Event::Signal(n, json!({"answer":answer,"seq":seq})));
                } else if let Some(link) = peer.link.as_mut()
                    && link.seq == seq
                    && let Ok(answer) =
                        serde_json::from_value::<SdpAnswer>(data[answer_key].clone())
                    && let Some(pending) = link.pending.take()
                    && link.rtc.sdp_api().accept_answer(pending, answer).is_err()
                {
                    peer.disconnect(n, &self.out);
                }
            }
        }
    }
    fn run(mut self) {
        let mut events = Events::with_capacity(32);
        let mut batch = Vec::with_capacity(38);
        loop {
            let requests = std::mem::take(&mut *self.ctrl.lock().unwrap());
            if requests.closed {
                return;
            }
            if let Some(ids) = requests.roster {
                self.control(Control::Roster(ids));
            }
            for (n, queue) in requests.signals {
                for signal in queue {
                    self.control(Control::Signal(n, signal));
                }
            }
            let mut next = Instant::now() + Duration::from_secs(1);
            for (&n, peer) in &mut self.peers {
                if !peer.link.as_ref().is_some_and(|l| l.up) && peer.retry <= Instant::now() {
                    peer.disconnect(n, &self.out);
                    if peer.browser || self.me < n {
                        self.epoch += 1;
                        let mut link = Link::new(self.sockets.rtc(), self.epoch);
                        let offer = if peer.browser {
                            link.browser_offer()
                        } else {
                            link.offer()
                        };
                        if let Some(mut offer) = offer {
                            if peer.browser {
                                offer["generation"] = json!(peer.generation);
                            }
                            self.out.emit(Event::Signal(n, offer));
                            peer.link = Some(link);
                        }
                        peer.retry = Instant::now() + Duration::from_secs(10);
                    } else {
                        self.out.emit(Event::Signal(n, json!({"restart":true})));
                        peer.retry = Instant::now() + Duration::from_secs(12);
                    }
                }
                if !peer.link.as_ref().is_some_and(|l| l.up) {
                    next = next.min(peer.retry);
                }
            }
            batch.clear();
            batch.extend(
                self.audio
                    .try_iter()
                    .take(32)
                    .chain(self.screen.try_iter().take(6)),
            );
            for (&n, peer) in &mut self.peers {
                let Some(link) = peer.link.as_mut() else {
                    continue;
                };
                if !link.pump(n, &batch, &self.sockets, &self.out) {
                    peer.disconnect(n, &self.out);
                    continue;
                }
                next = next.min(link.next);
                if !link.queued.is_empty() {
                    next = next.min(Instant::now() + Duration::from_millis(2));
                }
            }
            {
                let relay = &self.sockets;
                for (n, packet) in relay.rx.try_iter().take(256) {
                    let Some(peer) = self.peers.get_mut(&n) else {
                        continue;
                    };
                    let Some(link) = peer.link.as_mut() else {
                        continue;
                    };
                    let Ok(contents) = packet.as_slice().try_into() else {
                        continue;
                    };
                    let input = Input::Receive(
                        Instant::now(),
                        Receive {
                            proto: Protocol::Udp,
                            source: virtual_address(n),
                            destination: relay.addr,
                            contents,
                        },
                    );
                    if !link.rtc.accepts(&input) {
                        continue;
                    }
                    if link.rtc.handle_input(input).is_err()
                        || !link.drain(n, &self.sockets, &self.out)
                    {
                        peer.disconnect(n, &self.out);
                    } else {
                        next = next.min(link.next);
                    }
                }
            }
            let wait = next.saturating_duration_since(Instant::now());
            if let Err(error) = self.poll.poll(&mut events, Some(wait)) {
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
        }
    }
}
