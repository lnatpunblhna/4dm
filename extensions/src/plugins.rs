//! Local, declarative message plugins. Nothing from a room can run on the machine.
use rand::Rng;
use serde::Deserialize;
use std::{collections::BTreeMap, env, fs, path::Path};

const MAX_BYTES: usize = 2048;
const MAX_PLUGIN_BYTES: u64 = 32 * 1024;
const MAX_COMMANDS: usize = 64;
const BUILTINS: &[(&str, &str)] = &[
    ("roll", "/roll 20   掷骰子，默认 6 面"),
    ("pick", "/pick A B   随机选一个"),
    ("ready", "/ready   发送准备就绪"),
    ("shrug", "/shrug 文字   附加摊手表情"),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    command: String,
    description: String,
    templates: Vec<String>,
    #[serde(default)]
    min_args: usize,
    #[serde(default)]
    disabled: bool,
}
#[derive(Default)]
pub struct Plugins {
    custom: BTreeMap<String, Manifest>,
}

impl Plugins {
    /// Load local user manifests. If validation fails, no partial plugin set is installed.
    pub fn load() -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        let base = std::path::PathBuf::from(env::var_os("HOME").ok_or("无法读取用户目录")?)
            .join("Library/Application Support");
        #[cfg(not(target_os = "macos"))]
        let base = env::var_os("APPDATA").ok_or("无法读取 APPDATA")?;
        let current = Path::new(&base).join("4dm/plugins");
        if current.try_exists().map_err(|e| e.to_string())? {
            Self::from_dir(&current)
        } else {
            Self::from_dir(&Path::new(&base).join("EchoRoom/plugins"))
        }
    }

    pub fn from_dir(dir: &Path) -> Result<Self, String> {
        let mut registry = Self::default();
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(registry),
            Err(e) => return Err(e.to_string()),
        };
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json")
                || !entry.file_type().map_err(|e| e.to_string())?.is_file()
            {
                continue;
            }
            let file = entry.file_name().to_string_lossy().to_string();
            if entry.metadata().map_err(|e| e.to_string())?.len() > MAX_PLUGIN_BYTES {
                return Err(format!("{file} 超出 32 KiB 插件限制"));
            }
            let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
            let m: Manifest = serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("{file} · {e}"))?;
            if m.disabled {
                continue;
            }
            registry.add(m).map_err(|e| format!("{file} · {e}"))?;
        }
        Ok(registry)
    }

    fn add(&mut self, manifest: Manifest) -> Result<(), String> {
        let name = &manifest.command;
        if name.is_empty()
            || name.len() > 32
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err("命令名需为 1 到 32 位小写字母、数字、短横线或下划线".into());
        }
        if BUILTINS.iter().any(|(n, _)| n == name) || self.custom.contains_key(name) {
            return Err(format!("命令 /{name} 已存在"));
        }
        if self.custom.len() >= MAX_COMMANDS {
            return Err("最多加载 64 个插件".into());
        }
        if manifest.description.trim().is_empty()
            || manifest.description.chars().count() > 64
            || manifest.description.contains(char::is_control)
        {
            return Err("请输入 1 到 64 字的单行说明".into());
        }
        if manifest.min_args > 9 || manifest.templates.is_empty() || manifest.templates.len() > 64 {
            return Err("min_args 范围为 0 到 9，templates 需要 1 到 64 条模板".into());
        }
        for template in &manifest.templates {
            if template.trim().is_empty()
                || template.len() > MAX_BYTES
                || template.contains(char::is_control)
            {
                return Err("模板需为 1 到 2048 字节的单行文本".into());
            }
            substitute(template, "")?;
        }
        self.custom.insert(name.clone(), manifest);
        Ok(())
    }

    pub fn help(&self) -> String {
        BUILTINS
            .iter()
            .map(|(_, hint)| hint.to_string())
            .chain(
                self.custom
                    .values()
                    .map(|m| format!("/{}   {}", m.command, m.description)),
            )
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn expand(&self, text: &str) -> Result<String, String> {
        let Some(body) = text.strip_prefix('/') else {
            return Ok(text.into());
        };
        if body.starts_with('/') {
            return Ok(body.into());
        }
        let (command, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        let args = rest.trim();
        let mut rng = rand::rng();
        let result = match command {
            "ready" => "准备就绪，随时可以开始！".into(),
            "roll" => {
                let sides = if args.is_empty() {
                    6
                } else {
                    args.parse::<u32>().unwrap_or(0)
                };
                if !(2..=1000000).contains(&sides) {
                    return Err("用法 /roll 20，支持 2 到 1000000 面".into());
                }
                format!("掷出 {} 点（{} 面骰）", rng.random_range(1..=sides), sides)
            }
            "pick" => {
                let items: Vec<_> = args.split_whitespace().collect();
                if items.len() < 2 {
                    return Err("用法 /pick 开黑 看电影，至少给两个选项".into());
                }
                format!("选中「{}」", items[rng.random_range(0..items.len())])
            }
            "shrug" => format!("{args} ¯\\_(ツ)_/¯").trim().into(),
            _ => {
                // Preserve unknown commands, including those handled by remote bots.
                let Some(m) = self.custom.get(command) else {
                    return Ok(text.into());
                };
                if args.split_whitespace().count() < m.min_args {
                    return Err(format!("/{command} 需要至少 {} 个参数", m.min_args));
                }
                substitute(&m.templates[rng.random_range(0..m.templates.len())], args)?
            }
        };
        if result.trim().is_empty() || result.len() > MAX_BYTES {
            return Err("命令结果为空或超过 2048 字节".into());
        }
        Ok(result)
    }
}

/// Expand once, never evaluating text inserted by the sender.
fn substitute(template: &str, args: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut input = template.chars();
    while let Some(c) = input.next() {
        match c {
            '{' => {
                let mut key = String::new();
                loop {
                    match input.next() {
                        Some('}') => break,
                        Some(t) => key.push(t),
                        None => return Err("模板中缺少右花括号".into()),
                    }
                }
                match key.as_str() {
                    "args" => out.push_str(args),
                    _ if key.len() == 1 && matches!(key.as_bytes()[0], b'1'..=b'9') => {
                        let index = (key.as_bytes()[0] - b'1') as usize;
                        out.push_str(args.split_whitespace().nth(index).unwrap_or_default());
                    }
                    _ => return Err(format!("未知模板变量 {{{key}}}")),
                }
            }
            '}' => return Err("模板中多余的右花括号".into()),
            _ => out.push(c),
        }
        if out.len() > MAX_BYTES {
            return Err("命令结果超过 2048 字节".into());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtin_and_passthrough() {
        let p = Plugins::default();
        for text in ["普通文字", "/ping", "hello /ready", "/unknown !"] {
            assert_eq!(p.expand(text).unwrap(), text);
        }
        assert_eq!(p.expand("//ready").unwrap(), "/ready");
        assert_ne!(p.expand("/ready").unwrap(), "/ready");
        assert!(p.expand("/pick 只有一个").is_err());
        assert!(p.expand("/roll 1").is_err());
        assert!(p.expand("/roll 20").unwrap().ends_with("20 面骰）"));
    }
    #[test]
    fn manifests_are_non_recursive_and_bounded() {
        let mut p = Plugins::default();
        let m = || serde_json::from_str::<Manifest>(include_str!("../examples/team.json")).unwrap();
        p.add(m()).unwrap();
        assert!(p.add(m()).is_err());
        assert!(p.help().contains("/team"));
        assert!(p.expand("/team").is_err());
        assert_eq!(
            p.expand("/team 3 {1}").unwrap(),
            "组队还差 3 人，一起玩 {1} 吗？"
        );
        assert!(p.expand(&format!("/team 1 {}", "a".repeat(2048))).is_err());
        assert!(substitute("{bad}", "").is_err());
    }
    #[test]
    fn file_install_disable_reject_unknown() {
        let dir = env::temp_dir().join(format!("4dm-plugins-{}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("local.json");
        fs::write(&file, include_str!("../examples/team.json")).unwrap();
        assert!(Plugins::from_dir(&dir).unwrap().help().contains("/team"));
        fs::write(
            &file,
            r#"{"command":"a","description":"协作","templates":["hello"],"disabled":true}"#,
        )
        .unwrap();
        assert!(Plugins::from_dir(&dir).unwrap().custom.is_empty());
        fs::write(
            &file,
            r#"{"command":"a","description":"协作","templates":["hello"],"script":"test"}"#,
        )
        .unwrap();
        assert!(Plugins::from_dir(&dir).is_err());
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
