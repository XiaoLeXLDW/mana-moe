//! WebView2 renders into a compositor surface which PrintWindow may omit.
use anyhow::Result;
use std::path::Path;
use webview2_com::{
    CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
};
use windows::{
    Win32::{
        System::Com::{STGM_CREATE, STGM_SHARE_EXCLUSIVE, STGM_WRITE},
        UI::Shell::SHCreateStreamOnFileEx,
    },
    core::HSTRING,
};
use wry::{WebView, WebViewExtWindows};

pub fn save(view: &WebView, path: &Path) -> Result<()> {
    let file = HSTRING::from(std::path::absolute(path)?.as_os_str());
    let mode = STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE;
    // Keep the stream and COM interface alive until completion on the UI thread.
    let stream = unsafe { SHCreateStreamOnFileEx(&file, mode.0, 0, true, None)? };
    let webview = view.webview();
    CapturePreviewCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            webview
                .CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                    &stream,
                    &handler,
                )
                .map_err(Into::into)
        }),
        Box::new(|result| result),
    )?;
    Ok(())
}
