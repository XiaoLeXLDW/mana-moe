use serde_json::Value;
use std::{fs, io, path::Path};

pub fn read_json(path: &Path) -> io::Result<Value> {
    let data = fs::read(path)?;
    Ok(serde_json::from_slice(
        data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data),
    )?)
}

pub fn atomic_json(path: &Path, value: &Value) -> io::Result<()> {
    publish(path, value, true)
}

/// Publish a complete first-run config without overwriting another process's token.
pub fn create_json(path: &Path, value: &Value) -> io::Result<()> {
    publish(path, value, false)
}

fn publish(path: &Path, value: &Value, replace: bool) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let nonce = getrandom::u64().map_err(|_| io::Error::other("random source unavailable"))?;
    let temp = dir.join(format!(".mana-{nonce:x}.tmp"));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        std::io::Write::write_all(&mut file, &serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
        drop(file);
        if replace {
            fs::rename(&temp, path)
        } else {
            fs::hard_link(&temp, path)
        }
    })();
    if !replace || result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[test]
fn create_preserves_existing_and_replace_publishes() {
    let path = std::env::temp_dir().join(format!("mana-{}.json", getrandom::u64().unwrap()));
    create_json(&path, &Value::from(1)).unwrap();
    assert_eq!(
        create_json(&path, &Value::from(2)).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(read_json(&path).unwrap(), 1);
    atomic_json(&path, &Value::from(3)).unwrap();
    assert_eq!(read_json(&path).unwrap(), 3);
    fs::remove_file(path).unwrap();
}
