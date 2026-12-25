//! Native primary-display screen sharing. A wire packet is one Annex B H.264
//! access unit or a standalone JPEG. No browser, web server, or page is needed.
#[cfg(windows)]
mod gdi;
#[cfg(target_os = "macos")]
mod macos;
mod process;

use image::RgbaImage;
pub use process::set_binary_resolver;
use process::{Process, binary, command};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::Win32::UI::{HiDpi::*, WindowsAndMessaging::*};

const MAX_PACKET: usize = 2 * 1024 * 1024;
const PREVIEW_WIDTH: u32 = 1280;
const PREVIEW_HEIGHT: u32 = 720;
const ENCODERS: [&str; 4] = ["h264_nvenc", "h264_qsv", "h264_amf", "libx264"];

pub fn h264_available() -> bool {
    supports_decoder(binary())
}
fn supports_decoder(path: Option<std::path::PathBuf>) -> bool {
    // One short capability check at call startup. A shared FFmpeg executable
    // may be present without its codec DLLs, or built without H.264.
    let Some(exe) = path else { return false };
    command(&exe)
        .args(["-h", "decoder=h264"])
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"Decoder h264 "))
}

#[derive(Clone, Copy)]
enum Source {
    Main,
    #[cfg(test)]
    Pattern,
}
#[derive(Clone, Copy)]
struct Preset {
    height: u32,
    fps: u32,
    kbps: u32,
    source: Source,
}

#[cfg(target_os = "macos")]
fn desktop_input(_: &mut Command, _: &str) -> Result<(), String> {
    Err("macOS 使用系统屏幕采集".into())
}

#[cfg(windows)]
fn desktop_input(cmd: &mut Command, rate: &str) -> Result<(), String> {
    // Physical pixels, explicit origin and size. The default gdigrab
    // rectangle spans *every* connected display.
    let (w, h) = unsafe {
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let size = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        size
    };
    if w <= 0 || h <= 0 {
        return Err("未检测到主显示器".into());
    }
    cmd.args([
        "-f",
        "gdigrab",
        "-probesize",
        "32",
        "-analyzeduration",
        "1",
        "-draw_mouse",
        "1",
        "-offset_x",
        "0",
        "-offset_y",
        "0",
        "-video_size",
        &format!("{w}x{h}"),
        "-framerate",
        rate,
        "-i",
        "desktop",
    ]);
    Ok(())
}

impl Preset {
    fn configure(self, cmd: &mut Command, codec: &str) -> Result<(), String> {
        let (height, fps) = (self.height, self.fps);
        let width = match height {
            720 => 1280,
            1080 => 1920,
            2160 => 3840,
            _ => return Err("不支持的分辨率".into()),
        };
        let bitrate = self.kbps;
        let rate = fps.to_string();
        match self.source {
            Source::Main => desktop_input(cmd, &rate)?,
            #[cfg(test)]
            Source::Pattern => {
                cmd.args([
                    "-re",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("testsrc2=s={width}x{height}:r={fps}"),
                ]);
            }
        }
        let scaling = format!(
            "scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=fast_bilinear,\
             pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=nv12"
        );
        let bps = format!("{bitrate}k");
        cmd.args([
            "-an",
            "-vf",
            &scaling,
            "-c:v",
            codec,
            "-g",
            &rate,
            "-bf",
            "0",
            "-b:v",
            &bps,
            "-maxrate",
            &bps,
            "-bufsize",
            &format!("{}k", bitrate / 2),
        ]);
        match codec {
            "h264_nvenc" => cmd.args([
                "-preset",
                "p2",
                "-tune",
                "ull",
                "-rc",
                "cbr",
                "-zerolatency",
                "1",
                "-delay",
                "0",
                "-forced-idr",
                "1",
            ]),
            "h264_qsv" => cmd.args([
                "-aud",
                "0",
                "-preset",
                "veryfast",
                "-async_depth",
                "1",
                "-look_ahead",
                "0",
                "-forced_idr",
                "1",
            ]),
            "h264_amf" => cmd.args([
                // Some AMF drivers ignore GOP length in ultra-low latency mode.
                // Request IDRs explicitly so a late joiner can start decoding.
                "-forced_idr",
                "1",
                "-max_b_frames",
                "0",
                "-header_spacing",
                &rate,
                "-aud",
                "0",
                "-usage",
                "ultralowlatency",
                "-quality",
                "speed",
                "-rc",
                "cbr",
            ]),
            _ => cmd.args([
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-x264-params",
                "repeat-headers=1:scenecut=0",
            ]),
        };
        cmd.args([
            "-force_key_frames",
            &format!("expr:gte(n,n_forced*{fps})"),
            "-bsf:v",
            "h264_metadata=aud=insert",
            "-fps_mode",
            "passthrough",
            "-flush_packets",
            "1",
            "-f",
            "h264",
            "pipe:1",
        ]);
        Ok(())
    }
}

