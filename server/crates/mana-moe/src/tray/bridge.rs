//! WebView2 is restricted to a single embedded document. No HTTP server exposes desktop RPC.
use super::{Ui, copy, message, wide};
use crate::{agy, desktop, logs, pairing, startup};
use anyhow::{Context, Result, ensure};
use qrcodegen::{QrCode, QrCodeEcc};
use serde_json::{Value, json};
use std::{borrow::Cow, fmt::Write, path::PathBuf, ptr::null, sync::mpsc::Sender};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::{Controls::Dialogs::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
    core::w,
};
use wry::{WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, raw_window_handle::*};

const GITHUB: &str = "https://github.com/XiaoLeXLDW/mana-moe";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const ORIGIN: &str = "https://mana.localhost/";

pub enum Event {
    Request(Value),
    Reply(Value),
}

pub(super) fn is_write(request: &Value) -> bool {
    matches!(
        request["method"].as_str(),
        Some("save_config" | "regenerate_token" | "sync_relay_token" | "test_ntfy" | "clear_logs")
    )
}

struct Host(HWND);
impl HasWindowHandle for Host {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = Win32WindowHandle::new(
            (self.0 as isize)
                .try_into()
                .map_err(|_| HandleError::Unavailable)?,
        );
        // The owning pump drops its WebView before destroying this HWND.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

fn asset(path: &str) -> (&'static str, &'static [u8]) {
    match path {
        "/" => (
            "text/html; charset=utf-8",
            include_bytes!("../../ui/index.html"),
        ),
        "/app.css" => ("text/css", include_bytes!("../../ui/app.css")),
        "/app.js" => ("text/javascript", include_bytes!("../../ui/app.js")),
        "/mock.js" => ("text/javascript", include_bytes!("../../ui/mock.js")),
        "/mana-moe.ico" => ("image/x-icon", include_bytes!("../../mana-moe.ico")),
        _ => ("text/plain", b""),
    }
}

fn permitted(url: &str, query: &str) -> bool {
    url.strip_prefix(ORIGIN) == Some(query)
}

pub fn create(hwnd: HWND, profile: PathBuf, query: String, tx: Sender<Event>) -> Result<WebView> {
    let mut ctx = WebContext::new(Some(profile));
    let preview = !query.is_empty();
    let mut builder = WebViewBuilder::new_with_web_context(&mut ctx);
    if preview {
        let codes = [20, 21]
            .map(|last| {
                let ip = [192, 168, 1, last].map(|v| v.to_string()).join(".");
                qr(&format!(
                    "manamoe://pair?v=1&lan=http%3A%2F%2F{ip}%3A18745&token=EXAMPLE&name=MY-PC"
                ))
            })
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        builder = builder.with_initialization_script(format!(
            "window.previewQr={};window.previewVersion={};",
            json!(codes),
            json!(VERSION)
        ));
    }
    let nav = query.clone();
    const CSP: &str = concat!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; ",
        "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    Ok(builder
        .with_devtools(false)
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false)
        .with_https_scheme(true)
        .with_custom_protocol("mana".into(), move |_, req| {
            let (mime, data) = if req.uri().authority().is_some_and(|a| a == "localhost") {
                asset(req.uri().path())
            } else {
                asset("")
            };
            wry::http::Response::builder()
                .status(if data.is_empty() { 404 } else { 200 })
                .header("Content-Type", mime)
                .header("X-Content-Type-Options", "nosniff")
                .header("Cache-Control", "no-store")
                .header("Content-Security-Policy", CSP)
                .body(Cow::Borrowed(data))
                .unwrap()
        })
        .with_navigation_handler(move |url| permitted(&url, &nav))
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_url(format!("mana://localhost/{query}"))
        .with_ipc_handler(move |req| {
            if permitted(&req.uri().to_string(), &query)
                && let Ok(value) = serde_json::from_str(req.body())
            {
                let _ = tx.send(Event::Request(value));
            }
        })
        .build(&Host(hwnd))?)
}

