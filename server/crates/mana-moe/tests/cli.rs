use reqwest::Url;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn location() -> PathBuf {
    std::env::temp_dir().join(format!("mana-cli-{}", getrandom::u64().unwrap()))
}
fn cli(dir: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mana-moe"));
    cmd.arg("--data-dir").arg(dir);
    cmd
}

#[test]
fn pair_initializes_once_and_requires_opt_in() {
    let dir = location();
    let output = cli(&dir).arg("pair").output().unwrap();
    assert!(output.status.success());
    let path = dir.join("config.json");
    let mut config = mana_core::read_json(&path).unwrap();
    assert_eq!(config["server"]["host"], "0.0.0.0");
    assert_eq!(config["server"]["port"], 18745);
    let token = config["server"]["token"].as_str().unwrap();
    assert_eq!(token.len(), 43);
    assert!(
        token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    );
    let masked = String::from_utf8(output.stdout).unwrap();
    assert!(!masked.contains(token) && !masked.contains("manamoe://"));
    config["server"] = json!({"host":"127.0.0.1","token":"special+&=token","port":18746});
    config["relay"] = json!({"enabled":true,"url":"https://example.invalid/relay"});
    mana_core::atomic_json(&path, &config).unwrap();
    let output = cli(&dir).args(["pair", "--show-token"]).output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let uri = Url::parse(
        text.lines()
            .find(|s| s.starts_with("manamoe://pair?"))
            .unwrap(),
    )
    .unwrap();
    let params = uri
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(params["v"], "1");
    assert_eq!(params["token"], "special+&=token");
    assert_eq!(params["lan"], "http://127.0.0.1:18746");
    assert_eq!(params["remote"], "https://example.invalid/relay");
    assert!(!params["name"].is_empty());
    assert_eq!(mana_core::read_json(&path).unwrap(), config);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn statusline_preserves_inherited_streams() {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let dir = location();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("payload.json");
    // Load the debug image before measuring the three hook invocations.
    assert!(
        cli(&dir)
            .arg("--version")
            .output()
            .unwrap()
            .status
            .success()
    );
    let payload = br#"{"product":"antigravity","quota":{"gemini-5h":{"remaining_fraction":0.78}}}"#;
    fs::write(&path, payload).unwrap();
    for (flags, file) in [(0, false), (CREATE_NO_WINDOW, false), (0, true)] {
        let stdin = if file {
            Stdio::from(fs::File::open(&path).unwrap())
        } else {
            Stdio::piped()
        };
        let start = Instant::now();
        let mut child = cli(&dir)
            .arg("statusline")
            .creation_flags(flags)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(mut input) = child.stdin.take() {
            input.write_all(payload).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(1500),
            "{flags} file={file}: {elapsed:?}"
        );
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            "Mana: gemini-5h 78%"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn setup_command_runs_through_agy_cmd() {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let dir = location().join("Mana & Data");
    let preview = cli(&dir).arg("setup-agy").output().unwrap();
    assert!(preview.status.success());
    let patch: Value = serde_json::from_slice(&preview.stdout).unwrap();
    let command = patch["statusLine"]["command"].as_str().unwrap();
    let mut child = Command::new("cmd.exe")
        .raw_arg(format!(r#"/s /c "{command}""#))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"product":"antigravity"}"#)
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "Mana: quota unavailable"
    );
}

#[tokio::test]
async fn statusline_filters_and_posts_only_to_loopback() {
    use axum::{Json, Router, http::HeaderMap, routing::post};
    let dir = location();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    mana_core::atomic_json(
        &dir.join("config.json"),
        &json!({"server":{"host":"example.invalid","token":"synthetic","port":port}}),
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let router = Router::new().route(
        "/api/v1/antigravity/ingest",
        post(move |h: HeaderMap, Json(body): Json<Value>| async move {
            tx.send((h, body)).await.unwrap();
            tokio::time::sleep(Duration::from_secs(3)).await;
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut child = cli(&dir)
        .arg("statusline")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(br#"{"product":"antigravity","transcript_path":"private","quota":{"gemini-5h":{"remaining_fraction":0.78,"email":"private"}}}"#).unwrap();
    let (h, body) = tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h["authorization"], "Bearer synthetic");
    assert_eq!(
        body,
        json!({"product":"antigravity","quota":{"gemini-5h":{"remaining_fraction":0.78}}})
    );
    let start = Instant::now();
    let out = child.wait_with_output().unwrap();
    assert!(start.elapsed() < Duration::from_millis(1800));
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "Mana: gemini-5h 78%"
    );
    server.abort();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn statusline_invalid_input_and_blocked_stdin_exit_successfully() {
    let dir = location();
    let mut child = cli(&dir)
        .arg("statusline")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"not json").unwrap();
    assert!(child.wait().unwrap().success());
    let mut child = cli(&dir)
        .arg("statusline")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let _open = child.stdin.take().unwrap();
    let start = Instant::now();
    loop {
        if let Some(result) = child.try_wait().unwrap() {
            assert!(result.success());
            break;
        }
        if start.elapsed() > Duration::from_secs(7) {
            let _ = child.kill();
            panic!("watchdog failed");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!dir.exists());
}

#[test]
fn setup_agy_migrates_or_requires_explicit_replacement() {
    let dir = location();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.json");
    let apply = |extra: &[&str]| {
        cli(&dir)
            .args(["setup-agy", "--apply", "--settings-path"])
            .arg(&path)
            .args(extra)
            .output()
            .unwrap()
    };
    for (index, old) in [
        r"C:\legacy\mana_statusline.cmd",
        r#""C:\old bridge\mana_statusline.py" --arg"#,
        r"other.exe C:\legacy\mana_statusline.cmd",
        r#""C:\old\mana-moe.exe" statusline"#,
        r"C:\old\mana-moe.exe statusline",
        r#"@"C:\old path\mana-moe.exe" statusline"#,
        r#"python.exe -IS -c "import subprocess as s,sys;p=s.run([r'C:\old path\MANA-MOE.EXE','statusline'],input=sys.stdin.buffer.read(),stdout=s.PIPE,creationflags=s.CREATE_NO_WINDOW);sys.stdout.buffer.write(p.stdout);sys.exit(p.returncode)""#,
    ]
    .iter()
    .enumerate()
    {
        let hook = json!({"type":"command","command":old,"stack_with_default":true});
        let raw = format!("\u{feff}{{ \"keep\": 42, \"statusLine\": {hook} }}\r\n");
        fs::write(&path, &raw).unwrap();
        let mut output = apply(&[]);
        if index == 2 {
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("--replace"));
            assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
            output = apply(&["--replace"]);
        }
        assert!(output.status.success(), "{output:?}");
        let report = String::from_utf8(output.stderr).unwrap();
        assert!(report.contains(old));
        let backup = report
            .lines()
            .find_map(|line| line.strip_prefix("Backup: "))
            .unwrap();
        assert!(backup.starts_with(&format!("{}.mana-moe-backup-", path.display())));
        assert_eq!(fs::read(backup).unwrap(), raw.as_bytes());
        let saved = mana_core::read_json(&path).unwrap();
        assert_eq!(saved["keep"], 42);
        assert_eq!(
            saved["statusLine"],
            serde_json::from_slice::<Value>(&output.stdout).unwrap()["statusLine"]
        );
        let again = apply(&[]);
        assert!(again.status.success() && again.stderr.is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), index + 2);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clap_output_reaches_redirected_streams() {
    let run = |arg: &str| {
        Command::new(env!("CARGO_BIN_EXE_mana-moe"))
            .arg(arg)
            .output()
            .unwrap()
    };
    let version = run("--version");
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        concat!("mana-moe ", env!("CARGO_PKG_VERSION"))
    );
    let help = run("--help");
    assert!(help.status.success() && String::from_utf8_lossy(&help.stdout).contains("Usage:"));
    let invalid = run("--invalid-flag");
    assert!(
        !invalid.status.success() && String::from_utf8_lossy(&invalid.stderr).contains("error:")
    );
}
