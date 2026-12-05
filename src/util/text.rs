//! UTF-16 / Win32 字符串与坐标的小工具。

/// 把 Rust 字符串转成带结尾 NUL 的 UTF-16，供 Win32 W 系列 API 使用。
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读取以 NUL 结尾的 UTF-16 缓冲区；找不到 NUL 时取整个缓冲区。
pub fn decode_utf16_z(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// 从 `LPARAM` 拆出客户区坐标（低 16 位 x，高 16 位 y，均为有符号）。
pub fn unpack_point(l: isize) -> (i32, i32) {
    ((l & 0xFFFF) as i16 as i32, ((l >> 16) & 0xFFFF) as i16 as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated() {
        let w = wide("Ab");
        assert_eq!(w, vec![0x41, 0x62, 0]);
    }

    #[test]
    fn decode_stops_at_nul() {
        let buf = [0x4E2D, 0x6587, 0, 0x41];
        assert_eq!(decode_utf16_z(&buf), "中文");
        assert_eq!(decode_utf16_z(&[0x41, 0x42]), "AB");
    }

    #[test]
    fn unpack_signed_coordinates() {
        // x = -2, y = 300
        let l = ((-2i32 as u32 & 0xFFFF) as isize) | ((300isize) << 16);
        assert_eq!(unpack_point(l), (-2, 300));
    }
}
