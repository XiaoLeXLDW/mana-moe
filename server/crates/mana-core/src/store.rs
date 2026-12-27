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

pub use create_json as create_once_json;

/// Serialize a read-modify-write operation with other cooperating writers.
/// Lock a stable sibling: replacing the JSON changes its file identity. Leave
/// the sibling in place so waiters and new arrivals always lock the same file.
/// The ordinary JSON helpers do not re-lock and can be called inside `operation`.
pub fn with_file_lock<T>(path: &Path, operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options.open(path.with_added_extension("lock"))?;
    lock.lock()?;
    operation()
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

#[test]
fn locked_updates_serialize_across_processes() {
    use std::{env, process::Command};
    const TEST_NAME: &str = "store::locked_updates_serialize_across_processes";
    const CHILD: &str = "MANA_CORE_LOCK_TEST_NONCE";
    let path = |nonce: u64| env::temp_dir().join(format!("mana-{nonce}.json"));
    if let Ok(nonce) = env::var(CHILD) {
        let path = path(nonce.parse().unwrap());
        for _ in 0..5 {
            with_file_lock(&path, || {
                let n = read_json(&path)?.as_u64().unwrap();
                std::thread::sleep(std::time::Duration::from_millis(5));
                atomic_json(&path, &Value::from(n + 1))
            })
            .unwrap();
        }
        return;
    }
    let nonce = getrandom::u64().unwrap();
    let path = path(nonce);
    create_once_json(&path, &Value::from(0)).unwrap();
    let children: Vec<_> = (0..3)
        .map(|_| {
            Command::new(env::current_exe().unwrap())
                .args(["--exact", TEST_NAME])
                .env(CHILD, nonce.to_string())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(read_json(&path).unwrap(), 15);
    fs::remove_file(&path).unwrap();
    fs::remove_file(path.with_added_extension("lock")).unwrap();
}
