//! PDF export — the ExportPdf/CmdPdf port (MainWindow.xaml.cs). Prints the
//! live render through the page's @media print rules via WKWebView's
//! printOperationWithPrintInfo: — the one WebKit path that paginates (its
//! createPDF API produces a single endless page). The operation must run via
//! runOperationModalForWindow:… — the synchronous runOperation form yields
//! blank PDFs — with a delegate reporting completion back over a channel.
//!
//! Accepted delta vs Windows: no header/footer page numbers (WebView2's
//! PrintToPdfAsync drew them; NSPrintOperation has no equivalent switch).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, AnyThread};
use objc2_app_kit::{
    NSPrintInfo, NSPrintJobSavingURL, NSPrintOperation, NSPrintSaveJob, NSPrintingPaginationMode,
};
use objc2_foundation::{NSObject, NSString, NSURL};
use objc2_web_kit::WKWebView;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::control::{full_path, rendered_path};
use crate::scanner;
use crate::show;
use crate::state::{path_eq, Dirs, Tabs};

/// Printing these to PDF is either meaningless or a lossy round-trip
/// (the Windows NonPrintableExtensions).
const NON_PRINTABLE_EXTENSIONS: &[&str] = &["pdf", "mp4", "webm", "mp3", "wav"];

/// "pdf [pdf-path]" — exports the current artifact. Unlike the menu, the
/// control channel never prompts: no path defaults beside the source.
pub fn cmd_pdf(app: &AppHandle, arg: &str) -> Result<String, String> {
    let rendered = rendered_path(app)?;
    {
        let tabs = app.state::<Tabs>();
        let t = tabs.0.lock().unwrap();
        if !t.scanned.iter().any(|f| path_eq(&f.path, &rendered)) {
            return Err("the current artifact is no longer on disk".to_string());
        }
    }
    let output = if arg.is_empty() {
        Path::new(&rendered).with_extension("pdf")
    } else {
        let mut p = full_path(arg);
        if !p.to_ascii_lowercase().ends_with(".pdf") {
            p.push_str(".pdf");
        }
        PathBuf::from(p)
    };
    export(app, &rendered, &output)
}

/// The shared ExportPdf sequence: refuse non-printables, make sure the target
/// is what's showing, wait for its render to settle, then print. Blocking —
/// call from the control thread or a worker, never the main thread.
pub fn export(app: &AppHandle, source: &str, output: &Path) -> Result<String, String> {
    let ext = Path::new(source)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if NON_PRINTABLE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("can't print .{ext}"));
    }

    // The print operation prints what's on screen, so the tab has to be showing
    if !path_eq(&rendered_path(app)?, source) {
        scanner::select_or_reopen(app, source);
        if !path_eq(&rendered_path(app)?, source) {
            let name = Path::new(source)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            return Err(format!("'{name}' has no open tab to render"));
        }
    }
    show::wait_for_render(app);

    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    print_to(app, output)?;
    Ok(output.to_string_lossy().to_string())
}

/// File > Export as PDF… and the tab context menu: save dialog defaulting
/// into the watch folder (so the export lands as its own artifact), outcome
/// on the status line. Runs on a worker thread — the dialog blocks its
/// caller, and export waits on the render. `path` None means the current
/// artifact.
pub fn export_with_dialog(app: &AppHandle, path: Option<String>) {
    let source = match path.or_else(|| app.state::<Tabs>().0.lock().unwrap().rendered_path.clone())
    {
        Some(p) => p,
        None => return,
    };
    let ext = Path::new(&source)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if NON_PRINTABLE_EXTENSIONS.contains(&ext.as_str()) {
        scanner::set_status(app, format!("export failed: can't print .{ext}"));
        return;
    }

    let stem = Path::new(&source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("artifact");
    let watch = app.state::<Dirs>().watch.read().unwrap().clone();
    let Some(picked) = app
        .dialog()
        .file()
        .set_title("Export to PDF")
        .set_directory(&watch)
        .set_file_name(format!("{stem}.pdf"))
        .add_filter("PDF document", &["pdf"])
        .blocking_save_file()
    else {
        return; // cancelled
    };
    let Ok(mut output) = picked.into_path() else { return };
    if output
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| !e.eq_ignore_ascii_case("pdf"))
        .unwrap_or(true)
    {
        output.set_extension("pdf");
    }

    match export(app, &source, &output) {
        Ok(out) => scanner::set_status(
            app,
            format!(
                "exported → {}",
                Path::new(&out).file_name().unwrap_or_default().to_string_lossy()
            ),
        ),
        Err(e) => scanner::set_status(app, format!("export failed: {e}")),
    }
}

