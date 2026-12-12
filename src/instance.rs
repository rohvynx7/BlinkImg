//! Explorer starts one process per selected file. All but the first pass their
//! paths to the running window and exit.

use std::time::Duration;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

use crate::files::{File, wide};

pub const CLASS: PCWSTR = w!("BlinkImg.Window");
const TAG: usize = 0x424c_4e4b;

/// Returns `true` if another instance took the files.
pub fn hand_over(files: &[File]) -> bool {
    unsafe {
        // The handle is deliberately never closed: it marks us as running.
        let mutex = CreateMutexW(None, false, w!("Local\\BlinkImg.Running"));
        if mutex.is_err() || GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }

        let payload: Vec<u16> = files.iter().flat_map(|f| wide(f.as_os_str())).collect();
        let data = COPYDATASTRUCT {
            dwData: TAG,
            cbData: (payload.len() * 2) as u32,
            lpData: payload.as_ptr() as *mut _,
        };
        // The first instance may still be creating its window.
        for _ in 0..200 {
            if let Ok(window) = FindWindowW(CLASS, None)
                && send(window, &data)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

unsafe fn send(window: HWND, data: &COPYDATASTRUCT) -> bool {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
        let mut reply = 0;
        let sent = SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(data as *const _ as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut reply),
        );
        sent.0 != 0 && reply != 0
    }
}

/// Unpacks a `WM_COPYDATA` sent by [`hand_over`].
///
/// # Safety
/// `lparam` must be the one delivered with `WM_COPYDATA`.
pub unsafe fn receive(lparam: LPARAM) -> Option<Vec<File>> {
    use std::os::windows::ffi::OsStringExt;

    let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    if data.dwData != TAG || data.lpData.is_null() {
        return None;
    }
    let units =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2) };
    Some(
        units
            .split(|&u| u == 0)
            .filter(|s| !s.is_empty())
            .map(|s| File::from(std::path::PathBuf::from(std::ffi::OsString::from_wide(s))))
            .collect(),
    )
}
