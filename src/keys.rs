//! Call shortcuts. Only explicit toggles change the saved microphone setting.
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};
use gpui_kit::{Keystroke, NavigationDirection};
use std::time::{Duration, Instant};

pub const MAX_DELAY_MS: u16 = 2000;
pub const KEY_HINT: &str = "请选择鼠标侧键、字母、数字、空格或 F1 至 F19。";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SideButton {
    Mouse4,
    Mouse5,
}

impl From<NavigationDirection> for SideButton {
    fn from(direction: NavigationDirection) -> Self {
        match direction {
            NavigationDirection::Back => Self::Mouse4,
            NavigationDirection::Forward => Self::Mouse5,
        }
    }
}

impl SideButton {
    #[cfg(windows)]
    fn down(self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_XBUTTON1, VK_XBUTTON2,
        };
        let key = match self {
            Self::Mouse4 => VK_XBUTTON1,
            Self::Mouse5 => VK_XBUTTON2,
        };
        // Only the high bit reports the current state, independent of other callers.
        unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
    }

    #[cfg(target_os = "macos")]
    fn down(self) -> bool {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGMouseButton};
        let button = match self {
            Self::Mouse4 => 3,
            Self::Mouse5 => 4,
        };
        CGEventSource::button_state(
            CGEventSourceStateID::CombinedSessionState,
            CGMouseButton(button),
        )
    }
}

// Preserve the keyboard strings and null entries in existing keys.json files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Binding {
    Mouse(SideButton),
    Keyboard(HotKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Talk,
    Mute,
    Mic,
    Deaf,
    Noise,
    Stop,
}
pub const ACTIONS: [Action; 6] = [
    Action::Talk,
    Action::Mute,
    Action::Mic,
    Action::Deaf,
    Action::Noise,
    Action::Stop,
];
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Talk => "按住说话",
            Self::Mute => "按住静音",
            Self::Mic => "开关麦克风",
            Self::Deaf => "开关接收声音",
            Self::Noise => "开关背景降噪",
            Self::Stop => "停止共享屏幕",
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Bindings {
    pub global: bool,
    pub talk_press_ms: u16,
    pub talk_release_ms: u16,
    keys: [Option<Binding>; ACTIONS.len()],
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            global: false,
            talk_press_ms: 0,
            talk_release_ms: 0,
            keys: [
                "F8",
                "F9",
                "Ctrl+Shift+M",
                "Ctrl+Shift+D",
                "Ctrl+Shift+N",
                "",
            ]
            .map(|s| s.parse().ok().map(Binding::Keyboard)),
        }
    }
}

fn supported(key: &str) -> bool {
    (key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric())
        || key == "space"
        || key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=19).contains(&n))
}

pub fn hotkey(stroke: &Keystroke) -> Option<HotKey> {
    let key = stroke.key.to_ascii_lowercase();
    if !supported(&key) {
        return None;
    }
    Some(HotKey::new(
        Some(modifiers(stroke.modifiers)),
        key.parse::<HotKey>().ok()?.key,
    ))
}
fn modifiers(m: gpui_kit::Modifiers) -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, m.control);
    mods.set(Modifiers::SHIFT, m.shift);
    mods.set(Modifiers::ALT, m.alt);
    mods.set(Modifiers::META, m.platform);
    mods
}

fn key_name(key: HotKey) -> String {
    let name = key.key.to_string();
    name.trim_start_matches("Key")
        .trim_start_matches("Digit")
        .to_owned()
}

// Never reserve ordinary typing keys in other applications.
fn typing_key(key: HotKey) -> bool {
    let name = key_name(key);
    key.mods.difference(Modifiers::SHIFT).is_empty() && (name.len() == 1 || name == "Space")
}

impl Bindings {
    pub fn get(&self, action: Action) -> Option<Binding> {
        self.keys[action as usize]
    }

