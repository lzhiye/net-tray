//! 手写 Win32 FFI 声明（user32 / shell32 / kernel32），零第三方依赖。
#![allow(dead_code)]

use std::ffi::c_void;

pub type HWND = isize;
pub type HINSTANCE = isize;
pub type HICON = isize;
pub type HMENU = isize;
pub type HBRUSH = isize;
pub type HCURSOR = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_USER: u32 = 0x0400;
pub const WM_APP: u32 = 0x8000;
pub const HWND_MESSAGE: HWND = -3;

pub const NIM_ADD: u32 = 0x00;
pub const NIM_MODIFY: u32 = 0x01;
pub const NIM_DELETE: u32 = 0x02;
pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;

pub const MF_STRING: u32 = 0x0000;
pub const MF_GRAYED: u32 = 0x0001;
pub const MF_POPUP: u32 = 0x0010;
pub const MF_SEPARATOR: u32 = 0x0800;

pub const TPM_LEFTALIGN: u32 = 0x0000;
pub const TPM_BOTTOMALIGN: u32 = 0x0020;
pub const TPM_RETURNCMD: u32 = 0x0100;

pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

pub type WndProc = extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WndProc,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: HICON,
}

/// Shell_NotifyIcon 的 v1 布局（不含 guidItem/hBalloonIcon），基本操作足够。
#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: u32,
    pub hWnd: HWND,
    pub uID: u32,
    pub uFlags: u32,
    pub uCallbackMessage: u32,
    pub hIcon: HICON,
    pub szTip: [u16; 128],
    pub dwState: u32,
    pub dwStateMask: u32,
    pub szInfo: [u16; 256],
    pub uTimeoutOrVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
}

#[link(name = "user32")]
extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    pub fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: HWND,
        hMenu: HMENU,
        hInstance: HINSTANCE,
        lpParam: *mut c_void,
    ) -> HWND;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn GetMessageW(msg: *mut MSG, hwnd: HWND, wFilterMin: u32, wFilterMax: u32) -> i32;
    pub fn TranslateMessage(msg: *const MSG) -> i32;
    pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    pub fn PostMessageW(hwnd: HWND, msg: u32, wParam: WPARAM, lParam: LPARAM) -> i32;
    pub fn DestroyWindow(hwnd: HWND) -> i32;
    pub fn PostQuitMessage(nExitCode: i32);
    pub fn CreatePopupMenu() -> HMENU;
    pub fn AppendMenuW(hMenu: HMENU, uFlags: u32, uID: usize, uItem: *const u16) -> i32;
    pub fn TrackPopupMenu(
        hMenu: HMENU,
        uFlags: u32,
        x: i32,
        y: i32,
        nReserved: i32,
        hWnd: HWND,
        prc: *mut c_void,
    ) -> i32;
    pub fn DestroyMenu(hMenu: HMENU) -> i32;
    pub fn GetCursorPos(lpPoint: *mut POINT) -> i32;
    pub fn SetForegroundWindow(hwnd: HWND) -> i32;
    pub fn CreateIcon(
        hInstance: HINSTANCE,
        nWidth: i32,
        nHeight: i32,
        cPlanes: i32,
        cBitsPixel: i32,
        lpbANDbits: *const u8,
        lpbXORbits: *const u8,
    ) -> HICON;
    pub fn DestroyIcon(hIcon: HICON) -> i32;
    pub fn OpenClipboard(hWndNewOwner: HWND) -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn SetClipboardData(uFormat: u32, hMem: isize) -> isize;
    pub fn CloseClipboard() -> i32;
}

#[link(name = "shell32")]
extern "system" {
    pub fn Shell_NotifyIconW(msg: u32, data: *const NOTIFYICONDATAW) -> i32;
    pub fn ShellExecuteW(
        hwnd: HWND,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShow: i32,
    ) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetLastError() -> u32;
    pub fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> isize;
    pub fn GlobalLock(hMem: isize) -> *mut c_void;
    pub fn GlobalUnlock(hMem: isize) -> i32;
    pub fn GlobalFree(hMem: isize) -> isize;
    pub fn LocalFree(hMem: isize) -> isize;
}

// ---- 注册表（advapi32）：开机自启动用 HKCU Run 键 ----
pub const HKEY_CURRENT_USER: isize = 0x8000_0002;
pub const KEY_QUERY_VALUE: u32 = 0x0001;
pub const KEY_SET_VALUE: u32 = 0x0002;
pub const REG_SZ: u32 = 1;
/// 开机自启动键路径（HKCU 下）与值名
pub const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const RUN_VALUE_NAME: &str = "net-tray";

#[link(name = "advapi32")]
extern "system" {
    pub fn RegOpenKeyExW(
        hKey: isize,
        subKey: *const u16,
        options: u32,
        access: u32,
        result: *mut isize,
    ) -> i32;
    pub fn RegQueryValueExW(
        hKey: isize,
        lpValueName: *const u16,
        lpReserved: *mut u32,
        lpType: *mut u32,
        lpData: *mut u8,
        lpcbData: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(
        hKey: isize,
        lpValueName: *const u16,
        lpReserved: *mut u32,
        dwType: u32,
        lpData: *const u8,
        cbData: u32,
    ) -> i32;
    pub fn RegDeleteValueW(hKey: isize, lpValueName: *const u16) -> i32;
    pub fn RegCloseKey(hKey: isize) -> i32;
    pub fn OpenProcessToken(
        ProcessHandle: isize,
        DesiredAccess: u32,
        TokenHandle: *mut isize,
    ) -> i32;
    pub fn GetTokenInformation(
        TokenHandle: isize,
        TokenInformationClass: u32,
        TokenInformation: *mut u8,
        TokenInformationLength: u32,
        ReturnLength: *mut u32,
    ) -> i32;
    pub fn ConvertSidToStringSidW(Sid: *const u8, StringSid: *mut *mut u16) -> i32;
}
