//! 4dm's native voice engine. The wire format is one raw 20 ms Opus packet,
//! 48 kHz mono. The caller owns signaling and the transport.
mod denoise;
mod effects;
mod playout;
mod resample;
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use denoise::Denoiser;
pub use denoise::NoiseMode;
pub use effects::Effect;
use opus1::{Application, Bitrate, Channels, OpusDecoder, OpusEncoder, SampleRate, Signal};
use playout::{Track, limit};
use resample::Resample;
use sonora::{AudioProcessing, Config, StreamConfig as DspStream, config::GainController2};
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroU32,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

const RATE: u32 = 48_000;
const BLOCK: usize = 480;
const SAMPLES: usize = BLOCK * 2;
const MAX_PACKET: usize = 1275;
const MAX_DECODED: usize = 12 * BLOCK;
const NEURAL: u8 = 8;
const DEEP: u8 = 16;
const GATE: u8 = 32;
const NOISE: u8 = 1;
const ECHO: u8 = 2;
const GAIN: u8 = 4;
type Block = [f32; BLOCK];
type Played = Arc<Mutex<Playback>>;

/// Display names which can be passed directly to select_input/select_output.
/// The default device is a separate UI choice represented by None.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub default_input: Option<String>,
    pub default_output: Option<String>,
}

type Endpoints = Vec<(String, Device)>;

fn unique_names<T>(items: &mut [(String, T)]) {
    // Avoid treating the last remaining duplicate as a previously selected one.
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let mut used = std::collections::HashSet::new();
    for group in items.chunk_by_mut(|a, b| a.0 == b.0) {
        let mut index = if group.len() > 1 { 1 } else { 0 };
        for (name, _) in group {
            let base = name.clone();
            loop {
                if index > 0 {
                    *name = format!("{base} ({index})");
                }
                index += 1;
                if used.insert(name.clone()) {
                    break;
                }
            }
        }
    }
}

struct Catalog {
    inputs: Endpoints,
    outputs: Endpoints,
}

struct Selection {
    name: Option<String>,
    // Pin an explicitly named endpoint for the lifetime of this selection.
    // Two identical USB headsets can trade enumeration positions on unplug.
    pinned: Option<Device>,
}
impl Selection {
    fn new(name: Option<&str>) -> Self {
        Self {
            name: name.map(str::to_owned),
            pinned: None,
        }
    }
    fn resolve(
        &mut self,
        direction: Direction,
        catalog: Option<&Catalog>,
    ) -> Result<Device, String> {
        let device = direction.resolve(self.name.as_deref(), catalog)?;
        if let Some(name) = self.name.as_ref() {
            if let Some(previous) = self.pinned.as_ref() {
                if !same_device(previous, &device) {
                    return Err(format!("「{name}」已更换，请重新选择设备"));
                }
            } else {
                self.pinned = Some(device.clone());
            }
        }
        Ok(device)
    }
}

impl Catalog {
    fn scan() -> Result<Self, String> {
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        let devices = cpal::default_host()
            .devices()
            .map_err(|e| format!("无法列出音频设备：{e}"))?;
        for device in devices {
            let Ok(name) = device.name() else { continue };
            if device.supports_input() {
                inputs.push((name.clone(), device.clone()));
            }
            if device.supports_output() {
                outputs.push((name, device));
            }
        }
        unique_names(&mut inputs);
        unique_names(&mut outputs);
        Ok(Self { inputs, outputs })
    }
    fn names(self) -> Devices {
        let host = cpal::default_host();
        let default_name = |items: &Endpoints, default: Option<Device>| {
            let device = default?;
            items
                .iter()
                .find(|(_, d)| same_device(&device, d))
                .map(|(name, _)| name.clone())
                .or_else(|| device.name().ok())
        };
        Devices {
            default_input: default_name(&self.inputs, host.default_input_device()),
            default_output: default_name(&self.outputs, host.default_output_device()),
            inputs: self.inputs.into_iter().map(|v| v.0).collect(),
            outputs: self.outputs.into_iter().map(|v| v.0).collect(),
        }
    }
}

/// Enumerates endpoints without creating a microphone or a loopback stream.
pub fn devices() -> Result<Devices, String> {
    Ok(Catalog::scan()?.names())
}

#[derive(Clone, Copy)]
enum Direction {
    Input,
    Output,
}
impl Direction {
    fn resolve(self, name: Option<&str>, list: Option<&Catalog>) -> Result<Device, String> {
        let Some(name) = name else {
            let host = cpal::default_host();
            return match self {
                Self::Input => host
                    .default_input_device()
                    .ok_or_else(|| "没有可用的默认麦克风".into()),
                Self::Output => host
                    .default_output_device()
                    .ok_or_else(|| "没有可用的默认播放设备".into()),
            };
        };
        let fresh;
        let catalog = match list {
            Some(v) => v,
            None => {
                fresh = Catalog::scan()?;
                &fresh
            }
        };
        let (items, label) = match self {
            Self::Input => (&catalog.inputs, "麦克风"),
            Self::Output => (&catalog.outputs, "播放设备"),
        };
        items
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.clone())
            .ok_or_else(|| format!("找不到{label}「{name}」"))
    }
}

// The failure flag belongs to one stream, so an error from an old endpoint
// cannot invalidate the stream that replaced it.
struct Endpoint {
    _stream: Stream,
    device: Device,
    failed: Arc<AtomicBool>,
    pulse: Arc<Pulse>,
}
// A WASAPI endpoint can stop delivering callbacks during a headset profile
// change without reporting a stream error or changing the device ID.
struct Pulse {
    start: Instant,
    last: AtomicU32,
}
impl Pulse {
    fn mark(&self) {
        self.last
            .store(self.start.elapsed().as_millis() as u32, Ordering::Relaxed);
    }
    fn stalled(&self) -> bool {
        let last = self.last.load(Ordering::Relaxed);
        (self.start.elapsed().as_millis() as u32).wrapping_sub(last) > 2000
    }
}
type Report = Box<dyn FnMut(cpal::StreamError) + Send>;

impl Endpoint {
    fn open(
        device: Device,
        errors: &SyncSender<String>,
        label: &'static str,
        start: impl FnOnce(&Device, Report, Arc<Pulse>) -> Result<Stream, String>,
    ) -> Result<Self, String> {
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let tx = errors.clone();
        let report = Box::new(move |e| {
            if !flag.swap(true, Ordering::Relaxed) {
                let _ = tx.try_send(format!("{label}异常：{e}"));
            }
        });
        let pulse = Arc::new(Pulse {
            start: Instant::now(),
            last: AtomicU32::new(0),
        });
        let stream =
            start(&device, report, pulse.clone()).map_err(|e| format!("无法启动{label}：{e}"))?;
        Ok(Self {
            _stream: stream,
            device,
            failed,
            pulse,
        })
    }

    fn active_on(&self, device: &Device) -> bool {
        !self.failed.load(Ordering::Relaxed) && same_device(&self.device, device)
    }
}
fn same_device(previous: &Device, current: &Device) -> bool {
    #[cfg(windows)]
    {
        use cpal::platform::DeviceInner::Wasapi;
        let (Wasapi(a), Wasapi(b)) = (previous.as_inner(), current.as_inner());
        // CPAL's WASAPI equality compares IMMDevice IDs, not labels.
        a == b
    }
    #[cfg(not(windows))]
    {
        previous.name().ok() == current.name().ok()
    }
}