// ---------- the AppKit print run ----------

define_class!(
    // SAFETY: NSObject has no subclassing requirements and PrintDelegate
    // implements no Drop. One instance lives per (main) thread, parked in
    // DELEGATE below, because AppKit does not retain print-op delegates.
    #[unsafe(super(NSObject))]
    #[name = "AVPrintDelegate"]
    struct PrintDelegate;

    impl PrintDelegate {
        /// contextInfo carries a boxed SyncSender back from run_print.
        #[unsafe(method(printOperationDidRun:success:contextInfo:))]
        fn did_run(&self, _op: *mut NSPrintOperation, success: bool, context: *mut c_void) {
            let tx =
                unsafe { Box::<SyncSender<Result<(), String>>>::from_raw(context.cast()) };
            let _ = tx.try_send(if success {
                Ok(())
            } else {
                Err("the print job failed".to_string())
            });
        }
    }
);

std::thread_local! {
    /// The one delegate instance, created lazily on the main thread and kept
    /// alive for the life of the app (AppKit won't retain it for us).
    static DELEGATE: std::cell::RefCell<Option<Retained<PrintDelegate>>> =
        const { std::cell::RefCell::new(None) };
}

fn delegate() -> Retained<PrintDelegate> {
    DELEGATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let this = PrintDelegate::alloc().set_ivars(());
            *slot = Some(unsafe { msg_send![super(this), init] });
        }
        slot.clone().unwrap()
    })
}

/// Dispatches the print run to the main thread and blocks for the delegate's
/// verdict. A long print budget: a many-page SQL render takes a while to spool.
fn print_to(app: &AppHandle, output: &Path) -> Result<(), String> {
    let webview = app
        .get_webview("content")
        .ok_or_else(|| "nothing rendered yet".to_string())?;
    let out = output.to_path_buf();
    let (tx, rx) = sync_channel::<Result<(), String>>(2);
    let tx_err = tx.clone();
    webview
        .with_webview(move |pw| {
            if let Err(e) = unsafe { run_print(pw.inner().cast(), &out, tx) } {
                let _ = tx_err.try_send(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(120))
        .map_err(|_| "the print job timed out".to_string())?
}

/// Main thread. NSPrintSaveJob + NSPrintJobSavingURL turn the print run into
/// a save-to-PDF; margins are the Windows print settings (0.5 in top/bottom,
/// 0.55 in sides) in points.
unsafe fn run_print(
    wk: *const WKWebView,
    output: &Path,
    tx: SyncSender<Result<(), String>>,
) -> Result<(), String> {
    let wk = &*wk;

    let info = NSPrintInfo::new();
    info.setJobDisposition(NSPrintSaveJob);
    let url = NSURL::fileURLWithPath(&NSString::from_str(&output.to_string_lossy()));
    info.dictionary().insert(NSPrintJobSavingURL, &url);
    info.setTopMargin(36.0);
    info.setBottomMargin(36.0);
    info.setLeftMargin(39.6);
    info.setRightMargin(39.6);
    info.setScalingFactor(1.0);
    info.setHorizontalPagination(NSPrintingPaginationMode::Fit);
    info.setVerticalPagination(NSPrintingPaginationMode::Automatic);

    let op = wk.printOperationWithPrintInfo(&info);
    op.setShowsPrintPanel(false);
    op.setShowsProgressPanel(false);
    // The documented WKWebView print pitfall: the operation's view starts
    // zero-sized and spools blank pages unless given a real frame first.
    if let Some(view) = op.view() {
        view.setFrame(wk.frame());
    }

    let window = wk
        .window()
        .ok_or_else(|| "the content webview has no window".to_string())?;
    let delegate = delegate();
    let delegate_obj: &AnyObject = &delegate;
    let context = Box::into_raw(Box::new(tx)) as *mut c_void;
    op.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
        &window,
        Some(delegate_obj),
        Some(sel!(printOperationDidRun:success:contextInfo:)),
        context,
    );
    Ok(())
}
