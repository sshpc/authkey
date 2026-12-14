//! 读取 Windows 系统主题（浅色 / 深色）。
//! 直接调用 advapi32 注册表 API，零 crate 依赖。

use std::ffi::c_void;
use std::time::Duration;

type Hkey = isize;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        h_key: Hkey,
        sub_key: *const u16,
        options: u32,
        sam_desired: u32,
        ph_key: *mut Hkey,
    ) -> i32;
    fn RegQueryValueExW(
        h_key: Hkey,
        value_name: *const u16,
        reserved: *mut u32,
        value_type: *mut u32,
        data: *mut u8,
        data_size: *mut u32,
    ) -> i32;
    fn RegCloseKey(h_key: Hkey) -> i32;
    fn RegNotifyChangeKeyValue(
        h_key: Hkey,
        watch_subtree: i32,
        notify_filter: u32,
        event: isize,
        asynchronous: i32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(attributes: *const c_void, manual_reset: i32, initial_state: i32, name: *const u16) -> isize;
    fn WaitForSingleObject(handle: isize, timeout: u32) -> u32;
    fn CloseHandle(handle: isize) -> i32;
}

const HKEY_CURRENT_USER: Hkey = 0x8000_0001;
const KEY_READ: u32 = 0x0002_0019;
const REG_DWORD: u32 = 4;
const REG_NOTIFY_CHANGE_LAST_SET: u32 = 0x0000_0004;
const WAIT_OBJECT_0: u32 = 0;

fn key_path() -> Vec<u16> {
    r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\"
        .encode_utf16()
        .collect()
}

/// 返回 true 表示系统当前为深色应用主题；获取失败时默认浅色（false）。
pub fn is_dark() -> bool {
    unsafe {
        let mut hkey: Hkey = 0;
        if RegOpenKeyExW(HKEY_CURRENT_USER, key_path().as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut value: u32 = 1;
        let mut size = 4u32;
        let mut ty = 0u32;
        let name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
        let result = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            &mut value as *mut u32 as *mut u8,
            &mut size,
        );
        RegCloseKey(hkey);
        if result == 0 && ty == REG_DWORD {
            value == 0
        } else {
            false
        }
    }
}

/// 后台监听系统主题变化；变化时调用回调传入最新值。
pub fn watch(on_change: Box<dyn Fn(bool) + Send>) {
    std::thread::spawn(move || unsafe {
        loop {
            let mut hkey: Hkey = 0;
            if RegOpenKeyExW(HKEY_CURRENT_USER, key_path().as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event == 0 {
                RegCloseKey(hkey);
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            RegNotifyChangeKeyValue(hkey, 0, REG_NOTIFY_CHANGE_LAST_SET, event, 1);
            let last = is_dark();
            loop {
                if WaitForSingleObject(event, 1000) == WAIT_OBJECT_0 {
                    break;
                }
            }
            let now = is_dark();
            RegCloseKey(hkey);
            CloseHandle(event);
            if now != last {
                on_change(now);
            }
        }
    });
}
