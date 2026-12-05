# Fennec 架构与技术说明

> 受众：技术开发人员、代码贡献者、想理解实现取舍的同学。
> 产品理念看 [PRODUCT.md](PRODUCT.md)，用户安装使用看 [README.md](README.md)，
> 文档职责见 [DOCS.md](DOCS.md)。

## 技术目标与约束

Fennec 不是“用技术堆出来的功能”，而是反过来：先定资源和体验约束，再选实现。

- **单文件、零运行时**：最终产物只有一个 `fennec.exe`，不安装 .NET / WebView2 / VC 运行时，
  不注册服务，不常驻后台守护进程。
- **低资源**：空闲时每秒只做一次网卡采样和一次文本比较；数值不变不重绘。
- **原生行为**：任务栏四个方向、DPI 缩放、多显示器、全屏隐藏都按 Windows 自身规则处理，
  不做“假装原生”的自绘外壳。
- **默认不需要管理员权限**：提权只发生在用户主动安装/升级时。
- **可测试、可扩展**：采样、分组、排序、峰值、配置解析等纯逻辑与 Win32/GDI 分离，
  能在没有窗口的环境里跑单元测试。

当前支持 Windows 10 / 11 x64，进程按 **Per-Monitor DPI Aware V2** 运行。
非目标：跨平台、完整任务管理器替代品、防火墙/安全软件、云端账号体系。

## 技术栈与依赖

| 项 | 选择 | 原因 |
|---|---|---|
| 语言 | Rust 2021 | 内存安全、零成本抽象、单二进制 |
| 系统 API | `windows-sys 0.59` | 只生成绑定，不引入高层封装和运行时 |
| 链接器 | 工具链自带 `rust-lld` | 不要求 MSVC / MinGW，换机成本低 |
| HTTP | WinHTTP | 系统组件，无需 OpenSSL / reqwest |
| 哈希 | BCrypt | 系统组件，SHA-256 流式摘要 |
| JSON | 项目内极简解析器 | 只解析 GitHub Release 响应的少量字段 |
| 线程 | `std::thread` + 消息 | 只有更新检查/下载用后台线程，无 async 运行时 |

`Cargo.toml` 的 release profile：`opt-level = "z"`、`lto = true`、`codegen-units = 1`、
`panic = "abort"`、`strip = true`。目标是体积和启动速度，而不是极限数值性能。

## 分层架构

```
                         main.rs
              ┌────────────┼────────────┐
            tray        processes      update
              └────────────┼────────────┘
                       platform
                (taskbar / foreground / autostart / icon)
                           │
                        metrics
                  (net / rate / procs / system)
                           │
                         util
                  (text / dpi / gdi / win)
```

依赖方向只能向下：

- `util` 不依赖任何业务模块，也不持有全局状态；
- `metrics` 只把系统事实变成数值，不碰 HWND / GDI；
- `platform` 只读系统状态、做系统集成，不关心界面长什么样；
- `tray` / `processes` / `update` 是功能层，可以组合下面所有层；
- `main.rs` 只做入口和命令行模式分发，不写业务。

这条规则的价值是：想换一种绘制方式时不用动采样；想加一个指标时不用碰窗口生命周期；
纯逻辑可以在测试里直接构造输入。

### 状态模型

Win32 窗口过程没有 `self`，窗口生命周期又远长于任何一次调用，因此有两个 UI 线程单例：

- `app::APP: AtomicPtr<App>`：任务栏小窗的状态（配置、采样器、文本缓存、分层窗口缓冲）。
- `processes::VIEW: AtomicPtr<View>`：进程窗口的状态（分组、行、展开集合、峰值、图标缓存）。

它们只在 UI 线程读写；后台线程（更新检查/下载）只通过 `PostMessage` 回到 UI 线程，
不直接碰窗口状态。使用 `AtomicPtr` 而不是 `static mut`，是为了消除数据竞争隐患；
`app()` / `view()` 返回 `&'static mut` 的别名由“仅 UI 线程、不重入”的约束保证。

