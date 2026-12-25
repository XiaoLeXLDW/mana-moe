#![cfg_attr(windows, windows_subsystem = "windows")]

mod agy;
mod app;
mod codex;
#[cfg(windows)]
mod desktop;
mod http;
mod import;
mod logs;
mod notify;
mod pairing;
mod relay;
mod runtime;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod tray;

use anyhow::{Context, Result, ensure};
use app::{App, now};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use clap::{Parser, Subcommand};
use mana_core::{config::default_config, create_json, read_json};
use reqwest::{Client, redirect};
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(version, about = "Mana Moe PC companion")]
struct Cli {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open an isolated desktop preview with sample data
    #[cfg(windows)]
    UiPreview {
        #[arg(long, default_value="overview", value_parser=["overview","pairing","server","rules","logs"])]
        page: String,
        #[arg(long, value_parser=["dark","light"])]
        theme: Option<String>,
        #[arg(long)]
        screenshot: Option<PathBuf>,
    },
    /// Start the HTTP service and background watchers (default)
    Run,
    /// Read an official agy statusLine payload from stdin
    Statusline,
    /// Sample Codex once without initializing the data directory
    Check,
    /// Preview the statusLine patch, or install it with --apply
    SetupAgy {
        #[arg(long)]
        apply: bool,
        /// Replace an existing third-party statusLine after backing up settings
        #[arg(long, requires = "apply")]
        replace: bool,
        #[arg(long)]
        settings_path: Option<PathBuf>,
    },
    TestPush,
    /// Preview migration from a trusted Python daemon config
    ImportPythonConfig {
        path: PathBuf,
        #[arg(long)]
        apply: bool,
    },
    #[cfg(windows)]
    Autostart {
        action: startup::Action,
    },
    /// Show connection details. Treat --show-token output as a secret.
    Pair {
        #[arg(long)]
        show_token: bool,
    },
}

fn data_dir(dir: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = dir {
        return Ok(std::path::absolute(path)?);
    }
    let base = env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        .context("Specify --data-dir")?;
    Ok(base.join("ManaMoe"))
}

fn load(dir: &Path, create: bool) -> Result<Value> {
    let path = dir.join("config.json");
    let config = match read_json(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut cfg = default_config();
            if !create {
                return Ok(cfg);
            }
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes)
                .map_err(|_| anyhow::anyhow!("random source unavailable"))?;
            cfg["server"]["token"] = json!(URL_SAFE_NO_PAD.encode(bytes));
            match create_json(&path, &cfg) {
                Ok(()) => cfg,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => read_json(&path)?,
                Err(e) => return Err(e.into()),
            }
        }
        Err(e) => return Err(e.into()),
    };
    ensure!(
        config["server"]["token"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && !s.contains(['\r', '\n'])),
        "invalid server.token"
    );
    Ok(config)
}

fn port(config: &Value) -> Result<u16> {
    match config["server"].get("port") {
        None => Ok(18745),
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n != 0)
            .context("invalid server.port"),
    }
}

