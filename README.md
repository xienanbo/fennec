# Fennec

Windows 任务栏上的实时网速小窗。原生 Rust + Win32，单文件、零依赖、零运行时。
不使用 Electron / .NET / 第三方库，exe 约 360 KB，空闲时几乎不占 CPU。

```
↓ 12.4 MB/s    C 12%       ← 上排：下载 / CPU
↑ 340 KB/s     M 68%       ← 下排：上传 / 内存
```

小窗固定停在任务栏托盘区最左侧、紧挨「显示隐藏的图标」三角按钮，**底色完全透明，只显示文字**，
不注册托盘图标，不占通知区域格子。窗口位置固定、不可拖动。

## 名字与 Logo

<img src="assets/icon-512.png" width="160" alt="Fennec logo">

**Fennec** 既是项目名，也是吉祥物：一只耳廓狐。Logo 使用橙色线稿：大耳、尖脸和卷起的
尾巴用一条连贯的线概括，留白多、轮廓清楚，和程序“轻、快、只占一条任务栏”的定位一致。

- **白底不透明**：图标是纯白 `#FFFFFF` 底，不使用透明通道；放在深色或浅色壁纸上都不会
  出现黑边或半透明边缘。
- **单色线稿**：线色约 `#DA4D2D`，只靠一条粗细均匀的线表达结构，没有渐变和写实明暗；
  缩到 48px 仍然能认出耳廓狐的大耳与尾巴。
- **构图**：耳朵在上、尾巴在下，视觉重心居中；四周留白在裁切母版时统一控制。
- **干净底图**：裁切时去掉了原图右下角的水印，背景归一为纯白。

| 用途 | 色值 |
|---|---|
| 线稿 | `#DA4D2D` |
| 底色 | `#FFFFFF`（不透明） |

图标资产与生成管线：

```
assets/logo-source.png  # 1200px 清理后的白底母版（已去水印）
assets/icon-512.png     # 512px 安装用图标（白底、不透明）
tools/prepare-logo.ps1  # 1200px -> 512px，近白像素归一到纯白
tools/make-icon.ps1     # 512px -> 多尺寸 ICO（16/24/32/48/64/128/256）
```

`install.ps1` 会用 `assets\icon-512.png` 现生成多尺寸 ICO，不需要手工准备图标。

## 功能

- **四宫格实时网速**：下载、上传、CPU、内存（C / M 默认关闭，右键菜单可开）
- **标签和数值分列对齐**：箭头 / C / M 左对齐，数值（含百分比首位数字）左对齐；比例字体下
  `C` 比 `M` 窄，合并成一个字符串会让后面的数字错位，所以标签列取两者较宽者、数值列统一起点
- **尺寸恒定、不跳动**：列宽按最宽可能出现的字符串（`888.8 MB/s`、`100%`）预先算定，
  与当前数值无关；字号 10px、125% 缩放时小窗约 159×36 物理像素，刚好放进 60px 高的任务栏