    pub fn label(&self, action: Action) -> String {
        let key = match self.get(action) {
            None => return "未绑定".into(),
            Some(Binding::Mouse(SideButton::Mouse4)) => return "鼠标侧键 4（后退）".into(),
            Some(Binding::Mouse(SideButton::Mouse5)) => return "鼠标侧键 5（前进）".into(),
            Some(Binding::Keyboard(key)) => key,
        };
        let mut label = String::new();
        for (flag, name) in [
            (Modifiers::CONTROL, "Ctrl+"),
            (
                Modifiers::ALT,
                if cfg!(windows) { "Alt+" } else { "Option+" },
            ),
            (Modifiers::SHIFT, "Shift+"),
            (Modifiers::META, if cfg!(windows) { "Win+" } else { "Cmd+" }),
        ] {
            if key.mods.contains(flag) {
                label.push_str(name);
            }
        }
        label + &key_name(key)
    }

    pub fn bind(&mut self, action: Action, binding: Option<Binding>) -> Result<(), String> {
        if let Some(Binding::Keyboard(key)) = binding {
            let name = key_name(key).to_ascii_lowercase();
            if !supported(&name) {
                return Err(KEY_HINT.into());
            }
            if [
                "Ctrl+K",
                "Ctrl+I",
                "Ctrl+F",
                "Alt+F4",
                "Cmd+Q",
                "Cmd+W",
                "Ctrl+Alt+O",
                "Ctrl+Alt+P",
                "Ctrl+Alt+M",
                "Ctrl+Alt+D",
            ]
            .iter()
            .any(|s| s.parse::<HotKey>().ok() == Some(key))
            {
                return Err("该组合键已被应用或系统使用。".into());
            }
        }
        if let Some(other) = binding.and_then(|b| self.find(b))
            && other != action
        {
            return Err(format!("已用于「{}」，请换一个按键。", other.label()));
        }
        self.keys[action as usize] = binding;
        Ok(())
    }

    pub fn valid(&self) -> bool {
        let mut copy = self.clone();
        self.talk_press_ms <= MAX_DELAY_MS
            && self.talk_release_ms <= MAX_DELAY_MS
            && ACTIONS
                .into_iter()
                .all(|a| copy.bind(a, self.get(a)).is_ok())
    }

