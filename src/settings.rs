//! Only editable clients use the saved endpoint. Fixed installers have their own update asset.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

pub const PRESET: &str = match option_env!("FOURDM_SERVER_ADDR") {
    Some(addr) => addr,
    None => match option_env!("ECHO_SERVER_ADDR") {
        Some(addr) => addr,
        None => "",
    },
};

pub const FIXED_SETUP: Option<&str> = match option_env!("FOURDM_FIXED_SETUP") {
    Some(name) if !name.is_empty() => {
        assert!(
            !PRESET.is_empty(),
            "A fixed installer requires a server address"
        );
        Some(name)
    }
    _ => None,
};
pub const FIXED: bool = FIXED_SETUP.is_some();

pub fn connection_address(input: &str) -> String {
    if FIXED { PRESET } else { input }.trim().to_owned()
}

fn profile() -> io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    return env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support"))
        .ok_or(io::ErrorKind::NotFound.into());
    #[cfg(not(target_os = "macos"))]
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or(io::ErrorKind::NotFound.into())
}

// Call sites supply only operation names, error categories and elapsed times.
// Never log server replies, addresses, session IDs, tickets or media.
pub fn log_voice(event: &str) {
    if !cfg!(test)
        && let Ok(root) = profile()
    {
        let _ = append_voice_log(&root.join("4dm"), event);
    }
}

fn append_voice_log(dir: &Path, event: &str) -> io::Result<()> {
    use io::Write;
    fs::create_dir_all(dir)?;
    let path = dir.join("voice.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() >= 128 * 1024) {
        fs::rename(&path, dir.join("voice.previous.log"))?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{} {event}", jiff::Timestamp::now())
}
fn read_setting(root: &Path, name: &str) -> io::Result<String> {
    match fs::read_to_string(root.join("4dm").join(name)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::read_to_string(root.join("EchoRoom").join(name))
        }
        result => result,
    }
}
fn choose(saved: Option<String>, preset: &str) -> (String, bool) {
    if let Some(s) = saved
        && !s.trim().is_empty()
    {
        (s.trim().into(), true)
    } else {
        (preset.trim().into(), false)
    }
}
pub fn load() -> (String, bool) {
    if FIXED {
        return (PRESET.trim().into(), false);
    }
    choose(
        profile().and_then(|p| read_setting(&p, "server.txt")).ok(),
        PRESET,
    )
}
fn save_at(path: &Path, addr: &str) -> io::Result<()> {
    fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, addr)?;
    fs::rename(temp, path)
}
pub fn automatic_updates(default: bool) -> bool {
    profile()
        .and_then(|p| fs::read_to_string(p.join("4dm/updates.txt")))
        .map(|s| s.trim() == "on")
        .unwrap_or(default)
}
pub fn save_updates(on: bool) -> io::Result<()> {
    save_at(
        &profile()?.join("4dm/updates.txt"),
        if on { "on" } else { "off" },
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    #[default]
    Ask,
    Tray,
    Exit,
}

impl CloseAction {
    pub fn load() -> Self {
        profile()
            .map(|root| Self::load_at(&root.join("4dm/close.json")))
            .unwrap_or_default()
    }

    fn load_at(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|data| serde_json::from_str(&data).ok())
            .unwrap_or_default()
    }

    pub fn save(self) -> io::Result<()> {
        save_at(
            &profile()?.join("4dm/close.json"),
            &serde_json::to_string(&self)?,
        )
    }
}

pub fn save(addr: &str) -> io::Result<()> {
    if FIXED {
        return Ok(());
    }
    save_at(&profile()?.join("4dm/server.txt"), addr)
}