fn percent(value: u16) -> u8 {
    value.min(200) as u8
}
fn scale(percent: u8) -> f32 {
    f32::from(percent) / 100.
}

fn config(flags: u8) -> Config {
    Config {
        echo_canceller: (flags & ECHO != 0).then(Default::default),
        noise_suppression: (flags & NOISE != 0).then(Default::default),
        // Never change the shared hardware microphone volume.
        gain_controller2: (flags & GAIN != 0 && flags & (DEEP | NEURAL) == 0).then(|| {
            GainController2 {
                adaptive_digital: Some(Default::default()),
                ..Default::default()
            }
        }),
        ..Default::default()
    }
}

fn processor(config: Config) -> AudioProcessing {
    AudioProcessing::builder()
        .capture_config(DspStream::new(RATE, 1))
        .render_config(DspStream::new(RATE, 1))
        .config(config)
        .build()
}

fn active(pcm: &[f32]) -> bool {
    // About -42 dBFS RMS, after noise suppression.
    pcm.iter().map(|v| v * v).sum::<f32>() > pcm.len() as f32 * 0.008f32.powi(2)
}

struct Voice {
    encoder: OpusEncoder,
    apm: AudioProcessing,
    denoiser: Denoiser,
    flags: u8,
    packet: [f32; SAMPLES],
    half: usize,
    effect: Effect,
    processor: effects::Processor,
    gain: Arc<AtomicU8>,
}
impl Voice {
    fn new(flags: u8, gain: Arc<AtomicU8>) -> Result<Self, String> {
        // APM already conditions the microphone. Preserve the processed
        // waveform without the VoIP preset's extra high-pass filter.
        let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Audio)
            .map_err(|e| e.to_string())?;
        encoder.set_bitrate(Bitrate::BitsPerSecond(NonZeroU32::new(64_000).unwrap()));
        encoder.set_signal(Signal::Voice);
        encoder.set_complexity(9).map_err(|e| e.to_string())?;
        Ok(Self {
            encoder,
            apm: processor(config(flags)),
            denoiser: Denoiser::new(flags),
            flags,
            packet: [0.; SAMPLES],
            half: 0,
            effect: Effect::default(),
            processor: effects::Processor::default(),
            gain,
        })
    }
    fn process(
        &mut self,
        mic: &Block,
        render: &Block,
        delay: i32,
        flags: u8,
    ) -> Option<(Vec<u8>, bool)> {
        if self.flags != flags {
            if (self.flags ^ flags) & !GATE != 0 {
                self.apm.apply_config(config(flags));
            }
            self.denoiser.configure(self.flags, flags);
            self.flags = flags;
        }
        let output: &mut Block = (&mut self.packet[self.half..self.half + BLOCK])
            .try_into()
            .unwrap();
        if flags & ECHO != 0 {
            let mut scratch = [0.; BLOCK];
            self.apm
                .process_render_f32(&[render], &mut [&mut scratch])
                .ok()?;
            let _ = self.apm.set_stream_delay_ms(delay.clamp(0, 500));
        }
        self.apm
            .process_capture_f32(&[mic], &mut [&mut output[..]])
            .ok()?;
        self.denoiser.process(output);
        self.half += BLOCK;
        if self.half < SAMPLES {
            return None;
        }
        self.half = 0;
        // Apply the user's slider after AGC so automatic processing cannot
        // undo attenuation or restore a microphone set to zero.
        let gain = scale(self.gain.load(Ordering::Relaxed));
        self.processor.process(
            &mut self.packet,
            if gain == 0. {
                Effect::default()
            } else {
                self.effect
            },
        );
        for x in &mut self.packet {
            *x = limit(*x * gain);
        }
        let mut encoded = [0; MAX_PACKET];
        let n = self
            .encoder
            .encode(&self.packet, SAMPLES, &mut encoded)
            .ok()?;
        Some((encoded[..n].to_vec(), active(&self.packet)))
    }
}

struct Decoder {
    opus: OpusDecoder,
    expected_rtp: Option<(u64, u64)>,
}
impl Decoder {
    // Only repair short, confirmed sequence gaps. Timestamp jumps by
    // themselves are normal when a browser mutes or uses DTX.
    fn decode(
        &mut self,
        packet: &[u8],
        rtp: Option<(u64, u64)>,
        pcm: &mut [f32; MAX_DECODED + 2 * SAMPLES],
    ) -> Option<(usize, usize)> {
        let mut repaired = 0;
        if let Some((seq, time)) = rtp
            && let Some((expected, next)) = self.expected_rtp
            && seq > expected
            && let Some(gap) = time.checked_sub(next)
            && (120..=2 * SAMPLES as u64).contains(&gap)
            && gap.is_multiple_of(120)
        {
            // The codec uses concealment when the following packet has no FEC.
            repaired = self.opus.decode_fec(packet, gap as usize, pcm).unwrap_or(0);
        }
        let len = self
            .opus
            .decode(packet, MAX_DECODED, &mut pcm[repaired..])
            .ok()?;
        self.expected_rtp =
            rtp.map(|(seq, time)| (seq.saturating_add(1), time.saturating_add(len as u64)));
        Some((repaired, repaired + len))
    }
}
struct Levels {
    output: u8,
    system: u8,
    peers: HashMap<u64, u8>,
}
impl Default for Levels {
    fn default() -> Self {
        Self {
            output: 100,
            system: 100,
            peers: HashMap::new(),
        }
    }
}
impl Levels {
    fn gain(&self, track: i64) -> f32 {
        let peer = self
            .peers
            .get(&track.unsigned_abs())
            .copied()
            .unwrap_or(100);
        let system = if track < 0 { self.system } else { 100 };
        scale(peer) * scale(self.output) * scale(system)
    }
}
// The call thread hands off decoded packets. The output callback owns the
// jitter buffers and can play them even while another thread holds the lock.
struct Pending {
    fresh: Option<Track>,
    packets: VecDeque<(Box<[f32]>, usize)>,
    samples: usize,
}
#[derive(Default)]
struct Playback {
    levels: Levels,
    tracks: HashMap<i64, Pending>,
    // A short ring of actual playout samples, including silence and clipping.
    reference: VecDeque<f32>,
    output_ms: i32,
}
impl Playback {
    fn volumes(&mut self, output: u16, system: u16) {
        self.levels.output = percent(output);
        self.levels.system = percent(system);
    }
    fn peer_volume(&mut self, peer: i64, value: u16) {
        self.levels
            .peers
            .insert(peer.unsigned_abs(), percent(value));
    }
    fn enqueue(&mut self, peer: i64, pcm: &[f32], repaired: usize) {
        let pending = self.tracks.entry(peer).or_insert_with(|| Pending {
            fresh: Some(Track::new(self.levels.gain(peer))),
            packets: VecDeque::new(),
            samples: 0,
        });
        // Bound the handoff even if a device stops issuing callbacks.
        while pending.samples + pcm.len() > MAX_DECODED {
            let Some((old, _)) = pending.packets.pop_front() else {
                break;
            };
            pending.samples -= old.len();
        }
        let skip = if pending.fresh.is_some() && pending.packets.is_empty() {
            repaired
        } else {
            0
        };
        pending.samples += pcm.len() - skip;
        pending
            .packets
            .push_back((pcm[skip..].into(), repaired - skip));
    }
    fn render_reference(&mut self) -> (Block, i32) {
        let mut out = [0.; BLOCK];
        let lag = self.reference.len().saturating_sub(BLOCK) as i32 / 48;
        for sample in &mut out {
            if let Some(x) = self.reference.pop_front() {
                *sample = x
            } else {
                break;
            }
        }
        // The AEC analyzes at capture time; subtract time already spent in the ring.
        (out, self.output_ms - lag)
    }
}

