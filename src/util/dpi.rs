//! DPI 缩放。
//!
//! 项目里存在两种历史行为，这里显式拆开，避免重构时无意改变窗口几何：
//! - `scale`：向下取整，任务栏小窗的布局一直用它；
//! - `scale_round`：四舍五入（+48 再除 96），进程窗口与更新窗口用它。

/// 96 DPI 逻辑像素 → 当前 DPI 物理像素（向下取整）。
pub fn scale(v: i32, dpi: u32) -> i32 {
    (v * dpi as i32) / 96
}

/// 96 DPI 逻辑像素 → 当前 DPI 物理像素（四舍五入）。
pub fn scale_round(v: i32, dpi: u32) -> i32 {
    ((v * dpi as i32) + 48) / 96
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_like_the_tray_layout() {
        assert_eq!(scale(10, 120), 12);
        assert_eq!(scale(11, 120), 13); // 13.75 → 13
        assert_eq!(scale(5, 144), 7); // 7.5 → 7
    }

    #[test]
    fn rounds_like_the_process_window() {
        assert_eq!(scale_round(11, 120), 14); // 13.75 → 14
        assert_eq!(scale_round(5, 144), 8); // 7.5 → 8
        assert_eq!(scale_round(14, 96), 14);
    }
}
