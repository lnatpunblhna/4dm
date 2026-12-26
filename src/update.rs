//! Update source is fixed at build time. A chat server cannot supply a URL,
//! version, CA, installer path or command line.
use reqwest::{StatusCode, blocking::Client, redirect::Policy};
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const WEBSITE: &str = "https://lnatpunblhna.github.io/4dm";
const FROM_SITE: bool = cfg!(windows) && crate::settings::FIXED;

pub fn source() -> &'static str {
    if FROM_SITE { "4dm 官网" } else { "GitHub" }
}

fn manifest_url(site: bool) -> String {
    if site {
        format!("{WEBSITE}/updates/latest.json")
    } else {
        "https://api.github.com/repos/lnatpunblhna/4dm/releases/latest".into()
    }
}

fn installer_url(site: bool, version: &Version) -> String {
    // Never take an installer URL from the manifest or a chat server.
    let base = if site {
        format!("{WEBSITE}/downloads")
    } else {
        "https://github.com/lnatpunblhna/4dm/releases/download".into()
    };
    format!("{base}/v{version}/{SETUP}")
}
#[cfg(target_os = "macos")]
const SETUP: &str = if cfg!(target_arch = "aarch64") {
    "4dm-macOS-arm64.dmg"
} else {
    "4dm-macOS-x64.dmg"
};
#[cfg(windows)]
const SETUP: &str = match crate::settings::FIXED_SETUP {
    Some(name) => name,
    None => "4dm-Setup-x64.exe",
};
const MAX_SIZE: u64 = 256 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    size: u64,
    digest: String,
}
impl Release {
    fn parse(data: &Value, current: &Version) -> Result<Option<Self>> {
        if data["draft"] != false || data["prerelease"] != false {
            return Err("不是正式发行版".into());
        }
        let tag = data["tag_name"]
            .as_str()
            .and_then(|t| t.strip_prefix('v'))
            .ok_or("缺少版本号")?;
        let version = Version::parse(tag).map_err(|_| "无效版本号")?;
        if !version.pre.is_empty() || !version.build.is_empty() || &version <= current {
            return Ok(None);
        }
        let asset = data["assets"]
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|i| i["name"] == SETUP && i["state"] == "uploaded")
            })
            .ok_or("新版尚未上传当前平台的安装包")?;
        let size = asset["size"]
            .as_u64()
            .filter(|n| (1..=MAX_SIZE).contains(n))
            .ok_or("安装包大小异常")?;
        let digest = asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|d| d.len() == 64 && d.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or("缺少有效 SHA-256 校验值")?
            .to_ascii_lowercase();
        Ok(Some(Self {
            version,
            size,
            digest,
        }))
    }
    fn verify(&self, mut input: impl Read, mut output: impl Write) -> Result<()> {
        let mut buf = [0u8; 65536];
        let mut count = 0;
        let mut hash = Sha256::new();
        loop {
            let n = input.read(&mut buf).map_err(|_| "读取安装包失败")?;
            if n == 0 {
                break;
            }
            count += n as u64;
            if count > self.size {
                return Err("安装包超出声明大小".into());
            }
            hash.update(&buf[..n]);
            output.write_all(&buf[..n]).map_err(|_| "写入安装包失败")?;
        }
        if count != self.size || format!("{:x}", hash.finalize()) != self.digest {
            return Err("安装包校验失败，已停止更新".into());
        }
        Ok(())
    }
}
fn client() -> Result<Client> {
    Client::builder()
        .user_agent(concat!("4dm/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .redirect(Policy::custom(|attempt| {
            if !FROM_SITE
                && attempt.previous().len() < 5
                && matches!(
                    attempt.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
                && attempt.url().scheme() == "https"
            {
                attempt.follow()
            } else {
                attempt.error("unsupported redirect")
            }
        }))
        .build()
        .map_err(|_| "无法初始化更新连接".into())
}
fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
}
pub fn check() -> Result<Option<Release>> {
    let response = client()?
        .get(manifest_url(FROM_SITE))
        .timeout(Duration::from_secs(18))
        .send()
        .map_err(|_| format!("无法连接 {}，请稍后重试", source()))?;
    if !FROM_SITE && response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("更新检查失败 · {}", response.status()));
    }
    let data = serde_json::from_reader(response.take(1024 * 1024)).map_err(|_| "发行信息无效")?;
    Release::parse(&data, &current())
}
fn local() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    return env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Caches"))
        .ok_or_else(|| "无法定位用户目录".into());
    #[cfg(windows)]
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| "无法定位用户目录".into())
}
pub fn installed() -> bool {
    env::current_exe()
        .is_ok_and(|exe| exe.ends_with("4dm.exe") && exe.with_file_name("Uninstall.exe").is_file())
}
fn directory() -> Result<PathBuf> {
    Ok(local()?.join("4dm/updates"))
}
fn path(release: &Release) -> Result<PathBuf> {
    Ok(directory()?.join(format!("{}-{SETUP}", release.version)))
}
fn verified(release: &Release, file: &Path) -> bool {
    fs::File::open(file).is_ok_and(|input| release.verify(input, std::io::sink()).is_ok())
}
pub fn download(release: &Release) -> Result<()> {
    let dest = path(release)?;
    if verified(release, &dest) {
        return Ok(());
    }
    let response = client()?
        .get(installer_url(FROM_SITE, &release.version))
        .timeout(Duration::from_secs(300))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| "下载安装包失败，请重试")?;
    fs::create_dir_all(directory()?).map_err(|_| "创建更新目录失败")?;
    let mut tmp = tempfile::NamedTempFile::new_in(directory()?).map_err(|_| "创建临时文件失败")?;
    release.verify(response, &mut tmp)?;
    tmp.persist(dest).map_err(|_| "保存安装包失败")?;
    Ok(())
}
pub fn launch(release: &Release) -> Result<()> {
    let file = path(release)?;
    if !verified(release, &file) {
        return Err("安装包已变化，请重新检查更新".into());
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut open = std::process::Command::new("/usr/bin/open");
        open.arg(&file);
        open
    };
    #[cfg(windows)]
    let mut cmd = std::process::Command::new(&file);
    cmd.current_dir(directory()?);
    #[cfg(windows)]
    if installed() {
        use std::os::windows::process::CommandExt;
        let exe = env::current_exe().map_err(|_| "无法定位安装目录")?;
        let dir = exe.parent().ok_or("无法定位安装目录")?;
        // NSIS requires /D= last, without quotes even for paths containing spaces.
        cmd.args(["/S", "/UPDATE"])
            .raw_arg("/D=".to_owned() + &dir.to_string_lossy());
    }
    cmd.spawn().map_err(|_| "启动安装程序失败")?;
    Ok(())
}
pub fn cleanup() {
    if let Ok(dir) = directory() {
        let _ = fs::remove_file(dir.join(format!("{}-{SETUP}", current())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn fixed_updates_stay_on_the_website() {
        let version = Version::new(1, 0, 6);
        assert_eq!(manifest_url(true), format!("{WEBSITE}/updates/latest.json"));
        assert_eq!(
            installer_url(true, &version),
            format!("{WEBSITE}/downloads/v1.0.6/{SETUP}")
        );
        assert!(manifest_url(false).starts_with("https://api.github.com/"));
        assert!(installer_url(false, &version).starts_with("https://github.com/"));
        #[cfg(windows)]
        assert_eq!(FROM_SITE, crate::settings::FIXED_SETUP.is_some());
    }
    fn sample() -> Value {
        json!({"tag_name":"v0.9.0","draft":false,"prerelease":false,"assets":[
            {"name":SETUP,"state":"uploaded","size":3,"digest":format!("sha256:{:x}",Sha256::digest(b"abc"))}
        ]})
    }
    #[test]
    fn require_new_stable_tag_and_digest() {
        let version = Version::new(0, 8, 0);
        let mut r = sample();
        assert!(
            Release::parse(&r, &Version::new(0, 9, 0))
                .unwrap()
                .is_none()
        );
        for tag in ["v0.7.9", "v0.9.0-rc.1", "v1.0.0+custom"] {
            r["tag_name"] = json!(tag);
            assert!(Release::parse(&r, &version).unwrap().is_none());
        }
        for (key, value) in [
            ("size", json!(MAX_SIZE + 1)),
            ("digest", json!(null)),
            ("name", json!("other.exe")),
        ] {
            let mut r = sample();
            r["assets"][0][key] = value;
            assert!(Release::parse(&r, &version).is_err());
        }
    }
    #[test]
    fn checks_size_and_digest_before_install() {
        let r = Release::parse(&sample(), &Version::new(0, 8, 0))
            .unwrap()
            .unwrap();
        for bytes in [b"abd".as_slice(), b"ab", b"abcd"] {
            assert!(r.verify(bytes, std::io::sink()).is_err());
        }
        let mut file = tempfile::NamedTempFile::new().unwrap();
        r.verify(b"abc".as_slice(), &mut file).unwrap();
        assert!(verified(&r, file.path()));
        file.write_all(b"x").unwrap();
        assert!(!verified(&r, file.path()));
    }
}
