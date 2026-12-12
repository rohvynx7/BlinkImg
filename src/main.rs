#![windows_subsystem = "windows"]

mod app;
mod decode;
mod files;
mod gfx;
mod instance;
mod loader;
mod splash;
mod timing;
mod view;

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, Result, w};

use app::App;
use files::File;
use loader::{Job, Loader};

/// Largest texture side every Windows 11 GPU can take.
const MAX_TEXTURE: u32 = 16384;

/// How long to hold the window back for something to show in it.
const FIRST_PICTURE_WAIT: Duration = Duration::from_millis(250);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Messages can arrive while a handler is already running (window functions
/// that send messages back to us); those are ignored rather than re-entered.
fn with_app(action: impl FnOnce(&mut App)) {
    APP.with(|cell| {
        if let Ok(mut app) = cell.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            action(app);
        }
    });
}

fn point(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xffff) as i16 as i32,
        ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    )
}

fn pointf(lparam: LPARAM) -> (f32, f32) {
    let (x, y) = point(lparam);
    (x as f32, y as f32)
}

fn dropped(drop: HDROP) -> Vec<File> {
    use std::os::windows::ffi::OsStringExt;

    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    let found = (0..count)
        .filter_map(|i| {
            let length = unsafe { DragQueryFileW(drop, i, None) } as usize;
            let mut name = vec![0u16; length + 1];
            unsafe { DragQueryFileW(drop, i, Some(&mut name)) };
            let path = PathBuf::from(std::ffi::OsString::from_wide(&name[..length]));
            files::is_image(&path).then(|| File::from(path))
        })
        .collect();
    unsafe { DragFinish(drop) };
    found
}

extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            unsafe { BeginPaint(window, &mut paint) };
            with_app(App::paint);
            let _ = unsafe { EndPaint(window, &paint) };
        }
        loader::WM_DECODED => with_app(App::decoded),
        app::WM_LISTED => with_app(App::folder_listed),
        WM_TIMER if wparam.0 == app::ANIMATION_TIMER => with_app(App::animate),
        WM_KEYDOWN => with_app(|a| a.key(VIRTUAL_KEY(wparam.0 as u16))),
        WM_MOUSEWHEEL => {
            let (x, y) = point(lparam);
            let mut at = POINT { x, y };
            let _ = unsafe { ScreenToClient(window, &mut at) };
            let notches = (wparam.0 >> 16) as i16 as f32 / 120.0;
            with_app(|a| a.wheel(notches, (at.x as f32, at.y as f32)));
        }
        WM_LBUTTONDOWN => with_app(|a| a.mouse_down(pointf(lparam))),
        WM_MOUSEMOVE => with_app(|a| a.mouse_move(pointf(lparam))),
        WM_LBUTTONUP => with_app(|a| a.mouse_up(pointf(lparam))),
        WM_LBUTTONDBLCLK => with_app(|a| a.double_click(pointf(lparam))),
        WM_COPYDATA => {
            let Some(found) = (unsafe { instance::receive(lparam) }) else {
                return LRESULT(0);
            };
            with_app(|a| a.open(found, true));
            unsafe {
                if IsIconic(window).as_bool() {
                    let _ = ShowWindow(window, SW_RESTORE);
                }
                let _ = SetForegroundWindow(window);
            }
            return LRESULT(1);
        }
        WM_DROPFILES => {
            let found = dropped(HDROP(wparam.0 as _));
            with_app(|a| a.open(found, false));
        }
        WM_DPICHANGED => {
            // SAFETY: Windows passes a RECT with this message.
            let r = unsafe { *(lparam.0 as *const RECT) };
            let _ = unsafe {
                SetWindowPos(
                    window,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            with_app(App::dpi_changed);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn create_window() -> Result<HWND> {
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            // Resource id 1 is where the build script puts the icon.
            hIcon: LoadIconW(Some(module.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // Same shade as the canvas, so there is no flash before first paint.
            hbrBackground: CreateSolidBrush(COLORREF(0x0016_1312)),
            lpszClassName: instance::CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);

        let mut work = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let (width, height) = (work.right - work.left, work.bottom - work.top);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            instance::CLASS,
            w!("BlinkImg"),
            WS_OVERLAPPEDWINDOW,
            work.left + width / 10,
            work.top + height / 10,
            width * 4 / 5,
            height * 4 / 5,
            None,
            None,
            Some(module.into()),
            None,
        )?;
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        );
        DragAcceptFiles(window, true);
        // The opening animation would delay the picture by a fifth of a second.
        let instant = BOOL(1);
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&instant as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        );
        Ok(window)
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut opened = Vec::new();
    let mut timing = None;
    while let Some(arg) = args.next() {
        if arg == "--timing" {
            timing = args.next().map(|p| timing::Timing::new(p.into()));
        } else {
            opened.push(files::absolute(arg.into()));
        }
    }
    if instance::hand_over(&opened) {
        return Ok(());
    }

    // Start decoding before the window and the GPU device exist.
    let loader = Loader::new(MAX_TEXTURE);
    if let [only] = opened.as_slice() {
        loader.request(
            [false, true]
                .map(|full| Job {
                    file: only.clone(),
                    full,
                })
                .to_vec(),
        );
    }

    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let window = create_window()?;
    loader.attach(window);

    let mut first = None;
    if opened.len() == 1 {
        first = loader.wait(FIRST_PICTURE_WAIT);
        if let Some(image) = first.as_ref().and_then(|done| done.image.as_ref()) {
            let _ = unsafe { ShowWindow(window, SW_SHOWDEFAULT) };
            splash::paint(window, image);
        }
    }

    let mut app = App::new(window, loader, timing)?;
    app.open(opened, false);
    if let Some(done) = first {
        app.accept(done);
    }
    // Pick up anything that finished before the window could be notified.
    app.decoded();
    APP.set(Some(app));

    unsafe {
        let _ = ShowWindow(window, SW_SHOWDEFAULT);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    APP.set(None);
    Ok(())
}
