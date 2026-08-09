//! The `capture [png-path]` verb — the CmdCapture port (MainWindow.xaml.cs).
//! WKWebView.takeSnapshot with a nil configuration captures the current
//! viewport, matching WebView2's CapturePreviewAsync semantics; the NSImage
//! is re-encoded to PNG via NSBitmapImageRep and written to the argument path
//! or app_data/capture.png.

use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::Duration;

use block2::RcBlock;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_foundation::{NSDictionary, NSError};
use objc2_web_kit::WKWebView;
use tauri::{AppHandle, Manager};

use crate::control::{full_path, rendered_path};
use crate::state::Dirs;

pub fn cmd_capture(app: &AppHandle, arg: &str) -> Result<String, String> {
    let _ = rendered_path(app)?; // "nothing rendered yet"
    let output = if arg.is_empty() {
        app.state::<Dirs>().app_data.join("capture.png")
    } else {
        PathBuf::from(full_path(arg))
    };
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }

    let webview = app
        .get_webview("content")
        .ok_or_else(|| "nothing rendered yet".to_string())?;
    // with_webview dispatches to the main thread; the snapshot's completion
    // block hops the PNG bytes back here over the channel.
    let (tx, rx) = sync_channel::<Result<Vec<u8>, String>>(1);
    webview
        .with_webview(move |pw| take_snapshot(pw.inner().cast(), tx))
        .map_err(|e| e.to_string())?;
    let bytes = rx
        .recv_timeout(Duration::from_secs(15))
        .map_err(|_| "the snapshot timed out".to_string())??;

    std::fs::write(&output, &bytes).map_err(|e| e.to_string())?;
    Ok(output.to_string_lossy().to_string())
}

/// Main thread (with_webview's contract). Nil configuration = the visible
/// viewport at its backing scale.
fn take_snapshot(wk: *const WKWebView, tx: SyncSender<Result<Vec<u8>, String>>) {
    let wk = unsafe { &*wk };
    let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let outcome = match unsafe { image.as_ref() } {
            Some(image) => png_bytes(image),
            None => Err(unsafe { error.as_ref() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| "the snapshot failed".to_string())),
        };
        let _ = tx.try_send(outcome);
    });
    unsafe { wk.takeSnapshotWithConfiguration_completionHandler(None, &block) };
}

/// NSImage → TIFF representation → NSBitmapImageRep → PNG bytes.
fn png_bytes(image: &NSImage) -> Result<Vec<u8>, String> {
    let tiff = image
        .TIFFRepresentation()
        .ok_or("the snapshot held no bitmap")?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)
        .ok_or("could not decode the snapshot")?;
    let png = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("PNG encoding failed")?;
    Ok(png.to_vec())
}
