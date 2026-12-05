//! 速率格式化。放这里而不是 net.rs，是为了让进程窗口也能复用。

/// 紧凑格式：任务栏在屏幕左/右侧时横向空间不够，只保留整数和单位。
/// 竖排布局不画箭头，上传/下载靠颜色区分；这里也省掉小数和 `/s`。
pub fn fmt_rate_compact(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bps < KB * 0.95 {
        format!("{} B", bps.round() as u64)
    } else if bps < MB * 0.95 {
        format!("{} KB", (bps / KB).round() as u64)
    } else if bps < GB * 0.95 {
        format!("{} MB", (bps / MB).round() as u64)
    } else {
        format!("{} GB", (bps / GB).round() as u64)
    }
}

/// 把字节/秒格式化成人类可读文本。
pub fn fmt_rate(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bps < KB * 0.95 {
        format!("{} B/s", bps.round() as u64)
    } else if bps < MB * 0.95 {
        format!("{:.1} KB/s", bps / KB)
    } else if bps < GB * 0.95 {
        format!("{:.1} MB/s", bps / MB)
    } else {
        format!("{:.2} GB/s", bps / GB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_rate_drops_decimals_and_unit_per_second() {
        assert_eq!(fmt_rate_compact(500.4), "500 B");
        assert_eq!(fmt_rate_compact(1536.0), "2 KB");
        assert_eq!(fmt_rate_compact(12.0 * 1024.0 * 1024.0), "12 MB");
        assert_eq!(fmt_rate_compact(2.5 * 1024.0 * 1024.0 * 1024.0), "3 GB");
    }

    #[test]
    fn full_rate_keeps_one_decimal() {
        assert_eq!(fmt_rate(500.4), "500 B/s");
        assert_eq!(fmt_rate(1536.0), "1.5 KB/s");
        assert_eq!(fmt_rate(12.0 * 1024.0 * 1024.0), "12.0 MB/s");
    }
}
