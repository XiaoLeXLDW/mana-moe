use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

static LOG: OnceLock<Mutex<PathBuf>> = OnceLock::new();

#[cfg(windows)]
pub fn init(dir: &Path) -> io::Result<()> {
    let folder = dir.join("logs");
    fs::create_dir_all(&folder)?;
    let _ = LOG.set(Mutex::new(folder));
    Ok(())
}

pub fn info(message: &'static str) {
    event("INFO", message);
}

pub fn warn(message: &'static str) {
    event("WARN", message);
}

pub fn error(message: &'static str) {
    event("ERROR", message);
}

// Only static messages: never serialize config, request URLs or upstream errors.
fn event(level: &'static str, message: &'static str) {
    if let Some(folder) = LOG.get().and_then(|f| f.lock().ok()) {
        let _ = append(&folder, level, message, 1024 * 1024);
    }
}

#[cfg(windows)]
pub fn clear(dir: &Path) -> io::Result<()> {
    let _guard = LOG
        .get()
        .map(|log| log.lock().unwrap_or_else(|e| e.into_inner()));
    let folder = dir.join("logs");
    fs::create_dir_all(&folder)?;
    for name in ["server.1.log", "server.2.log"] {
        match fs::remove_file(folder.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
    }
    fs::File::create(folder.join("server.log"))?;
    Ok(())
}

fn append(dir: &Path, level: &'static str, message: &'static str, limit: u64) -> io::Result<()> {
    let line = format!("{} {level} {message}\n", chrono::Utc::now().to_rfc3339());
    let path = dir.join("server.log");
    if path
        .metadata()
        .is_ok_and(|m| m.len() + line.len() as u64 > limit)
    {
        let previous = dir.join("server.1.log");
        if previous.exists() {
            fs::rename(&previous, dir.join("server.2.log"))?;
        }
        fs::rename(&path, previous)?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_rotation() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("mana-log-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        for _ in 0..8 {
            append(&dir, "WARN", "test", 55)?;
        }
        assert_eq!(fs::read_dir(&dir)?.count(), 3);
        assert!(fs::read_to_string(dir.join("server.log"))?.ends_with(" WARN test\n"));
        fs::remove_dir_all(dir)
    }
}
