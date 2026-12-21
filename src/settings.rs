//! Only a verified endpoint is persisted. A compiled default is just an editable suggestion.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const PRESET: &str = match option_env!("FOURDM_SERVER_ADDR") {
    Some(addr) => addr,
    None => match option_env!("ECHO_SERVER_ADDR") {
        Some(addr) => addr,
        None => "",
    },
};

fn profile() -> io::Result<PathBuf> {
    env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or(io::ErrorKind::NotFound.into())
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
pub fn save(addr: &str) -> io::Result<()> {
    save_at(&profile()?.join("4dm/server.txt"), addr)
}

// Never restore microphone or loopback capture on launch.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct Sound {
    pub input: Option<String>,
    pub output: Option<String>,
    pub volumes: [u16; 3],
    pub effects: [bool; 3],
    pub quality: usize,
    pub ai: bool,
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
            ai: true,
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
        assert!(sound.ai);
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
