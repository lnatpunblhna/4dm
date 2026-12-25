use crate::room::{AUDIO, Out, Packet};
use cpal::{
    Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
#[cfg(windows)]
use std::ptr::null_mut;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
#[cfg(windows)]
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub type Mixer = Arc<Mutex<BTreeMap<usize, VecDeque<f32>>>>;

// Windows WASAPI shared mode exposes floating point on the default endpoints.
// On the wire every packet contains 20 ms of 16 kHz mono signed PCM.
pub fn microphone(tx: Option<Out>, speaking: Arc<AtomicBool>) -> Result<Stream, String> {
    let d = cpal::default_host()
        .default_input_device()
        .ok_or("没有找到麦克风")?;
    let config = d
        .default_input_config()
        .map_err(|e| e.to_string())?
        .config();
    let mut phase = 0;
    let mut samples = Vec::with_capacity(640);
    let channels = config.channels as usize;
    let rate = config.sample_rate.0;
    let stream = d
        .build_input_stream(
            &config,
            move |buf: &[f32], _| {
                for frame in buf.chunks_exact(channels) {
                    phase += 16000;
                    while phase >= rate {
                        phase -= rate;
                        let x = frame[0].clamp(-1., 1.);
                        if x.abs() > 0.035 {
                            speaking.store(true, Ordering::Relaxed);
                        }
                        samples.extend(((x * 32767.) as i16).to_le_bytes());
                        if samples.len() == 640 {
                            if let Some(tx) = &tx {
                                let _ = tx.try_send(Packet(AUDIO, 0, samples.clone()));
                            }
                            samples.clear();
                        }
                    }
                }
            },
            |e| eprintln!("{e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

pub fn speakers(mixer: Mixer) -> Result<Stream, String> {
    let d = cpal::default_host()
        .default_output_device()
        .ok_or("没有找到播放设备")?;
    let config = d
        .default_output_config()
        .map_err(|e| e.to_string())?
        .config();
    let rate = config.sample_rate.0;
    let channels = config.channels as usize;
    let mut phase = rate;
    let mut value = 0.;
    let stream = d
        .build_output_stream(
            &config,
            move |buf: &mut [f32], _| {
                let Ok(mut q) = mixer.try_lock() else {
                    buf.fill(0.);
                    return;
                };
                for frame in buf.chunks_exact_mut(channels) {
                    while phase >= rate {
                        phase -= rate;
                        value = q
                            .values_mut()
                            .filter_map(|queue| queue.pop_front())
                            .sum::<f32>()
                            .clamp(-1., 1.);
                    }
                    frame.fill(value);
                    phase += 16000;
                }
            },
            |e| eprintln!("{e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

pub fn push_audio(mixer: &Mixer, id: usize, data: &[u8]) {
    let mut queues = mixer.lock().unwrap();
    let q = queues.entry(id).or_default();
    if q.len() > 3200 {
        q.clear();
    }
    q.extend(
        data.as_chunks::<2>()
            .0
            .iter()
            .map(|&v| i16::from_le_bytes(v) as f32 / 32768.),
    );
}

// Keep all GDI handles on the capture thread. The DIB owns the pixel memory.
#[cfg(windows)]
fn desktop() -> Option<Vec<u8>> {
    unsafe {
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let scale = (1280. / sw as f32).min(720. / sh as f32).min(1.);
        let (w, h) = ((sw as f32 * scale) as i32, (sh as f32 * scale) as i32);
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let dib = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut pixels = Vec::with_capacity((w * h * 3) as usize);
        if !dc.is_null() && !dib.is_null() && !bits.is_null() {
            let old = SelectObject(dc, dib);
            SetStretchBltMode(dc, HALFTONE);
            if StretchBlt(dc, 0, 0, w, h, screen, 0, 0, sw, sh, SRCCOPY | CAPTUREBLT) != 0 {
                GdiFlush();
                let buf = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
                for &[b, g, r, _] in buf.as_chunks::<4>().0 {
                    pixels.extend_from_slice(&[r, g, b]);
                }
            }
            SelectObject(dc, old);
        }
        DeleteObject(dib);
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        if pixels.is_empty() {
            return None;
        }
        let mut data = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 74)
            .encode(&pixels, w as u32, h as u32, image::ExtendedColorType::Rgb8)
            .ok()?;
        Some(data)
    }
}
pub struct Capture {
    pub frames: mpsc::Receiver<Option<Vec<u8>>>,
    stop: Arc<AtomicBool>,
}
impl Capture {
    pub fn start() -> Self {
        let (tx, frames) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        thread::spawn(move || {
            #[cfg(target_os = "macos")]
            let mut screen = fourdm_screen::Capture::fallback().ok();
            while !done.load(Ordering::Acquire) {
                #[cfg(target_os = "macos")]
                let mut desktop = || loop {
                    match screen.as_mut()?.poll() {
                        Ok(Some(frame)) => return Some(frame),
                        Err(_) => return None,
                        Ok(None) if done.load(Ordering::Acquire) => return None,
                        Ok(None) => thread::sleep(Duration::from_millis(10)),
                    }
                };
                if tx.send(desktop()).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
        Self { frames, stop }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