fn qr(uri: &str) -> Result<String> {
    let code =
        QrCode::encode_text(uri, QrCodeEcc::Medium).map_err(|_| anyhow::anyhow!("配对地址过长"))?;
    let size = code.size() + 8;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-4 -4 {size} {size}" shape-rendering="crispEdges"><rect x="-4" y="-4" width="{size}" height="{size}" fill="white"/><path fill="black" d=""#
    );
    for y in 0..code.size() {
        for x in 0..code.size() {
            if code.get_module(x, y) {
                write!(svg, "M{x} {y}h1v1h-1z")?;
            }
        }
    }
    svg.push_str("\"/></svg>");
    Ok(svg)
}

fn browse(hwnd: HWND) -> Result<Value> {
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: w!("可执行文件 (*.exe)\0*.exe\0"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // The modal dialog only uses the writable buffer for the duration of this call.
    unsafe {
        if GetOpenFileNameW(&mut dialog) == 0 {
            ensure!(CommDlgExtendedError() == 0, "无法打开文件选择器");
            return Ok(Value::Null);
        }
    }
    Ok(json!(String::from_utf16(
        &path[..path.iter().position(|v| *v == 0).context("无效路径")?]
    )?))
}

impl Ui {
    fn hook(&self, hwnd: HWND, repair: bool) -> Result<Value> {
        let path = agy::settings_path()?;
        let dir = self.custom.then_some(self.dir.as_path());
        let preview = agy::patch(dir)?;
        let mut setup = agy::Setup::inspect(&path, &preview)?;
        if repair {
            let question = if setup.foreign {
                format!(
                    "{} 已有其他 statusLine 命令：\n\n{}\n\n是否备份原文件并替换为以下命令？\n\n{}",
                    path.display(),
                    setup.previous.as_deref().unwrap_or_default(),
                    preview["statusLine"]["command"].as_str().unwrap()
                )
            } else {
                format!(
                    "将在 {} 写入 statusLine，其他配置保持不变。\n\n{}\n\n确认安装或修复？",
                    path.display(),
                    preview["statusLine"]["command"].as_str().unwrap()
                )
            };
            if message(hwnd, &question, MB_YESNO | MB_ICONQUESTION) == IDYES {
                setup.apply(&path, &preview, setup.foreign)?;
                return Ok(json!({"installed":true,"foreign":false,"stale":false}));
            }
            anyhow::bail!("已取消安装")
        }
        let stale = agy::stale_hook(&path, dir)?;
        Ok(
            json!({"installed":setup.previous.is_some() && !setup.foreign && !stale,"foreign":setup.foreign,"stale":stale}),
        )
    }

    fn native(&self, hwnd: HWND, method: &str, p: &Value) -> Result<Option<Value>> {
        match method {
            "browse_file" => return browse(hwnd).map(Some),
            "agy_hook" => return self.hook(hwnd, p["repair"] == true).map(Some),
            "app_info" => return Ok(Some(json!({"version":VERSION,"github":GITHUB}))),
            "autostart" => {
                if let Some(on) = p["enabled"].as_bool() {
                    startup::set(on)?;
                }
                return Ok(Some(json!(startup::enabled()?)));
            }
            "pairing_info" => {
                let mut items = Vec::new();
                for c in pairing::candidates(&self.app.config())? {
                    items.push(json!({"name":c.name,"label":c.label,"lan":c.lan,"uri":c.uri,"svg":qr(&c.uri)?}));
                }
                return Ok(Some(Value::Array(items)));
            }
            "copy_to_clipboard" => copy(hwnd, p["text"].as_str().context("缺少复制内容")?)?,
            "open_data_dir" | "open_logs" | "open_github" => {
                let target = match method {
                    "open_github" => GITHUB.to_string(),
                    "open_logs" => self.dir.join("logs").display().to_string(),
                    _ => self.dir.display().to_string(),
                };
                let result = unsafe {
                    ShellExecuteW(
                        hwnd,
                        w!("open"),
                        wide(&target).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    )
                };
                ensure!(result as usize > 32, "无法打开目标");
            }
            _ => return Ok(None),
        }
        Ok(Some(Value::Bool(true)))
    }

    pub async fn finish_writes(&mut self) {
        while let Some(result) = self.writes.join_next().await {
            if result.is_err() {
                logs::error("Desktop write task failed");
            }
        }
    }

    pub fn request(&mut self, hwnd: HWND, request: Value, tx: Sender<Event>) {
        let id = request["id"].clone();
        let method = request["method"].as_str().unwrap_or_default();
        let params = &request["params"];
        let reply = move |result: Result<Value>| {
            let payload = match result {
                Ok(v) => json!({"id":id,"result":v}),
                Err(e) => json!({"id":id,"error":e.to_string()}),
            };
            let _ = tx.send(Event::Reply(payload));
        };
        match self.native(hwnd, method, params) {
            Ok(Some(v)) => reply(Ok(v)),
            Err(e) => reply(Err(e)),
            Ok(None) => {
                let app = self.app.clone();
                let write = is_write(&request);
                let task = async move {
                    reply(
                        desktop::dispatch(
                            &app,
                            request["method"].as_str().unwrap_or_default(),
                            &request["params"],
                        )
                        .await,
                    );
                };
                if write {
                    while let Some(result) = self.writes.try_join_next() {
                        if result.is_err() {
                            logs::error("Desktop write task failed");
                        }
                    }
                    self.writes.spawn(task);
                } else {
                    tokio::spawn(task);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_waits_for_listener_write_even_after_view_closes() {
        use std::time::Duration;
        use tokio::time::timeout;

        let dir = std::env::temp_dir().join(format!("mana-tray-{}", getrandom::u64().unwrap()));
        let mut ui = Ui {
            app: crate::App::new(mana_core::config::default_config(), dir.clone()),
            dir,
            custom: true,
            writes: Default::default(),
        };
        let (rebind, mut changes) = tokio::sync::mpsc::channel(1);
        assert!(ui.app.rebind.set(rebind).is_ok());
        let (tx, rx) = std::sync::mpsc::channel();
        let request = json!({"method":"save_config","params":{"server":{"port":18746}}});
        ui.request(std::ptr::null_mut(), request, tx);
        drop(rx);
        let limit = Duration::from_secs(3);
        let change = timeout(limit, changes.recv()).await.unwrap().unwrap();
        assert!(timeout(Duration::ZERO, ui.finish_writes()).await.is_err());
        drop(change);
        timeout(limit, ui.finish_writes()).await.unwrap();
        assert!(ui.writes.is_empty());
        for method in [
            "regenerate_token",
            "sync_relay_token",
            "test_ntfy",
            "clear_logs",
        ] {
            assert!(is_write(&json!({"method":method})));
        }
        assert!(!is_write(&json!({"method":"get_overview"})));
    }

    #[test]
    fn only_the_loaded_document_can_navigate_or_call_rpc() {
        assert!(permitted(ORIGIN, ""));
        assert!(permitted("https://mana.localhost/?mock=1", "?mock=1"));
        for url in [
            "http://mana.localhost/",
            "https://mana.localhost.evil/",
            "https://mana.localhost@evil/",
            "https://mana.localhost:99/",
            "https://mana.localhost/?mock=1",
            "https://mana.localhost/app.js",
            "about:blank",
            GITHUB,
        ] {
            assert!(!permitted(url, ""));
        }
    }
    #[test]
    fn pairing_svg_has_quiet_zone_and_never_interpolates_payload() {
        let svg = qr("manamoe://pair?token=<script>").unwrap();
        assert!(
            svg.contains("viewBox=\"-4 -4 ")
                && svg.contains("M0 0h1v1h-1z")
                && svg.ends_with("</svg>")
        );
        assert!(!svg.contains("token") && !svg.contains("script"));
    }
}
