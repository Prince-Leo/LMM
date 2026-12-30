use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::{
    HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};

pub(crate) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 直接通过 Win32 API 读取字符串值，避免为每次查询启动一个 `reg.exe` 子进程。
pub(crate) fn read_string(root: HKEY, subkey: &str, value: Option<&str>) -> Option<String> {
    let subkey = wide(subkey);
    let mut key: HKEY = null_mut();
    // SAFETY: `subkey` 以 NUL 结尾，`key` 可写；返回句柄在本函数内始终关闭。
    if unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        return None;
    }

    let value_name = value.map(wide);
    let value_ptr = value_name
        .as_ref()
        .map_or(null_mut(), |name| name.as_ptr() as *mut u16);
    let mut kind = 0u32;
    let mut size = 0u32;
    // SAFETY: 第一次查询只获取类型与所需字节数。
    let mut result =
        unsafe { RegQueryValueExW(key, value_ptr, null_mut(), &mut kind, null_mut(), &mut size) };
    if result != 0 || (kind != REG_SZ && kind != REG_EXPAND_SZ) || size == 0 {
        // SAFETY: `key` 是已打开的注册表句柄。
        unsafe { RegCloseKey(key) };
        return None;
    }

    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: `buffer` 至少可容纳 `size` 字节，且内存按 u16 对齐。
    result = unsafe {
        RegQueryValueExW(
            key,
            value_ptr,
            null(),
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    // SAFETY: 第二次查询结束后立即释放句柄。
    unsafe { RegCloseKey(key) };
    if result != 0 {
        return None;
    }

    let used = (size as usize / 2).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..used]);
    Some(text.trim_end_matches('\0').to_owned())
}
