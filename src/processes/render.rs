//! 进程窗口绘制。所有 GDI 操作集中在这里，数据来自 `View`（只读）。

use std::collections::{HashMap, HashSet};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::metrics::rate::fmt_rate;
use crate::platform::icon::exe_icon;
use crate::theme;
use crate::util::gdi::{
    color, draw_icon, draw_text_cell, draw_text_flags, fill_rect, frame_rect,
};

use super::layout::{Layout, IDX_KILL, IDX_REFRESH, IDX_WINDOW};
use super::model::{self, Group, Line, Sel, SortKey, TileData};
use super::View;

/// 一次绘制所需的只读视图 + 图标缓存（可变）。
struct Ctx<'a> {
    dc: HDC,
    w: i32,
    h: i32,
    lay: Layout,
    font: HFONT,
    font_small: HFONT,
    font_big: HFONT,
    groups: &'a [Group],
    lines: &'a [Line],
    expanded: &'a HashSet<String>,
    icons: &'a mut HashMap<String, HICON>,
    icons_big: &'a mut HashMap<String, HICON>,
    sel_idx: i32,
    scroll: i32,
    key: SortKey,
    asc: bool,
    hot: usize,
    window_min: u64,
    auto: bool,
}

unsafe fn ensure_backbuffer(v: &mut View, hdc: HDC, w: i32, h: i32) {
    if v.memdc.is_null() || v.buf_w != w || v.buf_h != h {
        if !v.memdc.is_null() {
            SelectObject(v.memdc, v.memold);
            DeleteObject(v.membmp as _);
            DeleteDC(v.memdc);
        }
        v.memdc = CreateCompatibleDC(hdc);
        v.membmp = CreateCompatibleBitmap(hdc, w, h);
        v.memold = SelectObject(v.memdc, v.membmp as _);
        v.buf_w = w;
        v.buf_h = h;
    }
}

pub(super) unsafe fn draw(v: &mut View) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(v.hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(v.hwnd, &mut rc);
    let w = rc.right;
    let h = rc.bottom;
    if w <= 0 || h <= 0 {
        EndPaint(v.hwnd, &ps);
        return;
    }

    // 尺寸 / DPI 会随最大化、跨屏拖动变化，每帧按当前客户区重算一次布局
    let lay = Layout::new(v.dpi, w, h);
    v.lay = lay;

    ensure_backbuffer(v, hdc, w, h);
    let dc = v.memdc;

    fill_rect(dc, &rc, color(theme::PANEL_BG));
    SetBkMode(dc, TRANSPARENT as i32);

    let n = v.lines.len() as i32;
    let rows = lay.rows.max(1);
    let max_scroll = (n - rows).max(0);
    if v.scroll > max_scroll {
        v.scroll = max_scroll;
    }

    let sel_idx = model::selected_line(&v.lines, &v.groups, &v.sel)
        .map(|i| i as i32)
        .unwrap_or(-1);
    let tiles = model::current_tiles(&v.peaks);

    // 拆分借用：groups/lines 只读，图标缓存可变，二者互不重叠。
    let View {
        groups,
        lines,
        expanded,
        sel,
        key,
        asc,
        hot,
        scroll,
        window_min,
        auto,
        icons,
        icons_big,
        font,
        font_small,
        font_big,
        ..
    } = v;
    let groups: &[Group] = groups;
    let lines: &[Line] = lines;
    let expanded: &HashSet<String> = expanded;
    let sel: &Sel = sel;

    let sel_key: Option<&str> = match sel {
        Sel::Group(k) => Some(k.as_str()),
        Sel::Pid(pid) => groups
            .iter()
            .find(|g| g.members.iter().any(|p| p.pid == *pid))
            .map(|g| g.key.as_str()),
        Sel::None => None,
    };

    let mut ctx = Ctx {
        dc,
        w,
        h,
        lay,
        font: *font,
        font_small: *font_small,
        font_big: *font_big,
        groups,
        lines,
        expanded,
        icons,
        icons_big,
        sel_idx,
        scroll: *scroll,
        key: *key,
        asc: *asc,
        hot: *hot,
        window_min: *window_min,
        auto: *auto,
    };

    ctx.paint_tiles(&tiles, sel_key);
    ctx.paint_header();
    ctx.paint_rows();
    ctx.paint_dir_bubble();
    ctx.paint_footer();

    BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    EndPaint(v.hwnd, &ps);
}

