//! macOS shell integration: Dock icon, Dock clicks and the floating call window level.

use std::ffi::{CStr, c_char};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSApplication;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Sets the macOS Dock & App Switcher icon at runtime (needed when running via `cargo run`).
pub fn set_dock_icon() {
    use objc2::AnyThread;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };

    const SIZE: u32 = 128;
    let rgba = crate::backend::icon::render_app_icon_rgba(SIZE);
    let png = encode_rgba_to_png(&rgba, SIZE, SIZE);
    let nsdata = NSData::with_bytes(&png);
    if let Some(nsimage) = NSImage::initWithData(NSImage::alloc(), &nsdata) {
        let img_size = nsimage.size();
        if img_size.width > 0.0 && img_size.height > 0.0 {
            let app = NSApplication::sharedApplication(mtm);
            // SAFETY: `nsimage` is a valid non-empty `NSImage` created on the main thread.
            unsafe {
                app.setApplicationIconImage(Some(&nsimage));
            }
        }
    }
}

static DOCK_REOPEN_REQUESTED: AtomicBool = AtomicBool::new(false);
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);

unsafe extern "C-unwind" fn handle_reopen(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
    _has_visible: Bool,
) -> Bool {
    DOCK_REOPEN_REQUESTED.store(true, Ordering::Release);
    crate::backend::wake::wake();
    Bool::YES
}

/// Cmd+Q, "Quit" of the menu bar and of the Dock would end the process at once and leave the
/// calls up on the server. The app is only told, asks the user and quits by itself when it has said
/// goodbye; a request while it is doing that is obeyed, in case it never does.
unsafe extern "C-unwind" fn handle_terminate(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
) -> usize {
    const TERMINATE_CANCEL: usize = 0;
    const TERMINATE_NOW: usize = 1;
    if QUITTING.load(Ordering::Acquire) {
        return TERMINATE_NOW;
    }
    QUIT_REQUESTED.store(true, Ordering::Release);
    crate::backend::wake::wake();
    TERMINATE_CANCEL
}

/// Restores hidden windows on a click on the Dock icon, and lets the app end in order.
///
/// WORKAROUND(winit 0.30.13): its delegate of `NSApplication` answers neither
/// `applicationShouldHandleReopen` nor `applicationShouldTerminate`, so both are added to it here.
/// Delete when it reports them as events, or takes a delegate of ours.
pub fn install_app_handlers() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: Querying `delegate` on `NSApplication` on the main thread.
        let delegate: *mut AnyObject = unsafe { msg_send![&*app, delegate] };
        if delegate.is_null() {
            return;
        }
        // SAFETY: `delegate` is a valid Objective-C object, and both functions have exactly the
        // signature that their selector and type encoding declare.
        unsafe {
            let cls = object_getClass(delegate).cast_mut();
            let reopen = std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, Bool) -> Bool,
                Imp,
            >(handle_reopen);
            let name = sel!(applicationShouldHandleReopen:hasVisibleWindows:);
            add_method(cls, name, reopen, c"B@:@B");
            let terminate = std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize,
                Imp,
            >(handle_terminate);
            add_method(cls, sel!(applicationShouldTerminate:), terminate, c"Q@:@");
        }
    });
}

unsafe extern "C" {
    fn object_getClass(obj: *const AnyObject) -> *const AnyClass;
    fn class_addMethod(cls: *mut AnyClass, name: Sel, imp: Imp, types: *const c_char) -> Bool;
}

/// Adds a method unless the class defines it already.
///
/// # Safety
/// `imp` must have the signature that `types` describes, and `cls` must be a class or null.
unsafe fn add_method(cls: *mut AnyClass, name: Sel, imp: Imp, types: &CStr) {
    // SAFETY: the caller vouches for the arguments.
    let added =
        !cls.is_null() && unsafe { class_addMethod(cls, name, imp, types.as_ptr()) }.as_bool();
    if !added {
        tracing::warn!(?name, "could not add a handler to the NSApp delegate");
    }
}

/// The app is on its way out.
pub fn set_quitting() {
    QUITTING.store(true, Ordering::Release);
}

/// Consumes a request of the OS to quit.
pub fn take_quit_requested() -> bool {
    QUIT_REQUESTED.swap(false, Ordering::AcqRel)
}

/// Consumes any pending macOS Dock icon reopen click.
pub fn take_dock_reopen_requested() -> bool {
    DOCK_REOPEN_REQUESTED.swap(false, Ordering::AcqRel)
}

/// Elevates a floating call window above all other applications, Spaces, and notifications on macOS.
pub fn elevate_floating_window(window: &dyn HasWindowHandle) {
    let handle = window.window_handle().map(|handle| handle.as_raw());
    let (Ok(RawWindowHandle::AppKit(appkit)), Some(_)) = (handle, MainThreadMarker::new()) else {
        return;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: `window` is borrowed, so its view is alive, and this is the main thread.
    unsafe {
        let ns_win: *mut AnyObject = msg_send![view, window];
        if ns_win.is_null() {
            return;
        }
        // NSStatusWindowLevel (25) floats above normal apps and notifications;
        // CanJoinAllSpaces (1 << 0) | FullScreenAuxiliary (1 << 8) keeps it visible across Spaces.
        let level: isize = 25;
        let behavior: usize = (1 << 0) | (1 << 8);
        let _: () = msg_send![ns_win, setLevel: level];
        let _: () = msg_send![ns_win, setCollectionBehavior: behavior];
        let _: () = msg_send![ns_win, setHidesOnDeactivate: Bool::NO];
        let _: () = msg_send![ns_win, orderFrontRegardless];
    }
}

/// Encodes RGBA8 pixels into an uncompressed 32-bit RGBA PNG for `NSImage`.
fn encode_rgba_to_png(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let row_bytes = (width * 4) as usize;
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for row in rgba.chunks_exact(row_bytes) {
        raw.push(0); // filter type 0 (None)
        raw.extend_from_slice(row);
    }

    // Zlib stream with stored (uncompressed) DEFLATE blocks.
    let mut zlib = Vec::with_capacity(raw.len() + 32);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut pos = 0;
    while pos < raw.len() {
        let end = (pos + 65_535).min(raw.len());
        let is_final = end == raw.len();
        let block = &raw[pos..end];
        let len = block.len() as u16;
        zlib.push(u8::from(is_final));
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
        pos = end;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    push_png_chunk(&mut out, *b"IHDR", &ihdr);
    push_png_chunk(&mut out, *b"IDAT", &zlib);
    push_png_chunk(&mut out, *b"IEND", &[]);
    out
}

fn push_png_chunk(out: &mut Vec<u8>, tag: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&tag);
    out.extend_from_slice(data);
    let crc = crc32(&tag, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(tag: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in tag.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}