    fn find(&self, key: Binding) -> Option<Action> {
        ACTIONS.into_iter().find(|&a| self.get(a) == Some(key))
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Talk {
    #[default]
    Idle,
    Starting(Instant),
    Open,
    Closing(Instant),
}

#[derive(Default)]
pub struct Keys {
    pub bindings: Bindings,
    pub recording: Option<Action>,
    manager: Option<GlobalHotKeyManager>,
    listening: bool,
    registered: Vec<HotKey>,
    pub unavailable: Vec<Action>,
    mouse_down: [bool; 2],
    talk: Talk,
    muted: bool,
}
impl Keys {
    pub fn load() -> Self {
        Self {
            bindings: crate::settings::load_keys(),
            ..Default::default()
        }
    }
    pub fn reset(&mut self) {
        self.listen(false);
        self.recording = None;
    }
    pub fn listen(&mut self, ready: bool) -> bool {
        if !ready {
            self.mouse_down.fill(false);
            self.clear_talk();
            self.muted = false;
        }
        let enable = ready && self.recording.is_none() && self.bindings.global;
        if enable == self.listening {
            return false;
        }
        self.listening = enable;
        self.unavailable.clear();
        if !enable {
            if let Some(manager) = &self.manager {
                for key in self.registered.drain(..) {
                    let _ = manager.unregister(key);
                }
            }
            while GlobalHotKeyEvent::receiver().try_recv().is_ok() {}
            return false;
        }
        if self.manager.is_none() {
            self.manager = GlobalHotKeyManager::new().ok();
        }
        for action in ACTIONS {
            if let Some(Binding::Mouse(button)) = self.bindings.get(action) {
                // A press used to record a shortcut must not also activate it.
                self.mouse_down[button as usize] |= button.down();
            }
            if let Some(Binding::Keyboard(key)) = self.bindings.get(action)
                && !typing_key(key)
            {
                if self
                    .manager
                    .as_ref()
                    .is_some_and(|m| m.register(key).is_ok())
                {
                    self.registered.push(key);
                } else {
                    self.unavailable.push(action);
                }
            }
        }
        !self.unavailable.is_empty()
    }
    pub fn mouse_event(&mut self, button: SideButton, down: bool) -> Option<Action> {
        let action = self.bindings.find(Binding::Mouse(button))?;
        let previous = std::mem::replace(&mut self.mouse_down[button as usize], down);
        (previous != down).then_some(action)
    }

    pub fn poll_events(&mut self) -> Vec<(Action, bool)> {
        let mut events: Vec<_> = GlobalHotKeyEvent::receiver()
            .try_iter()
            .filter_map(|e| {
                let key = self.registered.iter().find(|k| k.id() == e.id)?;
                Some((
                    self.bindings.find(Binding::Keyboard(*key))?,
                    e.state == HotKeyState::Pressed,
                ))
            })
            .collect();
        // In foreground-only mode, recover a release outside the window, but
        // never start a shortcut from a click in another application.
        for binding in self.bindings.keys.into_iter().flatten() {
            if let Binding::Mouse(button) = binding
                && (self.listening || self.mouse_down[button as usize])
            {
                let down = button.down();
                if let Some(action) = self.mouse_event(button, down) {
                    events.push((action, down));
                }
            }
        }
        events
    }
    pub fn local(&self, stroke: &Keystroke, typing: bool) -> Option<Action> {
        let key = hotkey(stroke)?;
        if (typing && typing_key(key)) || self.registered.contains(&key) {
            return None;
        }
        self.bindings.find(Binding::Keyboard(key))
    }
    fn release_matching(&mut self, matches: impl Fn(HotKey) -> bool, cancel: bool) -> bool {
        let old = (self.mic(false), self.muted);
        for action in [Action::Talk, Action::Mute] {
            let release = match self.bindings.get(action) {
                Some(Binding::Keyboard(key)) => !self.registered.contains(&key) && matches(key),
                Some(Binding::Mouse(_)) => cancel && !self.listening,
                None => false,
            };
            if release {
                if cancel && action == Action::Talk {
                    self.clear_talk();
                } else {
                    self.hold(action, false);
                }
            }
        }
        old != (self.mic(false), self.muted)
    }
    // Modifiers may have been released before the main key.
    pub fn release_local(&mut self, stroke: Option<&Keystroke>) -> bool {
        if stroke.is_none() && !self.listening {
            self.mouse_down.fill(false);
        }
        self.release_matching(
            |key| stroke.is_none_or(|s| hotkey(s).is_some_and(|k| k.key == key.key)),
            stroke.is_none(),
        )
    }
    pub fn release_modifiers(&mut self, mods: gpui_kit::Modifiers) -> bool {
        self.release_matching(|key| !modifiers(mods).contains(key.mods), false)
    }
    pub fn hold(&mut self, action: Action, down: bool) {
        self.hold_at(action, down, Instant::now());
    }
    fn hold_at(&mut self, action: Action, down: bool, now: Instant) {
        if action == Action::Mute {
            self.muted = down;
            if down && matches!(self.talk, Talk::Closing(_)) {
                self.clear_talk();
            }
        } else if action == Action::Talk {
            let deadline = |ms: u16| now + Duration::from_millis(ms.into());
            self.talk = match (self.talk, down) {
                (Talk::Idle, true) if self.bindings.talk_press_ms > 0 => {
                    Talk::Starting(deadline(self.bindings.talk_press_ms))
                }
                (Talk::Idle | Talk::Closing(_), true) => Talk::Open,
                (Talk::Open, false) if !self.muted && self.bindings.talk_release_ms > 0 => {
                    Talk::Closing(deadline(self.bindings.talk_release_ms))
                }
                (Talk::Open | Talk::Starting(_), false) => Talk::Idle,
                (state, _) => state,
            };
        }
    }
    pub fn advance_talk(&mut self, now: Instant) -> bool {
        self.talk = match self.talk {
            Talk::Starting(at) if now >= at => Talk::Open,
            Talk::Closing(at) if now >= at => Talk::Idle,
            _ => return false,
        };
        !self.muted
    }
    pub fn mic(&self, base: bool) -> bool {
        (base || matches!(self.talk, Talk::Open | Talk::Closing(_))) && !self.muted
    }
    pub fn clear_talk(&mut self) {
        self.talk = Talk::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_keyboard_settings_and_mouse_bindings_roundtrip() {
        let old = r#"{"global":true,"keys":["F7","F9","Ctrl+Shift+M",null,null,null]}"#;
        let mut b: Bindings = serde_json::from_str(old).unwrap();
        assert!(b.valid() && b.global);
        assert_eq!(b.label(Action::Talk), "F7");
        assert_eq!((b.talk_press_ms, b.talk_release_ms), (0, 0));
        assert_eq!(b.get(Action::Deaf), None);
        let back = Binding::Mouse(NavigationDirection::Back.into());
        let forward = Binding::Mouse(NavigationDirection::Forward.into());
        b.bind(Action::Talk, Some(back)).unwrap();
        assert!(b.bind(Action::Mute, Some(back)).is_err());
        b.bind(Action::Stop, Some(forward)).unwrap();
        assert_eq!(b.label(Action::Talk), "鼠标侧键 4（后退）");
        assert_eq!(b.label(Action::Stop), "鼠标侧键 5（前进）");
        b.talk_press_ms = 120;
        b.talk_release_ms = MAX_DELAY_MS;
        assert!(b.valid());
        let json = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Bindings>(&json).unwrap(), b);
        b.talk_release_ms += 1;
        assert!(!b.valid());
        b.bind(Action::Talk, None).unwrap();
        assert_eq!(b.find(back), None);
    }

    #[test]
    fn mouse_edges_trigger_once_and_respect_global_mode() {
        let mut keys = Keys::default();
        let button = SideButton::Mouse4;
        keys.bindings
            .bind(Action::Talk, Some(Binding::Mouse(button)))
            .unwrap();
        assert_eq!(keys.mouse_event(SideButton::Mouse5, true), None);
        assert_eq!(keys.mouse_event(button, true), Some(Action::Talk));
        keys.hold(Action::Talk, true);
        assert_eq!(keys.mouse_event(button, true), None);
        assert!(!keys.release_modifiers(Default::default()));
        assert!(!keys.release_local(Some(&Keystroke::parse("f8").unwrap())));
        assert!(keys.release_local(None));
        assert!(!keys.mic(false));
        keys.listening = true;
        assert_eq!(keys.mouse_event(button, true), Some(Action::Talk));
        keys.hold(Action::Talk, true);
        assert!(!keys.release_local(None));
        assert!(keys.mic(false));
        assert_eq!(keys.mouse_event(button, false), Some(Action::Talk));
        assert_eq!(keys.mouse_event(button, false), None);
    }

    #[test]
    fn talk_delays_cancel_short_presses_and_bridge_represses() {
        let mut keys = Keys::default();
        keys.bindings.talk_press_ms = 100;
        keys.bindings.talk_release_ms = 200;
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        keys.hold_at(Action::Talk, true, start);
        assert!(!keys.mic(false) && keys.mic(true));
        keys.hold_at(Action::Talk, false, at(50));
        assert!(!keys.advance_talk(at(100)));
        assert!(!keys.mic(false));
        keys.hold_at(Action::Talk, true, at(150));
        keys.hold_at(Action::Talk, true, at(175));
        assert!(!keys.advance_talk(at(249)));
        assert!(keys.advance_talk(at(250)) && keys.mic(false));
        keys.hold_at(Action::Talk, false, at(300));
        assert!(keys.mic(false));
        keys.hold_at(Action::Talk, true, at(450));
        assert!(!keys.advance_talk(at(500)) && keys.mic(false));
        keys.hold_at(Action::Talk, false, at(550));
        keys.hold_at(Action::Talk, false, at(560));
        assert!(!keys.advance_talk(at(749)));
        assert!(keys.advance_talk(at(750)));
        assert!(!keys.mic(false) && keys.mic(true));
    }

    #[test]
    fn local_release_delays_but_blur_manual_changes_and_mute_cancel() {
        let mut keys = Keys::default();
        keys.bindings.talk_release_ms = 200;
        keys.hold(Action::Talk, true);
        let f8 = Keystroke::parse("f8").unwrap();
        keys.release_local(Some(&f8));
        assert!(keys.mic(false));
        keys.hold(Action::Mute, true);
        assert!(!keys.mic(true));
        keys.hold(Action::Mute, false);
        assert!(!keys.mic(false));
        keys.hold(Action::Talk, true);
        keys.release_local(Some(&f8));
        keys.release_local(None);
        assert!(!keys.mic(false));
        keys.bindings.talk_press_ms = 100;
        let cancellations: [fn(&mut Keys); 4] = [
            Keys::clear_talk,
            Keys::reset,
            |k| {
                k.release_local(None);
            },
            |k| {
                k.listen(false);
            },
        ];
        for cancel in cancellations {
            keys.hold(Action::Talk, true);
            cancel(&mut keys);
            assert!(!keys.advance_talk(Instant::now() + Duration::from_secs(1)));
            assert!(!keys.mic(false));
        }
    }

    #[test]
    fn shortcuts_roundtrip_and_reject_conflicts() {
        let mut b = Bindings::default();
        assert!(b.valid());
        assert_eq!(b.label(Action::Mic), "Ctrl+Shift+M");
        for bad in ["F9", "Ctrl+K", "Alt+F4"] {
            assert!(
                b.bind(Action::Talk, Some(Binding::Keyboard(bad.parse().unwrap())))
                    .is_err()
            );
        }
        b.bind(
            Action::Talk,
            Some(Binding::Keyboard("Ctrl+Space".parse().unwrap())),
        )
        .unwrap();
        b.bind(Action::Mute, None).unwrap();
        b.global = true;
        let json = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<Bindings>(&json).unwrap(), b);
        assert!(b.valid());
    }
    #[test]
    fn plain_keys_leave_chat_alone_and_chords_release_in_either_order() {
        let mut keys = Keys::default();
        for name in ["v", "space", "1"] {
            let stroke = Keystroke::parse(name).unwrap();
            let key = hotkey(&stroke).unwrap();
            assert!(typing_key(key));
            keys.bindings
                .bind(Action::Talk, Some(Binding::Keyboard(key)))
                .unwrap();
            assert_eq!(keys.local(&stroke, true), None);
            assert_eq!(keys.local(&stroke, false), Some(Action::Talk));
        }
        let chord = Keystroke::parse("ctrl-shift-t").unwrap();
        keys.bindings
            .bind(Action::Talk, hotkey(&chord).map(Binding::Keyboard))
            .unwrap();
        assert_eq!(keys.local(&chord, true), Some(Action::Talk));
        keys.hold(Action::Talk, true);
        assert!(!keys.release_local(Some(&Keystroke::parse("x").unwrap())));
        assert!(keys.release_local(Some(&Keystroke::parse("t").unwrap())));
        keys.hold(Action::Talk, true);
        assert!(keys.release_modifiers(Default::default()));
        assert!(!keys.mic(false));
    }
    #[test]
    fn holds_restore_the_base_and_mute_wins() {
        let mut keys = Keys::default();
        assert!(!keys.mic(false));
        keys.hold(Action::Talk, true);
        assert!(keys.mic(false));
        keys.hold(Action::Mute, true);
        assert!(!keys.mic(false) && !keys.mic(true));
        keys.hold(Action::Talk, false);
        assert!(!keys.mic(true));
        keys.hold(Action::Mute, false);
        assert!(keys.mic(true) && !keys.mic(false));
        keys.hold(Action::Talk, true);
        assert!(keys.release_local(None));
        assert!(!keys.mic(false));
        keys.hold(Action::Talk, true);
        keys.reset();
        assert!(!keys.mic(false));
    }
}