impl Ctx<'_> {
    unsafe fn paint_tiles(&mut self, tiles: &[TileData; 4], sel_key: Option<&str>) {
        let lay = self.lay;
        let tm = lay.tile_margin;
        let tg = lay.tile_gap;
        let tile_w = (self.w - tm * 2 - tg * 3) / 4;
        let icon_tile = lay.icon_tile;
        let txt_x = lay.s(52);
        for (i, t) in tiles.iter().enumerate() {
            let x = tm + i as i32 * (tile_w + tg);
            let card = RECT {
                left: x,
                top: lay.s(2),
                right: x + tile_w,
                bottom: lay.tile_h - lay.s(2),
            };
            fill_rect(self.dc, &card, color(theme::CARD_BG));
            if !t.key.is_empty() && sel_key == Some(t.key.as_str()) {
                frame_rect(self.dc, &card, color(theme::CARD_FRAME));
            }

            let hicon = exe_icon(self.icons_big, &t.exe, true);
            draw_icon(
                self.dc,
                hicon,
                x + lay.s(10),
                (lay.tile_h - icon_tile) / 2,
                icon_tile,
            );

            SelectObject(self.dc, self.font_small);
            SetTextColor(self.dc, color(theme::AUX));
            draw_text_cell(
                self.dc,
                t.caption,
                x + txt_x,
                lay.s(2),
                tile_w - txt_x - lay.s(6),
                lay.s(16),
            );
            SelectObject(self.dc, self.font);
            SetTextColor(self.dc, color(theme::TEXT));
            draw_text_cell(
                self.dc,
                &t.name,
                x + txt_x,
                lay.s(16),
                tile_w - txt_x - lay.s(6),
                lay.s(21),
            );
            SelectObject(self.dc, self.font_big);
            SetTextColor(self.dc, t.color);
            draw_text_cell(
                self.dc,
                &t.value,
                x + txt_x,
                lay.s(37),
                tile_w - txt_x - lay.s(6),
                lay.s(24),
            );
        }
    }

    unsafe fn paint_header(&self) {
        let lay = self.lay;
        SetTextColor(self.dc, color(theme::HEADER));
        SelectObject(self.dc, self.font_small);
        let key = self.key;
        let asc = self.asc;
        let arrow = |k: SortKey| -> &'static str {
            if k != key {
                ""
            } else if asc {
                " ▲"
            } else {
                " ▼"
            }
        };
        let name_w = lay.x_pid - lay.x_name_group - lay.s(4);
        draw_text_cell(
            self.dc,
            &format!("进程{}", arrow(SortKey::Name)),
            lay.x_name_group,
            lay.tile_h,
            name_w,
            lay.head_h,
        );
        draw_text_cell(
            self.dc,
            &format!("PID{}", arrow(SortKey::Pid)),
            lay.x_pid,
            lay.tile_h,
            lay.w_pid,
            lay.head_h,
        );
        draw_text_cell(
            self.dc,
            &format!("↓{}", arrow(SortKey::Down)),
            lay.x_down,
            lay.tile_h,
            lay.w_down,
            lay.head_h,
        );
        draw_text_cell(
            self.dc,
            &format!("↑{}", arrow(SortKey::Up)),
            lay.x_up,
            lay.tile_h,
            lay.w_up,
            lay.head_h,
        );
        draw_text_cell(
            self.dc,
            &format!("CPU%{}", arrow(SortKey::Cpu)),
            lay.x_cpu,
            lay.tile_h,
            lay.w_cpu,
            lay.head_h,
        );
        draw_text_cell(
            self.dc,
            &format!("内存MB{}", arrow(SortKey::Mem)),
            lay.x_mem,
            lay.tile_h,
            lay.w_mem,
            lay.head_h,
        );

        SelectObject(self.dc, self.font);
    }

    unsafe fn paint_rows(&mut self) {
        let lay = self.lay;
        let rows = lay.rows.max(1);
        let n = self.lines.len() as i32;
        let name_w = lay.x_pid - lay.x_name_group - lay.s(4);

        for r in 0..rows {
            let idx = r + self.scroll;
            if idx >= n {
                break;
            }
            let y = lay.tile_h + lay.head_h + r * lay.row_h;
            let rowrect = RECT {
                left: 0,
                top: y,
                right: self.w,
                bottom: y + lay.row_h,
            };
            if idx == self.sel_idx {
                fill_rect(self.dc, &rowrect, color(theme::SELECTION));
            }

            match self.lines[idx as usize] {
                // 组标题：三角 + 图标 + "名字 (N)"，四项指标是成员之和
                Line::Group(gi) => {
                    let g = &self.groups[gi];
                    let count = g.members.len();
                    let is_open = self.expanded.contains(&g.key);

                    SetTextColor(self.dc, color(theme::TEXT_MUTED));
                    draw_text_cell(
                        self.dc,
                        if is_open { "▼" } else { "▶" },
                        lay.x_chev,
                        y,
                        lay.s(14),
                        lay.row_h,
                    );

                    let hicon = exe_icon(self.icons, &g.exe, false);
                    draw_icon(
                        self.dc,
                        hicon,
                        lay.x_icon_group,
                        y + (lay.row_h - lay.icon_row) / 2,
                        lay.icon_row,
                    );

                    SetTextColor(self.dc, color(theme::TEXT));
                    draw_text_cell(
                        self.dc,
                        &format!("{} ({})", g.name, count),
                        lay.x_name_group,
                        y,
                        name_w,
                        lay.row_h,
                    );
                    // 组没有单一 PID，PID 列留空

                    SetTextColor(self.dc, color(theme::DOWN));
                    draw_text_cell(self.dc, &fmt_rate(g.down_bps), lay.x_down, y, lay.w_down, lay.row_h);
                    SetTextColor(self.dc, color(theme::UP));
                    draw_text_cell(self.dc, &fmt_rate(g.up_bps), lay.x_up, y, lay.w_up, lay.row_h);
                    SetTextColor(self.dc, color(theme::CPU));
                    draw_text_cell(
                        self.dc,
                        &format!("{:.1}", g.cpu),
                        lay.x_cpu,
                        y,
                        lay.w_cpu,
                        lay.row_h,
                    );
                    SetTextColor(self.dc, color(theme::MEM));
                    draw_text_cell(
                        self.dc,
                        &format!("{:.1}", g.mem_mb),
                        lay.x_mem,
                        y,
                        lay.w_mem,
                        lay.row_h,
                    );
                }
                // 组内成员：展开后缩进显示
                Line::Member(gi, mi) => {
                    let group = &self.groups[gi];
                    let multi = group.members.len() > 1;
                    let p = &group.members[mi];
                    let (ix, nx) = if multi {
                        (lay.x_icon_member, lay.x_name_member)
                    } else {
                        (lay.x_icon_group, lay.x_name_group)
                    };

                    let hicon = exe_icon(self.icons, &p.exe, false);
                    draw_icon(
                        self.dc,
                        hicon,
                        ix,
                        y + (lay.row_h - lay.icon_row) / 2,
                        lay.icon_row,
                    );

                    SetTextColor(self.dc, color(theme::TEXT_MEMBER));
                    draw_text_cell(
                        self.dc,
                        &p.name,
                        nx,
                        y,
                        lay.x_pid - nx - lay.s(4),
                        lay.row_h,
                    );
                    SetTextColor(self.dc, color(theme::TEXT_MUTED));
                    draw_text_cell(
                        self.dc,
                        &p.pid.to_string(),
                        lay.x_pid,
                        y,
                        lay.w_pid,
                        lay.row_h,
                    );

                    SetTextColor(self.dc, color(theme::DOWN));
                    draw_text_cell(self.dc, &fmt_rate(p.down_bps), lay.x_down, y, lay.w_down, lay.row_h);
                    SetTextColor(self.dc, color(theme::UP));
                    draw_text_cell(self.dc, &fmt_rate(p.up_bps), lay.x_up, y, lay.w_up, lay.row_h);
                    SetTextColor(self.dc, color(theme::CPU));
                    draw_text_cell(
                        self.dc,
                        &format!("{:.1}", p.cpu),
                        lay.x_cpu,
                        y,
                        lay.w_cpu,
                        lay.row_h,
                    );
                    SetTextColor(self.dc, color(theme::MEM));
                    draw_text_cell(
                        self.dc,
                        &format!("{:.1}", p.mem_mb),
                        lay.x_mem,
                        y,
                        lay.w_mem,
                        lay.row_h,
                    );
                }
            }
        }
    }

    /// 选中项被滚出视窗时，在列表右上/右下画一个方向气泡；
    /// 选中项回到视窗内自动消失。
    unsafe fn paint_dir_bubble(&mut self) {
        if self.sel_idx < 0 {
            return;
        }
        let lay = self.lay;
        let rows = lay.rows.max(1);
        let above = self.sel_idx < self.scroll;
        let below = self.sel_idx >= self.scroll + rows;
        if !(above || below) {
            return;
        }

        let bw = lay.s(26);
        let bh = lay.s(36);
        let margin = lay.s(10);
        let x = self.w - bw - margin;
        let list_top = lay.tile_h + lay.head_h;
        let list_bottom = self.h - lay.foot_h;
        let mut y = if above {
            list_top + margin
        } else {
            list_bottom - bh - margin
        };
        if y + bh > list_bottom - margin {
            y = (list_bottom - bh - margin).max(list_top + margin);
        }

        // 气泡内部放选中项的进程图标；进程没有 exe 路径时留纯色水滴
        let exe = match self.lines[self.sel_idx as usize] {
            Line::Group(gi) => self.groups[gi].exe.as_str(),
            Line::Member(gi, mi) => self.groups[gi].members[mi].exe.as_str(),
        };
        let hicon = exe_icon(self.icons, exe, false);
        self.dir_bubble(x, y, bw, bh, above, hicon);
    }

    /// 列表右上/右下的水滴形方向气泡：尖端朝向选中项所在方向，内部放选中项的进程图标。
    /// 圆形身体 + 覆盖上半圆的三角尖端，同色无描边，合成一个完整水滴。
    /// 底色用选中行的高亮色，保持视觉一致。
    unsafe fn dir_bubble(&self, x: i32, y: i32, bw: i32, bh: i32, up: bool, icon: HICON) {
        let fill = CreateSolidBrush(color(theme::SELECTION));
        let old_brush = SelectObject(self.dc, fill);
        let old_pen = SelectObject(self.dc, GetStockObject(NULL_PEN));

        let circle_top = if up { y + bh - bw } else { y };
        Ellipse(self.dc, x, circle_top, x + bw, circle_top + bw);

        let cx = x + bw / 2;
        let widest_y = circle_top + bw / 2;
        let tip_y = if up { y } else { y + bh };
        let pts = [
            POINT { x: cx, y: tip_y },
            POINT { x, y: widest_y },
            POINT { x: x + bw, y: widest_y },
        ];
        Polygon(self.dc, pts.as_ptr(), 3);

        SelectObject(self.dc, old_pen);
        SelectObject(self.dc, old_brush);
        DeleteObject(fill as _);

        if !icon.is_null() {
            // 图标塞进圆形身体里，留一圈选中色作为边框
            let isz = bw * 7 / 10;
            let ix = x + (bw - isz) / 2;
            let iy = circle_top + (bw - isz) / 2;
            draw_icon(self.dc, icon, ix, iy, isz);
        }
    }

    unsafe fn paint_footer(&self) {
        let lay = self.lay;
        let (b1x, b1w) = lay.b1;
        let (b2x, b2w) = lay.b2;
        let (b3x, b3w) = lay.b3;
        self.button(IDX_KILL, b1x, lay.btn_y, b1w, lay.btn_h, "结束进程", true);
        let toggle_label = if self.auto { "停止刷新" } else { "继续刷新" };
        self.button(IDX_REFRESH, b2x, lay.btn_y, b2w, lay.btn_h, toggle_label, false);
        let win_label = format!("窗口 {} 分钟", self.window_min);
        self.button(IDX_WINDOW, b3x, lay.btn_y, b3w, lay.btn_h, &win_label, false);
    }

    unsafe fn button(
        &self,
        id: usize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        label: &str,
        primary: bool,
    ) {
        let (bgc, fgc) = if self.hot == id {
            if primary {
                (color(theme::BTN_KILL_HOT), color(theme::WHITE))
            } else {
                (color(theme::BTN_HOT), color(theme::WHITE))
            }
        } else if primary {
            (color(theme::BTN_KILL), color(theme::BTN_KILL_TEXT))
        } else {
            (color(theme::BTN), color(theme::BTN_TEXT))
        };
        let r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        fill_rect(self.dc, &r, bgc);
        SetTextColor(self.dc, fgc);
        let mut tr = r;
        tr.left += 4;
        tr.right -= 4;
        draw_text_flags(
            self.dc,
            label,
            &mut tr,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
        );
    }
}
