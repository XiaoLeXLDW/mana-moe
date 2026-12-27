//! The HWND and WebView stay on the main thread. Tokio owns the server.
mod bridge;
mod capture;

use crate::{App, agy, logs, now, runtime, startup};
use anyhow::{Result, ensure};
use bridge::Event;
use serde_json::json;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{
            DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Threading::CreateMutexW,
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const ICON: u32 = WM_APP + 1;
const ACTION: u32 = WM_APP + 2;
const MENU: [&str; 5] = [
    "打开 Mana Moe",
    "显示配对二维码",
    "立即刷新额度",
    "开机自启",
    "退出",
];
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn message(hwnd: HWND, s: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(hwnd, wide(s).as_ptr(), w!("Mana Moe"), flags) }
}
pub fn startup_error() {
    logs::error("Startup or HTTP service failed");
    message(
        null_mut(),
        "启动失败，请检查数据目录、config.json 和监听端口是否被占用。",
        MB_ICONERROR,
    );
}

pub async fn run(dir: PathBuf, custom: bool, show: bool) -> Result<()> {
    let mut name = "ManaMoe.Tray.1".to_owned();
    if custom {
        let mut hash = DefaultHasher::new();
        dir.to_string_lossy().to_lowercase().hash(&mut hash);
        name.push_str(&format!(".{:x}", hash.finish()));
    }
    let class = wide(&name);
    // SAFETY: keep the kernel handle alive until both the GUI and server have exited.
    let _instance = unsafe {
        let handle = CreateMutexW(null(), 0, wide(&format!("Local\\{name}")).as_ptr());
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        ensure!(!handle.is_null(), "mutex unavailable");
        let owned = OwnedHandle::from_raw_handle(handle);
        if exists {
            for _ in 0..40 {
                let hwnd = FindWindowW(class.as_ptr(), null());
                if !hwnd.is_null() {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    AllowSetForegroundWindow(pid);
                }
                if !hwnd.is_null() && PostMessageW(hwnd, ACTION, 1, 0) != 0 {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            message(null_mut(), "Mana Moe 已在运行。", MB_ICONINFORMATION);
            return Ok(());
        }
        owned
    };
    logs::init(&dir)?;
    let app = App::new(crate::load(&dir, true)?, dir.clone());
    let (quit, rx) = tokio::sync::oneshot::channel();
    let mut server = tokio::spawn(runtime::run(app.clone(), dir.clone(), async move {
        let _ = rx.await;
    }));
    let mut ui = Ui {
        app,
        dir,
        custom,
        writes: Default::default(),
    };

    let result = pump(&class, Some(&mut ui), show, String::new(), None, || {
        server.is_finished()
    });
    // save_config may still need the HTTP accept loop to rebind the listener.
    // Allow time for both a relay token change and its possible rollback.
    if tokio::time::timeout(Duration::from_secs(30), ui.finish_writes())
        .await
        .is_err()
    {
        logs::error("Desktop writes timed out during shutdown");
    }
    let _ = quit.send(());
    match tokio::time::timeout(Duration::from_secs(5), &mut server).await {
        Ok(out) => out??,
        Err(_) => {
            logs::error("Shutdown timed out");
            server.abort();
        }
    }
    logs::info("Stopped");
    result
}

struct Ui {
    app: App,
    dir: PathBuf,
    custom: bool,
    writes: tokio::task::JoinSet<()>,
}

pub fn preview(page: String, theme: Option<String>, screenshot: Option<PathBuf>) -> Result<()> {
    let mut query = format!("?mock=1&page={page}");
    if let Some(theme) = theme {
        query.push_str(&format!("&theme={theme}"));
    }
    pump(
        &wide("ManaMoe.Preview"),
        None,
        true,
        query,
        screenshot.as_deref(),
        || false,
    )
}

fn chrome(hwnd: HWND, dark: bool) {
    // Older Windows builds may reject the attributes. Keep the normal frame then.
    unsafe {
        for (attr, value) in [
            (DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark)),
            (DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW),
        ] {
            DwmSetWindowAttribute(hwnd, attr as u32, (&value as *const i32).cast(), 4);
        }
    }
}

// WebView2 lays out in logical pixels. Use the same system scale for the frame.
fn frame(width: i32, height: i32) -> RECT {
    unsafe {
        let dc = GetDC(null_mut());
        let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32).max(96);
        ReleaseDC(null_mut(), dc);
        let mut r = RECT {
            right: width * dpi / 96,
            bottom: height * dpi / 96,
            ..Default::default()
        };
        AdjustWindowRect(&mut r, STYLE, 0);
        r
    }
}

