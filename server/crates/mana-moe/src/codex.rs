//! One short-lived session against the documented Codex stdio API.
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    time::timeout,
};

const MAX_LINE_BYTES: usize = 2 * 1024 * 1024;

#[cfg(windows)]
fn executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(not(windows))]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn which(name: &str) -> Option<PathBuf> {
    if Path::new(name).components().count() > 1 {
        return executable(Path::new(name)).then(|| PathBuf::from(name));
    }
    let path = env::var_os("PATH").filter(|s| !s.is_empty())?;
    let dirs = env::split_paths(&path).filter(|dir| !dir.as_os_str().is_empty());
    #[cfg(not(windows))]
    let names = [name.to_owned()];
    #[cfg(windows)]
    let names = {
        let extensions = env::var("PATHEXT")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC".into());
        let lower = name.to_ascii_lowercase();
        let suffixes: Vec<_> = extensions.split(';').filter(|s| !s.is_empty()).collect();
        if suffixes
            .iter()
            .any(|ext| lower.ends_with(&ext.to_ascii_lowercase()))
        {
            vec![name.to_owned()]
        } else {
            suffixes.iter().map(|ext| format!("{name}{ext}")).collect()
        }
    };
    for dir in dirs {
        for candidate in &names {
            let path = dir.join(candidate);
            if executable(&path) {
                return Some(path);
            }
        }
    }
    None
}

pub fn resolve_codex_executable(configured: &str) -> Option<PathBuf> {
    if !configured.is_empty()
        && let Some(path) = which(configured)
    {
        return Some(path);
    }
    if let Some(path) = which("codex.exe").or_else(|| which("codex")) {
        return Some(path);
    }
    let local = env::var_os("LOCALAPPDATA").filter(|dir| !dir.is_empty())?;
    let base = PathBuf::from(local)
        .join("OpenAI")
        .join("Codex")
        .join("bin");
    std::fs::read_dir(base)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("codex.exe"))
        .filter(|path| path.is_file())
        .max_by_key(|path| path.metadata().and_then(|m| m.modified()).ok())
}

#[cfg(windows)]
fn spawn_in_job(
    command: &mut Command,
) -> Result<(std::process::Child, std::os::windows::io::OwnedHandle)> {
    use std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    };
    use windows_sys::Win32::System::{
        JobObjects::*,
        Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
    };
    // SAFETY: the job owns the new handle. The kernel copies the limits
    // synchronously and child owns the process and thread handles throughout.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        ensure!(!raw.is_null(), "Codex job unavailable");
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        ensure!(
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32
            ) != 0,
            "Codex job setup failed"
        );
        // Even a .cmd launcher must join the job before it can spawn descendants.
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()
            .map_err(|_| anyhow!("Codex app-server unavailable"))?;
        if AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0 {
            let _ = child.kill();
            bail!("Codex job assignment failed");
        }
        ensure!(
            ResumeThread(child.main_thread_handle().as_raw_handle()) != u32::MAX,
            "Codex app-server resume failed"
        );
        Ok((child, job))
    }
}

