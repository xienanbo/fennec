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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_px: 10,
            opacity: 235,
            show_cpu: false,
            autostart: false,
            ifaces: Vec::new(),
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let mut p = PathBuf::from(appdata);
    p.push("Fennec");
    let _ = std::fs::create_dir_all(&p);
    p.push("config.ini");
    Some(p)
}

impl Config {
    pub fn load() -> Self {
        let mut c = Config::default();
        let Some(path) = config_path() else { return c };
        let Ok(text) = std::fs::read_to_string(&path) else { return c };

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let k = k.trim();
            let v = v.trim();
            match k {
                "font_px" => c.font_px = v.parse().unwrap_or(13).clamp(9, 28),
                "opacity" => c.opacity = v.parse().unwrap_or(235),
                "show_cpu" => c.show_cpu = v == "1" || v == "true",
                "autostart" => c.autostart = v == "1" || v == "true",
                "ifaces" => {
                    c.ifaces = v
                        .split(',')
                        .filter_map(|s| u64::from_str_radix(s.trim(), 16).ok())
                        .collect();
                }
                _ => {}
            }
        }
        c
    }

    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        let ifaces: Vec<String> = self.ifaces.iter().map(|v| format!("{:X}", v)).collect();
        let text = format!(
            "; Fennec 配置\nfont_px={}\nopacity={}\nshow_cpu={}\nautostart={}\nifaces={}\n",
            self.font_px,
            self.opacity,
            self.show_cpu as u8,
            self.autostart as u8,
            ifaces.join(",")
        );
        let _ = std::fs::write(&path, text);
    }
}
