//! Only a verified endpoint is persisted. A compiled default is just an editable suggestion.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const PRESET: &str = match option_env!("ECHO_SERVER_ADDR") {
    Some(addr) => addr,
    None => "",
};

fn location() -> io::Result<PathBuf> {
    let root = env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(root).join("EchoRoom").join("server.txt"))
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
        location().ok().and_then(|p| fs::read_to_string(p).ok()),
        PRESET,
    )
}
fn save_at(path: &Path, addr: &str) -> io::Result<()> {
    fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, addr)?;
    fs::rename(temp, path)
}
pub fn save(addr: &str) -> io::Result<()> {
    save_at(&location()?, addr)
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
}
impl Default for Sound {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            volumes: [100; 3],
            effects: [true; 3],
            quality: 1,
        }
    }
}
impl Sound {
    fn parse(contents: &str) -> Self {
        let mut sound: Self = serde_json::from_str(contents).unwrap_or_default();
        sound.volumes = sound.volumes.map(|v| v.min(200));
        sound.quality = sound.quality.min(2);
        sound
    }
    pub fn load() -> Self {
        location()
            .and_then(|p| fs::read_to_string(p.with_file_name("audio.json")))
            .map(|s| Self::parse(&s))
            .unwrap_or_default()
    }
    pub fn save(&self) -> io::Result<()> {
        save_at(
            &location()?.with_file_name("audio.json"),
            &serde_json::to_string_pretty(self)?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sound_preferences_preserve_unicode_and_bound_values() {
        let mut sound = Sound::parse(r#"{"input":"耳机","volumes":[0,155,450],"quality":999}"#);
        assert_eq!(sound.volumes, [0, 155, 200]);
        assert_eq!(sound.quality, 2);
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
        let path = env::temp_dir().join(format!("echo-{}.txt", uuid::Uuid::new_v4()));
        save_at(&path, "old:47830").unwrap();
        save_at(&path, "new:47830").unwrap();
        assert_eq!(
            choose(fs::read_to_string(&path).ok(), "default:1234"),
            ("new:47830".into(), true)
        );
        fs::remove_file(path).unwrap();
    }
}
