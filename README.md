# Fennec

Windows 任务栏上的实时网速小窗。原生 Rust + Win32，单文件、零依赖、零运行时。
不使用 Electron / .NET / 第三方库，exe 约 540 KB（内嵌图标和自动更新模块），空闲时几乎不占 CPU。

```
↓ 12.4 MB/s    C 12%       ← 任务栏在顶部/底部：2×2
↑ 340 KB/s     M 68%

12 MB                      ← 任务栏在左侧/右侧：单列
340 KB                        上传、下载、C、M
C 12%
M 68%
```

小窗紧贴任务栏显示，**底色完全透明，只显示文字**，不注册托盘图标，不占通知区域格子。
位置随任务栏自动调整：图标居左时贴在托盘区左侧；Win11 图标居中时停在任务栏最左侧。
任务栏在屏幕左侧/右侧时，四宫格改成单列紧凑模式。窗口固定、不可拖动。

## 名字与 Logo

<img src="assets/icon-512.png" width="160" alt="Fennec logo">

**Fennec** 既是项目名，也是吉祥物：一只耳廓狐。新 Logo 是白色圆角磁贴上的 3D 橙色线稿：
大耳、尖脸和卷起的尾巴用一条连续的粗线概括，带柔和的高光、暖色反光和轻微投影；
既保持“轻、快、只占一条任务栏”的轮廓，又能在 256px 下呈现一点立体质感。

- **圆角磁贴、透明边角**：磁贴本身是白色圆角矩形，四角保留 SVG 的透明通道；标题栏、任务栏
  和深色壁纸上都能看到圆角，不会被拍平成白色方块。
- **3D 橙色线稿**：主色从亮橙 `#FF6C2A` 过渡到深橙 `#DE320E`，高光和阴影来自 SVG 里的
  渐变与光照滤镜；不是位图描边，缩放到任意尺寸都清晰。
- **构图**：耳朵在上、尾巴在下，视觉重心居中。源文件保留外阴影留白；生成安装/桌面图标时
  裁到磁贴边缘，满幅占满画布，桌面视觉大小和其它应用一致。
- **矢量母版**：`assets/logo.svg` 是唯一源文件，PNG / ICO 都由它生成，不再需要手工裁切。

| 用途 | 色值 |
|---|---|
| 高光 / 主色 / 暗部 | `#FF6C2A` / `#F8501C` / `#DE320E` |
| 磁贴底色 | `#FFFFFF`（圆角，四角透明） |
| 磁贴边缘高光 | `#ECEFF4`（半透明） |

图标资产与生成管线：

```
assets/logo.svg         # 1024×1024 矢量母版（唯一源文件）
assets/logo-source.png  # 1200px 母版（保留外阴影留白，render-logo.ps1 生成）
assets/icon-512.png     # 512px 安装图标（裁到磁贴边缘，满幅，保留 alpha）
installer/Fennec.ico    # 16/24/32/48/64/128/256 多尺寸 ICO（make-icon.ps1 生成）
tools/render-logo.ps1   # SVG -> 1200px PNG（构建期调用 Edge/Chrome，App 不依赖）
tools/prepare-logo.ps1  # 1200px -> 裁掉透明边距 -> 512px，满幅
tools/make-icon.ps1     # 512px -> 多尺寸 ICO，保留 alpha
```

`install.ps1` 会用 `assets/icon-512.png` 现生成多尺寸 ICO；App 和安装包都内嵌
`installer/Fennec.ico`。

`install.ps1` 会用 `assets\icon-512.png` 现生成多尺寸 ICO，不需要手工准备图标。

## 功能

- **四宫格实时网速**：下载、上传、CPU、内存（C / M 默认关闭，右键菜单可开）
- **自适应任务栏**：顶部/底部任务栏用 2×2 四宫格；左侧/右侧任务栏改成单列，顺序为
  上传、下载、C、M。竖排空间不足时网速只显示整数和单位（如 `12 MB`），省略箭头、
  小数和 `/s`，上下靠颜色区分
- **避开居中图标**：Win11 图标居中时，小窗停在任务栏最左侧；图标居左时仍贴在托盘区左侧
- **标签和数值分列对齐**：箭头 / C / M 左对齐，数值（含百分比首位数字）左对齐；比例字体下
  `C` 比 `M` 窄，合并成一个字符串会让后面的数字错位，所以标签列取两者较宽者、数值列统一起点
- **尺寸恒定、不跳动**：列宽按最宽可能出现的字符串（`888.8 MB/s`、`100%`）预先算定，
  与当前数值无关；字号 10px、125% 缩放时小窗约 159×36 物理像素，刚好放进 60px 高的任务栏