### 线程模型

- **UI 线程**：消息循环、两个窗口的绘制、1 秒采样定时器、250ms 位置/全屏检查。
- **更新线程**：启动 3 秒后检查 GitHub；手动检查/下载时另起线程。
- **下载进度窗口**：UI 线程上的原生 STATIC + PROGRESS + BUTTON，后台线程 PostMessage 更新百分比。
- 没有 async runtime，没有线程池，没有跨线程共享可变窗口状态。

## 模块地图

```
src/
├── main.rs                 入口与命令行模式分发
├── app.rs                  任务栏小窗全局状态 + AtomicPtr 访问
├── config.rs               %APPDATA%\Fennec\config.ini parse/serialize
├── theme.rs                全局配色（托盘与进程窗口共用）
├── util/
│   ├── text.rs             wide / decode_utf16_z / unpack_point
│   ├── dpi.rs              scale（向下取整）/ scale_round（四舍五入）
│   ├── gdi.rs              rgb / fill / frame / text / icon / DIB / FILETIME
│   └── win.rs              class_name / enable_dark_title
├── metrics/
│   ├── net.rs              GetIfTable2 网卡采样
│   ├── rate.rs             fmt_rate / fmt_rate_compact
│   ├── procs.rs            进程枚举与每进程 CPU/IO/内存
│   └── system.rs           整机 CPU / 内存采样
├── platform/
│   ├── taskbar.rs          任务栏探测与 place() 定位（含单测）
│   ├── foreground.rs       全屏检测 / Z 序 / EVENT_SYSTEM_FOREGROUND 钩子
│   ├── autostart.rs        HKCU Run 读写
│   └── icon.rs             内嵌应用图标 / exe 文件图标
├── tray/
│   ├── mod.rs              窗口生命周期、定时器、点击、定位
│   ├── layout.rs           TrayLayout（唯一布局真相）+ 字体
│   ├── render.rs           分层窗口绘制
│   └── menu.rs             右键菜单与命令分发
├── processes/
│   ├── mod.rs              View 状态与公共入口
│   ├── model.rs            分组 / 排序 / 展开 / 峰值（纯逻辑，可单测）
│   ├── layout.rs           DPI 布局、默认尺寸、命中测试
│   ├── render.rs           GDI 双缓冲绘制
│   ├── actions.rs          选择 / 展开 / 滚动 / 结束进程
│   └── window.rs           窗口创建、消息分发、刷新循环
└── update/
    ├── mod.rs              对外入口、用户提示、CLI
    ├── check.rs            GitHub Release 解析与版本比较
    ├── http.rs             WinHTTP GET（重定向/TLS/URL 白名单）
    ├── download.rs         流式下载 + 大小/哈希校验
    ├── sha256.rs           BCrypt SHA-256
    ├── progress.rs         下载进度窗口
    ├── installer.rs        更新助手、提权安装、重启
    └── json.rs             极简 JSON 解析器
```

### 想改什么，去哪里

| 需求 | 位置 |
|---|---|
| 改指标颜色/文字颜色 | `theme.rs` |
| 加一种网卡过滤规则 | `metrics/net.rs` |
| 改速率格式（小数位、单位） | `metrics/rate.rs` |
| 改进程分组/排序规则 | `processes/model.rs` |
| 改进程窗口布局/列宽 | `processes/layout.rs` |
| 改进程窗口交互 | `processes/actions.rs` |
| 改任务栏定位/横竖判断 | `platform/taskbar.rs` |
| 改小窗几何/字体 | `tray/layout.rs` |
| 改小窗绘制 | `tray/render.rs` |
| 改右键菜单 | `tray/menu.rs` |
| 改更新检查/下载/安装 | `update/` 对应子模块 |
| 改配置项 | `config.rs` + README 配置表 |

## 任务栏小窗与 Z 序

### 定时与渲染

