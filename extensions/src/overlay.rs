//! A process-local, click-through Windows popup. No global input hooks or game process access.
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const REFRESH: u32 = WM_APP + 7;
const CONTROL: u32 = WM_APP + 8;
const TOGGLE: i32 = 1;
const MOVE: i32 = 2;
const MUTE: i32 = 3;
const DEAF: i32 = 4;
const ROWS: usize = 4;
const CLASS: *const u16 = w!("4dm.Overlay.0.7");
const WIDTH: i32 = 350;
const MINT: u32 = 0x69ebbe;
const MUTED: u32 = 0xa8b0be;

#[derive(Default, Clone, PartialEq, Eq)]
struct Panel {
    title: String,
    lines: Vec<String>,
    active: usize,
    voice: bool,
}

fn single_line(s: &str) -> String {
    s.chars()
        .take(192)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

impl Panel {
    fn new(title: &str, lines: &[String]) -> Self {
        let latest = &lines[lines.len().saturating_sub(ROWS)..];
        Self {
            active: 0,
            voice: false,
            title: single_line(title),
            lines: latest.iter().map(|s| single_line(s)).collect(),
        }
    }
    fn height(&self) -> i32 {
        82 + self.lines.len().max(1) as i32 * 26
    }
}

// Windows dispatch is thread-affine. The paint callback only borrows the last flushed snapshot.
thread_local! {
    static PANEL: RefCell<Panel> = RefCell::new(Panel::default());
    static HINT: Cell<&'static str> = const { Cell::new("") };
}

fn shortcut_hint(toggle: bool, movement: bool) -> &'static str {
    match (toggle, movement) {
        (true, true) => "Ctrl+Alt+O  显隐       Ctrl+Alt+P  移动",
        (true, false) => "Ctrl+Alt+O  显隐       在设置中移动",
        (false, true) => "在设置中显隐       Ctrl+Alt+P  移动",
        (false, false) => "快捷键不可用，请在设置中显隐或移动",
    }
}

pub struct Overlay {
    hwnd: isize,
    hint: &'static str,
    latest: Arc<Mutex<Panel>>,
    voice_keys: (bool, bool),
    commands: mpsc::Receiver<i32>,
    worker: Option<JoinHandle<()>>,
}