- **左键点击小窗 → 进程窗口**：列出 图标 + 进程名、PID、↓、↑、CPU%、内存MB
  （内存用私有工作集，口径和任务管理器「内存」列一致）
  - **尺寸按屏幕与缩放比例自适应**：默认客户区约为所在显示器工作区的 40% 宽、58% 高
    （换算成 96 DPI 逻辑像素后夹在 760~1320 × 520~900 之间，再按当前 DPI 换算回物理像素），
    在屏幕工作区正中打开。高分屏、高缩放下不会缩成一小块，4K 100% 下也不会太小
  - **标准窗口外观**：左上角是 Fennec 图标，右上角是 Windows 标准的 最小化 / 最大化 / 关闭
    三个按钮（深色标题栏），底部原来的自定义「关闭」按钮已移除；双击标题栏可最大化/还原
  - **普通窗口 Z 序**：进程窗口不强制置顶，点哪个窗口哪个到前面；只有任务栏小窗保持置顶
  - **布局随尺寸重排**：行数由客户区高度算出，数值列固定在右侧、进程名列吸收多余宽度，
    所以最大化后能铺满屏幕而不会留下大片空白；跨显示器拖动时按新 DPI 重建字体和间距
  - **顶部四张峰值卡片**：最高下载 / 最高上传 / 最高 CPU / 最高内存，32px 大图标一行四张。
    统计单位是**应用（父进程组）**而不是单个子进程：每秒把整棵进程树的合计值压进峰值队列，
    取窗口内的最大值，所以卡片显示的是 `ego.exe (20)` 这类父行，数值也是父行（全组合计）；
    专门抓那种一瞬间很大、来回波动的应用。应用退出后峰值仍保留到窗口过期。
    底部「窗口 N 分钟」按钮在 1 / 3 / 5 分钟之间切换，默认 1 分钟。只有进程窗口开着且未停止刷新时
    才做峰值统计，窗口关闭即释放，不常驻内存
  - **峰值卡片可点击**：点卡片会选中并滚动到对应的**父进程行**（多进程应用选中组标题行，
    单进程应用选中该进程行，卡片显示蓝框；选中组内任意成员时所属应用的卡片也会高亮），
    再点「结束进程」即可结束它（选中组标题表示结束整棵进程树）；卡片上双击不会误触发结束。
    被结束进程所属应用的峰值会立即从卡片统计中移除
  - **选中项滚出视窗不拉回**：点击或卡片选中时会把目标滚进视窗；之后手动滚动把选中项滚出去，
    数据刷新不会再把视窗拽回去。列表右上/右下会出现一个与选中行同色的水滴形气泡，
    内部是选中项的进程图标、尖端朝上或朝下指示方向；选中项重新滚入视窗后气泡自动消失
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
数值采样和定时器不受影响，不是丢数据。

程序每 250ms 还会检查一次 Z 序（沿 `GW_HWNDPREV` 往上找，只比对任务栏）作为兜底，发现任务栏
跑到上面就重新 `SetWindowPos(HWND_TOPMOST)`。为了不让这段“被盖住”的间隔被看到，另外装了一个
`EVENT_SYSTEM_FOREGROUND` 前台切换钩子：任务栏一拿到前台就立刻把小窗提回去，闪烁从最多 250ms
缩短到一次窗口重排的时间。

同一轮检查里还会看前台窗口：如果它（全屏视频、全屏游戏、任务视图）把自己的显示器整个盖住，
小窗就 `ShowWindow(SW_HIDE)`；盖满屏幕的窗口消失后再重新显示。任务栏、桌面等 explorer 窗口
不算，所以点击任务栏或桌面不会误触发。

## 交互速查

| 操作 | 结果 |
|---|---|
| 左键单击小窗 | 打开/前置进程窗口；点 ↓↑CM 哪一格就按哪项排序；窗口最小化时会还原 |
| 右键小窗 | 设置菜单 |
| 标题栏右上角按钮 | 系统标准 最小化 / 最大化 / 关闭；双击标题栏 = 最大化/还原 |
| 点组行首的 ▶/▼ | 展开 / 折叠同名进程组 |
| 点顶部峰值卡片 | 选中峰值对应的应用/父进程行（自动滚动），配合「结束进程」结束它 |
| 滚动进程列表 | 选中项滚出视窗后刷新不会拉回；右上/右下显示含选中项图标的水滴气泡，回到视窗内消失 |
| 点底部「窗口 N 分钟」 | 峰值统计窗口在 1 / 3 / 5 分钟之间切换 |
| 双击进程行 | 结束该进程（需确认）；双击组行名字 = 展开/折叠 |
| 点多列表头 | 按该列排序 / 切换升降序 |