- `TIMER_ID`（1 秒）：采样网速；`show_cpu` 打开时顺带采样整机 CPU/内存。
- `TIMER_FAST_ID`（250ms）：全屏遮挡检查、任务栏方向变化、位置同步、Z 序兜底。
- 文本先格式化成 `Vec<u16>` 缓存在 `App` 里；只有字符串变化才触发重绘。
- 绘制流程：
  1. 32bpp 自上而下 ARGB DIB + 灰度蒙版 DIB；
  2. 用 GDI 把白字画进蒙版（灰度即透明度）；
  3. 按蒙版把颜色**预乘 alpha** 写进 ARGB；
  4. `UpdateLayeredWindow` 一次提交。

背景 RGB 为 0、alpha 为 1：肉眼完全透明，但分层窗口的命中测试只对 `alpha == 0` 放行。
如果设成 0，只有笔画能点中，点空白处会漏到任务栏上。

蒙版只清当前文字格子的矩形，而不是整块缓冲；ARGB 背景用一次 32 位填充。
这两处是重构时针对 1Hz 热路径做的资源优化。

### 布局

`TrayLayout` 是任务栏小窗的唯一几何真相：渲染、点击命中、窗口定位都读它，
不再各自用 DPI 重算。布局每次在字号、DPI、横竖模式、C/M 开关变化时重建。

- 标签（↓ / ↑ / C / M）与数值分列：标签左对齐、数值左对齐，避免比例字体下 `C`/`M`
  宽度不同导致数字错位。
- 列宽按最宽可能字符串预算（`888.8 MB/s`、`100%`），所以数值变化不会改变窗口尺寸。
- 横排 2×2，竖排单列；竖排省掉箭头、小数和 `/s`，靠颜色区分上下行。

### 定位与全屏

`platform/taskbar.rs` 探测 `Shell_TrayWnd` 与 `TrayNotifyWnd`，读取 `TaskbarAl` 判断
Win11 图标是否居中，最后用 `place()` 算出目标坐标。`place()` 是纯函数，有单元测试。

全屏检测看前台窗口是否覆盖同一监视器的整个 `rcMonitor`；任务栏、桌面（`Progman` /
`WorkerW`）和本进程窗口不算。覆盖时 `ShowWindow(SW_HIDE)`，退出全屏后重新显示。

任务栏本身也是 topmost。点它一下，Windows 会把任务栏提到 topmost 层顶端，把小窗压到下面。
程序用两条机制兜底：

- 每 250ms 沿 `GW_HWNDPREV` 检查任务栏是否跑到自己上面，是就重新 `SetWindowPos(HWND_TOPMOST)`；
- 安装 `EVENT_SYSTEM_FOREGROUND` 钩子，任务栏一拿到前台就立刻把小窗提回去，
  把闪烁窗口从最多 250ms 缩短到一次窗口重排。

## 网速采样

`GetIfTable2()` 一次系统调用返回所有网卡的累计收发字节，约 30–60 微秒。只统计：

- 类型为 Ethernet / IEEE 802.11 / WWAN / WWANPP2；
- `OperStatus == Up`；
- 用户在右键菜单里选中的网卡（空 = 全部）。

差分时用 LUID 做 `HashMap` 索引，负增量按 0 处理（网卡重连会清零计数）；
新插上的网卡下一轮才开始计数，避免把历史流量算成 1 秒。速率 = 增量 / 实际时间差。

不用 WMI、不用 PDH 性能计数器、不轮询注册表——这些单次查询要几十毫秒 CPU。

## 整机 CPU / 内存

- CPU：`GetSystemTimes()` 取 idle / kernel / user 累计值，总时间取 kernel + user 增量，
  占用率 = `100 × (1 - idle_delta / total_delta)`。第一次采样只记录基线。
- 内存：`GlobalMemoryStatusEx()`，占用率 = `(total - avail) / total`。

两者都只在 `show_cpu` 打开时每秒采样一次；关闭时不产生额外调用。

## 进程窗口

### 采样

`metrics/procs.rs` 每秒一次：