- **左键点击小窗 → 进程窗口**：列出 图标 + 进程名、PID、↓、↑、CPU%、内存MB
  - **顶部四张峰值卡片**：最高下载 / 最高上传 / 最高 CPU / 最高内存，32px 大图标一行四张。
    统计的是「时间窗口内每个进程被采样到的峰值」，专门抓那种一瞬间很大、来回波动的进程；
    进程退出后峰值仍保留到窗口过期。底部「窗口 N 分钟」按钮在 1 / 3 / 5 分钟之间切换。
    只有进程窗口开着且未停止刷新时才做峰值统计，窗口关闭即释放，不常驻内存
  - **峰值卡片可点击**：点卡片会选中对应的进程行（在折叠组里会自动展开并滚到该行，
    卡片显示蓝框），再点「结束进程」即可结束它；卡片上双击不会误触发结束。
    被结束进程的峰值会立即从卡片统计中移除
  - 点小窗的哪一格，进程表就默认按哪个指标倒序：↓ 下载、↑ 上传、C CPU、M 内存
  - 点表头任意列都能排序，再点同一列切换升降序，表头有 ▲/▼ 指示
  - **按父进程树折叠成组**（对齐任务管理器）：沿 ParentProcessId 向上找到最近的非系统祖先作为
    “应用根”，根进程及其子孙归一组；组行显示 `根进程名 (N)`，↓↑/CPU/内存是整棵树的合计，
    点行首的 ▶/▼ 展开/折叠，成员行缩进显示各自的 PID 和数值；只有 1 个进程的不显示组标题
  - **多进程的子应用簇独立成组**：不同名的子进程如果自己还有子进程（WebView2、内嵌浏览器等），
    算独立应用、不并进宿主组；多个实例按根 PID 分开（两个 WebView2 家族分别显示 `(7)`、`(6)`，
    和任务管理器一致）。单进程 helper（如 crashpad_handler、conhost）仍并入父组
  - **系统 / 外壳进程是归并边界**（explorer、services、svchost、wininit、winlogon 等），
    避免所有用户程序并进 explorer、几十个服务进程并进 services；没有其他关系的同名单进程
    （如多个 RuntimeBroker、可读取的 svchost）按名字合并
  - 选中状态按组名 / PID 锁定，列表刷新重排时高亮会跟着那一组/那个进程走
  - 「停止刷新」可冻结列表；「结束进程」或双击结束进程（结束前二次确认；
    选中组标题时结束整棵进程树，确认框会写明进程数）
  - 进程图标直接取自 exe 文件本身，按路径缓存，关闭窗口时统一释放
- **右键菜单**：字号、显示 C/M、统计网卡多选、开机自启、退出（点别处自动关闭）
- **位置固定**：窗口紧贴托盘区左侧，不能拖动；右键菜单之外没有设置窗口位置的入口
- **全屏时自动隐藏**：前台窗口（全屏视频 / 全屏游戏 / 任务视图）盖满所在屏幕时小窗自动藏起来，
  退出全屏后再出现——只在任务栏之上，不会压在全屏画面上面
- 任务栏移动/隐藏、多显示器、DPI 变化、explorer 重启都能自动跟上
- 纯 Win32 分层窗口绘制，数值不变就不重绘

### 关于「点任务栏后小窗消失」

任务栏（`Shell_TrayWnd`）本身也是 topmost 窗口。点它一下，Windows 会把它提到 topmost
层顶端，把同样 topmost 的小窗压到下面——窗口还在、`IsWindowVisible` 仍为 True，只是被盖住。
程序每 250ms 检查一次 Z 序（沿 `GW_HWNDPREV` 往上找，只比对任务栏），发现任务栏跑到上面就重新
`SetWindowPos(HWND_TOPMOST)`。正常情况这条检查一次都不会触发，实测 CPU 增加为 0。

同一轮检查里还会看前台窗口：如果它（全屏视频、全屏游戏、任务视图）把自己的显示器整个盖住，
小窗就 `ShowWindow(SW_HIDE)`；盖满屏幕的窗口消失后再重新显示。任务栏、桌面等 explorer 窗口
不算，所以点击任务栏或桌面不会误触发。

## 交互速查

| 操作 | 结果 |
|---|---|
| 左键单击小窗 | 打开/前置进程窗口；点 ↓↑CM 哪一格就按哪项排序 |
| 右键小窗 | 设置菜单 |
| 点组行首的 ▶/▼ | 展开 / 折叠同名进程组 |
| 点顶部峰值卡片 | 选中峰值的那个进程（自动展开/滚动），配合「结束进程」结束它 |
| 点底部「窗口 N 分钟」 | 峰值统计窗口在 1 / 3 / 5 分钟之间切换 |
| 双击进程行 | 结束该进程（需确认）；双击组行名字 = 展开/折叠 |
| 点多列表头 | 按该列排序 / 切换升降序 |

## 资源占用（实测，125% 缩放的 1920×1080）

| 指标 | 实测 |
|---|---|
| exe 体积 | 约 360 KB |
| 小窗尺寸 | 159×36 物理像素（字号 10，125% 缩放） |
| 私有字节（平时） | 1.7 MB |
| 私有字节（首次开过进程窗口后） | 8.7 MB，之后开/关任意次都不再增长 |
| GDI 对象 | 14；打开进程窗口 27，关闭后回落，不累积 |
| 句柄 | 141 → 315（首次枚举进程后），之后恒定 |
| CPU | 空闲约 0.08 秒/十分钟；进程窗口打开时每秒枚举一次，仍 <0.1% |