fn bounds(ui: Option<&Ui>) -> RECT {
    let saved = ui.and_then(|u| mana_core::read_json(&u.dir.join("window.json")).ok());
    let rect = frame(1180, 760);
    unsafe {
        let mut work = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
        let width = (rect.right - rect.left).min((work.right - work.left).max(980));
        let height = (rect.bottom - rect.top).min((work.bottom - work.top).max(660));
        let x = work.left + (work.right - work.left - width).max(0) / 2;
        let y = work.top + (work.bottom - work.top - height).max(0) / 2;
        if let Some([left, top, right, bottom]) =
            saved.and_then(|v| serde_json::from_value::<[i32; 4]>(v).ok())
        {
            let candidate = RECT {
                left,
                top,
                right,
                bottom,
            };
            if (980..=16384).contains(&right.saturating_sub(left))
                && (660..=16384).contains(&bottom.saturating_sub(top))
                && !MonitorFromPoint(
                    POINT {
                        x: left.saturating_add(80),
                        y: top.saturating_add(20),
                    },
                    MONITOR_DEFAULTTONULL,
                )
                .is_null()
            {
                return candidate;
            }
        }
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }
}

fn remember(hwnd: HWND, ui: Option<&Ui>) {
    let mut rect = RECT::default();
    if let Some(ui) = ui
        && unsafe { IsIconic(hwnd) == 0 && GetWindowRect(hwnd, &mut rect) != 0 }
    {
        let _ = mana_core::atomic_json(
            &ui.dir.join("window.json"),
            &json!([rect.left, rect.top, rect.right, rect.bottom]),
        );
    }
}