## 资源占用（实测，125% 缩放的 1920×1080）

| 指标 | 实测 |
|---|---|
| exe 体积 | 约 540 KB |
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
├── install.ps1             # 装到 D:\Program Files\Fennec（无 D: 回退；需管理员）
├── installer/
│   ├── fennec.iss          # Inno Setup 安装脚本
│   ├── ChineseSimplified.isl # 安装器简体中文界面
│   └── Fennec.ico          # 安装/快捷方式图标（圆角透明边角）
├── dist/
│   └── Fennec-Setup-1.1.2.exe
├── README.md
├── assets/
│   ├── logo.svg            # 1024px 矢量母版
│   ├── logo-source.png     # 1200px 母版（含外阴影留白）
│   └── icon-512.png        # 512px 图标（裁到磁贴边缘，满幅）
├── tools/
│   ├── render-logo.ps1     # SVG -> 1200px PNG
│   ├── prepare-logo.ps1    # 1200px -> 裁边 -> 512px（满幅）
│   ├── make-icon.ps1       # 512px -> 多尺寸 ICO
│   └── release.ps1         # 版本号 -> 编译 -> Inno 打包 -> GitHub Release
└── src/
    ├── main.rs             # 入口、窗口过程、App 状态
    ├── ui.rs               # 分层窗口绘制、托盘定位、全屏隐藏、右键菜单、自启
    ├── net.rs              # GetIfTable2 采样与速率计算
    ├── procs.rs            # 进程枚举、排序、结束
    ├── update.rs           # GitHub Release 检查、WinHTTP 下载、SHA-256、静默升级
    └── config.rs           # %APPDATA%\Fennec\config.ini 读写
```

修改图标：改 `assets/logo.svg` 后依次运行 `tools\render-logo.ps1` → `tools\prepare-logo.ps1`
→ `tools\make-icon.ps1`，生成 1200px PNG、512px PNG 和多尺寸 ICO；`install.ps1` 也会自动
把 512px PNG 转成 ICO。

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

直接运行 `dist\Fennec-Setup-<version>.exe`：

- 默认安装到 `D:\Program Files\Fennec`；没有 D: 盘时回退到系统 Program Files
- 安装/卸载界面为简体中文
- 创建开始菜单快捷方式，可选桌面快捷方式
- 可选“登录时启动”（写入 HKCU Run）
- 卸载时自动结束正在运行的 Fennec，并清理自启项，不需要手动退出程序
- 检测到旧版 `%APPDATA%\NetSpeedTray\config.ini` 时迁移到 `%APPDATA%\Fennec\config.ini`
- 自带卸载程序（设置 → 应用 → Fennec）
- 未签名，SmartScreen 提示时选择“更多信息 → 仍要运行”

每个 Release 的 `Fennec-Setup.exe` 的 SHA-256 以 GitHub Release 页面/API 显示为准。

### 脚本安装（开发用）

```powershell
# 以管理员身份运行（会弹 UAC）
.\install.ps1 -Autostart
```

安装脚本会：

1. 停掉正在运行的 Fennec（以及旧版 NetSpeedTray）；
2. 把旧版 `%APPDATA%\NetSpeedTray\config.ini` 迁移到 `%APPDATA%\Fennec\config.ini`（新配置不存在时）；
3. 删除旧版的自启项、桌面快捷方式和 `C:\Program Files\NetSpeedTray` 目录；
4. 把 `target\...\release\fennec.exe` 复制到 `D:\Program Files\Fennec\Fennec.exe`
   （没有 D: 盘时回退到系统 Program Files）；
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

需要 Inno Setup 6；`installer\ChineseSimplified.isl` 必须随仓库一起保留：

```powershell
ISCC.exe installer\fennec.iss
```

输出 `dist\Fennec-Setup-<version>.exe`。安装器默认路径和中文界面在 `fennec.iss` 里配置。

## 卸载

**安装包安装的版本**：设置 → 应用 → Fennec → 卸载。卸载器会自动结束正在运行的 Fennec
并清理自启项，不需要先手动退出。

**install.ps1 脚本安装的版本**（没有注册卸载器）：

```powershell
# 1. 右键小窗 → 退出（或 Stop-Process -Name Fennec）
# 2. 删除自启项
Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name Fennec
# 3. 删除程序目录（需要管理员）和桌面快捷方式
Remove-Item 'D:\Program Files\Fennec' -Recurse -Force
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
update_check=1   ; 每次启动检查更新
update_skip_version= ; 用户选择跳过的版本
update_api=      ; 覆盖检查地址（仅测试用；http 只允许 127.0.0.1 / localhost）
```

## 自动更新

- 每次启动约 3 秒后，后台请求
  `https://api.github.com/repos/xienanbo/fennec/releases/latest`，从 `tag_name` 取版本，
  从资产 `Fennec-Setup.exe` 的 `digest` 取 SHA-256。网络失败静默忽略。