// Annex B prefixes can be either three or four bytes. NAL type 9 signals
// the start of a new access unit, independent of pipe read boundaries.
fn nal_at(bytes: &[u8], mut pos: usize, kind: u8) -> Option<usize> {
    pos = pos.max(3);
    while pos < bytes.len() {
        if bytes[pos] & 31 == kind && bytes[pos - 3..pos] == [0, 0, 1] {
            return Some(if pos >= 4 && bytes[pos - 4] == 0 {
                pos - 4
            } else {
                pos - 3
            });
        }
        pos += 1;
    }
    None
}

fn read_h264(mut reader: impl Read, tx: SyncSender<Vec<u8>>) {
    let mut pending = Vec::with_capacity(128 * 1024);
    let mut block = [0u8; 32 * 1024];
    let mut offset = 0;
    let mut synced = false;
    while let Ok(len) = reader.read(&mut block) {
        if len == 0 {
            break;
        }
        pending.extend_from_slice(&block[..len]);
        while let Some(i) = nal_at(&pending, offset, 9) {
            if synced {
                let frame: Vec<_> = pending.drain(..i).collect();
                if frame.len() <= MAX_PACKET && tx.send(frame).is_err() {
                    return;
                }
            } else {
                pending.drain(..i);
                synced = true;
            }
            offset = 5;
        }
        if pending.len() > MAX_PACKET + block.len() {
            break;
        }
        offset = pending.len();
    }
    if synced && pending.len() <= MAX_PACKET {
        let _ = tx.send(pending);
    }
}