impl Overlay {
    pub fn start() -> Result<Self, String> {
        let latest = Arc::new(Mutex::new(Panel::default()));
        let shared = latest.clone();
        let (tx, commands) = mpsc::sync_channel(4);
        let (ready, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("4dm-overlay".into())
            .spawn(move || unsafe {
                let hwnd = match create() {
                    Ok(hwnd) => hwnd,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                let mut corner = 0;
                let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                let hint = shortcut_hint(
                    RegisterHotKey(hwnd, TOGGLE, modifiers, VK_O as u32) != 0,
                    RegisterHotKey(hwnd, MOVE, modifiers, VK_P as u32) != 0,
                );
                let voice_keys = (
                    RegisterHotKey(hwnd, MUTE, modifiers, VK_M as u32) != 0,
                    RegisterHotKey(hwnd, DEAF, modifiers, VK_D as u32) != 0,
                );
                HINT.set(hint);
                if ready.send(Ok((hwnd as isize, hint, voice_keys))).is_err() {
                    DestroyWindow(hwnd);
                    return;
                }
                place(hwnd, corner);
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    match msg.message {
                        REFRESH => {
                            let next = shared.lock().unwrap().clone();
                            let prev = PANEL.replace(next);
                            if prev.height() != PANEL.with_borrow(Panel::height) {
                                place(hwnd, corner);
                            }
                            InvalidateRect(hwnd, null(), 0);
                        }
                        WM_HOTKEY if matches!(msg.wParam as i32, MUTE | DEAF) => {
                            if PANEL.with_borrow(|p| p.voice) {
                                let _ = tx.try_send(msg.wParam as i32);
                            }
                        }
                        WM_HOTKEY | CONTROL if msg.wParam == TOGGLE as usize => {
                            if IsWindowVisible(hwnd) == 0 {
                                place(hwnd, corner);
                                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            } else {
                                ShowWindow(hwnd, SW_HIDE);
                            }
                        }
                        WM_HOTKEY | CONTROL if msg.wParam == MOVE as usize => {
                            corner = (corner + 1) % 4;
                            place(hwnd, corner);
                        }
                        _ => {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
                // If Windows terminates the loop directly, release the window on its own thread.
                if IsWindow(hwnd) != 0 {
                    DestroyWindow(hwnd);
                }
            })
            .map_err(|e| e.to_string())?;
        let (hwnd, hint, voice_keys) = rx.recv().map_err(|_| "浮窗启动失败")??;
        Ok(Self {
            hwnd,
            hint,
            latest,
            voice_keys,
            commands,
            worker: Some(worker),
        })
    }

    pub fn shortcuts(&self) -> &'static str {
        self.hint
    }

    pub fn toggle_visibility(&self) {
        unsafe {
            PostMessageW(self.hwnd as HWND, CONTROL, TOGGLE as usize, 0);
        }
    }

    pub fn move_corner(&self) {
        unsafe {
            PostMessageW(self.hwnd as HWND, CONTROL, MOVE as usize, 0);
        }
    }

    /// Use chronological order. At most the latest four lines appear.
    pub fn update(&self, title: &str, lines: &[String]) {
        self.show(Panel::new(title, lines));
    }
    pub fn voice_keys(&self) -> String {
        let mic = if self.voice_keys.0 {
            "M 关麦"
        } else {
            "M 被占用"
        };
        let deaf = if self.voice_keys.1 {
            "D 切换接收"
        } else {
            "D 被占用"
        };
        format!("Ctrl+Alt+{mic}   /   {deaf}")
    }
    pub fn poll_voice_key(&self) -> Option<bool> {
        self.commands.try_recv().ok().map(|k| k == MUTE)
    }
    pub fn voice(&self, title: &str, lines: &[String], active: usize) {
        let mut panel = Panel::new(title, &lines[..lines.len().min(ROWS)]);
        panel.voice = true;
        panel.active = active.min(panel.lines.len());
        self.show(panel);
    }
    fn show(&self, panel: Panel) {
        let mut current = self.latest.lock().unwrap();
        if *current != panel {
            *current = panel;
            unsafe {
                PostMessageW(self.hwnd as HWND, REFRESH, 0, 0);
            }
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if !worker.is_finished() {
                unsafe {
                    PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
                }
            }
            let _ = worker.join();
        }
    }
}

unsafe fn create() -> Result<HWND, String> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW,
            CLASS,
            w!("4dm 游戏浮窗"),
            WS_POPUP,
            0,
            0,
            WIDTH,
            100,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if SetLayeredWindowAttributes(hwnd, 0, 232, LWA_ALPHA) == 0 {
            let error = std::io::Error::last_os_error();
            DestroyWindow(hwnd);
            return Err(error.to_string());
        }
        // Best-effort privacy protection on Windows versions that support it.
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        Ok(hwnd)
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                PANEL.with_borrow(|p| paint(hwnd, p));
                0
            }
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_ERASEBKGND => 1,
            WM_DESTROY => {
                UnregisterHotKey(hwnd, TOGGLE);
                UnregisterHotKey(hwnd, MOVE);
                UnregisterHotKey(hwnd, MUTE);
                UnregisterHotKey(hwnd, DEAF);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

unsafe fn place(hwnd: HWND, corner: usize) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let px = |n: i32| (n * dpi + 48) / 96;
        let mut work = RECT::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0 {
            work.right = GetSystemMetrics(SM_CXSCREEN);
            work.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        let (width, height) = (px(WIDTH), px(PANEL.with_borrow(Panel::height)));
        let left = if corner == 0 || corner == 1 {
            work.right - width - px(20)
        } else {
            work.left + px(20)
        };
        let top = if corner == 0 || corner == 3 {
            work.top + px(20)
        } else {
            work.bottom - height - px(20)
        };
        SetWindowPos(hwnd, HWND_TOPMOST, left, top, width, height, SWP_NOACTIVATE);
        let clip = CreateRoundRectRgn(0, 0, width + 1, height + 1, px(26), px(26));
        if !clip.is_null() && SetWindowRgn(hwnd, clip, 1) == 0 {
            DeleteObject(clip);
        }
    }
}

fn bgr(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

unsafe fn paint(hwnd: HWND, panel: &Panel) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        if dc.is_null() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let px = |n: i32| (n * dpi + 48) / 96;
        let height = panel.height();
        let fill = |x: i32, y: i32, w: i32, h: i32, color: u32| {
            let r = RECT {
                left: px(x),
                top: px(y),
                right: px(x + w),
                bottom: px(y + h),
            };
            let brush = CreateSolidBrush(bgr(color));
            FillRect(dc, &r, brush);
            DeleteObject(brush);
        };
        fill(0, 0, WIDTH, height, 0x12161c);
        fill(15, 43, WIDTH - 30, 1, 0x303941);
        for (i, h) in [6, 14, 21, 12, 6].into_iter().enumerate() {
            fill(16 + 5 * i as i32, 22 - h / 2, 3, h, MINT);
        }
        SetBkMode(dc, TRANSPARENT as i32);
        let label = |text: &str, x: i32, y: i32, size: i32, color: u32, bold: bool| {
            // The first WM_PAINT can arrive before a title has been supplied.
            if text.is_empty() {
                return;
            }
            let font = CreateFontW(
                -px(size),
                0,
                0,
                0,
                if bold { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                w!("Microsoft YaHei UI"),
            );
            let old = SelectObject(dc, font);
            let utf16: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let mut rect = RECT {
                left: px(x),
                top: px(y),
                right: px(WIDTH - 15),
                bottom: px(y + 24),
            };
            SetTextColor(dc, bgr(color));
            DrawTextW(
                dc,
                utf16.as_ptr(),
                (utf16.len() - 1) as i32,
                &mut rect,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            DeleteObject(font);
        };
        label("4dm", 49, 10, 16, MINT, true);
        label(&panel.title, 101, 10, 14, 0xf1f5fa, true);
        if panel.lines.is_empty() {
            label("等待新消息…", 16, 50, 13, MUTED, false);
        }
        for (i, line) in panel.lines.iter().enumerate() {
            let latest = !panel.voice && i + 1 == panel.lines.len();
            let active = i < panel.active;
            if panel.voice {
                let y = 62 + 26 * i as i32;
                for (offset, h) in [6, 14, 9].into_iter().enumerate() {
                    let bar = if active { h } else { 3 };
                    fill(
                        17 + offset as i32 * 4,
                        y - bar / 2,
                        2,
                        bar,
                        if active { MINT } else { MUTED },
                    );
                }
            }
            label(
                line,
                if panel.voice { 38 } else { 16 },
                50 + 26 * i as i32,
                14,
                if active {
                    MINT
                } else if latest {
                    0xffffff
                } else {
                    0xc0c8d0
                },
                active || latest,
            );
        }
        label(HINT.get(), 16, height - 29, 12, MUTED, false);
        EndPaint(hwnd, &ps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_last_four_sanitized_lines() {
        let p = Panel::new("队伍\0", &["0", "1", "2", "3", "4\n5"].map(String::from));
        assert_eq!(p.title, "队伍 ");
        assert_eq!(p.lines, ["1", "2", "3", "4 5"]);
        assert_eq!(p.height(), 186);
    }

    #[test]
    #[ignore = "opens a real overlay for an interactive Windows desktop"]
    fn popup_is_click_through_moves_hides_and_releases_keys() {
        use std::time::Duration;
        let overlay = Overlay::start().unwrap();
        let hint = overlay.shortcuts();
        let hwnd = overlay.hwnd as HWND;
        overlay.update("测试频道", &["4dm · 语音通话".into(), "消息预览".into()]);
        let wait = || thread::sleep(Duration::from_millis(180));
        wait();
        unsafe {
            assert_ne!(IsWindowVisible(hwnd), 0);
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let required = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
            assert_eq!(style & required, required);
            overlay.voice(
                "大厅 · 3 人",
                &["小夏  正在说话".into(), "我  已静音".into()],
                1,
            );
            wait();
            PostMessageW(hwnd, WM_HOTKEY, MUTE as usize, 0);
            PostMessageW(hwnd, WM_HOTKEY, DEAF as usize, 0);
            wait();
            assert_eq!(overlay.poll_voice_key(), Some(true));
            assert_eq!(overlay.poll_voice_key(), Some(false));
            let mut before = RECT::default();
            GetWindowRect(hwnd, &mut before);
            PostMessageW(hwnd, WM_HOTKEY, MOVE as usize, 0);
            wait();
            let mut after = RECT::default();
            GetWindowRect(hwnd, &mut after);
            assert_ne!(before.top, after.top);
            PostMessageW(hwnd, WM_HOTKEY, TOGGLE as usize, 0);
            wait();
            assert_eq!(IsWindowVisible(hwnd), 0);
            // The first instance or another process owns each global shortcut.
            let second = Overlay::start().unwrap();
            assert_eq!(second.shortcuts(), shortcut_hint(false, false));
            let second_hwnd = second.hwnd as HWND;
            wait();
            GetWindowRect(second_hwnd, &mut before);
            second.move_corner();
            wait();
            GetWindowRect(second_hwnd, &mut after);
            assert_ne!(before.top, after.top);
            second.toggle_visibility();
            wait();
            assert_eq!(IsWindowVisible(second_hwnd), 0);
            drop(second);
            drop(overlay);
            assert_eq!(IsWindow(hwnd), 0);
        }
        assert_eq!(Overlay::start().unwrap().shortcuts(), hint);
    }
}
