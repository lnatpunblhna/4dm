//! Call shortcuts. Only explicit toggles change the saved microphone setting.
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};
use gpui_kit::Keystroke;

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
    keys: [Option<HotKey>; ACTIONS.len()],
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            global: false,
            keys: [
                "F8",
                "F9",
                "Ctrl+Shift+M",
                "Ctrl+Shift+D",
                "Ctrl+Shift+N",
                "",
            ]
            .map(|s| s.parse().ok()),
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
    pub fn label(&self, action: Action) -> String {
        let Some(key) = self.keys[action as usize] else {
            return "未绑定".into();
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

    pub fn bind(&mut self, action: Action, key: Option<HotKey>) -> Result<(), String> {
        if let Some(key) = key {
            let name = key_name(key).to_ascii_lowercase();
            if !supported(&name) {
                return Err("请选择字母、数字、空格或 F1 至 F19。".into());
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
            if let Some(other) = self.find(key)
                && other != action
            {
                return Err(format!("已用于「{}」，请换一个组合键。", other.label()));
            }
        }
        self.keys[action as usize] = key;
        Ok(())
    }

    pub fn valid(&self) -> bool {
        let mut copy = self.clone();
        ACTIONS
            .into_iter()
            .all(|a| copy.bind(a, self.keys[a as usize]).is_ok())
    }

    fn find(&self, key: HotKey) -> Option<Action> {
        ACTIONS
            .into_iter()
            .find(|&a| self.keys[a as usize] == Some(key))
    }
}

#[derive(Default)]
pub struct Keys {
    pub bindings: Bindings,
    pub recording: Option<Action>,
    manager: Option<GlobalHotKeyManager>,
    listening: bool,
    registered: Vec<HotKey>,
    pub unavailable: Vec<Action>,
    held: [bool; ACTIONS.len()],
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
        self.held.fill(false);
        self.recording = None;
    }
    pub fn listen(&mut self, ready: bool) -> bool {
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
            if let Some(key) = self.bindings.keys[action as usize]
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
    pub fn global_events(&self) -> Vec<(Action, bool)> {
        GlobalHotKeyEvent::receiver()
            .try_iter()
            .filter_map(|e| {
                let key = self.registered.iter().find(|k| k.id() == e.id)?;
                Some((self.bindings.find(*key)?, e.state == HotKeyState::Pressed))
            })
            .collect()
    }
    pub fn local(&self, stroke: &Keystroke, typing: bool) -> Option<Action> {
        let key = hotkey(stroke)?;
        if (typing && typing_key(key)) || self.registered.contains(&key) {
            return None;
        }
        self.bindings.find(key)
    }
    fn release_matching(&mut self, matches: impl Fn(HotKey) -> bool) -> bool {
        let mut changed = false;
        for (i, held) in self.held.iter_mut().enumerate() {
            if *held
                && let Some(key) = self.bindings.keys[i]
                && !self.registered.contains(&key)
                && matches(key)
            {
                *held = false;
                changed = true;
            }
        }
        changed
    }
    // Modifiers may have been released before the main key.
    pub fn release_local(&mut self, stroke: Option<&Keystroke>) -> bool {
        self.release_matching(|key| {
            stroke.is_none_or(|s| hotkey(s).is_some_and(|k| k.key == key.key))
        })
    }
    pub fn release_modifiers(&mut self, mods: gpui_kit::Modifiers) -> bool {
        self.release_matching(|key| !modifiers(mods).contains(key.mods))
    }
    pub fn hold(&mut self, action: Action, down: bool) {
        self.held[action as usize] = down;
    }
    pub fn mic(&self, base: bool) -> bool {
        (base || self.held[Action::Talk as usize]) && !self.held[Action::Mute as usize]
    }
    pub fn clear_talk(&mut self) {
        self.held[Action::Talk as usize] = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_roundtrip_and_reject_conflicts() {
        let mut b = Bindings::default();
        assert!(b.valid());
        assert_eq!(b.label(Action::Mic), "Ctrl+Shift+M");
        for bad in ["F9", "Ctrl+K", "Alt+F4"] {
            assert!(b.bind(Action::Talk, Some(bad.parse().unwrap())).is_err());
        }
        b.bind(Action::Talk, Some("Ctrl+Space".parse().unwrap()))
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
            keys.bindings.bind(Action::Talk, Some(key)).unwrap();
            assert_eq!(keys.local(&stroke, true), None);
            assert_eq!(keys.local(&stroke, false), Some(Action::Talk));
        }
        let chord = Keystroke::parse("ctrl-shift-t").unwrap();
        keys.bindings.bind(Action::Talk, hotkey(&chord)).unwrap();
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