pub struct Capture {
    preset: Preset,
    index: usize,
    rx: Receiver<Vec<u8>>,
    worker: Option<Process>,
    stop: Arc<AtomicBool>,
    last: Instant,
}
/// H.264 target in kbit/s per viewer. The compatibility encoder ignores it.
pub fn target_kbps(height: u32, fps: u32, tier: usize) -> Option<u32> {
    let rates = match (height, fps) {
        (720, 30) => [1500, 3000, 4500],
        (720, 60) => [2500, 4500, 6500],
        (1080, 30) => [2500, 4500, 7000],
        (1080, 60) => [4000, 7000, 12000],
        (2160, 30) => [8000, 14000, 20000],
        _ => return None,
    };
    rates.get(tier).copied()
}
impl Capture {
    pub fn start(height: u32, fps: u32) -> Result<Self, String> {
        Self::with_bitrate(height, fps, 1)
    }
    pub fn with_bitrate(height: u32, fps: u32, tier: usize) -> Result<Self, String> {
        let kbps = target_kbps(height, fps, tier).ok_or("不支持的共享画质")?;
        Self::open(
            Preset {
                height,
                fps,
                kbps,
                source: Source::Main,
            },
            if cfg!(windows) { 0 } else { ENCODERS.len() },
        )
    }
    pub fn fallback() -> Result<Self, String> {
        Self::open(
            Preset {
                height: 720,
                fps: 10,
                kbps: 0,
                source: Source::Main,
            },
            ENCODERS.len(),
        )
    }
    fn open(preset: Preset, index: usize) -> Result<Self, String> {
        let mut capture = Self {
            preset,
            index,
            rx: mpsc::sync_channel(1).1,
            worker: None,
            stop: Default::default(),
            last: Instant::now(),
        };
        capture.launch()?;
        Ok(capture)
    }
    fn launch(&mut self) -> Result<(), String> {
        self.worker = None;
        let (tx, rx) = mpsc::sync_channel(4);
        self.rx = rx;
        self.last = Instant::now();
        if let (Some(codec), Some(path)) = (ENCODERS.get(self.index), binary()) {
            let mut cmd = command(&path);
            self.preset.configure(&mut cmd, codec)?;
            if let Ok(mut worker) = Process::start(&mut cmd) {
                let stdout = worker.child.stdout.take().unwrap();
                thread::spawn(move || read_h264(stdout, tx));
                self.worker = Some(worker);
                return Ok(());
            }
        }
        #[cfg(test)]
        if matches!(self.preset.source, Source::Pattern) {
            return Err("Synthetic encoder unavailable. Test will not capture the desktop.".into());
        }
        self.index = ENCODERS.len();
        let stop = self.stop.clone();
        thread::spawn(move || {
            #[cfg(target_os = "macos")]
            let Some(mut screen) = macos::Screen::main() else {
                return;
            };
            #[cfg(windows)]
            // This dedicated thread never captures another display's coordinates.
            unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            while !stop.load(Ordering::Acquire) {
                let t = Instant::now();
                #[cfg(windows)]
                let frame = gdi::desktop();
                #[cfg(target_os = "macos")]
                let frame = screen.frame();
                let Some(frame) = frame else { break };
                if tx.send(frame).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(100).saturating_sub(t.elapsed()));
            }
        });
        Ok(())
    }
    pub fn encoder(&self) -> String {
        match self.index {
            0 => "H.264 · NVIDIA NVENC",
            1 => "H.264 · Intel QSV",
            2 => "H.264 · AMD AMF",
            3 => "H.264 · x264 CPU",
            _ => "JPEG · 720p10",
        }
        .to_owned()
    }
    pub fn poll(&mut self) -> Result<Option<Vec<u8>>, String> {
        match self.rx.try_recv() {
            Ok(frame) => {
                self.last = Instant::now();
                Ok(Some(frame))
            }
            Err(mpsc::TryRecvError::Empty) if self.last.elapsed() < Duration::from_secs(5) => {
                Ok(None)
            }
            Err(_) if self.index < ENCODERS.len() => {
                self.index += 1;
                self.launch()?;
                Ok(None)
            }
            Err(_) => Err("屏幕采集失败，请检查主显示器与系统权限".into()),
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

type Latest = Arc<Mutex<Option<RgbaImage>>>;
struct Stream {
    worker: Option<Process>,
    tx: SyncSender<Vec<u8>>,
    latest: Latest,
    synced: bool,
}

impl Stream {
    fn jpeg() -> Self {
        let latest: Latest = Default::default();
        let display = latest.clone();
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(2);
        thread::spawn(move || {
            for bytes in rx {
                let mut reader = image::ImageReader::with_format(
                    std::io::Cursor::new(bytes),
                    image::ImageFormat::Jpeg,
                );
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(PREVIEW_WIDTH);
                limits.max_image_height = Some(PREVIEW_HEIGHT);
                reader.limits(limits);
                if let Ok(decoded) = reader.decode() {
                    let pixels = decoded.into_rgba8();
                    *display.lock().unwrap() = Some(pixels);
                }
            }
        });
        Self {
            worker: None,
            tx,
            latest,
            synced: true,
        }
    }

    fn avc(hardware: bool, height: u32) -> Result<Self, String> {
        let width = height * 16 / 9;
        let mut cmd = command(&binary().ok_or("接收 H.264 共享需要 FFmpeg，请切换至兼容模式")?);
        if hardware {
            cmd.args(["-hwaccel", "auto"]);
        }
        cmd.stdin(Stdio::piped()).args([
            "-protocol_whitelist",
            "pipe",
            "-f",
            "h264",
            "-max_pixels",
            "8294400",
            "-probesize",
            "32",
            "-analyzeduration",
            "1",
            "-threads",
            "1",
            "-flags",
            "low_delay",
            "-i",
            "pipe:0",
            "-an",
            "-vf",
            &format!("scale={width}:{height}:flags=fast_bilinear"),
            "-pix_fmt",
            "rgba",
            "-threads",
            "1",
            "-fps_mode",
            "passthrough",
            "-flush_packets",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        let mut worker =
            Process::start(&mut cmd).map_err(|e| format!("无法启动 H.264 解码器：{e}"))?;
        let mut input = worker.child.stdin.take().unwrap();
        let mut output = worker.child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(8);
        thread::spawn(move || {
            for packet in rx {
                if input.write_all(&packet).is_err() {
                    break;
                }
            }
        });
        let latest: Latest = Default::default();
        let display = latest.clone();
        thread::spawn(move || {
            loop {
                let mut pixels = vec![0; (width * height * 4) as usize];
                if output.read_exact(&mut pixels).is_err() {
                    break;
                }
                let image = RgbaImage::from_raw(width, height, pixels);
                let old = std::mem::replace(&mut *display.lock().unwrap(), image);
                drop(old);
            }
        });
        Ok(Self {
            worker: Some(worker),
            tx,
            latest,
            synced: false,
        })
    }
}

pub struct Decoder {
    stream: Option<Stream>,
    software: bool,
    error: Option<String>,
    height: u32,
}
impl Decoder {
    pub fn new() -> Result<Self, String> {
        Self::with_height(PREVIEW_HEIGHT)
    }
    /// H.264 output size for the GPUI texture. Recreating the decoder waits
    /// for the next keyframe. JPEG compatibility mode keeps its native size.
    pub fn with_height(height: u32) -> Result<Self, String> {
        if !matches!(height, 720 | 1080 | 2160) {
            return Err("不支持的解码尺寸".to_owned());
        }
        Ok(Self {
            stream: None,
            software: false,
            error: None,
            height,
        })
    }

    pub fn push(&mut self, encoded: Vec<u8>) {
        if self.error.is_some() || encoded.len() > MAX_PACKET {
            return;
        }
        let jpeg = encoded.starts_with(&[255, 216]);
        if !jpeg && !(encoded.starts_with(&[0, 0, 0, 1]) || encoded.starts_with(&[0, 0, 1])) {
            return;
        }
        if self
            .stream
            .as_ref()
            .is_none_or(|s| s.worker.is_some() == jpeg)
        {
            if jpeg {
                self.stream = Some(Stream::jpeg());
            } else {
                if nal_at(&encoded, 0, 7).is_none() {
                    return;
                } // Wait for SPS on a late join.
                match Stream::avc(!self.software, self.height) {
                    Ok(s) => self.stream = Some(s),
                    Err(e) => {
                        self.error = Some(e);
                        return;
                    }
                }
            }
        }
        let s = self.stream.as_mut().unwrap();
        if !jpeg && !s.synced && nal_at(&encoded, 0, 7).is_none() {
            return;
        }
        s.synced = s.tx.try_send(encoded).is_ok();
    }
    pub fn poll(&mut self) -> Result<Option<RgbaImage>, String> {
        if let Some(e) = self.error.take() {
            return Err(e);
        }
        let Some(stream) = &mut self.stream else {
            return Ok(None);
        };
        if let Some(proc) = &mut stream.worker
            && proc.child.try_wait().ok().flatten().is_some()
        {
            self.stream = None;
            if self.software {
                return Err("H.264 解码失败，请切换至兼容模式".into());
            }
            self.software = true;
            return Ok(None);
        }
        Ok(stream.latest.lock().unwrap().take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_split_across_reads() {
        struct ByteReader(&'static [u8]);
        impl Read for ByteReader {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(&mut b[..1])
            }
        }
        let source = ByteReader(&[0, 0, 0, 1, 9, 41, 0, 0, 1, 103, 22, 0, 0, 1, 9, 42]);
        let (tx, rx) = mpsc::sync_channel(4);
        read_h264(source, tx);
        let frames: Vec<_> = rx.into_iter().collect();
        assert_eq!(
            frames,
            vec![
                vec![0, 0, 0, 1, 9, 41, 0, 0, 1, 103, 22],
                vec![0, 0, 1, 9, 42]
            ]
        );
    }

    #[test]
    fn synthetic_jpeg() {
        let mut data = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut data)
            .encode(&[170; 64 * 32 * 3], 64, 32, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut d = Decoder::new().unwrap();
        d.push(data);
        for _ in 0..500 {
            if let Some(result) = d.poll().unwrap() {
                assert_eq!(result.dimensions(), (64, 32));
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("JPEG timeout");
    }

    #[test]
    fn rejects_incorrect_sizes_and_payloads_without_starting_capture() {
        assert!(Capture::start(123, 15).is_err());
        assert!(Decoder::with_height(u32::MAX).is_err());
        let mut decoder = Decoder::new().unwrap();
        decoder.push(vec![0, 0, 1, 9, 1, 2, 3]);
        decoder.push(vec![0; MAX_PACKET + 1]);
        decoder.push(Vec::new());
        assert!(decoder.stream.is_none());
    }

    #[test]
    fn no_external_codec() {
        assert!(!supports_decoder(None));
        if std::env::var_os("FOURDM_FFMPEG").is_some() && binary().is_none() {
            assert!(!h264_available());
        }
    }

    #[test]
    fn target_rate_is_applied_to_the_encoder() {
        for (h, f, t, b) in [
            (1080, 60, 0, 4000),
            (1080, 60, 1, 7000),
            (1080, 60, 2, 12000),
            (1080, 30, 1, 4500),
            (720, 60, 1, 4500),
        ] {
            let mut cmd = Command::new("ffmpeg");
            Preset {
                height: h,
                fps: f,
                kbps: target_kbps(h, f, t).unwrap(),
                source: Source::Pattern,
            }
            .configure(&mut cmd, "libx264")
            .unwrap();
            let args: Vec<_> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().to_string())
                .collect();
            for flag in ["-b:v", "-maxrate"] {
                assert_eq!(
                    args[args.iter().position(|a| a == flag).unwrap() + 1],
                    format!("{b}k")
                );
            }
        }
        assert!(target_kbps(2160, 60, 1).is_none());
        assert!(target_kbps(1080, 60, 3).is_none());
    }
    // Only lavfi testsrc2, including when a codec fails. GDI never runs here.
    #[test]
    #[ignore = "uses local FFmpeg and optional GPU on synthetic input"]
    fn synthetic_h264() {
        assert!(h264_available());
        for (index, height, fps) in [
            (0, 720, 30),
            (0, 1080, 60),
            (0, 2160, 30),
            (2, 720, 30),
            (3, 720, 30),
        ] {
            let mut c = Capture::open(
                Preset {
                    height,
                    fps,
                    kbps: target_kbps(height, fps, 1).unwrap(),
                    source: Source::Pattern,
                },
                index,
            )
            .unwrap();
            let mut d = Decoder::with_height(height).unwrap();
            if index == 3 {
                d.software = true;
            }
            let mut sent = 0;
            let mut got = 0;
            let mut bytes = 0;
            let mut keys = vec![];
            let start = Instant::now();
            let mut first = None;
            while start.elapsed().as_secs() < 10 {
                while let Some(frame) = c.poll().unwrap() {
                    if nal_at(&frame, 0, 7).is_some() {
                        keys.push(sent);
                    }
                    if sent == fps {
                        first = Some(Instant::now());
                    }
                    bytes += frame.len();
                    sent += 1;
                    if sent > fps / 2 {
                        d.push(frame)
                    } // Connect partway through the GOP.
                }
                if let Some(decoded) = d.poll().unwrap() {
                    assert_eq!(decoded.dimensions(), (height * 16 / 9, height));
                    got += 1;
                }
                if sent >= fps * 3 && got > 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            let actual = (sent - fps) as f32 / first.unwrap().elapsed().as_secs_f32();
            eprintln!(
                "{} {height}p{fps}: {actual:.1}fps sent={sent} keys={keys:?} decoded={got} bytes={bytes}",
                c.encoder()
            );
            assert!(keys.len() >= 2, "no repeated headers");
            assert!(got > 0, "decoder could not join midstream");
        }
    }
}
