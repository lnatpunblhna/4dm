#![cfg_attr(windows, windows_subsystem = "windows")]
mod call;
mod client;
#[cfg(windows)]
mod ffmpeg;
mod keys;
mod media;
mod room;
mod session;
mod settings;
#[cfg(windows)]
mod tray;
mod ui;
mod update;

use gpui_kit::{
    component::{
        Theme, ThemeMode, TitleBar,
        input::{InputEvent, InputState},
    },
    *,
};
use image::{DynamicImage, Frame};
use room::{Packet, Room};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
type Picture = Arc<RenderImage>;

fn picture(img: DynamicImage) -> Picture {
    let mut pixels = img.into_rgba8();
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

const CHANNELS: [&str; 4] = ["深夜放映室", "游戏开黑", "音乐小屋", "休闲闲聊"];
const NAMES: [&str; 4] = ["小满", "阿柴", "北岛", "桃子"];
#[derive(Clone, Copy, PartialEq)]
enum Popup {
    Invite,
    Share,
    Emoji,
    Leave,
    Mic,
}
struct Member {
    name: String,
    mic: bool,
    last_spoke: Option<Instant>,
}
impl Member {
    fn new(name: &str, mic: bool) -> Self {
        Self {
            name: name.to_owned(),
            mic,
            last_spoke: None,
        }
    }
}
struct Message {
    id: usize,
    name: String,
    text: String,
    time: String,
}
struct ClassicRoom {
    close_settings: Entity<ui::close::CloseSettings>,
    address: Entity<InputState>,
    endpoint: Option<String>,
    checking: Option<(String, mpsc::Receiver<std::io::Result<()>>)>,
    error: Option<&'static str>,
    avatars: [Picture; 4],
    input: Entity<InputState>,
    nickname: Entity<InputState>,
    code: Entity<InputState>,
    room: Option<Room>,
    connecting: Option<mpsc::Receiver<std::io::Result<Room>>>,
    channel: usize,
    joined: bool,
    me: usize,
    members: std::collections::BTreeMap<usize, Member>,
    messages: Vec<Message>,
    scroll: ScrollHandle,
    started: Instant,
    seconds: u64,
    popup: Option<Popup>,
    #[cfg(windows)]
    component: ffmpeg::Download,
    chat: bool,
    expanded: bool,
    unread: usize,
    notice: Option<(String, Instant)>,
    capture: Option<media::Capture>,
    frame: Option<(usize, Picture)>,
    mic: Option<cpal::Stream>,
    speaker: Option<cpal::Stream>,
    deaf: bool,
    mixer: media::Mixer,
    speaking: Arc<AtomicBool>,
}
impl ClassicRoom {
    fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let sheet = image::load_from_memory(include_bytes!("../assets/avatars.png")).unwrap();
        let side = sheet.width() / 2;
        let avatars = std::array::from_fn(|i| {
            picture(
                sheet
                    .crop_imm(
                        i as u32 % 2 * side + 6,
                        i as u32 / 2 * side + 6,
                        side - 12,
                        side - 12,
                    )
                    .thumbnail(180, 180),
            )
        });
        let (initial, remembered) = settings::load();
        let address = cx.new(|cx| {
            InputState::new(win, cx)
                .placeholder("例如 192.168.1.8:47830")
                .default_value(initial)
        });
        cx.subscribe_in(&address, win, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && !this.joined
                && this.endpoint.is_none()
            {
                this.verify(cx);
                cx.notify();
            }
        })
        .detach();
        let input = cx.new(|cx| InputState::new(win, cx).placeholder("发送消息…"));
        let nickname = cx.new(|cx| {
            InputState::new(win, cx)
                .default_value(NAMES[2])
                .placeholder("你的昵称")
        });
        let code = cx.new(|cx| InputState::new(win, cx).placeholder("粘贴房间邀请码"));
        cx.subscribe_in(&code, win, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && !this.joined
                && this.endpoint.is_some()
            {
                this.connect(false, cx);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&input, win, |this, _, event, win, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && this.popup.is_none() {
                this.send(win, cx);
            }
        })
        .detach();
        let executor = cx.background_executor().clone();
        cx.spawn_in(win, async move |weak, cx| {
            loop {
                executor.timer(Duration::from_millis(18)).await;
                if !matches!(
                    cx.update(|win, cx| weak.update(cx, |this, cx| this.tick(win, cx))),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        })
        .detach();
        let mut app = Self {
            close_settings: ui::close::install(win, cx),
            address,
            endpoint: None,
            checking: None,
            error: None,
            avatars,
            input,
            nickname,
            code,
            room: None,
            connecting: None,
            channel: 0,
            joined: false,
            me: 2,
            members: Default::default(),
            messages: vec![],
            scroll: ScrollHandle::new(),
            started: Instant::now(),
            seconds: 0,
            popup: None,
            #[cfg(windows)]
            component: Default::default(),
            chat: true,
            expanded: false,
            unread: 0,
            notice: None,
            capture: None,
            frame: None,
            mic: None,
            speaker: None,
            deaf: false,
            mixer: Default::default(),
            speaking: Default::default(),
        };
        if remembered {
            app.verify(cx);
        } else if !settings::FIXED {
            app.address.update(cx, |a, cx| a.focus(win, cx));
        }
        app
    }
    fn reset(&mut self) {
        self.room = None;
        self.error = None;
        self.chat = true;
        self.connecting = None;
        self.capture = None;
        self.mic = None;
        self.speaker = None;
        self.deaf = false;
        self.expanded = false;
        self.popup = None;
        self.unread = 0;
        self.mixer = Default::default();
        self.speaking = Default::default();
        self.members = Default::default();
        self.messages.clear();
        self.started = Instant::now();
        self.seconds = 0;
        self.joined = false;
    }
    fn demo(&mut self, index: usize) {
        self.reset();
        self.channel = index;
        self.me = 2;
        self.joined = true;
        for (i, name) in NAMES.into_iter().enumerate() {
            if index == 0 || i == 2 || i == index - 1 {
                self.members.insert(i, Member::new(name, i < 2));
            }
        }
        if index == 0 {
            for (id, time, msg) in [
                (0, "21:06", "都到齐了吗？我要开播啦～"),
                (1, "21:06", "来了来了！🍿"),
                (3, "21:07", "画面好清晰，声音也刚刚好"),
                (2, "21:08", "这个夕阳也太好看了吧"),
                (0, "21:09", "等一下，还有流星！✨"),
                (1, "21:10", "右边那只小黑猫好可爱"),
                (3, "21:10", "截图当壁纸了 🥰"),
            ] {
                self.messages.push(Message {
                    id,
                    name: NAMES[id].into(),
                    text: msg.into(),
                    time: time.into(),
                });
            }
        }
    }
    fn note(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }
    fn name(&self, id: usize) -> String {
        self.members
            .get(&id)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| NAMES[id % NAMES.len()].into())
    }
    fn message(&mut self, id: usize, text: String) {
        if self.messages.len() >= 200 {
            self.messages.remove(0);
        }
        self.messages.push(Message {
            id,
            name: self.name(id),
            text,
            time: jiff::Zoned::now().strftime("%H:%M").to_string(),
        });
        self.scroll.scroll_to_bottom();
        if !self.chat {
            self.unread += 1;
        }
    }
    fn post(&mut self, text: String) -> bool {
        if text.is_empty() || !self.joined {
            return false;
        }
        if text.len() > 2048 {
            self.note("消息太长，请分段发送");
            return false;
        }
        if let Some(room) = &self.room
            && room
                .tx
                .try_send(Packet(room::TEXT, 0, text.as_bytes().to_vec()))
                .is_err()
        {
            self.note("发送失败，请重试");
            return false;
        }
        self.message(self.me, text);
        true
    }
    fn send(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value();
        if self.post(text.trim().into()) {
            self.input.update(cx, |s, cx| s.set_value("", win, cx));
        }
        cx.notify();
    }
    fn verify(&mut self, cx: &App) {
        if self.checking.is_some() {
            return;
        }
        self.error = None;
        let addr = settings::connection_address(&self.address.read(cx).value());
        if addr.is_empty() {
            self.error = Some("请输入服务器地址和端口。");
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.checking = Some((addr.clone(), rx));
        std::thread::spawn(move || {
            let _ = tx.send(room::check(&addr));
        });
    }
    fn connect(&mut self, create: bool, cx: &App) {
        let Some(address) = self.endpoint.clone() else {
            return;
        };
        if self.connecting.is_some() {
            return;
        }
        self.error = None;
        let name = self.nickname.read(cx).value().trim().to_string();
        if name.is_empty() || name.chars().count() > 12 || name.contains(char::is_control) {
            self.error = Some("昵称需要 1 到 12 个字符。");
            return;
        }
        let invite = self.code.read(cx).value();
        let (tx, rx) = mpsc::channel();
        self.connecting = Some(rx);
        std::thread::spawn(move || {
            let result = Room::connect(&address, (!create).then_some(invite.as_ref()), &name);
            let _ = tx.send(result);
        });
    }
    fn clear_frame(&mut self, win: &mut Window) {
        if let Some((_, frame)) = self.frame.take() {
            let _ = win.drop_image(frame);
        }
    }
    fn stop_share(&mut self, win: &mut Window) {
        self.capture = None;
        self.clear_frame(win);
        self.expanded = false;
        if let Some(r) = &self.room {
            let _ = r.tx.try_send(Packet(room::STOP, 0, vec![]));
        }
    }
    fn toggle_mic(&mut self) {
        self.popup = None;
        if self.mic.is_some() {
            self.mic = None;
        } else {
            match media::microphone(
                self.room.as_ref().map(|x| x.tx.clone()),
                self.speaking.clone(),
            ) {
                Ok(s) => self.mic = Some(s),
                Err(e) => self.note(format!("麦克风不可用 · {e}")),
            }
        }
        let active = self.mic.is_some();
        if let Some(m) = self.members.get_mut(&self.me) {
            m.mic = active;
        }
        if let Some(room) = &self.room {
            let _ = room.tx.try_send(Packet(room::MIC, 0, vec![active as u8]));
        }
    }
    fn open_speakers(&mut self) {
        self.deaf = false;
        if self.room.is_some() {
            match media::speakers(self.mixer.clone()) {
                Ok(s) => self.speaker = Some(s),
                Err(e) => {
                    self.deaf = true;
                    self.note(format!("播放设备不可用 · {e}"));
                }
            }
        }
    }
    fn tick(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if self.component.progress.is_some() && self.popup == Some(Popup::Share) {
            cx.notify();
        }
        let sec = self.started.elapsed().as_secs();
        let mut redraw = sec != self.seconds && self.joined;
        self.seconds = sec;
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed().as_secs() >= 4)
        {
            self.notice = None;
            redraw = true;
        }
        if let Some((addr, rx)) = &self.checking
            && let Ok(result) = rx.try_recv()
        {
            let addr = addr.clone();
            self.checking = None;
            match result {
                Ok(()) => {
                    if settings::save(&addr).is_err() {
                        self.note("验证成功，但无法保存地址，下次启动需重新填写");
                    }
                    self.address
                        .update(cx, |v, cx| v.set_value(addr.clone(), win, cx));
                    self.endpoint = Some(addr);
                    self.nickname.update(cx, |v, cx| v.focus(win, cx));
                }
                Err(e) => {
                    use std::io::ErrorKind::*;
                    self.error = Some(match e.kind() {
                        InvalidInput => "请使用 主机名:端口 或 IP:端口 格式。",
                        InvalidData | UnexpectedEof => "未识别到 4dm 服务，请检查端口和版本。",
                        ResourceBusy => "服务器繁忙，请稍后重试。",
                        _ => "连接失败，请检查地址并确认服务端已启动。",
                    });
                    if !settings::FIXED {
                        self.address.update(cx, |v, cx| v.focus(win, cx));
                    }
                }
            }
            redraw = true;
        }
        if let Some(rx) = &self.connecting
            && let Ok(result) = rx.try_recv()
        {
            self.connecting = None;
            match result {
                Ok(room) => {
                    self.clear_frame(win);
                    self.reset();
                    self.me = room.id;
                    self.members.insert(self.me, Member::new(&room.name, false));
                    let created = room.created;
                    self.code.update(cx, |v, cx| v.set_value("", win, cx));
                    self.joined = true;
                    self.room = Some(room);
                    self.input.update(cx, |s, cx| s.set_value("", win, cx));
                    self.open_speakers();
                    if created {
                        self.popup = Some(Popup::Invite);
                    }
                }
                Err(e) => {
                    use std::io::ErrorKind::*;
                    self.error = Some(match e.kind() {
                        InvalidInput => "请输入完整的房间邀请码。",
                        NotFound => "房间不存在或已关闭，请确认服务器和邀请码。",
                        ResourceBusy => "服务器繁忙，请稍后重试。",
                        _ => "无法进入房间，请检查服务器连接。",
                    });
                }
            }
            redraw = true;
        }
        let mut latest = None;
        for _ in 0..40 {
            let Some(room) = &self.room else { break };
            let Packet(kind, id, data) = match room.rx.try_recv() {
                Ok(p) => p,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.clear_frame(win);
                    self.reset();
                    self.error = Some("已与服务器断开连接。请重试。");
                    latest = None;
                    redraw = true;
                    break;
                }
            };
            let i = id;
            match kind {
                room::JOIN => {
                    self.members
                        .insert(i, Member::new(&String::from_utf8_lossy(&data), false));
                }
                room::LEFT | room::STOP => {
                    if kind == room::LEFT {
                        self.members.remove(&i);
                        self.mixer.lock().unwrap().remove(&i);
                    }
                    if self.frame.as_ref().is_some_and(|(j, _)| *j == i) {
                        self.clear_frame(win);
                        self.expanded = false;
                    }
                    if latest.as_ref().is_some_and(|(j, _)| *j == i) {
                        latest = None;
                    }
                }
                room::TEXT => self.message(i, String::from_utf8_lossy(&data).to_string()),
                room::MIC => {
                    if let Some(m) = self.members.get_mut(&i) {
                        m.mic = data[0] != 0;
                    }
                }
                room::SCREEN => {
                    if self.capture.is_none() {
                        latest = Some((i, data));
                    }
                }
                room::AUDIO => {
                    if !self.deaf && self.members.contains_key(&i) {
                        media::push_audio(&self.mixer, i, &data);
                    }
                    if data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .any(|&v| i16::from_le_bytes(v).unsigned_abs() > 1100)
                        && let Some(m) = self.members.get_mut(&i)
                    {
                        m.last_spoke = Some(Instant::now());
                        redraw = true;
                    }
                    continue;
                }
                _ => (),
            }
            redraw = true;
        }
        if self.speaking.swap(false, Ordering::Relaxed)
            && let Some(m) = self.members.get_mut(&self.me)
        {
            m.last_spoke = Some(Instant::now());
            redraw = true;
        }
        for m in self.members.values_mut() {
            if m.last_spoke.is_some_and(|t| t.elapsed().as_millis() > 400) {
                m.last_spoke = None;
                redraw = true;
            }
        }
        if let Some(cap) = &self.capture
            && let Ok(data) = cap.frames.try_recv()
        {
            if let Some(bytes) = data {
                if let Some(room) = &self.room {
                    let _ = room.tx.try_send(Packet(room::SCREEN, 0, bytes.clone()));
                }
                latest = Some((self.me, bytes));
            } else {
                self.stop_share(win);
                self.note("无法采集主屏幕，已停止共享");
                redraw = true;
            }
        }
        if let Some((i, data)) = latest {
            let mut reader = image::ImageReader::with_format(
                std::io::Cursor::new(data),
                image::ImageFormat::Jpeg,
            );
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(1280);
            limits.max_image_height = Some(720);
            reader.limits(limits);
            if let Ok(decoded) = reader.decode() {
                self.clear_frame(win);
                self.frame = Some((i, picture(decoded)));
                redraw = true;
            }
        }
        if redraw {
            cx.notify();
        }
    }
}