1. `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` 枚举 PID / 父 PID / exe 名；
2. 对每个进程 `OpenProcess`（先 `QUERY_INFORMATION | VM_READ`，失败退回 `QUERY_LIMITED_INFORMATION`）；
3. `GetProcessTimes` 取 CPU 100ns 累计值；
4. `GetProcessIoCounters` 取读写字节；
5. `GetProcessMemoryInfo` + `PROCESS_MEMORY_COUNTERS_EX2` 取私有工作集；
6. `QueryFullProcessImageNameW` 取 exe 路径（用于图标）。

CPU% 按“增量 / 墙钟时间 / 逻辑核数”计算，并 clamp 到 0–100。
拿不到的进程（权限不足/已退出）直接跳过，不影响整表刷新。

### 分组算法

目标是对齐任务管理器的“应用”视图，而不是简单按名字合并。

1. 建立 `PID -> 样本下标`、`父 PID -> 是否有子进程` 的索引；
2. 对每个进程沿 `ParentProcessId` 向上找“应用根”，带记忆化，整轮接近 O(n)；
3. 遇到系统/外壳进程（explorer、services、svchost、wininit、winlogon、lsass、csrss、
   smss、fontdrvhost、dwm、sihost、userinit 等）就停；
4. 如果当前进程自己已有子进程、且父进程名不同，就停在当前进程——WebView2、内嵌浏览器
   这类多进程子应用簇独立成组；
5. 多进程簇按根 PID 分组（`p:<root>`），不同实例互不合并；
6. 单进程同名根按名字合并（`n:<name>`），例如多个 RuntimeBroker；
7. 组指标是成员之和，`min_pid` 取最小根 PID，成员保持采样顺序。

只有 1 个成员的组不显示组标题，直接当普通进程行；展开状态按组 key 记住，
刷新重建时不会丢。

### 排序、选中、峰值

- 排序：组按合计值、成员按各自数值；升降序由表头/点击格决定，数值相同用 PID / 名字兜底。
- 选中：组按 key、进程按 PID 记住，而不是行号；刷新重排后高亮跟着目标走。
- 峰值：每个应用每个指标一个单调队列（队头是窗口内最大值），窗口 1 / 3 / 5 分钟可切。
  每秒把整棵进程树的合计值压进队列；卡片取所有应用里的最大值。窗口关闭时整个
  `View` 释放，不常驻内存。

### 绘制与交互

- 标准窗口 + 内存 DC 双缓冲，`BitBlt` 一次上屏；
- 每帧按当前客户区重新算 `Layout`，所以最大化/跨屏/DPI 变化不会错位；
- 顶部四张卡片、表头、分组行、成员行、方向气泡、底部按钮全部由 `render.rs` 绘制；
- 命中测试在 `layout.rs`，交互在 `actions.rs`，窗口生命周期在 `window.rs`；
- 结束进程前二次确认；系统关键进程主动拒绝；结束组标题 = 结束整棵进程树。

## 自动更新

### 检查

启动约 3 秒后（或右键菜单手动触发）请求：

```
GET https://api.github.com/repos/xienanbo/fennec/releases/latest
```

从 `tag_name` 读版本，从 `assets` 里找 `Fennec-Setup.exe`（或同前缀 `.exe`），
读取 `size` 和 `digest`（`sha256:<hex>`）。版本比较是严格三段数字。

### 下载与校验

- 流式写入 `%TEMP%\Fennec\update\Fennec-Setup.part`；
- 大小上限 64 MB，JSON 响应上限 4 MB；
- 边下边算 SHA-256，大小和哈希都与 API 清单一致才改名为正式文件；
- 取消按钮/关闭窗口会置位取消标志，写入逻辑立即中止并删除临时文件。

### 应用更新

1. 主进程把自身复制到 `%TEMP%\Fennec\update\fennec-helper-<pid>.exe`；
2. 启动助手，助手等待主进程退出；
3. 助手用 `ShellExecuteEx` + `runas` 提权运行安装包（静默参数
   `/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS`）；
4. 安装完成后删除安装包，再用**普通权限**拉起新版——Inno 从提权进程启动时拿不到
   原始用户令牌，所以不能由安装器自己重启。

