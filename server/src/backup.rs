//! Make a consistent SQLite snapshot without starting a second chat server.
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use std::{io, path::Path};

pub fn create(source: &Path, destination: &Path) -> io::Result<()> {
    // Don't pair the snapshot with an old journal when restoring it.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = destination.as_os_str().to_owned();
        name.push(suffix);
        if Path::new(&name).try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Choose a new backup filename",
            ));
        }
    }
    let parent = destination.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let file = tempfile::NamedTempFile::new_in(parent)?;
    snapshot(source, file.path()).map_err(io::Error::other)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(())
}

fn snapshot(
    source: &Path,
    destination: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let db = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut copy = Connection::open_with_flags(destination, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    if !matches!(Backup::new(&db, &mut copy)?.step(-1)?, StepResult::Done) {
        return Err("Database busy. Retry the backup later.".into());
    }
    // Never restore sessions that have since been logged out.
    copy.execute_batch("PRAGMA journal_mode=DELETE; DELETE FROM sessions;")?;
    copy.prepare("SELECT users.password_hash, messages.id FROM users, messages LIMIT 0")?;
    let status: String = copy.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if status != "ok" || copy.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(format!("Backup failed integrity or foreign key check ({status})").into());
    }
    Ok(())
}