const STYLE: u32 = WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX | WS_CLIPCHILDREN;
fn pump(
    class: &[u16],
    mut ui: Option<&mut Ui>,
    show: bool,
    query: String,
    screenshot: Option<&Path>,
    finished: impl Fn() -> bool,
) -> Result<()> {
    // All dispatch happens on this thread, outside WebView callbacks and modal loops.
    unsafe {
        SetProcessDPIAware();
        let module = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: module,
            hIcon: LoadIconW(module, 1usize as _),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0);
        let r = bounds(ui.as_deref());
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            w!("Mana Moe"),
            STYLE,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        ensure!(!hwnd.is_null());
        chrome(hwnd, query.contains("theme=dark"));
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let mut present = ui.as_ref().is_some_and(|u| u.notify(hwnd, NIM_ADD, None));
        if let Some(u) = &ui {
            u.start(hwnd);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let profile = ui
            .as_ref()
            .map(|u| u.dir.join("WebView2"))
            .unwrap_or_else(|| std::env::temp_dir().join("ManaMoe-Preview"));
        let view = match bridge::create(hwnd, profile, query, tx.clone()) {
            Ok(view) => Some(view),
            Err(e) if ui.is_none() => return Err(e),
            Err(_) => {
                logs::warn("WebView2 unavailable");
                message(hwnd, WEBVIEW_ERROR, MB_ICONWARNING);
                None
            }
        };
        ensure!(SetTimer(hwnd, 1, 50, None) != 0);
        if let Some(view) = &view {
            if show {
                ShowWindow(hwnd, SW_SHOW);
            } else {
                let _ = view.set_visible(false);
            }
        }
        let mut started = Instant::now();
        let mut last_tray = started;
        let mut ready = false;
        let mut pairing = false;
        let mut msg = MSG::default();
        let mut result = if screenshot.is_some() {
            Err(anyhow::anyhow!(
                "preview closed before screenshot was saved"
            ))
        } else {
            Ok(())
        };
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd == hwnd && msg.message == ACTION {
                let Some(u) = &ui else {
                    if msg.wParam != 7 {
                        continue;
                    }
                    break;
                };
                match msg.wParam {
                    1 | 2 => {
                        if let Some(view) = &view {
                            let _ = view.set_visible(true);
                            ShowWindow(hwnd, SW_RESTORE);
                            SetForegroundWindow(hwnd);
                            let _ = view.focus();
                            if ready {
                                let _ = view.evaluate_script("window.setWindowVisible?.(true)");
                            }
                            if msg.wParam == 2 {
                                if ready {
                                    let _ = view.evaluate_script("window.showPage('pairing')");
                                } else {
                                    pairing = true;
                                }
                            }
                        } else {
                            message(hwnd, WEBVIEW_ERROR, MB_ICONWARNING);
                        }
                    }
                    3 => {
                        u.app.refresh();
                        logs::info("Manual refresh requested");
                        u.notify(hwnd, NIM_MODIFY, Some("已请求刷新 Codex 和 agy 额度。"));
                    }
                    4 => {
                        if startup::enabled().and_then(|on| startup::set(!on)).is_err() {
                            message(hwnd, "无法更改开机自启设置。", MB_ICONWARNING);
                        }
                    }
                    5 => break,
                    6 => remember(hwnd, ui.as_deref()),
                    7 => {
                        remember(hwnd, ui.as_deref());
                        if let Some(view) = &view {
                            let _ = view.set_visible(false);
                            let _ = view.evaluate_script("window.setWindowVisible?.(false)");
                        }
                    }
                    _ => (),
                }
            } else if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam == 1 {
                if finished() {
                    break;
                }
                if let Some(u) = &ui
                    && last_tray.elapsed() >= Duration::from_secs(if present { 15 } else { 1 })
                {
                    present = u.notify(hwnd, if present { NIM_MODIFY } else { NIM_ADD }, None);
                    last_tray = Instant::now();
                }
                if let Some(view) = &view {
                    for event in rx.try_iter() {
                        match event {
                            Event::Request(v) => match v["method"].as_str() {
                                Some("ready") => {
                                    ready = true;
                                    started = Instant::now();
                                    if IsWindowVisible(hwnd) == 0 {
                                        let _ = view
                                            .evaluate_script("window.setWindowVisible?.(false)");
                                    }
                                    if pairing {
                                        let _ = view.evaluate_script("window.showPage('pairing')");
                                        pairing = false;
                                    }
                                }
                                Some("theme") => chrome(hwnd, v["params"]["dark"] == true),
                                _ => {
                                    if let Some(u) = &mut ui {
                                        u.request(hwnd, v, tx.clone());
                                    }
                                }
                            },
                            Event::Reply(v) => {
                                let _ = view.evaluate_script(&format!("window.receive({v})"));
                            }
                        }
                    }
                }
                if let Some(path) = screenshot {
                    if ready && started.elapsed() >= Duration::from_millis(800) {
                        result = capture::save(view.as_ref().unwrap(), path);
                        break;
                    }
                    if started.elapsed() > Duration::from_secs(20) {
                        result = Err(anyhow::anyhow!("preview did not become ready"));
                        break;
                    }
                }
            } else if msg.message == created && created != 0 {
                present = ui.as_ref().is_some_and(|u| u.notify(hwnd, NIM_ADD, None));
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        drop(view);
        if let Some(u) = ui {
            // The tray may have received Exit between IPC delivery and the next timer tick.
            for event in rx.try_iter() {
                if let Event::Request(v) = event
                    && bridge::is_write(&v)
                {
                    u.request(hwnd, v, tx.clone());
                }
            }
            remember(hwnd, Some(u));
            u.notify(hwnd, NIM_DELETE, None);
        }
        DestroyWindow(hwnd);
        result
    }
}
const WEBVIEW_ERROR: &str = "无法启动 WebView2。请安装或修复 Microsoft Edge WebView2 运行时，然后重新启动 Mana Moe。\nhttps://developer.microsoft.com/microsoft-edge/webview2/\n后台服务将继续运行。";
impl Ui {
    fn start(&self, hwnd: HWND) {
        logs::info("Tray started");
        if self.custom {
            return;
        }
        match startup::repair() {
            Ok(true) => logs::info("Repaired autostart path"),
            Err(_) => logs::warn("Could not check autostart"),
            _ => (),
        }
        if let Ok(path) = agy::settings_path()
            && agy::stale_hook(&path, None).unwrap_or(false)
        {
            self.notify(
                hwnd,
                NIM_MODIFY,
                Some("agy 路径已变更，请在「关于」中修复额度钩子。"),
            );
        }
    }
    fn notify(&self, hwnd: HWND, op: u32, info: Option<&str>) -> bool {
        fn age(t: &serde_json::Value) -> String {
            match t.as_i64().map(|n| now().saturating_sub(n).max(0)) {
                None => "暂无".into(),
                Some(n @ 0..60) => format!("{n}秒前"),
                Some(n @ 60..3600) => format!("{}分前", n / 60),
                Some(n) => format!("{}小时前", n / 3600),
            }
        }
        fn put(buf: &mut [u16], text: &str) {
            let n = buf.len() - 1;
            for (slot, c) in buf[..n].iter_mut().zip(text.encode_utf16()) {
                *slot = c;
            }
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_TIP | NIF_ICON,
            uCallbackMessage: ICON,
            hIcon: unsafe { LoadIconW(GetModuleHandleW(null()), 1usize as _) },
            ..Default::default()
        };
        let snapshot = self.app.snapshot();
        let d = &snapshot["daemon"];
        put(
            &mut data.szTip,
            &format!(
                "Mana Moe · :{}  |  Codex {}  |  agy {}",
                crate::port(&self.app.config()).unwrap_or_default(),
                age(&d["last_codex_sample_at"]),
                age(&d["last_antigravity_sample_at"])
            ),
        );
        if let Some(text) = info {
            data.uFlags |= NIF_INFO;
            data.dwInfoFlags = NIIF_INFO;
            put(&mut data.szInfoTitle, "Mana Moe");
            put(&mut data.szInfo, text);
        }
        unsafe { Shell_NotifyIconW(op, &data) != 0 }
    }
}

unsafe extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Post actions so modal dialogs never reenter a mutable page borrow.
    unsafe {
        match msg {
            WM_CLOSE => {
                ShowWindow(hwnd, SW_HIDE);
                PostMessageW(hwnd, ACTION, 7, 0);
            }
            WM_EXITSIZEMOVE => {
                PostMessageW(hwnd, ACTION, 6, 0);
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(l as *mut MINMAXINFO);
                let r = frame(980, 660);
                info.ptMinTrackSize = POINT {
                    x: r.right - r.left,
                    y: r.bottom - r.top,
                };
            }
            WM_COMMAND => {
                PostMessageW(hwnd, ACTION, w & 0xffff, 0);
            }
            ICON if l as u32 == WM_LBUTTONUP => {
                PostMessageW(hwnd, ACTION, 1, 0);
            }
            ICON if l as u32 == WM_RBUTTONUP => {
                let menu = CreatePopupMenu();
                let enabled = startup::enabled().unwrap_or(false);
                for (i, label) in MENU.iter().enumerate() {
                    if matches!(i, 2 | 4) {
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    }
                    AppendMenuW(
                        menu,
                        if i == 3 && enabled {
                            MF_CHECKED
                        } else {
                            MF_STRING
                        },
                        i + 1,
                        wide(label).as_ptr(),
                    );
                }
                let mut p = POINT::default();
                GetCursorPos(&mut p);
                SetForegroundWindow(hwnd);
                TrackPopupMenu(menu, TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null());
                PostMessageW(hwnd, WM_NULL, 0, 0);
                DestroyMenu(menu);
            }

            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}
fn copy(hwnd: HWND, s: &str) -> Result<()> {
    let data = wide(s);
    // SAFETY: a successful SetClipboardData transfers ownership to the system.
    unsafe {
        ensure!(OpenClipboard(hwnd) != 0);
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        let mut ok = false;
        if !mem.is_null() {
            let ptr = GlobalLock(mem).cast::<u16>();
            if !ptr.is_null() {
                ptr.copy_from_nonoverlapping(data.as_ptr(), data.len());
                GlobalUnlock(mem);
                ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
            }
            if !ok {
                GlobalFree(mem);
            }
        }
        CloseClipboard();
        ensure!(ok);
    }
    Ok(())
}