### 安全边界

- 只允许 HTTPS；检查地址限定 `api.github.com`（本机测试地址除外）；
- 安装包地址限定 `https://github.com/...`；
- 跟随重定向后再次检查最终域名（`github.com`、`api.github.com`、`*.githubusercontent.com`）；
- 哈希来自 GitHub API 的资产 digest，不额外维护清单文件；
- 目前没有代码签名，UAC 会显示“未知发布者”。

### 诊断

```powershell
Fennec.exe --check-update      # 0=最新 3=有更新 4=失败
Fennec.exe --download-update   # 0=下载校验成功 5=失败
```

日志：`%TEMP%\Fennec\update\update.log`。

## 关键设计决策

| 决策 | 选择 | 取舍 |
|---|---|---|
| 技术路线 | 原生 Rust + Win32 | 开发成本高于 Electron，但体积/内存/启动速度差一个数量级 |
| 绘制 | GDI + 分层窗口 | 足够画文字；不引入 Direct2D/DirectWrite 的复杂度和依赖 |
| 采样 | 1 秒轮询系统计数器 | 简单、稳定、低开销；不监听 ETW，不需要管理员 |
| 进程流量 | `GetProcessIoCounters` 增量 | 免权限；会把磁盘 I/O 算进去，是已知代理指标 |
| 进程内存 | 私有工作集 | 与任务管理器同口径；总工作集受共享 DLL 影响，不适合展示 |
| 小窗命中 | 背景 alpha=1 | 整块可点；不是完全 alpha=0，但肉眼无差异 |
| 布局 | 预先按最宽字符串算列宽 | 数值变化不跳动；代价是固定宽度略大于当前内容 |
| 状态 | UI 线程单例 + AtomicPtr | 符合 Win32 生命周期；避免 `static mut` 数据竞争 |
| DPI | 保留两种取整语义 | `tray` 用向下取整、`processes` 用四舍五入，重构时显式保留以免几何变化 |
| 依赖 | 只有 `windows-sys` | 供应链小、构建快；自己写极简 JSON/哈希封装 |

## 性能与资源

实测环境：125% 缩放的 1920×1080，Windows 11。

| 指标 | 实测 |
|---|---|
| exe 体积 | 约 540 KB |
| 小窗尺寸 | 159×36 物理像素（字号 10，125% 缩放） |
| 私有字节（平时） | 约 1.7 MB |
| 私有字节（首次开过进程窗口后） | 约 8.7 MB，之后开/关任意次都不再增长 |
| GDI 对象 | 14；打开进程窗口 27，关闭后回落，不累积 |
| 句柄 | 141 → 315（首次枚举进程后），之后恒定 |
| CPU | 空闲约 0.08 秒/十分钟；进程窗口打开时每秒枚举一次，仍低于 0.1% |

热路径上的具体做法：

- 网速采样从线性查找改为 LUID `HashMap`；
- 进程分组不再为每个进程克隆名字/exe，改为按样本下标走父链，元数据每组只克隆一次；
- 小窗蒙版只清当前文字格，ARGB 背景一次 32 位填充；
- 250ms 快定时器每轮只探测一次任务栏，位置计算复用同一份结果；
- 进程窗口绘制通过拆分借用直接引用分组数据，去掉每行 name/exe 克隆；
- 文本不变不重绘；进程窗口关闭即释放峰值、图标和字体。

GDI 刷子/画笔按需创建并立即删除，句柄数保持恒定，不随运行时间增长。

## 测试

```powershell
cargo test
```

当前 23 个单元测试，覆盖：

- 速率格式化（紧凑/完整）；
- 任务栏四方向定位（`platform/taskbar.rs`）；
- 配置解析与序列化往返；
- 进程分组（父子折叠、系统锚点、多进程子簇、同名合并）、排序、展开行、峰值队列；
- 版本比较、JSON 解析与转义；
- UTF-16 转换/解码/坐标拆包、DPI 两种取整语义。