- 发现新版本时提示「立即升级 / 稍后提醒」；选择稍后再问「是否跳过这个版本」。
  跳过的版本记在 `update_skip_version`，右键菜单「检查更新」仍可手动升级。
- 升级流程：下载安装包到 `%TEMP%\Fennec\update` → 校验大小和 SHA-256 → 复制自身为临时助手 →
  主程序退出 → 助手提权运行 Inno 安装包（Program Files 需要过一次 UAC）→ 安装完成后以
  **普通权限**重启（Inno 从提权进程启动时拿不到原始用户令牌，所以重启由助手负责）。
- 安装器静默参数：`/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS`。
- Release 里的安装包资产固定命名为 `Fennec-Setup.exe`，所以
  `https://github.com/xienanbo/fennec/releases/latest/download/Fennec-Setup.exe`
  永远指向最新版本；版本号和 SHA-256 来自 GitHub API，不需要额外维护清单文件。
- 首次从 1.0.0 升级：1.0.0 的发布包还没有更新模块，需要手动安装一次带自动更新的版本，
  之后即可自动升级。
- 诊断：`Fennec.exe --check-update`（退出码 0=最新 / 3=有更新 / 4=失败）、
  `Fennec.exe --download-update`（0=下载校验成功 / 5=失败），
  日志在 `%TEMP%\Fennec\update\update.log`。
- 安全：只允许 HTTPS；检查地址限定 `api.github.com`（本机测试地址除外），安装包限定
  `https://github.com/…`；用 API 资产自带的 `sha256` digest 校验。目前没有代码签名，
  UAC 会显示"未知发布者"。

### 发布新版本

```powershell
# 首次发布前：安装 Inno Setup 6（本机已装在 %LOCALAPPDATA%\Programs\Inno Setup 6）并登录 gh
gh auth login

# 只本地编译打包
.\tools\release.ps1 -Version 1.1.0

# 提交当前工作区、推送、创建 Release 并上传 Fennec-Setup.exe
.\tools\release.ps1 -Version 1.1.0 -Publish
```

`-Publish` 是公开操作：会提交当前工作区、推送分支、创建 tag `vX.Y.Z`，并把安装包以固定名
`Fennec-Setup.exe` 上传；脚本最后会校验 GitHub API 返回的 tag 和 digest。

## 已知限制

- **每进程「网速」实际是 I/O 速率**：Windows 没有免管理员权限的按进程网络字节接口
  （ETW 的 Kernel-Network 提供程序要提权），这里用 `GetProcessIoCounters` 的读写增量代替。
  对走 socket 的进程基本准确，但会把磁盘 I/O 也算进去。
- **内存列是私有工作集，不是总工作集**：用 `PROCESS_MEMORY_COUNTERS_EX2.PrivateWorkingSetSize`，
  和任务管理器「内存」列同口径。总工作集（`WorkingSetSize`）把共享 DLL/映射页也算进去，
  会大很多：例如 Fennec 总工作集约 31 MB，私有工作集约 4.6 MB。
- 小窗底色用 alpha=1 的「隐形底」而不是 alpha=0：分层窗口的命中测试只对 alpha=0 放行，
  设成 0 的话只有笔画能点中，点空白处会漏到任务栏上。
- 结束系统关键进程（csrss、lsass、winlogon 等）会被拒绝；其它进程一般需要管理员权限。
- exe 没有内嵌图标资源（需要 rc 编译器）：桌面快捷方式和安装目录的 `Fennec.ico`
  使用新图标，但 exe 文件本身在资源管理器里仍是系统默认图标。
- 小窗跟随主任务栏，上/下/左/右四个方向自动适配；任务栏自动隐藏时会贴在屏幕底/侧边缘；
  多显示器下跟随主任务栏。Windows 11 原生只支持底部任务栏，左右布局需要系统或第三方壳支持。

---

## 许可

[MIT License](LICENSE)。
