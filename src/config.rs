// 极简 INI 配置，放在 %APPDATA%\Fennec\config.ini
// 不用 serde，省掉一整棵依赖树。

use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub font_px: i32,
    pub opacity: u8,
    pub show_cpu: bool, // 是否显示 CPU/内存
    pub autostart: bool,
    pub ifaces: Vec<u64>, // 选中的网卡 LUID；空 = 全部

    pub update_check: bool,          // 每次启动检查更新
    pub update_skip_version: String, // 用户选择跳过的版本
    pub update_api: String,          // 覆盖检查地址（仅用于测试）
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_px: 10,
            opacity: 235,
            show_cpu: false,
            autostart: false,
            ifaces: Vec::new(),
            update_check: true,
            update_skip_version: String::new(),
            update_api: String::new(),
        }
    }
}

/// %APPDATA%\Fennec；没有 APPDATA 环境变量时返回 None。
pub fn data_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Fennec"))
}

pub fn config_path() -> Option<PathBuf> {
    data_dir().map(|p| p.join("config.ini"))
}

impl Config {
    pub fn load() -> Self {
        let Some(path) = config_path() else {
            return Config::default();
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Config::default();
        };
        Self::parse(&text)
    }

    fn parse(text: &str) -> Self {
        let mut c = Config::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "font_px" => c.font_px = v.parse().unwrap_or(13).clamp(9, 28),
                "opacity" => c.opacity = v.parse().unwrap_or(235),
                "show_cpu" => c.show_cpu = parse_bool(v),
                "autostart" => c.autostart = parse_bool(v),
                "ifaces" => {
                    c.ifaces = v
                        .split(',')
                        .filter_map(|s| u64::from_str_radix(s.trim(), 16).ok())
                        .collect();
                }
                "update_check" => c.update_check = parse_bool(v),
                "update_skip_version" => c.update_skip_version = v.to_string(),
                "update_api" => c.update_api = v.to_string(),
                _ => {}
            }
        }
        c
    }

    fn serialize(&self) -> String {
        let ifaces: Vec<String> = self.ifaces.iter().map(|v| format!("{:X}", v)).collect();
        format!(
            "; Fennec 配置\nfont_px={}\nopacity={}\nshow_cpu={}\nautostart={}\nifaces={}\nupdate_check={}\nupdate_skip_version={}\nupdate_api={}\n",
            self.font_px,
            self.opacity,
            self.show_cpu as u8,
            self.autostart as u8,
            ifaces.join(","),
            self.update_check as u8,
            self.update_skip_version,
            self.update_api
        )
    }

    pub fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, self.serialize());
    }
}

fn parse_bool(v: &str) -> bool {
    v == "1" || v == "true"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_invalid_keys_keep_defaults() {
        let c = Config::parse("; comment\nfont_px=30\nopacity=x\nunknown=1\n");
        assert_eq!(c.font_px, 28); // clamp 到上限
        assert_eq!(c.opacity, 235); // 非法值回退
        assert!(c.update_check); // 未出现时保持默认 true
        assert!(c.ifaces.is_empty());
    }

    #[test]
    fn ifaces_are_hex_and_roundtrip() {
        let mut c = Config::default();
        c.ifaces = vec![0x1A2B, 0xFF];
        let back = Config::parse(&c.serialize());
        assert_eq!(back.ifaces, c.ifaces);
        assert!(c.serialize().contains("ifaces=1A2B,FF"));
    }
}
