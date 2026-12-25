//! Native call orchestration. Keep network round trips off the media and UI threads.
use crate::settings::{Sound, Voice};
use crate::{Picture, client::Client, picture};
use fourdm_audio::Audio;
use fourdm_rtc::{Event, Session};
use fourdm_screen::{Capture, Decoder};
use fourdm_server::social::voice_rules;
use serde_json::{Value as V, json};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(test)]
mod browser_test;
mod network;
use network::signaling;

type Id = i64;
const OPUS: u8 = 1;
const SCREEN: u8 = 2;
const STATE: u8 = 3;
type FrameSlot = Arc<Mutex<Option<(Id, Picture)>>>;
#[derive(Default, Clone, PartialEq)]
pub struct Person {
    pub web: bool,
    generation: String,
    pub name: String,
    pub mic: bool,
    pub connected: bool,
    pub talking: bool,
    pub sharing: bool,
    pub codec: String,
    pub height: u32,
    h264: Option<bool>,
}
#[derive(Default, Clone, PartialEq)]
pub struct Live {
    pub web_direct: bool,
    pub restrictions: i64,
    pub people: BTreeMap<Id, Person>,
    pub source: Option<Id>,
    pub fps: u32,
    pub system: bool,
    pub deaf: bool,
    pub mic: bool,
    pub sharing: bool,
    pub ready: bool,
    pub encoder: String,
}
impl Live {
    pub fn allows(&self, feature: i64) -> bool {
        self.restrictions & feature == 0
    }

