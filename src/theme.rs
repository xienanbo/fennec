//! 全局配色。任务栏小窗与进程窗口共用同一套指标颜色，避免两边各自维护。

/// (r, g, b)
pub type Rgb = (u8, u8, u8);

// ---------------------------------------------------------------- 指标语义色
pub const DOWN: Rgb = (126, 214, 140);
pub const UP: Rgb = (240, 176, 88);
pub const AUX: Rgb = (150, 150, 158);
pub const CPU: Rgb = (150, 190, 235);
pub const MEM: Rgb = (190, 160, 220);

// ---------------------------------------------------------------- 进程窗口
pub const PANEL_BG: Rgb = (28, 28, 30);
pub const CARD_BG: Rgb = (36, 36, 40);
pub const CARD_FRAME: Rgb = (80, 130, 190);
pub const TEXT: Rgb = (238, 238, 244);
pub const TEXT_MEMBER: Rgb = (226, 226, 232);
pub const TEXT_MUTED: Rgb = (150, 150, 158);
pub const HEADER: Rgb = (160, 160, 168);
pub const SELECTION: Rgb = (45, 75, 110);
pub const WHITE: Rgb = (255, 255, 255);

// 底部按钮
pub const BTN_KILL: Rgb = (120, 40, 40);
pub const BTN_KILL_HOT: Rgb = (180, 60, 60);
pub const BTN_KILL_TEXT: Rgb = (245, 220, 220);
pub const BTN: Rgb = (52, 52, 58);
pub const BTN_HOT: Rgb = (70, 70, 78);
pub const BTN_TEXT: Rgb = (210, 210, 216);