修改纯逻辑时优先补单元测试；涉及 Win32 的行为用下面的手工矩阵验证。

### 手工测试矩阵

- 缩放：100% / 125% / 150% / 200%；
- 任务栏：顶部 / 底部 / 左侧 / 右侧，图标居左 / 居中，自动隐藏；
- 多显示器：跨屏拖动进程窗口、主副屏 DPI 不同；
- 全屏：全屏视频、全屏游戏、任务视图；
- Shell：explorer 重启、任务栏隐藏/移动；
- 进程窗口：排序、展开、峰值卡片、结束进程、停止刷新、窗口分钟切换、ESC 关闭后重开；
- 更新：`--check-update` / `--download-update`、手动检查、跳过版本、静默升级。

## 代码规范与贡献

### 模块边界

- 新代码先判断属于哪一层：系统事实（`metrics`）、系统集成（`platform`）、
  通用工具（`util`），还是某个功能窗口；不要跨层反向依赖。
- 纯数据/算法放 `model.rs` 这类不碰 HWND 的模块，并为关键分支写单元测试。
- 窗口生命周期和状态访问集中在一个模块，其他模块通过明确参数拿到需要的数据，
  不要到处 `crate::app::app()`。

### unsafe 纪律

- `unsafe` 只出现在 Win32/GDI 调用边界；能用 RAII（如 `WinHandle`）就用 RAII。
- 解引用原始指针前检查空值；返回的窗口/句柄在销毁路径统一释放。
- 修改全局状态指针时保持“仅 UI 线程访问”的约束；后台线程只用 `PostMessage`。

### 行为契约

- 用户可见的几何、颜色、文案、交互默认视为兼容性契约；重构不应改变它们。
- 需要改变交互时，同时更新 README 的交互速查和 PRODUCT 的功能映射。
- 性能改动要说明热路径和实测影响，避免“看起来更快”的微优化。

### 依赖与构建

- 除非有明确收益，不新增第三方依赖；能用系统 API 就用系统 API。
- 提交前至少跑 `cargo build` 和 `cargo test`。
- 发布前跑 `cargo build --release`，确认体积和启动行为没有退化。

## 构建与发布

### 从源码构建

需要 Rust stable（GNU 工具链）。**不需要 MSVC、不需要 MinGW**：
`.cargo/config.toml` 指定用工具链自带的 `rust-lld` 链接。

```powershell
.\build.ps1
```

产物位于 `target\x86_64-pc-windows-gnu\release\fennec.exe`。

> `.cargo/config.toml` 里的 linker 路径是按当前机器写死的
> （`C:/Users/41361/.rustup/...rust-lld.exe`）。换机器/换用户名后请改成自己的实际路径，
> 或安装 MSVC Build Tools 后改用默认的 `stable-x86_64-pc-windows-msvc` 工具链。

### 安装脚本

```powershell
# 以管理员身份运行（会弹 UAC）
.\install.ps1 -Autostart
```

脚本会停掉旧版、迁移配置、复制 exe 到 `D:\Program Files\Fennec`（没有 D: 盘时回退到
系统 Program Files）、生成多尺寸 ICO、创建桌面快捷方式、按需写
`HKCU\...\Run\Fennec`。默认不启动程序，避免继承管理员权限。

| 参数 | 作用 |
|---|---|
| `-Autostart` | 注册开机自启；不传时旧版/现有注册项也会迁移 |
| `-Start` | 安装完立即启动（继承管理员权限，不推荐日常使用） |

### 安装包

需要 Inno Setup 6；简体中文语言文件 `installer/ChineseSimplified.isl` 必须随仓库保留：

```powershell
ISCC.exe installer\fennec.iss
```

- `DefaultDirName` 由 `GetDefaultDir()` 决定：有 D: 盘时用 `D:\Program Files\Fennec`，
  否则回退到 `{autopf}\Fennec`；
- 安装/卸载界面使用简体中文；
- 不设置 `AppMutex`：避免卸载器启动时要求用户手动关闭程序；安装时用
  `CloseApplications` 关闭占用文件的程序，卸载时用 `[UninstallRun]` 执行
  `taskkill /F /IM Fennec.exe` 并删除 Run 自启项；
