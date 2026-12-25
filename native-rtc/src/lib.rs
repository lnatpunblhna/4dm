//! 4dm's browser-free WebRTC mesh transport.
//!
//! Native pairs use three data channels. Browser pairs use an Opus audio
//! track and one data channel for microphone state. Opus and call state
//! never sit in the video frame queue. Sessions use local UDP sockets or a caller-provided datagram
//! tunnel. Tunnel sessions never open UDP sockets or advertise real addresses.
use mio::{Events, Interest, Poll, Token, Waker, net::UdpSocket};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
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
    Connected(i64, bool),
}
type Roster = BTreeMap<i64, String>;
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
            Event::Media(..) => {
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
    pub fn start(me: i64) -> Result<Self, String> {
        Self::create(me, None, false).map_err(|e| format!("WebRTC UDP 初始化失败：{e}"))
    }
    /// Browser links always use UDP. Create separately from a relayed
    /// native session only after the user allows direct connections.
    pub fn browser(me: i64) -> Result<Self, String> {
        Self::create(me, None, true).map_err(|e| format!("网页语音 UDP 初始化失败：{e}"))
    }
    pub fn relayed(me: i64) -> Result<(Self, Relay), String> {
        let (tx, outgoing) = mpsc::sync_channel(256);
        let (incoming, rx) = mpsc::sync_channel(256);
        let io = RelaySockets {
            addr: virtual_address(me),
            tx,
            rx,
        };
        let session = Self::create(me, Some(io), false).map_err(|e| e.to_string())?;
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
    fn create(me: i64, relay: Option<RelaySockets>, browser: bool) -> io::Result<Self> {
        let poll = Poll::new()?;
        let wake = Arc::new(Waker::new(poll.registry(), Token(0))?);
        let sockets = if let Some(io) = relay {
            Sockets(vec![], Some(io))
        } else {
            Sockets::new(&poll)?
        };
        let control = Arc::new(Mutex::new(Requests::default()));
        let notifications = Arc::new(Mutex::new(Notifications::default()));
        let (media, audio) = mpsc::sync_channel(32);
        let (video, screen) = mpsc::sync_channel(6);
        let (tx, events) = mpsc::sync_channel(192);
        let (vt, frames) = mpsc::sync_channel(6);
        let worker = Worker {
            me,
            browser,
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
        self.update_roster(peers.iter().map(|&id| (id, String::new())).collect());
    }
    /// A leave and rejoin can happen between two membership snapshots.
    pub fn update_roster(&mut self, mut ids: BTreeMap<i64, String>) {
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
        // Disconnect before waking so an idle session releases its UDP ports immediately.
        self.control.lock().unwrap().closed = true;
        let _ = self.wake.wake();
    }
}

// One socket per interface allows str0m to identify the precise destination of
// received packets, and to send ICE checks from the advertised source address.
struct Sockets(Vec<(SocketAddr, UdpSocket)>, Option<RelaySockets>);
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
impl Sockets {
    fn new(poll: &Poll) -> io::Result<Self> {
        let mut ips = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
        for iface in if_addrs::get_if_addrs().unwrap_or_default() {
            let ip = iface.ip();
            if let IpAddr::V4(v) = ip
                && !v.is_unspecified()
                && !v.is_multicast()
                && !v.is_link_local()
                && !ips.contains(&ip)
            {
                ips.push(ip);
            }
        }
        let mut list = Vec::new();
        for ip in ips.into_iter().take(12) {
            let Ok(socket) = std::net::UdpSocket::bind((ip, 0)) else {
                continue;
            };
            socket.set_nonblocking(true)?;
            let _ = socket2::SockRef::from(&socket).set_recv_buffer_size(2 * 1024 * 1024);
            let addr = socket.local_addr()?;
            let mut s = UdpSocket::from_std(socket);
            poll.registry()
                .register(&mut s, Token(list.len() + 1), Interest::READABLE)?;
            list.push((addr, s));
        }
        if list.is_empty() {
            return Err(io::ErrorKind::AddrNotAvailable.into());
        }
        Ok(Self(list, None))
    }
    fn rtc(&self) -> Rtc {
        let mut rtc = Rtc::new(Instant::now());
        if let Some(relay) = &self.1 {
            rtc.add_local_candidate(
                Candidate::host(relay.addr, "udp").expect("virtual ICE candidate"),
            );
        }
        for (addr, _) in &self.0 {
            if let Ok(c) = Candidate::host(*addr, "udp") {
                rtc.add_local_candidate(c);
            }
        }
        rtc
    }
}

struct Worker {
    browser: bool,
    me: i64,
    ctrl: Arc<Mutex<Requests>>,
    audio: Receiver<Media>,
    screen: Receiver<Media>,
    sockets: Sockets,
    poll: Poll,
    out: Outputs,
    peers: BTreeMap<i64, Peer>,
    epoch: u64,
}
struct Peer {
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
            if kind != STATE {
                return;
            }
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
    fn flush_video(&mut self) {
        let Some(channel) = self.slots[1] else { return };
        let Some(mut ch) = self.rtc.channel(channel) else {
            return;
        };
        // Keep only a short prefix of the current frame in SCTP at once. That
        // leaves space for opportunistic Opus and control writes on every wake.
        while let Some(frame) = self.queued.front() {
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
        }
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
    fn drain(&mut self, peer: i64, sockets: &Sockets, out: &Outputs) -> bool {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    self.next = t;
                    return self.rtc.is_alive();
                }
                Ok(Output::Transmit(t)) => {
                    if let Some(relay) = &sockets.1 {
                        let _ = relay.tx.try_send((peer, t.contents.to_vec()));
                    } else if let Some((_, socket)) =
                        sockets.0.iter().find(|(addr, _)| *addr == t.source)
                    {
                        let _ = socket.send_to(&t.contents, t.destination);
                    }
                }
                Ok(Output::Event(e)) => match e {
                    RtcEvent::MediaData(d) => {
                        if self.audio.as_ref().is_some_and(|a| a.mid == d.mid)
                            && d.params.spec().codec == Codec::Opus
                            && (1..4096).contains(&d.data.len())
                        {
                            let mut packet = Vec::with_capacity(d.data.len() + 1);
                            packet.push(0);
                            packet.extend_from_slice(&d.data);
                            out.emit(Event::Media(peer, AUDIO, packet));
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
                    if ids.get(n) == Some(&p.generation) {
                        true
                    } else {
                        p.disconnect(*n, &self.out);
                        false
                    }
                });
                for (n, generation) in ids {
                    self.peers.entry(n).or_insert_with(|| Peer {
                        generation,
                        link: None,
                        retry: Instant::now()
                            + if self.browser || n > self.me {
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
                if !self.browser && n > self.me && data["restart"] == true {
                    peer.disconnect(n, &self.out);
                    return;
                }
                let Some(seq) = data["seq"].as_u64() else {
                    return;
                };
                // The desktop offers to browsers regardless of user ID.
                // Native pairs keep the smaller-ID offerer convention.
                let answer_key = if self.browser {
                    "description"
                } else {
                    "answer"
                };
                if !self.browser && n < self.me {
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
        let mut packet = [0; 4096];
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
                    if self.browser || self.me < n {
                        self.epoch += 1;
                        let mut link = Link::new(self.sockets.rtc(), self.epoch);
                        let offer = if self.browser {
                            link.browser_offer()
                        } else {
                            link.offer()
                        };
                        if let Some(mut offer) = offer {
                            if self.browser {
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
            for (kind, data) in self
                .audio
                .try_iter()
                .take(32)
                .chain(self.screen.try_iter().take(6))
            {
                for link in self.peers.values_mut().filter_map(|p| p.link.as_mut()) {
                    link.send(kind, &data);
                }
            }
            for (&n, peer) in &mut self.peers {
                let Some(link) = peer.link.as_mut() else {
                    continue;
                };
                link.flush_video();
                let now = Instant::now();
                if (now >= link.next && link.rtc.handle_input(Input::Timeout(now)).is_err())
                    || !link.drain(n, &self.sockets, &self.out)
                {
                    peer.disconnect(n, &self.out);
                    continue;
                }
                next = next.min(link.next);
                if !link.queued.is_empty() {
                    next = next.min(now + Duration::from_millis(2));
                }
            }
            if let Some(relay) = &self.sockets.1 {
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
            for event in &events {
                let Some(i) = event.token().0.checked_sub(1) else {
                    continue;
                };
                let (addr, socket) = &self.sockets.0[i];
                // Edge-triggered sockets must be drained to WouldBlock.
                loop {
                    let (len, source) = match socket.recv_from(&mut packet) {
                        Ok(pair) => pair,
                        // Windows reports ICMP rejection of an ICE probe on the
                        // next read. Other candidates may still be reachable.
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::ConnectionReset | io::ErrorKind::Interrupted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    };
                    let Ok(contents) = packet[..len].try_into() else {
                        continue;
                    };
                    let input = Input::Receive(
                        Instant::now(),
                        Receive {
                            proto: Protocol::Udp,
                            source,
                            destination: *addr,
                            contents,
                        },
                    );
                    let Some((&n, peer)) = self
                        .peers
                        .iter_mut()
                        .find(|(_, p)| p.link.as_ref().is_some_and(|l| l.rtc.accepts(&input)))
                    else {
                        continue;
                    };
                    let link = peer.link.as_mut().unwrap();
                    if link.rtc.handle_input(input).is_err()
                        || !link.drain(n, &self.sockets, &self.out)
                    {
                        peer.disconnect(n, &self.out);
                    }
                }
            }
        }
    }
}