#[cfg(windows)]
const UI_FONT: &str = "Microsoft YaHei UI";
#[cfg(target_os = "macos")]
const UI_FONT: &str = "PingFang SC";

fn main() {
    #[cfg(target_os = "macos")]
    fourdm_screen::set_binary_resolver(|| None);
    #[cfg(windows)]
    ffmpeg::init();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            #[cfg(windows)]
            {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
                };
                let mut enabled = 1i32;
                // SPI_GETCLIENTAREAANIMATION writes one Windows BOOL to pvParam.
                let read = unsafe {
                    SystemParametersInfoW(
                        SPI_GETCLIENTAREAANIMATION,
                        0,
                        (&raw mut enabled).cast(),
                        0,
                    )
                };
                if read != 0 {
                    cx.set_reduce_motion(enabled == 0);
                }
            }
            Theme::change(ThemeMode::Dark, None, cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let preferred = size(px(1340.), px(840.));
            let bounds = if let Some(screen) = cx.primary_display() {
                let area = screen.visible_bounds();
                let size = preferred.min(&area.size);
                Bounds::new(area.center() - (size / 2.).into(), size)
            } else {
                Bounds::centered(None, preferred, cx)
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1040.), px(680.))),
                ..TitleBar::window_options()
            };
            if std::env::args().any(|a| a == "--classic") {
                gpui_kit::open_window(options, cx, |win, cx| {
                    win.set_window_title("4dm · 经典房间");
                    cx.new(|cx| ClassicRoom::new(win, cx))
                })
                .detach_and_log_err(cx);
            } else {
                gpui_kit::open_window(options, cx, |win, cx| {
                    win.set_window_title("4dm · 社区");
                    cx.new(|cx| ui::desk::Desk::new(win, cx))
                })
                .detach_and_log_err(cx);
            }
        });
}
