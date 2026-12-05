//! 与业务无关的通用小工具：字符串、DPI、GDI、Win32 窗口杂项。
//!
//! 这一层不持有任何全局状态，也不依赖 `App` / 窗口模型，方便单独复用和测试。

pub mod dpi;
pub mod gdi;
pub mod text;
pub mod win;