#[derive(Default)]
struct Mixer {
    tracks: HashMap<i64, Track>,
    reference: VecDeque<f32>,
}
impl Mixer {
    fn sync(&mut self, played: &Played) {
        let Ok(mut inbox) = played.try_lock() else {
            return;
        };
        let Playback { levels, tracks, .. } = &mut *inbox;
        self.tracks.retain(|peer, _| tracks.contains_key(peer));
        for (&peer, pending) in tracks {
            // Removing and rejoining between callbacks must reset the track.
            if let Some(track) = pending.fresh.take() {
                self.tracks.insert(peer, track);
            }
            let track = self.tracks.get_mut(&peer).unwrap();
            track.gain = levels.gain(peer);
            for (pcm, repaired) in pending.packets.drain(..) {
                // Don't replay missing time already rendered as silence.
                track.enqueue(&pcm[repaired.min(track.missing)..]);
            }
            pending.samples = 0;
        }
    }
    fn next(&mut self) -> f32 {
        let x = limit(self.tracks.values_mut().map(Track::next).sum());
        if self.reference.len() >= BLOCK * 4 {
            self.reference.pop_front();
        }
        self.reference.push_back(x);
        x
    }
    fn publish_reference(&mut self, played: &Played, output_ms: i32) {
        if let Ok(mut inbox) = played.try_lock() {
            let excess = (inbox.reference.len() + self.reference.len()).saturating_sub(4 * BLOCK);
            inbox.reference.drain(..excess);
            inbox.reference.append(&mut self.reference);
            inbox.output_ms = output_ms;
        }
    }
}
struct Microphone {
    endpoint: Endpoint,
    packets: Receiver<(Vec<u8>, bool, Instant)>,
    last: Option<Instant>,
}

struct Loopback {
    endpoint: Endpoint,
    packets: Receiver<(Vec<u8>, Instant)>,
}
fn music_encoder() -> Result<OpusEncoder, String> {
    let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Audio)
        .map_err(|e| e.to_string())?;
    encoder.set_signal(Signal::Music);
    encoder.set_bitrate(Bitrate::BitsPerSecond(NonZeroU32::new(80_000).unwrap()));
    encoder.set_complexity(6).map_err(|e| e.to_string())?;
    Ok(encoder)
}