pub async fn sample(config: &Value) -> Result<Value> {
    let configured = config["executable"].as_str().unwrap_or("codex");
    let exe =
        resolve_codex_executable(configured).ok_or_else(|| anyhow!("Codex CLI is unavailable"))?;
    let wait = config["timeout_seconds"]
        .as_f64()
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or(Duration::from_secs(15));
    // std::process resolves .cmd/.bat launchers through cmd.exe on Windows.
    let mut command = Command::new(exe);
    command
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Closing the job also terminates the launcher tree on cancellation or error.
    #[cfg(windows)]
    let (mut child, job) = spawn_in_job(&mut command)?;
    #[cfg(not(windows))]
    let mut child = tokio::process::Command::from(command)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| anyhow!("Codex app-server unavailable"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("Codex stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("Codex stdout unavailable"))?;
    #[cfg(windows)]
    let (stdin, stdout) = (
        tokio::process::ChildStdin::from_std(stdin)?,
        tokio::process::ChildStdout::from_std(stdout)?,
    );
    let result = session(stdin, BufReader::new(stdout), wait).await;
    #[cfg(windows)]
    drop(job);
    #[cfg(not(windows))]
    let _ = timeout(Duration::from_secs(2), child.kill()).await;
    result
}

async fn session(
    mut writer: impl AsyncWrite + Unpin,
    mut reader: impl AsyncBufRead + Unpin,
    wait: Duration,
) -> Result<Value> {
    let requests = [
        (
            "initialize",
            json!({"clientInfo":{"name":"mana-moe","version":env!("CARGO_PKG_VERSION")},"capabilities":{}}),
        ),
        ("account/read", json!({"refreshToken":false})),
        ("account/rateLimits/read", json!({})),
    ];
    for (i, (method, params)) in requests.into_iter().enumerate() {
        let id = i + 1;
        let result = timeout(wait, async {
            if id == 2 {
                writer
                    .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n")
                    .await?;
            }
            let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
            writer.write_all(format!("{request}\n").as_bytes()).await?;
            writer.flush().await?;
            let mut line = Vec::new();
            loop {
                line.clear();
                // Limit the read itself, including an unterminated stream.
                let n = (&mut reader)
                    .take((MAX_LINE_BYTES + 1) as u64)
                    .read_until(b'\n', &mut line)
                    .await?;
                ensure!(n != 0, "Codex app-server exited");
                ensure!(n <= MAX_LINE_BYTES, "Codex app-server line too long");
                let Ok(mut message) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                if message["id"] != id {
                    continue;
                }
                ensure!(
                    message.get("error").is_none(),
                    "Codex app-server request failed"
                );
                return Ok::<_, anyhow::Error>(
                    message
                        .get_mut("result")
                        .map(Value::take)
                        .unwrap_or_else(|| json!({})),
                );
            }
        })
        .await
        .map_err(|_| anyhow!("Codex app-server request timed out"))??;
        // Neither account/read nor initialize may leave this scope.
        if id == 3 {
            return Ok(result);
        }
    }
    bail!("Codex quota sample unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ignores_noise_and_discards_account() {
        let input = br#"noise
{"id":1,"result":{}}
{"method":"notification"}
{"id":2,"result":{"identity":"private"}}
{"id":3,"result":{"rateLimits":{}}}
"#;
        let mut output = Vec::new();
        let result = session(&mut output, &input[..], Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(result, json!({"rateLimits":{}}));
        let requests: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(requests[0]["method"], "initialize");
        assert_eq!(requests[1]["method"], "initialized");
        assert_eq!(requests[2]["method"], "account/read");
        assert_eq!(requests[2]["params"]["refreshToken"], false);
        assert_eq!(requests[3]["method"], "account/rateLimits/read");
    }

    #[tokio::test]
    async fn limits_each_line_even_without_a_newline() {
        let input = vec![b'x'; MAX_LINE_BYTES * 2];
        let mut reader = input.as_slice();
        let err = session(Vec::new(), &mut reader, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "Codex app-server line too long");
        assert_eq!(reader.len(), MAX_LINE_BYTES - 1);

        let mut input = vec![b' '; MAX_LINE_BYTES - 1];
        input.extend_from_slice(b"\n{\"id\":1}\n{\"id\":2}\n{\"id\":3,\"result\":42}\n");
        let result = session(Vec::new(), &input[..], Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(result, 42);
    }

    #[tokio::test]
    async fn timeout_and_error_do_not_expose_rpc_details() {
        let (reader, _peer) = tokio::io::duplex(128);
        let err = session(
            Vec::new(),
            BufReader::new(reader),
            Duration::from_millis(10),
        )
        .await
        .unwrap_err();
        assert_eq!(err.to_string(), "Codex app-server request timed out");
        let input = br#"{"id":1,"error":"private"}"#;
        let err = session(Vec::new(), &input[..], Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "Codex app-server request failed");
    }

    #[test]
    fn prefers_explicit_file() {
        let path = env::current_exe().unwrap();
        assert_eq!(resolve_codex_executable(path.to_str().unwrap()), Some(path));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn job_resumes_and_terminates_launcher() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0,
            System::{JobObjects::IsProcessInJob, Threading::WaitForSingleObject},
        };

        let cmd = PathBuf::from(env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("cmd.exe");
        let mut command = Command::new(cmd);
        command
            .args(["/d", "/q", "/c", "echo ready&set /p answer="])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let (mut child, job) = spawn_in_job(&mut command).unwrap();
        let stdout = tokio::process::ChildStdout::from_std(child.stdout.take().unwrap()).unwrap();
        let mut line = String::new();
        timeout(
            Duration::from_secs(10),
            BufReader::new(stdout).read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(line.trim(), "ready");
        // SAFETY: child owns the process handle even after the job closes.
        unsafe {
            let mut member = 0;
            assert_ne!(
                IsProcessInJob(child.as_raw_handle(), job.as_raw_handle(), &mut member),
                0
            );
            assert_ne!(member, 0);
            assert!(child.try_wait().unwrap().is_none());
            drop(job);
            assert_eq!(
                WaitForSingleObject(child.as_raw_handle(), 3000),
                WAIT_OBJECT_0
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn bare_name_ignores_unlisted_working_directory() {
        let name = "mana-nonexistent-codex-test";
        let script = format!("{name}.cmd");
        if env::var_os("MANA_TEST_CODEX_CWD").is_some() {
            assert!(Path::new(&script).is_file());
            assert!(which(name).is_none());
            assert!(resolve_codex_executable(&script).is_none());
            return;
        }

        // Only the child changes its working directory and search path.
        let dir = env::temp_dir().join(format!("mana-codex-{}", getrandom::u64().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(script), b"@exit /b 1").unwrap();
        let status = std::process::Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "codex::tests::bare_name_ignores_unlisted_working_directory",
            ])
            .current_dir(&dir)
            .env("MANA_TEST_CODEX_CWD", "1")
            .env("PATH", dir.join("empty"))
            .env("PATHEXT", ".CMD")
            .env_remove("LOCALAPPDATA")
            .status()
            .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(status.success());
    }
}