async fn local_post(
    cfg: &Value,
    path: &str,
    body: &Value,
    timeout: Duration,
) -> Result<reqwest::Response> {
    let token = cfg["server"]["token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("missing token")?;
    let url = format!("http://127.0.0.1:{}/api/v1/{path}", port(cfg)?);
    Ok(Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(timeout)
        .build()?
        .post(url)
        .bearer_auth(token)
        .json(body)
        .send()
        .await?)
}

async fn statusline(dir: Option<PathBuf>) -> Result<()> {
    use mana_core::agy::{sanitize_payload, summarize};
    let input: Value = serde_json::from_reader(io::stdin().lock().take(1024 * 1024 + 1))?;
    let payload = sanitize_payload(&input);
    let cfg = data_dir(dir).and_then(|dir| load(&dir, false));
    if cfg
        .as_ref()
        .is_ok_and(|config| http::contains_secret(config, &payload))
    {
        return Ok(());
    }
    writeln!(io::stdout(), "{}", summarize(&payload))?;
    io::stdout().flush()?;
    if payload["quota"].as_object().is_some_and(|q| !q.is_empty())
        || !payload["ai_credits_remaining"].is_null()
    {
        local_post(
            &cfg?,
            "antigravity/ingest",
            &payload,
            Duration::from_millis(800),
        )
        .await?;
    }
    Ok(())
}

async fn execute(cli: Cli) -> Result<()> {
    let dir = data_dir(cli.data_dir.clone())?;
    #[cfg(windows)]
    let show = cli.command.is_none() || cli.data_dir.is_some();
    match cli.command.unwrap_or(Command::Run) {
        Command::ImportPythonConfig { path, apply } => import::run(&dir, &path, apply)?,
        #[cfg(windows)]
        Command::Autostart { action } => startup::cli(action)?,
        #[cfg(windows)]
        Command::Run => tray::run(dir, cli.data_dir.is_some(), show).await?,
        #[cfg(windows)]
        Command::UiPreview {
            page,
            theme,
            screenshot,
        } => tray::preview(page, theme, screenshot)?,
        #[cfg(not(windows))]
        Command::Run => {
            let app = App::new(load(&dir, true)?, dir.clone());
            runtime::run(app, dir, async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        }
        Command::Statusline => unreachable!(),
        Command::SetupAgy {
            apply,
            replace,
            settings_path,
        } => {
            let path = match settings_path {
                Some(path) => path,
                None => agy::settings_path()?,
            };
            let patch = agy::patch(cli.data_dir.as_deref())?;
            if apply {
                let mut setup = agy::Setup::inspect(&path, &patch)?;
                if let Some(saved) = setup.apply(&path, &patch, replace)? {
                    eprintln!("Backup: {}", saved.display());
                    if let Some(old) = setup.previous {
                        eprintln!("Replaced statusLine: {old}");
                    }
                }
            }
            println!("{patch:#}");
        }
        Command::Check => {
            let config = load(&dir, false)?;
            let found = agy::resolve_agy_executable(
                config["antigravity"]["executable"]
                    .as_str()
                    .unwrap_or_default(),
            )
            .is_some();
            let sample = codex::sample(&config["codex"]).await.unwrap_or(Value::Null);
            let quotas = mana_core::codex::normalize_rate_limits(&sample, now());
            ensure!(
                !http::contains_secret(&config, &quotas),
                "Codex sample unavailable"
            );
            println!("{}", json!({"quotas":quotas,"agy_found":found}));
            ensure!(
                quotas.as_array().is_some_and(|q| !q.is_empty()),
                "Codex sample unavailable"
            );
        }
        Command::Pair { show_token } => pairing::pair(&load(&dir, true)?, show_token)?,
        Command::TestPush => {
            let config = load(&dir, true)?;
            // Prefer the running service so its in-memory history stays authoritative.
            let response = local_post(
                &config,
                "test-push",
                &json!({"channel":"both"}),
                Duration::from_secs(8),
            )
            .await;
            let result = match response {
                Ok(r) => {
                    ensure!(r.status().is_success(), "test push rejected");
                    r.json::<Value>().await?
                }
                Err(e)
                    if e.downcast_ref::<reqwest::Error>()
                        .is_some_and(|e| e.is_connect()) =>
                {
                    let app = App::new(config.clone(), dir);
                    let event = json!({"kind":"test","title":"Mana Moe test","message":"Test notification"});
                    let item = app.notifier.record(&config, &event, "both", now()).await?;
                    json!({"ok":true,"event_id":item["event_id"],"ntfy_sent":item["delivered_ntfy"]})
                }
                Err(_) => anyhow::bail!("test push unavailable"),
            };
            ensure!(
                !http::contains_secret(&config, &result),
                "invalid test response"
            );
            println!(
                "{}",
                json!({"ok":result["ok"],"event_id":result["event_id"],"ntfy_sent":result["ntfy_sent"]})
            );
        }
    }
    Ok(())
}

#[cfg(windows)]
fn attach_parent_console(statusline: bool) {
    use std::os::windows::io::{AsRawHandle, IntoRawHandle};
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType},
        System::Console::*,
    };

    // AttachConsole can replace standard handles. Snapshot them before attaching.
    let streams = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|stream| {
        let handle = unsafe { GetStdHandle(stream) };
        let inherited = !handle.is_null()
            && handle != INVALID_HANDLE_VALUE
            && unsafe { GetFileType(handle) } != FILE_TYPE_UNKNOWN;
        (stream, inherited.then_some(handle))
    });
    let inherited = streams.iter().filter(|(_, h)| h.is_some()).count();
    if inherited == streams.len() || (statusline && inherited != 0) {
        return;
    }
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    for (stream, original) in streams {
        if let Some(handle) = original {
            if unsafe { GetStdHandle(stream) } != handle {
                unsafe { SetStdHandle(stream, handle) };
            }
            continue;
        }
        let device = if stream == STD_INPUT_HANDLE {
            "CONIN$"
        } else {
            "CONOUT$"
        };
        if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(device)
            && unsafe { SetStdHandle(stream, file.as_raw_handle()) } != 0
        {
            let _ = file.into_raw_handle();
        }
    }
}

fn main() -> Result<()> {
    let parsed = Cli::try_parse();
    #[cfg(windows)]
    match parsed.as_ref().map(|cli| &cli.command) {
        Ok(None | Some(Command::Run)) => {}
        Ok(Some(Command::Statusline)) => attach_parent_console(true),
        _ => attach_parent_console(false),
    }
    let cli = parsed.unwrap_or_else(|err| err.exit());
    if matches!(cli.command, Some(Command::Statusline)) {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(5));
            std::process::exit(0)
        });
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            let _ = rt.block_on(statusline(cli.data_dir));
        }
        return Ok(());
    }
    #[cfg(windows)]
    let gui = matches!(cli.command, None | Some(Command::Run));
    let result = tokio::runtime::Runtime::new()?.block_on(execute(cli));
    #[cfg(windows)]
    if gui && result.is_err() {
        tray::startup_error();
    }
    result
}