- 输出 `dist\Fennec-Setup-<version>.exe`。

单实例互斥量是 `Fennec.SingleInstance.v2`，而不是旧名。旧安装器的 `unins000.dat`
会保留 `AppMutex=Fennec.SingleInstance`，改名让旧检查失效；卸载自动结束交给
安装器的 `[UninstallRun] taskkill`。

### 发布

```powershell
# 首次发布前：安装 Inno Setup 6 并登录 gh
gh auth login

# 只本地编译打包
.\tools\release.ps1 -Version 1.1.2

# 提交当前工作区、推送、创建 Release 并上传 Fennec-Setup.exe
.\tools\release.ps1 -Version 1.1.2 -Publish
```

`-Publish` 是公开操作：会提交当前工作区、推送分支、创建 tag `vX.Y.Z`，并把安装包以固定名
`Fennec-Setup.exe` 上传；脚本最后会校验 GitHub API 返回的 tag 和 digest。

## 图标与品牌资产

- 矢量母版 `assets/logo.svg`：白色圆角磁贴 + 3D 橙色线稿，四角保留透明通道；
- 主色 `#FF6C2A` → `#F8501C` → `#DE320E`；磁贴底色 `#FFFFFF`，边缘高光
  `#ECEFF4`（半透明）；
- `tools/render-logo.ps1`：SVG → 1200px `assets/logo-source.png`（构建期调用
  Edge/Chrome，App 运行时不依赖）；
- `tools/prepare-logo.ps1`：1200px → 裁掉透明边距 → 512px `assets/icon-512.png`
  （满幅、保留 alpha）；
- `tools/make-icon.ps1`：512px → 16/24/32/48/64/128/256 多尺寸
  `installer/Fennec.ico`（保留 alpha）。

应用图标通过 `include_bytes!("installer/Fennec.ico")` 编进 exe，并在多尺寸 ICO 里
选最接近目标尺寸的一档；找不到时回退到 exe 同目录的 `Fennec.ico`。
进程图标用 `SHGetFileInfoW` 按 exe 路径取，按路径缓存在 `View` 里。

已知限制：exe 没有内嵌 Win32 图标资源（需要 rc 编译器），所以资源管理器里 exe 文件
本身仍显示系统默认图标；桌面快捷方式和安装目录的 `Fennec.ico` 使用新图标。

## 已知技术限制

- **每进程“网速”实际是 I/O 速率**：Windows 没有免管理员权限的按进程网络字节接口
  （ETW 的 Kernel-Network 提供程序要提权），这里用 `GetProcessIoCounters` 的读写增量代替。
  对走 socket 的进程基本准确，但会把磁盘 I/O 也算进去。
- **内存列是私有工作集，不是总工作集**：与任务管理器「内存」列同口径；总工作集把共享
  DLL/映射页也算进去，会大很多。
- **小窗底色用 alpha=1**：分层窗口的命中测试只对 alpha=0 放行，设成 0 时只有笔画能点中。
- **结束系统关键进程会被拒绝**：csrss、lsass、winlogon、svchost 等；其它进程一般需要管理员权限。
- **exe 没有内嵌图标资源**：原因见上一节。
- **任务栏方向**：小窗跟随主任务栏，上/下/左/右四个方向自动适配；任务栏自动隐藏时贴在
  屏幕底/侧边缘；多显示器下跟随主任务栏。Windows 11 原生只支持底部任务栏，左右布局需要
  系统或第三方壳支持。
- **更新未签名**：UAC 会显示“未知发布者”；更新包通过 GitHub API 的 SHA-256 digest 校验。

## 相关文档

- [README.md](README.md)：用户视角的产品介绍、安装与 FAQ
- [PRODUCT.md](PRODUCT.md)：产品理念、用户、方向与边界
- [DOCS.md](DOCS.md)：四份文档的职责与维护规则
- [LICENSE](LICENSE)：MIT
