use std::{
    env, io,
    net::TcpListener,
    path::{Path, PathBuf},
};

fn default_database(dir: &Path) -> io::Result<PathBuf> {
    let current = dir.join("4dm.sqlite3");
    let legacy = dir.join("echo.sqlite3");
    if !current.try_exists()? && legacy.try_exists()? {
        Ok(legacy)
    } else {
        Ok(current)
    }
}

fn main() -> io::Result<()> {
    let mut addr = None;
    let mut db = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!(
                    "4dm-server [IP:PORT] [--db FILE]  (default 127.0.0.1:47830, 4dm.sqlite3)"
                );
                return Ok(());
            }
            "--db" => {
                db = Some(PathBuf::from(args.next().ok_or(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--db requires a database path",
                ))?))
            }
            _ if !arg.starts_with('-') && addr.is_none() => addr = Some(arg),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Unknown option: {arg}"),
                ));
            }
        }
    }
    let listener = TcpListener::bind(addr.as_deref().unwrap_or("127.0.0.1:47830"))?;
    let db = match db {
        Some(path) => path,
        None => default_database(Path::new(""))?,
    };
    let server = fourdm_server::Server::open(&db)?;
    println!(
        "4dm Server listening on {}. Database {}. Plain TCP, trusted networks only. Ctrl+C to stop.",
        listener.local_addr()?,
        db.display()
    );
    server.run(listener)
}

#[test]
fn prefer_current_database_and_reuse_existing_legacy_data() {
    let dir = env::temp_dir().join(format!("4dm-{}", uuid::Uuid::new_v4()));
    let current = dir.join("4dm.sqlite3");
    let legacy = dir.join("echo.sqlite3");
    std::fs::create_dir(&dir).unwrap();
    assert_eq!(default_database(&dir).unwrap(), current);
    std::fs::write(&legacy, []).unwrap();
    assert_eq!(default_database(&dir).unwrap(), legacy);
    std::fs::write(&current, []).unwrap();
    assert_eq!(default_database(&dir).unwrap(), current);
    std::fs::remove_dir_all(dir).unwrap();
}