## 工作原理

- **网速**：每秒一次 `GetIfTable2()`（约 30~60 微秒）取所有网卡的累计收发字节，做差分求速率。
  只统计 `OperStatus == Up` 的物理网卡（以太网/无线/WWAN），自动排除回环、隧道和虚拟网卡，
  走 SOCKS5 代理时不会重复计数。不用 WMI、不用 PDH 性能计数器、不轮询注册表。
- **绘制**：GDI 画到内存 DC，再 BitBlt 到分层窗口；字体/画笔/刷子全程复用，GDI 句柄恒定，
  不存在长时间运行后句柄耗尽的问题。
- **进程表**：每进程流量取自 `GetProcessIoCounters` 的读写增量（原因见「已知限制」），
  CPU 取自系统时间差分，内存取自进程工作集。

## 项目结构

源码目录保持干净：根目录不放 exe 和构建缓存，`target/` 被 `.gitignore` 忽略；
`dist/` 只放发布安装包，`assets/` 里只有可编辑的图标源文件：

```
fennec/
├── Cargo.toml              # 包名 fennec；仅依赖 windows-sys
├── Cargo.lock
├── .cargo/config.toml      # 固定 GNU 工具链 + 工具链自带 rust-lld
├── .gitignore
├── build.ps1               # 编译，产物只写进 target/
├── install.ps1             # 装到 C:\Program Files\Fennec（需管理员）
├── installer/
│   ├── fennec.iss          # Inno Setup 安装脚本
│   └── Fennec.ico          # 安装/快捷方式图标
├── dist/
│   └── Fennec-Setup-1.0.0.exe
├── README.md
├── assets/
│   ├── logo-source.png     # 1200px 白底线稿母版（已去水印）
│   └── icon-512.png        # 512px 安装用图标（白底、不透明）
├── tools/
│   ├── prepare-logo.ps1    # 1200px -> 512px（白底归一）
│   └── make-icon.ps1       # 512px -> 多尺寸 ICO
└── src/
    ├── main.rs             # 入口、窗口过程、App 状态
    ├── ui.rs               # 分层窗口绘制、托盘定位、全屏隐藏、右键菜单、自启
    ├── net.rs              # GetIfTable2 采样与速率计算
    ├── procs.rs            # 进程枚举、排序、结束
    └── config.rs           # %APPDATA%\Fennec\config.ini 读写
```

修改图标：替换 `assets/logo-source.png`（1200px、白底）后运行 `tools\prepare-logo.ps1`
重新生成 512px PNG；`install.ps1` 会自动把 PNG 转成多尺寸 ICO，也可以单独运行
`tools\make-icon.ps1`。

## 构建

需要 Rust stable（GNU 工具链）。**不需要 MSVC、不需要 MinGW**：
`.cargo/config.toml` 指定用工具链自带的 `rust-lld` 链接。

```powershell
.\build.ps1
```

产物位于 `target\x86_64-pc-windows-gnu\release\fennec.exe`。

> `.cargo/config.toml` 里的 linker 路径是按当前机器写死的
> （`C:/Users/41361/.rustup/...rust-lld.exe`）。换机器/换用户名后请改成自己的实际路径，
> 或安装 MSVC Build Tools 后改用默认的 `stable-x86_64-pc-windows-msvc` 工具链。

## 安装 / 升级

### 安装包（推荐）

直接运行 `dist\Fennec-Setup-1.0.0.exe`：

- 安装到 `C:\Program Files\Fennec`
- 创建开始菜单快捷方式，可选桌面快捷方式
- 可选“登录时启动”（写入 HKCU Run）
- 检测到旧版 `%APPDATA%\NetSpeedTray\config.ini` 时迁移到 `%APPDATA%\Fennec\config.ini`
- 自带卸载程序（设置 → 应用 → Fennec）
- 未签名，SmartScreen 提示时选择“更多信息 → 仍要运行”