fn output<T: SizedSample + FromSample<f32>>(
    device: &Device,
    cfg: &StreamConfig,
    played: Played,
    report: Report,
    pulse: Arc<Pulse>,
) -> Result<Stream, String> {
    let channels = cfg.channels as usize;
    let mut resample = Resample::new(RATE, cfg.sample_rate.0);
    let mut mix = Mixer {
        reference: VecDeque::with_capacity(4 * BLOCK),
        ..Default::default()
    };
    played.lock().unwrap().tracks.clear();
    let stream = device
        .build_output_stream(
            cfg,
            move |data: &mut [T], info| {
                pulse.mark();
                mix.sync(&played);
                let ts = info.timestamp();
                let output_ms = ts
                    .playback
                    .duration_since(&ts.callback)
                    .unwrap_or(Duration::from_millis(10))
                    .as_millis() as i32;
                for dst in data.chunks_exact_mut(channels) {
                    dst.fill(T::from_sample(resample.pull(|| mix.next())));
                }
                mix.publish_reference(&played, output_ms);
            },
            report,
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

type Captured = (Block, i32, Instant);

fn input<T: SizedSample>(
    device: &Device,
    cfg: &StreamConfig,
    tx: SyncSender<Captured>,
    report: Report,
    pulse: Arc<Pulse>,
) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let channels = cfg.channels as usize;
    let mut block = [0.; BLOCK];
    let mut cursor = 0;
    let mut resample = Resample::new(cfg.sample_rate.0, RATE);
    let stream = device
        .build_input_stream(
            cfg,
            move |data: &[T], info| {
                pulse.mark();
                let ts = info.timestamp();
                let lag = ts
                    .callback
                    .duration_since(&ts.capture)
                    .unwrap_or(Duration::from_millis(10))
                    .as_millis() as i32;
                for src in data.chunks_exact(channels) {
                    let x = src.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32;
                    resample.push(x.clamp(-1., 1.), |v| {
                        block[cursor] = v;
                        cursor += 1;
                        if cursor == BLOCK {
                            let _ = tx.try_send((block, lag, Instant::now()));
                            cursor = 0;
                        }
                    });
                }
            },
            report,
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

// Common WASAPI shared-mode and integer endpoint formats.
macro_rules! stream {
    ($build:ident,$device:ident,$cfg:ident,$sender:expr,$errors:expr,$pulse:expr) => {
        match $cfg.sample_format() {
            SampleFormat::F32 => $build::<f32>($device, &$cfg.config(), $sender, $errors, $pulse),
            SampleFormat::I16 => $build::<i16>($device, &$cfg.config(), $sender, $errors, $pulse),
            SampleFormat::I32 => $build::<i32>($device, &$cfg.config(), $sender, $errors, $pulse),
            SampleFormat::U16 => $build::<u16>($device, &$cfg.config(), $sender, $errors, $pulse),
            other => Err(format!("不支持的音频设备格式 {other:?}")),
        }
    };
}

pub struct Audio {
    mic: Option<Microphone>,
    system: Option<Loopback>,
    speaker: Option<Endpoint>,
    input: Selection,
    output: Selection,
    scan_failed: bool,
    gain: Arc<AtomicU8>,
    flags: Arc<AtomicU8>,
    effect: Arc<AtomicU32>,
    deaf: bool,
    played: Played,
    decoders: HashMap<i64, Decoder>,
    errors: SyncSender<String>,
    events: Receiver<String>,
}
impl Audio {
    /// Start playback only. No capture device is touched until mic(true).
    pub fn new() -> Result<Self, String> {
        Self::new_with_output(None)
    }
    pub fn new_with_output(name: Option<&str>) -> Result<Self, String> {
        let mut audio = Self::detached(None, None);
        audio.select_output(name)?;
        Ok(audio)
    }
    /// Keep the chosen routes even when the output device is unplugged.
    /// No capture will start until the caller explicitly enables it.
    pub fn configured(input: Option<&str>, output: Option<&str>) -> Self {
        let mut audio = Self::detached(input, output);
        let _ = audio.refresh(true);
        audio
    }
    fn detached(input: Option<&str>, output: Option<&str>) -> Self {
        let played = Arc::new(Mutex::new(Playback {
            reference: VecDeque::with_capacity(4 * BLOCK),
            ..Default::default()
        }));
        let (errors, events) = mpsc::sync_channel(8);
        Self {
            mic: None,
            system: None,
            speaker: None,
            input: Selection::new(input),
            output: Selection::new(output),
            scan_failed: false,
            gain: Arc::new(AtomicU8::new(100)),
            effect: Arc::new(AtomicU32::new(0)),
            flags: Arc::new(AtomicU8::new(NOISE | ECHO | GAIN)),
            deaf: false,
            played,
            decoders: HashMap::new(),
            errors,
            events,
        }
    }

    pub fn mic_enabled(&self) -> bool {
        self.mic.is_some()
    }
    pub fn system_enabled(&self) -> bool {
        self.system.is_some()
    }

    /// Change voice output only. The separately consented loopback still
    /// captures the system's default render endpoint.
    pub fn select_output(&mut self, name: Option<&str>) -> Result<(), String> {
        self.output = Selection::new(name);
        self.speaker = None;
        self.route_output(None)
    }
    fn route_output(&mut self, catalog: Option<&Catalog>) -> Result<(), String> {
        let result = self
            .output
            .resolve(Direction::Output, catalog)
            .and_then(|d| self.bind_output(d));
        if result.is_err() {
            self.speaker = None;
            let mut playback = self.played.lock().unwrap();
            playback.tracks.clear();
            playback.reference.clear();
        }
        result
    }
    fn bind_output(&mut self, device: Device) -> Result<(), String> {
        if self
            .speaker
            .as_ref()
            .is_some_and(|s| s.active_on(&device) && !s.pulse.stalled())
        {
            return Ok(());
        }
        // Never let two endpoint callbacks consume the same playback queue.
        self.speaker = None;
        let endpoint = Endpoint::open(
            device,
            &self.errors,
            "播放设备",
            |device, report, pulse| {
                let cfg = device.default_output_config().map_err(|e| e.to_string())?;
                stream!(output, device, cfg, self.played.clone(), report, pulse)
            },
        )?;
        self.speaker = Some(endpoint);
        self.played.lock().unwrap().reference.clear();
        Ok(())
    }

    /// With the mic off, selection only validates a label. It must never
    /// create a stream, including when the user picks the default endpoint.
    pub fn select_input(&mut self, name: Option<&str>) -> Result<(), String> {
        if let Some(mic) = &self.mic {
            mic.endpoint.failed.store(true, Ordering::Relaxed);
        }
        self.choose_input(name, None)
    }
    fn choose_input(
        &mut self,
        name: Option<&str>,
        catalog: Option<&Catalog>,
    ) -> Result<(), String> {
        self.input = Selection::new(name);
        if !self.mic_enabled() {
            if name.is_some() {
                self.input.resolve(Direction::Input, catalog)?;
            }
            return Ok(());
        }
        self.route_input(catalog)
    }
    fn route_input(&mut self, catalog: Option<&Catalog>) -> Result<(), String> {
        let result = self
            .input
            .resolve(Direction::Input, catalog)
            .and_then(|d| self.bind_input(d));
        if result.is_err() {
            self.mic = None;
        }
        result
    }

    /// All three controls are linear 0–200 percent, unity at 100.
    /// Publish one coherent snapshot to the microphone worker, without opening devices.
    pub fn voice_effect(&self, effect: Effect) {
        self.effect.store(effect.pack(), Ordering::Relaxed);
    }
    pub fn volumes(&mut self, mic: u16, output: u16, system: u16) {
        self.gain.store(percent(mic), Ordering::Relaxed);
        self.played.lock().unwrap().volumes(output, system);
    }
    /// Adjust both remote tracks of a participant, without scaling other peers.
    pub fn peer_volume(&mut self, peer: i64, value: u16) {
        self.played.lock().unwrap().peer_volume(peer, value);
    }

    /// Reconcile hot-plug events. Only playback retries while disconnected.
    /// A failed capture is closed until the caller explicitly starts it again.
    pub fn refresh_devices(&mut self) -> Result<Devices, String> {
        self.refresh(false)
    }
    fn refresh(&mut self, initial: bool) -> Result<Devices, String> {
        let catalog = Catalog::scan().inspect_err(|e| {
            if !self.scan_failed {
                self.scan_failed = true;
                let _ = self.errors.try_send(e.clone());
            }
        })?;
        self.scan_failed = false;
        self.reconcile(&catalog, initial);
        Ok(catalog.names())
    }
    fn reconcile(&mut self, catalog: &Catalog, initial: bool) {
        self.refresh_capture(catalog);
        let was_playing = self.speaker.is_some();
        if let Err(e) = self.route_output(Some(catalog)) {
            if initial || was_playing {
                let _ = self.errors.try_send(format!("{e}，正在等待播放设备恢复"));
            }
        } else if !initial && !was_playing {
            let _ = self.errors.try_send("音频播放已恢复".into());
        }
    }
    fn refresh_capture(&mut self, catalog: &Catalog) {
        if self.mic_enabled()
            && let Err(e) = self.route_input(Some(catalog))
        {
            let _ = self
                .errors
                .try_send(format!("{e}，麦克风已关闭，请重新开启"));
        }
        if self.system_enabled() {
            let result = Direction::Output
                .resolve(None, Some(catalog))
                .and_then(|d| self.bind_loopback(d));
            if let Err(e) = result {
                self.system = None;
                let _ = self.errors.try_send(format!("{e}，已停止共享系统声音"));
            }
        }
    }

    pub fn mic(&mut self, enabled: bool) -> Result<(), String> {
        if !enabled {
            // Dropping the capture stream also disconnects its worker. Its
            // outgoing queue cannot be reused after unmuting.
            self.mic = None;
            return Ok(());
        }
        if self.mic.is_some() {
            return Ok(());
        }
        self.route_input(None)
    }

    fn bind_input(&mut self, device: Device) -> Result<(), String> {
        if self
            .mic
            .as_ref()
            .is_some_and(|m| m.endpoint.active_on(&device) && !m.endpoint.pulse.stalled())
        {
            return Ok(());
        }
        self.mic = None;
        let cfg = device
            .default_input_config()
            .map_err(|e| format!("无法读取麦克风格式：{e}"))?;
        let (tx, rx) = mpsc::sync_channel::<Captured>(5);
        let (encoded, packets) = mpsc::sync_channel(5);
        let (ready, init) = mpsc::sync_channel(1);
        let flags = self.flags.clone();
        let effect = self.effect.clone();
        let gain = self.gain.clone();
        let played = self.played.clone();
        played.lock().unwrap().reference.clear();
        std::thread::Builder::new()
            .name("4dm-opus".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                let mut dsp = match Voice::new(flags.load(Ordering::Relaxed), gain) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                while let Ok((block, capture_ms, when)) = rx.recv() {
                    let (render, output_ms) = played.lock().unwrap().render_reference();
                    dsp.effect = Effect::unpack(effect.load(Ordering::Relaxed));
                    let delay = output_ms + capture_ms + when.elapsed().as_millis() as i32;
                    if let Some((packet, speaking)) =
                        dsp.process(&block, &render, delay, flags.load(Ordering::Relaxed))
                        && let Err(mpsc::TrySendError::Disconnected(_)) =
                            encoded.try_send((packet, speaking, when))
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        init.recv().map_err(|_| "无法启动音频处理线程")??;
        let endpoint = Endpoint::open(
            device,
            &self.errors,
            "麦克风",
            |device, report, pulse| stream!(input, device, cfg, tx, report, pulse),
        )?;
        self.mic = Some(Microphone {
            endpoint,
            packets,
            last: None,
        });
        Ok(())
    }

    /// Opt-in Windows WASAPI loopback, independent of the microphone.
    /// This taps the entire default output, including calls and notifications.
    /// The owner must disable it when screen sharing ends.
    pub fn system_audio(&mut self, on: bool) -> Result<(), String> {
        if !on {
            self.system = None;
            return Ok(());
        }
        if self.system.is_some() {
            return Ok(());
        }
        if !cfg!(windows) {
            return Err("系统声音共享需要 Windows WASAPI".into());
        }
        self.bind_loopback(Direction::Output.resolve(None, None)?)
    }
    fn bind_loopback(&mut self, device: Device) -> Result<(), String> {
        if self
            .system
            .as_ref()
            .is_some_and(|s| s.endpoint.active_on(&device))
        {
            return Ok(());
        }
        let cfg = device.default_output_config().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::sync_channel::<Captured>(5);
        let (encoded, packets) = mpsc::sync_channel(5);
        let mut encoder = music_encoder()?;
        std::thread::Builder::new()
            .name("4dm-loopback".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                let mut frame = [0.; SAMPLES];
                let mut buffer = [0; MAX_PACKET];
                while let Ok((first, _, time)) = rx.recv() {
                    let Ok((second, _, _)) = rx.recv() else {
                        break;
                    };
                    frame[..BLOCK].copy_from_slice(&first);
                    frame[BLOCK..].copy_from_slice(&second);
                    if let Ok(n) = encoder.encode(&frame, SAMPLES, &mut buffer)
                        && let Err(mpsc::TrySendError::Disconnected(_)) =
                            encoded.try_send((buffer[..n].to_vec(), time))
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        // CPAL activates AUDCLNT_STREAMFLAGS_LOOPBACK for a capture stream
        // built on a WASAPI render endpoint.
        let endpoint = Endpoint::open(
            device,
            &self.errors,
            "系统声音",
            |device, report, pulse| stream!(input, device, cfg, tx, report, pulse),
        )?;
        self.system = Some(Loopback { endpoint, packets });
        Ok(())
    }

    pub fn poll_system(&mut self) -> Option<Vec<u8>> {
        let system = self.system.as_ref()?;
        while let Ok((packet, time)) = system.packets.try_recv() {
            if time.elapsed().as_millis() <= 120 {
                return Some(packet);
            }
        }
        None
    }

    pub fn options(&mut self, noise: bool, aec: bool, agc: bool) {
        self.processing(noise, aec, agc, false);
    }

    pub fn processing(&mut self, noise: bool, aec: bool, agc: bool, ai: bool) {
        let ns = if ai { NEURAL } else { NOISE };
        self.set_processing(if noise { ns } else { 0 }, aec, agc);
    }

    /// Select a microphone model without changing playback or screen audio.
    pub fn microphone_processing(&mut self, mode: Option<NoiseMode>, aec: bool, agc: bool) {
        self.set_processing(mode.map_or(0, NoiseMode::flags), aec, agc);
    }

    fn set_processing(&mut self, ns: u8, aec: bool, agc: bool) {
        self.flags.store(
            ns | ((aec as u8) * ECHO) | ((agc as u8) * GAIN),
            Ordering::Relaxed,
        );
    }

    pub fn deafen(&mut self, deaf: bool) {
        self.deaf = deaf;
        if deaf {
            self.played.lock().unwrap().tracks.clear();
        }
    }

    pub fn poll(&mut self) -> Option<Vec<u8>> {
        let mic = self.mic.as_mut()?;
        while let Ok((packet, voice, t)) = mic.packets.try_recv() {
            if t.elapsed().as_millis() > 120 {
                continue;
            }
            if voice {
                mic.last = Some(t);
            }
            return Some(packet);
        }
        None
    }

    pub fn speaking(&self) -> bool {
        self.mic
            .as_ref()
            .and_then(|m| m.last)
            .is_some_and(|t| t.elapsed().as_millis() < 240)
    }

    pub fn receive(&mut self, peer: i64, opus: &[u8]) -> bool {
        self.receive_packet(peer, opus, None)
    }

    /// Browser microphone with extended RTP sequence and 48 kHz timestamp.
    pub fn receive_rtp(&mut self, peer: i64, sequence: u64, timestamp: u64, opus: &[u8]) -> bool {
        self.receive_packet(peer, opus, Some((sequence, timestamp)))
    }

    fn receive_packet(&mut self, peer: i64, opus: &[u8], rtp: Option<(u64, u64)>) -> bool {
        if opus.is_empty() || opus.len() > MAX_PACKET {
            return false;
        }
        // The call only forwards tracks of current members and removes both
        // tracks on leave. Allocate one decoder per active track on demand.
        if let std::collections::hash_map::Entry::Vacant(entry) = self.decoders.entry(peer) {
            let Ok(dec) = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono) else {
                return false;
            };
            entry.insert(Decoder {
                opus: dec,
                expected_rtp: None,
            });
        }
        // Browser senders can change Opus packet duration during a call.
        // At 48 kHz the maximum 120 ms packet contains 5760 mono samples.
        let mut pcm = [0.; MAX_DECODED + 2 * SAMPLES];
        let decoder = self.decoders.get_mut(&peer).unwrap();
        let Some((repaired, end)) = decoder.decode(opus, rtp, &mut pcm) else {
            return false;
        };
        if !self.deaf && self.speaker.is_some() {
            self.played
                .lock()
                .unwrap()
                .enqueue(peer, &pcm[..end], repaired);
        }
        active(&pcm[repaired..end])
    }

    pub fn remove(&mut self, peer: i64) {
        self.decoders.remove(&peer);
        let mut play = self.played.lock().unwrap();
        play.tracks.remove(&peer);
        if peer > 0 {
            play.levels.peers.remove(&peer.unsigned_abs());
        }
    }

    pub fn take_error(&self) -> Option<String> {
        self.events.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(offset: usize, hz: f32) -> Block {
        std::array::from_fn(|i| {
            0.25 * ((offset + i) as f32 * std::f32::consts::TAU * hz / RATE as f32).sin()
        })
    }
    fn energy(block: &[f32]) -> f32 {
        block.iter().map(|v| v * v).sum::<f32>() / block.len() as f32
    }
    fn noise(seed: &mut u32, amplitude: f32) -> Block {
        std::array::from_fn(|_| {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (*seed as i32 as f32 / i32::MAX as f32) * amplitude
        })
    }
    #[test]
    fn callback_watchdog_recovers_after_new_audio() {
        let pulse = Pulse {
            start: Instant::now() - Duration::from_secs(3),
            last: AtomicU32::new(0),
        };
        assert!(pulse.stalled());
        pulse.mark();
        assert!(!pulse.stalled());
    }
    #[test]
    fn device_labels_disambiguate_duplicates_and_numbered_devices() {
        let mut list = [
            ("麦克风 (1)".to_string(), 1),
            ("麦克风".to_string(), 2),
            ("麦克风".to_string(), 3),
            ("USB".to_string(), 4),
        ];
        unique_names(&mut list);
        assert_eq!(list[0], ("USB".into(), 4));
        assert_eq!(list[1], ("麦克风 (1)".into(), 2));
        assert_eq!(list[2], ("麦克风 (2)".into(), 3));
        assert_eq!(list[3], ("麦克风 (1) (1)".into(), 1));
    }
    #[test]
    fn muted_refresh_and_selection_never_start_capture_or_fall_back() {
        let mut audio = Audio::detached(Some("USB"), None);
        let empty = Catalog {
            inputs: vec![],
            outputs: vec![],
        };
        audio.mic(false).unwrap();
        audio.refresh_capture(&empty);
        assert_eq!(audio.input.name.as_deref(), Some("USB"));
        assert!(audio.choose_input(Some("不存在"), Some(&empty)).is_err());
        assert_eq!(audio.input.name.as_deref(), Some("不存在"));
        audio.select_input(None).unwrap();
        assert_eq!(audio.input.name, None);
        audio.options(true, true, true);
        audio.volumes(200, 50, 0);
        audio.peer_volume(5, 25);
        audio.refresh_capture(&empty);
        assert!(!audio.mic_enabled() && !audio.system_enabled());
        assert!(!audio.speaking() && audio.poll().is_none() && audio.poll_system().is_none());
        assert!(audio.take_error().is_none());
    }
    #[test]
    fn offline_output_stays_silent_and_does_not_touch_input() {
        let empty = Catalog {
            inputs: vec![],
            outputs: vec![],
        };
        let mut audio = Audio::detached(Some("麦克风A"), Some("耳机B"));
        audio.reconcile(&empty, true);
        let message = audio.take_error().unwrap();
        assert!(message.contains("耳机B") && !message.contains("麦克风A"));
        assert!(!audio.mic_enabled() && !audio.system_enabled() && audio.speaker.is_none());
        assert!(audio.take_error().is_none());
        audio.reconcile(&empty, false);
        assert_eq!(audio.output.name.as_deref(), Some("耳机B"));
        assert_eq!(audio.input.name.as_deref(), Some("麦克风A"));
        assert!(audio.take_error().is_none());
        {
            let mut play = audio.played.lock().unwrap();
            play.enqueue(3, &[0.5; SAMPLES], 0);
            play.reference.push_back(0.);
        }
        audio.output = Selection::new(Some("耳机C"));
        assert!(audio.route_output(Some(&empty)).is_err());
        assert_eq!(audio.output.name.as_deref(), Some("耳机C"));
        let play = audio.played.lock().unwrap();
        assert!(play.tracks.is_empty() && play.reference.is_empty());
    }
    #[test]
    fn levels_apply_to_queued_and_future_tracks_and_echo_reference() {
        let mut audio = Audio::detached(None, None);
        let mut mix = Mixer::default();
        {
            let mut q = audio.played.lock().unwrap();
            q.enqueue(1, &[0.25; SAMPLES], 0);
            q.enqueue(2, &[0.5; SAMPLES], 0);
        }
        audio.volumes(100, 50, 25);
        audio.peer_volume(1, 200);
        audio.peer_volume(2, 0);
        {
            let mut q = audio.played.lock().unwrap();
            q.enqueue(-1, &[0.25; SAMPLES], 0);
            q.enqueue(-2, &[0.5; SAMPLES], 0);
            drop(q);
            mix.sync(&audio.played);
            prime(&mut mix);
            for _ in 0..BLOCK {
                assert_eq!(mix.next(), 0.3125);
            }
            mix.publish_reference(&audio.played, 10);
            assert_eq!(
                audio.played.lock().unwrap().render_reference().0,
                [0.3125; BLOCK]
            );
        }
        audio.volumes(0, 500, 0);
        mix.sync(&audio.played);
        assert_eq!(mix.next(), limit(1.));
        audio.volumes(100, 0, 200);
        mix.sync(&audio.played);
        assert_eq!(mix.next(), 0.);
        audio.deafen(true);
        audio.volumes(100, 100, 100);
        audio.deafen(false);
        mix.sync(&audio.played);
        assert_eq!(mix.next(), 0.);
        audio.played.lock().unwrap().enqueue(1, &[0.25; BLOCK], 0);
        mix.sync(&audio.played);
        prime(&mut mix);
        assert_eq!(mix.next(), 0.5);
        audio.remove(1);
        audio.played.lock().unwrap().enqueue(1, &[0.25], 0);
        mix.sync(&audio.played);
        prime(&mut mix);
        assert_eq!(mix.next(), 0.25);
    }

    fn prime(mix: &mut Mixer) {
        for _ in 0..SAMPLES {
            assert_eq!(mix.next(), 0.);
        }
        mix.reference.clear();
    }
    #[test]
    fn microphone_volume_tracks_live_slider_after_processing() {
        let mut audio = Audio::detached(None, None);
        let mut voice = Voice::new(0, audio.gain.clone()).unwrap();
        for (value, expected) in [(100, 0.25), (50, 0.125), (0, 0.), (999, 0.5)] {
            audio.volumes(value, 100, 100);
            voice.process(&[0.25; BLOCK], &[0.; BLOCK], 0, 0);
            let (_, speaks) = voice.process(&[0.25; BLOCK], &[0.; BLOCK], 0, 0).unwrap();
            assert_eq!(speaks, value != 0);
            assert_eq!(voice.packet, [expected; SAMPLES]);
        }
        audio.volumes(0, 100, 100);
        for _ in 0..10 {
            voice.process(&[0.5; BLOCK], &[0.; BLOCK], 0, GAIN);
        }
        assert_eq!(voice.packet, [0.; SAMPLES]);
        assert!(!audio.mic_enabled());
    }
    #[test]
    fn decodes_many_members_and_reclaims_their_tracks() {
        let mut audio = Audio::detached(None, None);
        let mut voice = Voice::new(0, audio.gain.clone()).unwrap();
        let mut mix = Mixer::default();
        for i in 1..=16 {
            voice.process(&tone(0, 400.), &[0.; BLOCK], 0, 0);
            let (packet, _) = voice
                .process(&tone(BLOCK, 400.), &[0.; BLOCK], 0, 0)
                .unwrap();
            assert!(audio.receive(i, &packet), "voice {i}");
            audio
                .played
                .lock()
                .unwrap()
                .enqueue(i, &[0.025; SAMPLES], 0);
            if i == 16 {
                assert!(audio.receive(-i, &packet), "screen audio");
            }
        }
        assert_eq!(audio.decoders.len(), 17);
        mix.sync(&audio.played);
        prime(&mut mix);
        assert!((mix.next() - 0.4).abs() < 0.0001);
        for i in 1..=16 {
            audio.remove(i);
            audio.remove(-i);
        }
        assert!(audio.decoders.is_empty());
    }
    #[test]
    fn repairs_short_rtp_loss_but_not_mute_or_long_gaps() {
        let mut encoder =
            OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip).unwrap();
        encoder.set_bitrate(Bitrate::BitsPerSecond(NonZeroU32::new(24_000).unwrap()));
        encoder.set_signal(Signal::Voice);
        encoder.set_inband_fec(opus1::InbandFec::On);
        encoder.set_packet_loss_perc(15).unwrap();
        let mut decoder = Decoder {
            opus: OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap(),
            expected_rtp: None,
        };
        let mut packet = [0; MAX_PACKET];
        let mut pcm = [0.; MAX_DECODED + 2 * SAMPLES];
        let mut timestamp = u32::MAX as u64 - 6 * SAMPLES as u64;
        for i in 0..24 {
            let input: Vec<_> = (0..2)
                .flat_map(|j| tone((2 * i + j) * BLOCK, 220.))
                .collect();
            let n = encoder.encode(&input, SAMPLES, &mut packet).unwrap();
            timestamp += SAMPLES as u64;
            if matches!(i, 5 | 9 | 10 | 16..=18) {
                continue;
            }
            if i == 13 {
                timestamp += SAMPLES as u64; // DTX, with contiguous sequence numbers
            }
            let rtp = Some((65_530 + i as u64, timestamp));
            let (repaired, end) = decoder.decode(&packet[..n], rtp, &mut pcm).unwrap();
            assert_eq!(end - repaired, SAMPLES);
            match i {
                6 => assert_eq!(repaired, SAMPLES),
                11 => assert_eq!(repaired, 2 * SAMPLES),
                _ => assert_eq!(repaired, 0),
            }
            if repaired > 0 {
                assert!(active(&pcm[..repaired]));
            }
            assert!(active(&pcm[repaired..end]));
        }
    }
    #[test]
    fn receive_accepts_variable_opus_packet_durations() {
        let mut audio = Audio::detached(None, None);
        let mut encoder =
            OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip).unwrap();
        let mut packet = [0; MAX_PACKET];
        for blocks in [2, 1, 4, 6, 2] {
            let pcm: Vec<_> = (0..blocks).flat_map(|i| tone(i * BLOCK, 400.)).collect();
            let len = encoder.encode(&pcm, pcm.len(), &mut packet).unwrap();
            assert!(audio.receive(1, &packet[..len]), "{blocks}0 ms");
        }
    }
    #[test]
    fn opus_preserves_a_swept_fundamental_and_its_harmonics() {
        // Isolate the codec from intentional changes by AEC, AGC and denoising.
        let mut voice = Voice::new(0, Arc::new(AtomicU8::new(100))).unwrap();
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        let delay = voice.encoder.lookahead();
        let mut source = Vec::new();
        let mut decoded = Vec::new();
        for b in 0..400 {
            let mic = std::array::from_fn(|i| {
                let t = (b * BLOCK + i) as f32 / RATE as f32;
                let phase = std::f32::consts::TAU * (150. * t + 15. * t * t);
                let envelope = 0.5 + 0.5 * (std::f32::consts::TAU * 3. * t).sin();
                envelope
                    * (phase.sin() * 0.20
                        + (phase * 3.).sin() * 0.09
                        + (phase * 7.).sin() * 0.07
                        + (phase * 14.).sin() * 0.04
                        + (phase * 24.).sin() * 0.02)
            });
            source.extend_from_slice(&mic);
            if let Some((packet, _)) = voice.process(&mic, &[0.; BLOCK], 0, 0) {
                let mut pcm = [0.; SAMPLES];
                assert_eq!(decoder.decode(&packet, SAMPLES, &mut pcm).unwrap(), SAMPLES);
                decoded.extend_from_slice(&pcm);
            }
        }
        let (mut signal, mut error) = (0.0f64, 0.0f64);
        for (&a, &b) in source.iter().zip(&decoded[delay..]).skip(10 * BLOCK) {
            signal += (a * a) as f64;
            error += ((a - b) * (a - b)) as f64;
        }
        let snr = 10. * (signal / error).log10();
        println!("Harmonic sweep SNR {snr:.2} dB");
        assert!(snr > 24.);
    }
    #[test]
    fn raw_opus_48k_roundtrip_preserves_tone_frequency_and_duration() {
        let mut voice = Voice::new(0, Arc::new(AtomicU8::new(100))).unwrap();
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        let mut all = vec![];
        for i in 0..100 {
            let block = tone(i * BLOCK, 400.);
            let result = voice.process(&block, &[0.; BLOCK], 10, 0);
            if i % 2 == 0 {
                assert!(result.is_none());
                continue;
            }
            let (packet, active) = result.unwrap();
            assert!(active && !packet.is_empty() && packet.len() < SAMPLES);
            let mut out = [0.; SAMPLES];
            assert_eq!(decoder.decode(&packet, SAMPLES, &mut out).unwrap(), SAMPLES);
            all.extend_from_slice(&out);
        }
        assert_eq!(all.len(), 48_000);
        let crossings = all.windows(2).filter(|p| p[0] < 0. && p[1] >= 0.).count();
        assert!((390..=415).contains(&crossings), "{crossings}");
        assert!(energy(&all) > 0.01);
    }
    #[test]
    fn changing_pitch_survives_opus_and_zero_gain_discards_tails() {
        let mut engine = Audio::detached(None, None);
        let mut voice = Voice::new(0, engine.gain.clone()).unwrap();
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        for (step, hz) in [(0, 220), (-12, 110), (12, 440), (0, 220)] {
            engine.voice_effect(Effect::new(0, step, 100));
            let mut pcm = Vec::new();
            for i in 0..100 {
                voice.effect = Effect::unpack(engine.effect.load(Ordering::Relaxed));
                if let Some((packet, _)) = voice.process(&tone(i * BLOCK, 220.), &[0.; BLOCK], 0, 0)
                {
                    let mut out = [0.; SAMPLES];
                    assert_eq!(decoder.decode(&packet, SAMPLES, &mut out).unwrap(), SAMPLES);
                    pcm.extend(out);
                }
            }
            assert_eq!(pcm.len(), 48000);
            let crossings = pcm[4800..]
                .windows(2)
                .filter(|p| p[0] < 0. && p[1] >= 0.)
                .count();
            assert!(
                (crossings as f32 / 0.9 - hz as f32).abs() < 5.,
                "{step} semitones: {crossings} crossings"
            );
        }
        voice.effect = Effect::new(5, 3, 100);
        for i in 0..16 {
            voice.process(&tone(i * BLOCK, 220.), &[0.; BLOCK], 0, 0);
        }
        engine.volumes(0, 100, 100);
        for i in 0..2 {
            voice.process(&tone(i * BLOCK, 220.), &[0.; BLOCK], 0, 0);
        }
        assert_eq!(voice.packet, [0.; SAMPLES]);
        engine.volumes(100, 100, 100);
        for _ in 0..24 {
            voice.process(&[0.; BLOCK], &[0.; BLOCK], 0, 0);
            assert_eq!(voice.packet, [0.; SAMPLES]);
        }
        assert!(!engine.mic_enabled() && !engine.system_enabled());
    }
    #[test]
    fn input_conversion_has_no_cumulative_clock_drift() {
        for rate in [16000, 44100, 48000, 96000] {
            let mut resampler = Resample::new(rate, RATE);
            let mut count = 0;
            for _ in 0..rate {
                resampler.push(0.5, |v| {
                    assert!(v.is_finite() && v.abs() <= 1.);
                    if count > BLOCK {
                        assert!((v - 0.5).abs() < 1e-5);
                    }
                    count += 1;
                });
            }
            assert_eq!(count, RATE as usize);
        }
    }
    #[test]
    fn synthetic_system_audio_is_opus_and_never_needs_a_microphone() {
        let mut encoder = music_encoder().unwrap();
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        let mut buf = [0; MAX_PACKET];
        let mut output = [0.; SAMPLES];
        let mut frame = [0.; SAMPLES];
        for i in 0..25 {
            frame[..BLOCK].copy_from_slice(&tone(i * SAMPLES, 1600.));
            frame[BLOCK..].copy_from_slice(&tone(i * SAMPLES + BLOCK, 1600.));
            let n = encoder.encode(&frame, SAMPLES, &mut buf).unwrap();
            assert_eq!(
                decoder.decode(&buf[..n], SAMPLES, &mut output).unwrap(),
                SAMPLES
            );
            assert!(active(&output));
        }
    }
    #[test]
    fn contended_output_plays_buffered_audio_and_preserves_echo_history() {
        let played = Played::default();
        let mut mix = Mixer::default();
        played.lock().unwrap().enqueue(1, &[0.4; SAMPLES], 0);
        mix.sync(&played);
        prime(&mut mix);
        let mut busy = played.lock().unwrap();
        mix.sync(&played);
        for _ in 0..BLOCK {
            assert_eq!(mix.next(), 0.4);
        }
        mix.publish_reference(&played, 10);
        assert!(busy.reference.is_empty());
        for _ in 0..100 {
            busy.enqueue(1, &[0.2; SAMPLES], 0);
        }
        assert!(busy.tracks[&1].samples <= MAX_DECODED);
        drop(busy);
        mix.sync(&played);
        mix.publish_reference(&played, 10);
        assert_eq!(played.lock().unwrap().render_reference().0, [0.4; BLOCK]);
    }
    #[test]
    fn playback_keeps_tracks_separate_and_supplies_limited_echo_reference() {
        let played = Played::default();
        let mut mix = Mixer::default();
        played.lock().unwrap().enqueue(7, &[0.75; SAMPLES], 0);
        played.lock().unwrap().enqueue(11, &[0.5; SAMPLES], 0);
        mix.sync(&played);
        prime(&mut mix);
        for _ in 0..BLOCK {
            assert_eq!(mix.next(), limit(1.25));
        }
        mix.publish_reference(&played, 10);
        assert_eq!(
            played.lock().unwrap().render_reference().0,
            [limit(1.25); BLOCK]
        );
        mix.tracks.remove(&7);
        assert_eq!(mix.next(), 0.5);
    }
    #[test]
    fn deep_filter_reduces_noise_and_strong_further_quiets_pauses() {
        let measure = |flags| {
            let mut voice = Voice::new(flags, Arc::new(AtomicU8::new(100))).unwrap();
            let mut seed = 41;
            let (mut raw, mut filtered) = (0., 0.);
            for i in 0..200 {
                let near = noise(&mut seed, 0.03);
                let result = voice.process(&near, &[0.; BLOCK], 10, flags);
                assert_eq!(result.is_some(), i % 2 == 1);
                if i >= 100 {
                    raw += energy(&near);
                    if result.is_some() {
                        filtered += 2. * energy(&voice.packet);
                    }
                }
            }
            10. * (raw / filtered.max(f32::EPSILON)).log10()
        };
        let smart = measure(DEEP);
        let strong = measure(DEEP | GATE);
        eprintln!("White noise attenuation: Smart {smart:.1} dB, Strong {strong:.1} dB");
        assert!(smart > 10. && strong > smart);
    }

    #[test]
    fn live_denoiser_changes_preserve_packet_cadence_and_volume_control() {
        let mut audio = Audio::detached(None, None);
        let mut voice = Voice::new(0, audio.gain.clone()).unwrap();
        let mut frames = 0;
        for mode in [
            Some(NoiseMode::Light),
            Some(NoiseMode::Smart),
            Some(NoiseMode::Strong),
            None,
        ] {
            let enabled = mode.is_some();
            audio.microphone_processing(mode, enabled, enabled);
            let flags = audio.flags.load(Ordering::Relaxed);
            assert_eq!(flags, mode.map_or(0, |m| m.flags() | GAIN | ECHO));
            for i in 0..21 {
                audio.volumes(if i < 15 { 100 } else { 0 }, 100, 100);
                let result = voice.process(&tone(i * BLOCK, 240.), &[0.; BLOCK], 15, flags);
                frames += 1;
                assert_eq!(result.is_some(), frames % 2 == 0);
                assert_eq!(voice.denoiser.enabled(), enabled);
                if result.is_some() {
                    assert!(voice.packet.iter().all(|v| v.is_finite() && v.abs() <= 1.));
                    if i > 16 {
                        assert_eq!(voice.packet, [0.; SAMPLES]);
                    }
                }
            }
        }
    }

    #[test]
    fn neural_denoiser_suppresses_stationary_noise_and_resets() {
        let mut voice = Voice::new(0, Arc::new(AtomicU8::new(100))).unwrap();
        let mut seed = 41;
        let mut raw = 0.;
        let mut filtered = 0.;
        for i in 0..160 {
            let near = noise(&mut seed, 0.03);
            if voice
                .process(&near, &[0.; BLOCK], 10, NEURAL | ECHO)
                .is_some()
                && i > 80
            {
                filtered += energy(&voice.packet);
                raw += energy(&near);
            }
        }
        assert!(filtered < raw * 0.4 && filtered > 0.);
        assert!(voice.denoiser.enabled());
        for _ in 0..2 {
            voice.process(&[0.25; BLOCK], &[0.; BLOCK], 0, 0);
        }
        assert!(!voice.denoiser.enabled());
        assert!(voice.packet.iter().all(|x| (*x - 0.25).abs() < 0.001));
    }

    #[test]
    fn real_audio_processing_reduces_correlated_echo_and_background_noise() {
        let mut voice = Voice::new(ECHO, Arc::new(AtomicU8::new(100))).unwrap();
        let mut seed = 99;
        let mut history = VecDeque::from([[0.; BLOCK]; 4]);
        let mut echo = 0.;
        let mut input = 0.;
        for n in 0..360 {
            let far = noise(&mut seed, 0.17);
            let near = history.pop_front().unwrap().map(|x| x * 0.57);
            history.push_back(far);
            let result = voice.process(&near, &far, 40, ECHO);
            if result.is_some() && n > 250 {
                echo += energy(&voice.packet);
                input += energy(&near);
            }
        }
        eprintln!("AEC3 suppression {:.1} dB", 10. * (input / echo).log10());
        assert!(echo < input * 0.4, "{echo} {input}");

        let mut suppress = 0.;
        let mut raw = 0.;
        for i in 0..200 {
            let near = noise(&mut seed, 0.008);
            let result = voice.process(&near, &[0.; BLOCK], 0, NOISE);
            if result.is_some() && i > 150 {
                suppress += energy(&voice.packet);
                raw += energy(&near);
            }
        }
        eprintln!("noise suppression {:.1} dB", 10. * (raw / suppress).log10());
        assert!(suppress < raw * 0.6);
        for flags in [GAIN, ECHO | NOISE | GAIN, 0] {
            for i in 0..8 {
                let source = tone(i * BLOCK, 300.).map(|s| s * 0.1);
                let packet = voice.process(&source, &[0.; BLOCK], 10, flags);
                if i == 7 {
                    assert!(packet.is_some());
                    assert!(voice.packet.iter().all(|x| x.is_finite()));
                    if flags == GAIN {
                        let agc_db = 10. * (energy(&voice.packet) / energy(&source)).log10();
                        eprintln!("AGC2 gain {:.1} dB", agc_db);
                        assert!(agc_db > 1.);
                    }
                }
            }
        }
    }
}