// The endpoint and signed-in user together identify the peer ID namespace.
// Only explicit preferences belong here. Temporary key holds and loopback never persist.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Voice {
    pub mic: bool,
    pub deaf: bool,
    pub peers: std::collections::BTreeMap<i64, u16>,
}
impl Voice {
    fn path(root: &Path, addr: &str, user: i64) -> PathBuf {
        use sha2::{Digest, Sha256};
        let server = Sha256::digest(addr.as_bytes());
        root.join(format!("4dm/voice/{server:x}/{user}.json"))
    }
    fn load_at(path: &Path) -> Self {
        let mut v: Self = fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        v.peers.retain(|&id, level| {
            *level = (*level).min(200);
            id > 0 && *level != 100
        });
        v
    }
    pub fn load(addr: &str, user: i64) -> Self {
        profile()
            .map(|root| Self::load_at(&Self::path(&root, addr, user)))
            .unwrap_or_default()
    }
    pub fn save(&self, addr: &str, user: i64) -> io::Result<()> {
        save_at(
            &Self::path(&profile()?, addr, user),
            &serde_json::to_string_pretty(self)?,
        )
    }
}

pub fn load_keys() -> crate::keys::Bindings {
    profile()
        .and_then(|root| read_setting(&root, "keys.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .filter(crate::keys::Bindings::valid)
        .unwrap_or_default()
}
pub fn save_keys(keys: &crate::keys::Bindings) -> io::Result<()> {
    save_at(
        &profile()?.join("4dm/keys.json"),
        &serde_json::to_string_pretty(keys)?,
    )
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct Sound {
    pub input: Option<String>,
    pub output: Option<String>,
    pub volumes: [u16; 3],
    pub effects: [bool; 3],
    pub quality: usize,
    pub noise_mode: fourdm_audio::NoiseMode,
    pub preset: u8,
    pub bypass: bool,
    pub pitch: i8,
    pub mix: u8,
    pub bitrate: usize,
}
impl Default for Sound {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            volumes: [100; 3],
            effects: [true; 3],
            quality: 1,
            noise_mode: fourdm_audio::NoiseMode::Smart,
            preset: 0,
            bypass: false,
            pitch: 0,
            mix: 100,
            bitrate: 1,
        }
    }
}
impl Sound {
    pub fn effect(&self) -> fourdm_audio::Effect {
        if self.bypass {
            return fourdm_audio::Effect::default();
        }
        fourdm_audio::Effect::new(self.preset, self.pitch, self.mix)
    }
    fn parse(contents: &str) -> Self {
        let mut sound: Self = serde_json::from_str(contents).unwrap_or_default();
        sound.volumes = sound.volumes.map(|v| v.min(200));
        if sound.preset > 5 {
            sound.preset = 0;
            sound.pitch = 0;
        }
        sound.pitch = sound.pitch.clamp(-12, 12);
        sound.mix = sound.mix.min(100);
        sound.quality = sound.quality.min(4);
        sound.bitrate = sound.bitrate.min(2);
        sound
    }
    pub fn load() -> Self {
        profile()
            .and_then(|p| read_setting(&p, "audio.json"))
            .map(|s| Self::parse(&s))
            .unwrap_or_default()
    }
    pub fn save(&self) -> io::Result<()> {
        save_at(
            &profile()?.join("4dm/audio.json"),
            &serde_json::to_string_pretty(self)?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_log_rotates_and_keeps_one_previous_file() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join("voice.log");
        let previous = dir.join("voice.previous.log");
        fs::write(&previous, "old").unwrap();
        fs::write(&path, vec![0; 128 * 1024]).unwrap();
        append_voice_log(dir, "relay ConnectionReset").unwrap();
        assert_eq!(fs::metadata(previous).unwrap().len(), 128 * 1024);
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .ends_with("relay ConnectionReset\n")
        );
    }

    #[test]
    fn call_preferences_are_scoped_and_bounded() {
        let root = tempfile::tempdir().unwrap();
        let path = |server, user| Voice::path(root.path(), server, user);
        let p = path("tls://one:47830", 2);
        assert_eq!(Voice::load_at(&p), Voice::default());
        save_at(
            &p,
            r#"{"mic":true,"deaf":true,"peers":{"7":0,"8":230,"9":100,"-2":1}}"#,
        )
        .unwrap();
        let v = Voice::load_at(&p);
        assert!(v.mic && v.deaf);
        assert_eq!(v.peers, [(7, 0), (8, 200)].into());
        assert_eq!(Voice::load_at(&path("two:47830", 2)), Voice::default());
        assert_eq!(
            Voice::load_at(&path("tls://one:47830", 3)),
            Voice::default()
        );
        save_at(&p, "broken").unwrap();
        assert_eq!(Voice::load_at(&p), Voice::default());
    }

    #[test]
    fn close_action_defaults_to_asking_and_can_be_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("close.json");
        assert_eq!(CloseAction::load_at(&path), CloseAction::Ask);
        for action in [CloseAction::Tray, CloseAction::Exit, CloseAction::Ask] {
            save_at(&path, &serde_json::to_string(&action).unwrap()).unwrap();
            assert_eq!(CloseAction::load_at(&path), action);
        }
        save_at(&path, r#""unknown""#).unwrap();
        assert_eq!(CloseAction::load_at(&path), CloseAction::Ask);
    }

    #[test]
    fn legacy_preferences_are_read_per_file_without_overwriting_them() {
        let root = env::temp_dir().join(format!("4dm-{}", uuid::Uuid::new_v4()));
        let old = root.join("EchoRoom/server.txt");
        save_at(&old, "old:123").unwrap();
        save_at(&root.join("EchoRoom/audio.json"), "{}").unwrap();
        assert_eq!(read_setting(&root, "server.txt").unwrap(), "old:123");
        save_at(&root.join("4dm/server.txt"), "new:456").unwrap();
        assert_eq!(read_setting(&root, "server.txt").unwrap(), "new:456");
        assert_eq!(read_setting(&root, "audio.json").unwrap(), "{}");
        assert_eq!(fs::read_to_string(old).unwrap(), "old:123");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn sound_preferences_preserve_unicode_and_bound_values() {
        let mut sound = Sound::parse(r#"{"input":"耳机","volumes":[0,155,450],"quality":999}"#);
        assert_eq!(sound.volumes, [0, 155, 200]);
        assert_eq!(sound.quality, 4);
        assert_eq!(sound.noise_mode, fourdm_audio::NoiseMode::Smart);
        assert!(!sound.effect().active());
        sound.preset = 3;
        sound.pitch = -6;
        sound.mix = 73;
        assert!(sound.effect().active());
        sound.bypass = true;
        assert!(!sound.effect().active());
        assert_eq!(Sound::parse(r#"{"bitrate":44}"#).bitrate, 2);
        assert_eq!(sound.input.as_deref(), Some("耳机"));
        sound.effects[0] = false;
        assert_eq!(Sound::parse(&serde_json::to_string(&sound).unwrap()), sound);
        assert_eq!(Sound::parse("bad data"), Sound::default());
    }
    #[test]
    fn old_audio_settings_use_smart_without_enabling_disabled_effects() {
        use fourdm_audio::NoiseMode;
        let mut prefs = Sound::parse(r#"{"ai":false,"effects":[false,true,false],"input":"USB"}"#);
        assert_eq!(prefs.noise_mode, NoiseMode::Smart);
        assert_eq!(prefs.effects, [false, true, false]);
        assert_eq!(prefs.input.as_deref(), Some("USB"));
        for mode in [NoiseMode::Light, NoiseMode::Smart, NoiseMode::Strong] {
            prefs.noise_mode = mode;
            assert_eq!(Sound::parse(&serde_json::to_string(&prefs).unwrap()), prefs);
        }
    }
    #[test]
    fn connection_uses_the_fixed_server_only_in_dedicated_builds() {
        let input = " 127.0.0.1:47830 ";
        if FIXED {
            assert_eq!(load(), (PRESET.into(), false));
            assert_eq!(connection_address(input), PRESET);
        } else {
            assert_eq!(connection_address(input), input.trim());
        }
    }
    #[test]
    fn first_run_requires_confirmation_and_saved_address_wins() {
        assert_eq!(choose(None, ""), ("".into(), false));
        assert_eq!(
            choose(None, " chat.local:47830 "),
            ("chat.local:47830".into(), false)
        );
        let path = env::temp_dir().join(format!("4dm-{}.txt", uuid::Uuid::new_v4()));
        save_at(&path, "old:47830").unwrap();
        save_at(&path, "new:47830").unwrap();
        assert_eq!(
            choose(fs::read_to_string(&path).ok(), "default:1234"),
            ("new:47830".into(), true)
        );
        fs::remove_file(path).unwrap();
    }
}