SHA256：

```text
943C053A259EF00DB84D00FB0E57CEF20AF90989D6B26FD3A69F51537D396682
```

### 脚本安装（开发用）

```powershell
# 以管理员身份运行（会弹 UAC）
.\install.ps1 -Autostart
```

安装脚本会：

1. 停掉正在运行的 Fennec（以及旧版 NetSpeedTray）；
2. 把旧版 `%APPDATA%\NetSpeedTray\config.ini` 迁移到 `%APPDATA%\Fennec\config.ini`（新配置不存在时）；
3. 删除旧版的自启项、桌面快捷方式和 `C:\Program Files\NetSpeedTray` 目录；
4. 把 `target\...\release\fennec.exe` 复制到 `C:\Program Files\Fennec\Fennec.exe`；
5. 从 `assets\icon-512.png` 生成 16–256 共 7 档的 `Fennec.ico`；
6. 创建/更新桌面快捷方式 `Fennec.lnk`，并刷新图标缓存；
7. 按需写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Fennec` 注册开机自启
   （旧版注册项会自动迁移）；
8. **默认不启动程序**——安装脚本是提权运行的，由它拉起的程序会继承管理员权限。
   安装完成后双击桌面快捷方式启动即可（非管理员运行）。

| 参数 | 作用 |
|---|---|
| `-Autostart` | 注册开机自启；不传时旧版/现有注册项也会迁移 |
| `-Start` | 安装完立即启动（继承管理员权限，不推荐日常使用） |

**升级**：安装包直接运行新版本覆盖安装；脚本方式 `.\build.ps1` → 管理员运行 `.\install.ps1 -Autostart` → 双击桌面快捷方式重新启动。
配置和窗口位置保存在 `%APPDATA%`，升级不会丢。若换了图标但资源管理器还显示旧图，
运行一次 `ie4uinit.exe -show` 刷新图标缓存。

### 重新生成安装包

需要 Inno Setup 6：

```powershell
ISCC.exe installer\fennec.iss
```

输出 `dist\Fennec-Setup-<version>.exe`。

## 卸载

```powershell
# 1. 右键小窗 → 退出（或 Stop-Process -Name Fennec）
# 2. 删除自启项
Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name Fennec
# 3. 删除程序目录（需要管理员）和桌面快捷方式
Remove-Item 'C:\Program Files\Fennec' -Recurse -Force
Remove-Item "$env:USERPROFILE\Desktop\Fennec.lnk"
# 4.（可选）删除配置
Remove-Item "$env:APPDATA\Fennec" -Recurse -Force
```

## 配置

`%APPDATA%\Fennec\config.ini`，纯文本，可手改（程序运行时会回写）：

```ini
font_px=10       ; 逻辑像素，按 DPI 缩放，范围 9–28
opacity=120      ; 0–255（预留，当前版本未使用）
show_cpu=1       ; 1=额外显示 CPU / 内存
autostart=1      ; 仅作记录，实际以注册表为准
ifaces=          ; 空=全部网卡；或逗号分隔的网卡 LUID 十六进制
```

## 已知限制

- **每进程「网速」实际是 I/O 速率**：Windows 没有免管理员权限的按进程网络字节接口
  （ETW 的 Kernel-Network 提供程序要提权），这里用 `GetProcessIoCounters` 的读写增量代替。
  对走 socket 的进程基本准确，但会把磁盘 I/O 也算进去。
- 小窗底色用 alpha=1 的「隐形底」而不是 alpha=0：分层窗口的命中测试只对 alpha=0 放行，
  设成 0 的话只有笔画能点中，点空白处会漏到任务栏上。
- 结束系统关键进程（csrss、lsass、winlogon 等）会被拒绝；其它进程一般需要管理员权限。
- exe 没有内嵌图标资源（需要 rc 编译器）：桌面快捷方式和安装目录的 `Fennec.ico`
  使用新图标，但 exe 文件本身在资源管理器里仍是系统默认图标。
- 小窗依赖任务栏位置，任务栏自动隐藏时会贴在屏幕底/侧边缘；多显示器下跟随主任务栏。

---

## 许可

[MIT License](LICENSE)。
