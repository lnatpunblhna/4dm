//! Optional screen sharing component. No executable search on PATH, and no
//! server-provided URLs, archive members or checksums.
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const URLS: [&str; 2] = [
    "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z",
    "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.7z",
];
const ARCHIVE_SIZE: usize = 36_671_021;
const ARCHIVE_SHA: &str = "835b9a733445ba7a56a37a26cf7bde84e2f3ce7da2a8ec984276bb2abb1b922c";
const EXE_SHA: &str = "ed8f66cb877087a96f5bbb40a2944f0e764f2ad8870d5cb647360d912e62bc07";
const MEMBER: &str = "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe";
type Result<T> = std::result::Result<T, String>;

// Keep a read-only handle without write/delete sharing for the process lifetime.
static VERIFIED: OnceLock<(PathBuf, File)> = OnceLock::new();

fn destination() -> Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("4dm/components/ffmpeg-9.1/ffmpeg.exe"))
        .ok_or_else(|| "无法定位本地应用目录".into())
}

fn verify(path: &Path, digest: &str) -> Result<File> {
    let mut file = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| "无法读取屏幕共享组件")?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(|_| "无法校验组件")?;
    if format!("{:x}", hash.finalize()) != digest {
        return Err("FFmpeg 校验失败，请重试下载".into());
    }
    Ok(file)
}

fn activate(path: PathBuf) -> Result<()> {
    let file = verify(&path, EXE_SHA)?;
    let _ = VERIFIED.set((path, file));
    Ok(())
}

pub fn init() {
    fourdm_screen::set_binary_resolver(|| VERIFIED.get().map(|(p, _)| p.clone()));
    if let Ok(path) = destination()
        && path.is_file()
    {
        let _ = activate(path);
    }
}

pub fn ready() -> bool {
    VERIFIED.get().is_some()
}

#[derive(Default)]
pub struct Download {
    pub progress: Option<std::sync::Arc<AtomicUsize>>,
    pub error: Option<String>,
}

impl Download {
    pub fn label(&self) -> String {
        match &self.progress {
            Some(p) => match p.load(Ordering::Relaxed) {
                100 => "正在校验并安装…".into(),
                n => format!("正在下载  {n}%"),
            },
            None if self.error.is_some() => "重新下载".into(),
            None => "下载并安装 FFmpeg  ·  35 MB".into(),
        }
    }
}

fn fetch(client: &Client, url: &str, path: &Path, progress: &AtomicUsize) -> Result<()> {
    progress.store(0, Ordering::Relaxed);
    let mut response = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| "无法连接下载站，请检查网络后重试")?;
    let mut file = File::create(path).map_err(|_| "无法创建临时文件")?;
    let mut buf = [0u8; 65536];
    let mut size = 0;
    loop {
        let n = response.read(&mut buf).map_err(|_| "下载中断，请重试")?;
        if n == 0 {
            break;
        }
        size += n;
        if size > ARCHIVE_SIZE {
            return Err("FFmpeg 压缩包大小异常".into());
        }
        file.write_all(&buf[..n])
            .map_err(|_| "无法写入下载文件，请检查磁盘空间")?;
        progress.store(size * 100 / ARCHIVE_SIZE, Ordering::Relaxed);
    }
    if size != ARCHIVE_SIZE {
        return Err("下载不完整，请重试".into());
    }
    Ok(())
}

fn unpack(archive: &Path, dest: &Path) -> Result<()> {
    let _archive = verify(archive, ARCHIVE_SHA)?;
    let root = dest.parent().ok_or("无效的组件路径")?;
    let stage = tempfile::tempdir_in(root).map_err(|_| "无法创建解压目录")?;
    let tar = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or("未找到 Windows 系统目录")?
        .join("System32/tar.exe");
    let status = Command::new(tar)
        .creation_flags(0x0800_0000)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(stage.path())
        .args(["--strip-components", "2", MEMBER])
        .status()
        .map_err(|_| "无法启动 Windows tar 解压组件")?;
    if !status.success() {
        return Err("无法解压 FFmpeg，请更新 Windows 的 tar 工具后重试".into());
    }
    let exe = stage.path().join("ffmpeg.exe");
    verify(&exe, EXE_SHA)?;
    fs::rename(&exe, dest).map_err(|_| "安装失败，请检查磁盘空间、目录权限或文件占用".to_string())
}

fn install_at(dest: &Path, progress: &AtomicUsize) -> Result<()> {
    let root = dest.parent().ok_or("无效的组件路径")?;
    fs::create_dir_all(root).map_err(|_| "无法创建屏幕共享组件目录")?;
    let tmp = tempfile::tempdir_in(root).map_err(|_| "无法创建下载目录")?;
    let archive = tmp.path().join("ffmpeg.7z");
    let client = Client::builder()
        .user_agent("4dm-screen-component")
        .https_only(true)
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| "无法初始化下载")?;
    let mut last = String::new();
    for url in URLS {
        match fetch(&client, url, &archive, progress) {
            Ok(()) => {
                if verify(&archive, ARCHIVE_SHA).is_ok() {
                    return unpack(&archive, dest);
                }
                last = "下载文件校验失败".into();
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

pub fn install(progress: &AtomicUsize) -> Result<()> {
    if ready() {
        return Ok(());
    }
    let dest = destination()?;
    if activate(dest.clone()).is_err() {
        install_at(&dest, progress)?;
        activate(dest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bad_download_never_replaces_existing_component() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bad.7z");
        let dest = dir.path().join("ffmpeg.exe");
        fs::write(&archive, b"invalid").unwrap();
        fs::write(&dest, b"keep").unwrap();
        assert!(unpack(&archive, &dest).is_err());
        assert_eq!(fs::read(dest).unwrap(), b"keep");
    }
    #[test]
    #[ignore = "downloads the pinned FFmpeg build"]
    fn download_and_install() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ffmpeg.exe");
        let progress = AtomicUsize::new(0);
        install_at(&dest, &progress).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 100);
        let _held = verify(&dest, EXE_SHA).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(
            Command::new(dest)
                .args(["-h", "decoder=h264"])
                .output()
                .unwrap()
                .stdout
                .starts_with(b"Decoder h264 ")
        );
    }
}