    pub fn supports_h264(&self) -> bool {
        self.ready && self.people.values().all(|p| p.h264 != Some(false))
    }
}
pub enum Command {
    AllowWebDirect,
    Mic(bool),
    Deaf(bool),
    Share(u32, u32, usize, Option<bool>),
    Stop,
    Configure(Sound),
    ReopenDevice(bool),
    PeerVolume(Id, u16),
    Expand(bool),
}
enum Update {
    Live(Live),
    Note(String),
    MicFailed,
    Done(String),
}
pub struct Call {
    pub server: Id,
    pub channel: Id,
    pub name: String,
    pub me: Id,
    pub started: Instant,
    pub live: Live,
    pub expanded: bool,
    events: Receiver<Update>,
    cmd: Sender<Command>,
    stop: Arc<AtomicBool>,
    latest: FrameSlot,
    finished: bool,
}
impl Call {
    pub fn start(
        client: Client,
        server: Id,
        channel: Id,
        name: String,
        me: Id,
        audio: (Sound, Voice),
        answer: Option<String>,
    ) -> Result<Self, String> {
        let (tx, events) = mpsc::channel();
        let (cmd, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let latest: FrameSlot = Default::default();
        let setup = Job {
            sound: audio.0,
            voice: audio.1,
            client,
            destination: if server == 0 {
                json!({"user":channel,"answer":answer})
            } else {
                json!({"channel":channel})
            },
            me,
            tx: tx.clone(),
            stop: stop.clone(),
            rx,
            latest: latest.clone(),
        };
        thread::Builder::new()
            .name("4dm media".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let result = setup.run();
                let _ = tx.send(Update::Done(
                    result.err().unwrap_or_else(|| "通话已结束".into()),
                ));
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            server,
            channel,
            name,
            me,
            live: Live::default(),
            started: Instant::now(),
            expanded: false,
            events,
            cmd,
            stop,
            latest,
            finished: false,
        })
    }
    pub fn send(&self, cmd: Command) {
        let _ = self.cmd.send(cmd);
    }
    pub fn tick(
        &mut self,
        frame: &mut Option<Picture>,
        win: &mut gpui_kit::Window,
    ) -> (bool, Option<String>, bool) {
        let mut mic_failed = false;
        let mut note = None;
        let mut dirty = false;
        loop {
            match self.events.try_recv() {
                Ok(Update::Live(state)) => {
                    if state.source != self.live.source {
                        if let Some(old) = frame.take() {
                            let _ = win.drop_image(old);
                        }
                        if state.source.is_none() {
                            self.expanded = false;
                            self.send(Command::Expand(false));
                        }
                    }
                    self.live = state;
                    dirty = true;
                }
                Ok(Update::MicFailed) => mic_failed = true,
                Ok(Update::Note(n)) => note = Some(n),
                Ok(Update::Done(n)) => {
                    self.finished = true;
                    note = Some(n);
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finished = true;
                    note = Some("通话线程已退出".into());
                    break;
                }
                Err(_) => break,
            }
        }
        if let Some((source, f)) = self.latest.lock().unwrap().take()
            && self.live.source == Some(source)
        {
            if let Some(old) = frame.replace(f) {
                let _ = win.drop_image(old);
            }
            dirty = true;
        }
        (dirty || note.is_some(), note, mic_failed)
    }
    pub fn active(&self) -> bool {
        !self.finished
    }
}
impl Drop for Call {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct Job {
    destination: V,
    sound: Sound,
    voice: Voice,
    client: Client,
    me: Id,
    stop: Arc<AtomicBool>,
    tx: Sender<Update>,
    rx: Receiver<Command>,
    latest: FrameSlot,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn permitted_effect(sound: &Sound, restrictions: i64) -> fourdm_audio::Effect {
    if restrictions & voice_rules::EFFECTS != 0 {
        return Default::default();
    }
    sound.effect()
}

fn apply_levels(audio: &mut Audio, sound: &Sound, restrictions: i64) {
    let [mic, output, system] = sound.volumes;
    audio.voice_effect(permitted_effect(sound, restrictions));
    audio.volumes(mic, output, system);
    let [ns, aec, agc] = sound.effects;
    audio.microphone_processing(ns.then_some(sound.noise_mode), aec, agc);
}
/// Private Opus round trip. This worker owns no session, socket or file.
pub fn preview(sound: Sound, phase: Arc<AtomicU8>) -> Result<(), String> {
    let cancelled = || phase.load(Ordering::Acquire) == 0;
    if cancelled() {
        return Ok(());
    }
    let mut audio = Audio::new_with_output(sound.output.as_deref())?;
    audio.select_input(sound.input.as_deref())?;
    apply_levels(&mut audio, &sound, 0);
    if cancelled() {
        return Ok(());
    }
    audio.mic(true)?;
    if phase
        .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    let start = Instant::now();
    let mut packets = Vec::with_capacity(150);
    while !cancelled() && start.elapsed() < Duration::from_secs(3) {
        if let Some(e) = audio.take_error() {
            return Err(e);
        }
        while let Some(p) = audio.poll() {
            packets.push(p);
        }
        thread::sleep(Duration::from_millis(4));
    }
    audio.mic(false)?;
    if phase
        .compare_exchange(2, 3, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    if packets.is_empty() {
        return Err("没有收到麦克风数据，请检查输入设备".into());
    }
    let start = Instant::now();
    for (i, packet) in packets.iter().enumerate() {
        if cancelled() {
            return Ok(());
        }
        if let Some(e) = audio.take_error() {
            return Err(e);
        }
        audio.receive(1, packet);
        thread::sleep(Duration::from_millis(20 * (i + 1) as u64).saturating_sub(start.elapsed()));
    }
    for _ in 0..12 {
        if cancelled() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
impl Job {
    fn note(&self, n: impl Into<String>) {
        let _ = self.tx.send(Update::Note(n.into()));
    }
    fn run(&self) -> Result<(), String> {
        let (mut rtc, relay) = if self.client.secure() {
            let (session, relay) = Session::relayed(self.me)?;
            (session, Some(relay))
        } else {
            (Session::start(self.me)?, None)
        };
        let destination = self.destination.clone();
        let (signals, out) = mpsc::channel();
        let (input, roster) = mpsc::channel();
        let (client, stop) = (self.client.clone(), self.stop.clone());
        let updates = self.tx.clone();
        thread::spawn(move || {
            signaling(client, destination, relay, stop, out, input, |message| {
                let _ = updates.send(Update::Note(message.into()));
            })
        });
        let mut current = Live {
            web_direct: !self.client.secure(),
            ..Live::default()
        };
        let mut browser: Option<Session> = None;
        let mut sound = self.sound.clone();
        let mut voice = self.voice.clone();
        let mut scan = Instant::now();
        let mut published = Live::default();
        let mut capture: Option<Capture> = None;
        let mut audio: Option<Audio> = None;
        let (mut height, mut expanded) = (1080u32, false);
        let mut decoder: Option<Decoder> = None;
        let mut decode_key = (0, 0);
        let mut speak: BTreeMap<Id, Instant> = BTreeMap::new();
        let mut last_state = Instant::now() - Duration::from_secs(2);
        let mut last_video = Instant::now();
        let mut last_publish = Instant::now();
        let mut stamp = Instant::now();
        let mut frames = 0;
        #[cfg(windows)]
        let mut installed = crate::ffmpeg::ready();
        #[cfg(target_os = "macos")]
        let h264 = false;
        #[cfg(windows)]
        let mut h264 = installed && !cfg!(test) && fourdm_screen::h264_available();

        let mut previous = Vec::new();
        while !self.stop.load(Ordering::Acquire) {
            while let Ok(result) = roster.try_recv() {
                let v = result?;
                if v["id"] != self.me {
                    return Err("通话身份不匹配".into());
                }
                // The active call can outlive the selected community in the UI.
                let restrictions = v["voice_restrictions"].as_i64().unwrap_or_default();
                if restrictions != current.restrictions {
                    current.restrictions = restrictions;
                    if let Some(a) = &mut audio {
                        a.voice_effect(permitted_effect(&sound, restrictions));
                    }
                    if !current.allows(voice_rules::SCREEN) {
                        capture = None;
                        for person in current.people.values_mut() {
                            person.sharing = false;
                        }
                    }
                    if !current.allows(voice_rules::SCREEN | voice_rules::SYSTEM)
                        && let Some(a) = &mut audio
                    {
                        let _ = a.system_audio(false);
                        for &id in current.people.keys() {
                            a.remove(-id);
                        }
                    }
                    if current.ready {
                        self.note("频道通话权限已更新");
                    }
                }
                if !current.ready {
                    current.ready = true;
                    current.deaf = voice.deaf;
                    // Screen transport tests use synthetic peers and must not
                    // open a real WASAPI endpoint on a headless Windows host.
                    if !cfg!(test) {
                        let mut engine =
                            Audio::configured(sound.input.as_deref(), sound.output.as_deref());
                        apply_levels(&mut engine, &sound, current.restrictions);
                        engine.deafen(voice.deaf);
                        if voice.mic
                            && let Err(e) = engine.mic(true)
                        {
                            let _ = self.tx.send(Update::MicFailed);
                            self.note(e);
                        }
                        audio = Some(engine);
                        scan = Instant::now();
                    }
                    current.people.insert(
                        self.me,
                        Person {
                            name: v["name"].as_str().unwrap_or_default().into(),
                            connected: true,
                            h264: Some(h264),
                            ..Person::default()
                        },
                    );
                }
                let mut native = BTreeMap::new();
                let mut web = BTreeMap::new();
                for peer in v["peers"].as_array().into_iter().flatten() {
                    let Some(id) = peer["id"].as_i64().filter(|id| *id > 0 && *id != self.me)
                    else {
                        continue;
                    };
                    let is_web = peer["web"] == true;
                    let generation = peer["generation"].as_str().unwrap_or_default().to_owned();
                    if is_web {
                        web.insert(id, generation.clone());
                    } else {
                        native.insert(id, generation.clone());
                    }
                    if current
                        .people
                        .get(&id)
                        .is_some_and(|p| p.generation != generation || p.web != is_web)
                    {
                        current.people.remove(&id);
                        speak.remove(&id);
                        if let Some(a) = &mut audio {
                            a.remove(id);
                            a.remove(-id);
                        }
                    }
                    if !current.people.contains_key(&id)
                        && let Some(&level) = voice.peers.get(&id)
                        && let Some(a) = &mut audio
                    {
                        a.peer_volume(id, level);
                    }
                    current.people.entry(id).or_insert_with(|| Person {
                        web: is_web,
                        generation,
                        name: peer["name"].as_str().unwrap_or_default().into(),
                        ..Person::default()
                    });
                }
                current.people.retain(|id, _| {
                    let keep = *id == self.me || native.contains_key(id) || web.contains_key(id);
                    if !keep {
                        if let Some(a) = &mut audio {
                            a.remove(*id);
                            a.remove(-*id);
                        }
                        speak.remove(id);
                    }
                    keep
                });
                rtc.update_roster(native);
                if web.is_empty() {
                    browser = None;
                } else if current.web_direct && browser.is_none() {
                    match Session::browser(self.me) {
                        Ok(session) => browser = Some(session),
                        Err(e) => {
                            current.web_direct = false;
                            self.note(e);
                        }
                    }
                }
                if let Some(session) = &mut browser {
                    session.update_roster(web);
                }
                for msg in v["signals"].as_array().into_iter().flatten() {
                    if let Some(from) = msg["from"].as_i64() {
                        if current.people.get(&from).is_some_and(|p| p.web) {
                            if let Some(session) = &mut browser {
                                session.signal(from, msg["data"].clone());
                            }
                        } else {
                            rtc.signal(from, msg["data"].clone());
                        }
                    }
                }
            }
            #[cfg(windows)]
            if !installed && crate::ffmpeg::ready() {
                installed = true;
                h264 = fourdm_screen::h264_available();
                if let Some(me) = current.people.get_mut(&self.me) {
                    me.h264 = Some(h264);
                }
            }
            for command in self.rx.try_iter() {
                if !current.ready && !matches!(command, Command::Configure(_)) {
                    self.note("请等待语音频道连接成功");
                    continue;
                }
                match command {
                    Command::AllowWebDirect => current.web_direct = true,
                    Command::Mic(on) => {
                        if let Some(a) = &mut audio {
                            match a.mic(on) {
                                Ok(()) => current.mic = on,
                                Err(e) => {
                                    let _ = self.tx.send(Update::MicFailed);
                                    self.note(e);
                                }
                            }
                        }
                    }
                    Command::Deaf(on) => {
                        current.deaf = on;
                        if let Some(a) = &mut audio {
                            a.deafen(on);
                        }
                    }
                    Command::Configure(next) => {
                        if let Some(a) = &mut audio {
                            if sound.input != next.input
                                && let Err(e) = a.select_input(next.input.as_deref())
                            {
                                self.note(e);
                            }
                            if sound.output != next.output
                                && let Err(e) = a.select_output(next.output.as_deref())
                            {
                                self.note(e);
                            }
                            apply_levels(a, &next, current.restrictions);
                        }
                        sound = next;
                    }
                    Command::ReopenDevice(input) => {
                        if let Some(a) = &mut audio {
                            let result = if input {
                                a.select_input(sound.input.as_deref())
                            } else {
                                a.select_output(sound.output.as_deref())
                            };
                            if let Err(e) = result {
                                self.note(e);
                            }
                        }
                    }
                    Command::PeerVolume(id, level) => {
                        if let Some(a) = &mut audio
                            && current.people.contains_key(&id)
                            && id != self.me
                        {
                            voice.peers.insert(id, level);
                            a.peer_volume(id, level);
                        }
                    }
                    Command::Share(h, fps, tier, system) => {
                        if !current.allows(voice_rules::SCREEN) {
                            self.note("此频道已禁用屏幕共享");
                            continue;
                        }
                        #[cfg(windows)]
                        if !crate::ffmpeg::ready() {
                            self.note("请先在设置的「屏幕共享」中下载 FFmpeg");
                            continue;
                        }
                        // A quality change cannot start a new capture or change loopback.
                        if system.is_none() && capture.is_none() {
                            continue;
                        }
                        if system.is_some() && (capture.is_some() || current.source.is_some()) {
                            self.note("已有成员在共享屏幕");
                            continue;
                        }
                        match if current.supports_h264() {
                            Capture::with_bitrate(h, fps, tier)
                        } else {
                            Capture::fallback()
                        } {
                            Ok(c) => {
                                height = h;
                                capture = Some(c);
                                if system == Some(true)
                                    && current.allows(voice_rules::SYSTEM)
                                    && let Some(a) = &mut audio
                                {
                                    match a.system_audio(true) {
                                        Ok(()) => current.system = true,
                                        Err(e) => self.note(e),
                                    }
                                }
                                current.encoder = "正在启动".into();
                            }
                            Err(e) => self.note(e),
                        }
                    }
                    Command::Stop => capture = None,
                    Command::Expand(on) => expanded = on,
                }
            }
            if let Some(a) = &mut audio {
                if scan.elapsed() >= Duration::from_secs(1) {
                    let _ = a.refresh_devices();
                    scan = Instant::now();
                }
                if current.mic && !a.mic_enabled() {
                    let _ = self.tx.send(Update::MicFailed);
                }
                current.mic = a.mic_enabled();
                current.system = a.system_enabled();
                while let Some(mut bytes) = a.poll() {
                    bytes.insert(0, 0);
                    if let Some(session) = &mut browser {
                        session.send(OPUS, bytes.clone());
                    }
                    rtc.send(OPUS, bytes);
                }
                if a.speaking() {
                    speak.insert(self.me, Instant::now());
                }
                if let Some(e) = a.take_error() {
                    self.note(e);
                }
            }
            let mut remote_frames = vec![];
            for i in 0..96 {
                let mut web_event = || browser.as_mut().and_then(Session::poll).map(|e| (true, e));
                let mut native_event = || rtc.poll().map(|e| (false, e));
                let next = if i % 2 == 0 {
                    native_event().or_else(web_event)
                } else {
                    web_event().or_else(native_event)
                };
                let Some((web, event)) = next else { break };
                let id = match &event {
                    Event::Signal(id, _) | Event::Connected(id, _) | Event::Media(id, _, _) => id,
                };
                if current.people.get(id).is_none_or(|p| p.web != web) {
                    continue;
                }
                match event {
                    Event::Signal(to, data) => {
                        signals.send((to, data)).map_err(|_| "信令服务已断开")?;
                    }
                    Event::Connected(id, on) => {
                        if let Some(p) = current.people.get_mut(&id) {
                            p.connected = on;
                            if !on {
                                if let Some(a) = &mut audio {
                                    a.remove(-id);
                                }
                                p.sharing = false;
                                p.mic = false;
                                p.h264 = None;
                            }
                        }

                        last_state = Instant::now() - Duration::from_secs(2);
                    }
                    Event::Media(id, kind, bytes) => {
                        let Some(p) = current.people.get_mut(&id) else {
                            continue;
                        };
                        match kind {
                            OPUS if (2..=4096).contains(&bytes.len()) => {
                                if let Some(a) = &mut audio {
                                    if bytes[0] == 0 && a.receive(id, &bytes[1..]) {
                                        speak.insert(id, Instant::now());
                                    }
                                    if bytes[0] == 1
                                        && p.sharing
                                        && current.restrictions & voice_rules::SYSTEM == 0
                                    {
                                        a.receive(-id, &bytes[1..]);
                                    }
                                }
                            }
                            SCREEN => {
                                if p.sharing {
                                    remote_frames.push((id, bytes));
                                }
                            }
                            STATE if bytes.len() <= 512 => {
                                if let Ok(v) = serde_json::from_slice::<V>(&bytes) {
                                    p.mic = v["mic"] == true;
                                    if p.web {
                                        continue;
                                    }
                                    if p.sharing
                                        && v["share"] != true
                                        && let Some(a) = &mut audio
                                    {
                                        a.remove(-id);
                                    }
                                    p.sharing = v["share"] == true
                                        && current.restrictions & voice_rules::SCREEN == 0;
                                    p.h264 = v["h264"].as_bool();
                                    p.codec = v["codec"]
                                        .as_str()
                                        .unwrap_or("")
                                        .chars()
                                        .take(32)
                                        .collect();
                                    p.height = v["height"].as_u64().unwrap_or(720) as u32;
                                }
                            }
                            _ => (),
                        }
                    }
                }
            }
            if capture.is_some()
                && current
                    .people
                    .iter()
                    .any(|(id, p)| *id < self.me && p.sharing)
            {
                capture = None;
                self.note("另一位成员已开始共享");
            }
            if capture.is_some()
                && current.encoder.starts_with("H.264")
                && current.people.values().any(|p| p.h264 == Some(false))
            {
                capture = Capture::fallback().map_err(|e| self.note(e)).ok();
                self.note("有成员缺少 H.264 解码器，已切换兼容模式");
            }
            let mut local_frames = vec![];
            if let Some(c) = &mut capture {
                for _ in 0..5 {
                    match c.poll() {
                        Ok(Some(bytes)) => {
                            current.encoder = c.encoder();
                            local_frames.push(bytes);
                        }
                        Ok(None) => break,
                        Err(e) => {
                            self.note(e);
                            capture = None;
                            break;
                        }
                    }
                }
            }
            current.sharing = capture.is_some();
            if !current.sharing && current.system {
                if let Some(a) = &mut audio {
                    let _ = a.system_audio(false);
                }
                current.system = false;
            }
            if current.sharing
                && current.system
                && let Some(a) = &mut audio
            {
                while let Some(mut bytes) = a.poll_system() {
                    bytes.insert(0, 1);
                    rtc.send(OPUS, bytes);
                }
            }
            if let Some(me) = current.people.get_mut(&self.me) {
                me.mic = current.mic;
                me.sharing = current.sharing;
                me.codec = current.encoder.clone();
                me.height = if current.encoder.contains("JPEG") {
                    720
                } else {
                    height
                };
                let status=json!({"mic":me.mic,"share":me.sharing,"height":me.height,"codec":me.codec,"h264":h264}).to_string().into_bytes();
                if status != previous || last_state.elapsed().as_millis() > 800 {
                    if let Some(session) = &mut browser {
                        session.send(STATE, json!({"mic":me.mic}).to_string().into_bytes());
                    }
                    rtc.send(STATE, status.clone());
                    previous = status;
                    last_state = Instant::now();
                }
            }
            for (id, p) in current.people.iter_mut() {
                p.talking = p.mic && speak.get(id).is_some_and(|t| t.elapsed().as_millis() < 290);
            }
            current.source = current
                .people
                .iter()
                .find(|(_, p)| p.sharing)
                .map(|(id, _)| *id);
            let source = current.source.unwrap_or_default();
            let resolution = if expanded {
                current
                    .people
                    .get(&source)
                    .map(|p| p.height)
                    .filter(|h| matches!(h, 1080 | 2160))
                    .unwrap_or(720)
            } else {
                720
            };
            if (source, resolution) != decode_key {
                decode_key = (source, resolution);
                frames = 0;
                current.fps = 0;
                last_video = Instant::now();
                decoder = if source > 0 {
                    Decoder::with_height(resolution)
                        .map_err(|e| self.note(e))
                        .ok()
                } else {
                    None
                };
            }
            for bytes in local_frames {
                if source == self.me {
                    if let Some(d) = &mut decoder {
                        d.push(bytes.clone());
                    }
                    rtc.send(SCREEN, bytes);
                    frames += 1;
                }
            }
            for (id, bytes) in remote_frames {
                if id == source
                    && let Some(d) = &mut decoder
                {
                    d.push(bytes);
                    frames += 1;
                }
            }
            if let Some(d) = &mut decoder {
                match d.poll() {
                    Ok(Some(image)) => {
                        last_video = Instant::now();
                        if self.latest.lock().unwrap().is_none() {
                            let f = picture(image::DynamicImage::ImageRgba8(image));
                            *self.latest.lock().unwrap() = Some((source, f));
                        }
                    }
                    Ok(None) => (),
                    Err(e) => {
                        decoder = None;
                        self.note(e);
                    }
                }
            }
            if source > 0 && last_video.elapsed().as_secs() > 9 {
                self.note("正在等待可解码的屏幕画面");
                last_video = Instant::now();
                decode_key = (0, 0);
            }
            if stamp.elapsed().as_secs() >= 1 {
                current.fps = frames;
                frames = 0;
                stamp = Instant::now();
            }
            if last_publish.elapsed().as_millis() >= 50 && published != current {
                published = current.clone();
                last_publish = Instant::now();
                if self.tx.send(Update::Live(published.clone())).is_err() {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(3));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn channel_effect_bypass_preserves_presets_and_custom_pitch() {
        for preset in [0, 3] {
            let sound = Sound {
                preset,
                pitch: 5,
                ..Default::default()
            };
            assert!(permitted_effect(&sound, voice_rules::SCREEN | voice_rules::SYSTEM).active());
            assert!(!permitted_effect(&sound, voice_rules::EFFECTS).active());
            assert!(permitted_effect(&sound, 0).active());
        }
    }

    /// A native peer publishes a synthetic JPEG. Exercise the actual server,
    /// signaling thread, WebRTC connection, decoder and GPUI frame handoff.
    #[test]
    fn native_call_receives_screen_and_observes_leave() {
        call_screen(false, false)
    }
    #[test]
    fn tls_relays_native_screen_and_waits_for_web_direct_consent() {
        call_screen(true, false)
    }
    #[test]
    fn tls_call_recovers_after_lost_polls_and_cut_relay_streams() {
        call_screen(true, true)
    }
    fn call_screen(secure: bool, interrupt: bool) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let closed = stop.clone();
        let mut server = fourdm_server::Server::open(std::path::Path::new(":memory:")).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let mut base = Client {
            addr: addr.to_string(),
            ..Default::default()
        };
        if secure {
            let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
            let chain = temp.path().join("test.pem");
            let key = temp.path().join("test.key");
            std::fs::write(&chain, cert.cert.pem()).unwrap();
            std::fs::write(&key, cert.signing_key.serialize_pem()).unwrap();
            server = server.with_tls(&chain, &key).unwrap();
            base.addr = format!("tls://{addr}");
            base.trust = Some(crate::client::make_config(Some(chain)).unwrap());
        }
        let capture = Arc::new(AtomicBool::new(false));
        let routing = capture.clone();
        let offline = Arc::new(AtomicBool::new(false));
        let blocked = offline.clone();
        let (connections, sockets) = mpsc::channel();
        let worker = thread::spawn(move || {
            for socket in listener.incoming() {
                if closed.load(Ordering::Acquire) {
                    break;
                }
                if blocked.load(Ordering::Acquire) {
                    continue;
                }
                let socket = socket.unwrap();
                if routing.load(Ordering::Acquire) {
                    connections.send(socket.try_clone().unwrap()).unwrap();
                }
                server.accept(socket);
            }
        });
        if secure {
            let mut bad = base.clone();
            bad.trust = Some(crate::client::make_config(None).unwrap());
            assert!(bad.rpc(json!({"op":"hello"})).is_err());
            bad = base.clone();
            bad.addr = format!("tls://localhost:{}", addr.port());
            assert!(bad.rpc(json!({"op":"hello"})).is_err());
            bad.addr = addr.to_string();
            assert!(bad.rpc(json!({"op":"hello"})).is_err());
        }
        let register = |name: &str| {
            let mut client = base.clone();
            let user = client
                .rpc(json!({"op":"register","name":name,"password":"test-password"}))
                .unwrap();
            client.token = user["token"].as_str().unwrap().to_owned();
            (client, user["id"].as_i64().unwrap())
        };
        let (alice, a) = register("Alice");
        let (bob, b) = register("Bob");
        let community = alice
            .rpc(json!({"op":"create_server","name":"Testing"}))
            .unwrap();
        bob.rpc(json!({"op":"join_server","invite":community["invite"]}))
            .unwrap();
        let group = community["id"].as_i64().unwrap();
        let channels = alice.rpc(json!({"op":"channels","server":group})).unwrap();
        let channel = channels["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "voice")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        capture.store(interrupt, Ordering::Release);
        let call = Call::start(
            alice.clone(),
            group,
            channel,
            "Voice".into(),
            a,
            (
                Sound::default(),
                Voice {
                    deaf: true,
                    ..Default::default()
                },
            ),
            None,
        )
        .unwrap();
        let (mut peer, relay) = if secure {
            let (peer, relay) = Session::relayed(b).unwrap();
            (peer, Some(relay))
        } else {
            (Session::start(b).unwrap(), None)
        };
        let (signals, out) = mpsc::channel();
        let (input, roster) = mpsc::channel();
        let leave = Arc::new(AtomicBool::new(false));
        let done = leave.clone();
        let sender = thread::spawn(move || {
            signaling(
                bob,
                json!({"channel":channel}),
                relay,
                done,
                out,
                input,
                |_| {},
            )
        });
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&image::RgbImage::new(160, 90))
            .unwrap();
        let status = json!({"share":true,"codec":"JPEG","mic":false,"h264":false})
            .to_string()
            .into_bytes();
        let timeout = Instant::now() + Duration::from_secs(15);
        let mut connected = false;
        let mut interrupted = false;
        let mut recovering = false;
        let mut restored = false;
        let mut restriction_requested = false;
        let mut restriction_seen = false;
        let mut restriction_lifted = false;
        let set_rules = |disabled: i64| {
            alice
                .rpc(json!({"op":"edit_channel","server":group,"channel":channel,
                "name":"Voice","voice_restrictions":disabled}))
                .unwrap();
        };
        loop {
            assert!(Instant::now() < timeout, "no decoded screen frame");
            for msg in roster.try_iter() {
                let msg = msg.unwrap();
                if msg["peers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p["id"] == a)
                {
                    peer.update_peers(&[a]);
                }
                for signal in msg["signals"].as_array().unwrap() {
                    peer.signal(a, signal["data"].clone());
                }
            }
            while let Some(event) = peer.poll() {
                match event {
                    Event::Signal(to, data) => signals.send((to, data)).unwrap(),
                    Event::Connected(_, on) => connected = on,
                    _ => (),
                }
            }
            if connected {
                peer.send(STATE, status.clone());
                peer.send(SCREEN, jpeg.clone());
            }
            for event in call.events.try_iter() {
                match event {
                    Update::Done(reason) => panic!("{reason}"),
                    Update::Note(n) if n.contains("正在重连") => recovering = true,
                    Update::Note(n) if n.contains("连接已恢复") => restored = true,
                    Update::Live(state) if !state.allows(voice_rules::SCREEN) => {
                        assert!(state.source.is_none() && !state.people[&b].sharing);
                        if !restriction_seen {
                            restriction_seen = true;
                            set_rules(0);
                        }
                    }
                    Update::Live(state) if restriction_seen && state.source == Some(b) => {
                        restriction_lifted = true;
                    }
                    _ => {}
                }
            }
            let frame = call.latest.lock().unwrap().take();
            if let Some((id, image)) = frame {
                assert_eq!(id, b);
                // Keep publishing while the channel forbids screen sharing.
                if !secure && !restriction_lifted {
                    if !restriction_requested {
                        restriction_requested = true;
                        set_rules(voice_rules::SCREEN);
                    }
                    continue;
                }
                if !interrupt || (restored && image.size(0).width.0 == 320) {
                    break;
                }
                if !interrupted {
                    interrupted = true;
                    capture.store(false, Ordering::Release);
                    offline.store(true, Ordering::Release);
                    for stream in sockets.try_iter() {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                    }
                    thread::sleep(Duration::from_millis(1100));
                    offline.store(false, Ordering::Release);
                    // A new frame size rules out a buffered pre-outage frame.
                    jpeg.clear();
                    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
                        .encode_image(&image::RgbImage::new(320, 180))
                        .unwrap();
                }
            }
            thread::sleep(Duration::from_millis(40));
        }
        assert!(!interrupt || (recovering && restored));
        if !interrupt {
            // A third, browser-only member joins while both desktop clients are live.
            let (web, id) = register("Browser");
            web.rpc(json!({"op":"join_server","invite":community["invite"]}))
                .unwrap();
            let request = |op| {
                web.rpc(json!({"op":op,"channel":channel,"session":"w".repeat(32),
                "mixed_voice":true,"voice_rules":true}))
                    .unwrap()
            };
            assert_eq!(request("web_join")["peers"].as_array().unwrap().len(), 2);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Update::Live(state) = call
                    .events
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap()
                    && state.people.get(&id).is_some_and(|p| p.web)
                {
                    assert!(state.people[&b].connected);
                    assert_eq!(state.web_direct, !secure);
                    break;
                }
            }
            if secure {
                thread::sleep(Duration::from_millis(550));
                assert_eq!(request("web_poll")["signals"], json!([]));
                call.send(Command::AllowWebDirect);
            }
            loop {
                let reply = request("web_poll");
                if let Some(msg) = reply["signals"].as_array().unwrap().first() {
                    assert_eq!(msg["from"], a);
                    let offer = &msg["data"]["description"];
                    assert_eq!(offer["type"], "offer");
                    let sdp = offer["sdp"].as_str().unwrap();
                    assert!(sdp.contains("m=audio") && !sdp.contains("m=video"));
                    break;
                }
                assert!(Instant::now() < deadline, "no browser offer");
                thread::sleep(Duration::from_millis(60));
            }
            request("web_leave");
        }
        leave.store(true, Ordering::Release);
        drop(signals);
        sender.join().unwrap();
        drop(peer);
        let timeout = Instant::now() + Duration::from_secs(5);
        loop {
            let update = call
                .events
                .recv_timeout(timeout.saturating_duration_since(Instant::now()))
                .unwrap();
            if let Update::Live(state) = update
                && !state.people.contains_key(&b)
            {
                assert_eq!(state.source, None);
                assert!(state.deaf);
                assert!(!state.mic && !state.system);
                break;
            }
        }
        if interrupt {
            // Hang up during a second outage, before a retry can succeed.
            offline.store(true, Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match call
                    .events
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap()
                {
                    Update::Note(n) if n.contains("正在重连") => break,
                    Update::Done(reason) => panic!("{reason}"),
                    _ => {}
                }
            }
        }
        // Wait for media cleanup before taking the test server down.
        call.stop.store(true, Ordering::Release);
        offline.store(false, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = call
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            if let Update::Done(reason) = update {
                assert_eq!(reason, "通话已结束");
                break;
            }
        }
        drop(call);
        if interrupt {
            // The server should see a leave, not have to wait 20s for expiry.
            loop {
                let channels = alice.rpc(json!({"op":"channels","server":group})).unwrap();
                let room = channels["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["id"] == channel)
                    .unwrap();
                if room["participants"].as_array().is_none_or(Vec::is_empty) {
                    break;
                }
                assert!(Instant::now() < deadline, "call still active after hangup");
                thread::sleep(Duration::from_millis(50));
            }
        }
        stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(addr);
        worker.join().unwrap();
    }
}
