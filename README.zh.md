# MiniBook Toolkit

[English](README.md) · [Русский](README.ru.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [Français](README.fr.md) · [Português](README.pt-BR.md) · **中文** · [日本語](README.ja.md)

[![Latest release](https://img.shields.io/github/v/release/geladons/minibook-toolkit?logo=github&label=release&color=2878d0)](https://github.com/geladons/minibook-toolkit/releases/latest)
[![Total release downloads](https://img.shields.io/github/downloads/geladons/minibook-toolkit/total?label=downloads&color=13865c&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/releases)
[![GitHub stars](https://img.shields.io/github/stars/geladons/minibook-toolkit?logo=github&label=stars&color=e5aa24&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/stargazers)

[![许可证: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![平台: Windows · Linux](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux-lightgrey.svg)](#状态)
[![Rust: edition 2021](https://img.shields.io/badge/rust-edition%202021-orange.svg)](#技术栈)

**CHUWI MiniBook X 出厂从未附带的控制中心——电源模式、睡眠耗电取证、风扇与电池遥测、显示器养护——尽在这款小巧的无驱动托盘应用中。它也可以在任何 Windows PC 上作为快速的 Eco / Normal / Max 电源模式切换器使用。**

<p><img src="docs/screenshots/panel.png" height="540" alt="弹出面板：模式卡片、快捷系统控制、电池/CPU/风扇实时遥测"></p>

## 状态

净室（clean-room）实现，`0.19.0`，MIT 许可证，不含任何第三方产品代码或资源。Windows 是主要测试平台——在一台真实日常使用的 CHUWI MiniBook X（Intel U300）上开发并验证，每一项外部可观测的测量都记录在 [`AGENT_LOG.md`](AGENT_LOG.md) 中。Linux 后端基于 `power-profiles-daemon` 实现并通过编译检查，但尚未在实体 Linux 硬件上运行。**527 个自动化测试全部通过。** 0.19.0 安装程序已在运行中的程序副本上验证。

## 截图

弹出面板通过文档记载的 `Shell_NotifyIconGetRect` 锚定到托盘边缘——右键单击托盘图标即可。左键单击会打开控制中心；Shift+右键单击会打开经典备用菜单。实时遥测（电池功率、CPU、风扇转速）仅在面板可见时更新；在短而宽的显示器上，面板会按当前 Windows 文本缩放比例重排为两列：

<table>
<tr>
<td><img src="docs/screenshots/widget.png" alt="悬浮小部件"></td>
<td><img src="docs/screenshots/settings-overview.png" alt="带实时机器状态的设置概览" width="510"></td>
</tr>
<tr>
<td align="center"><em>无边框悬浮小部件：三个模式按钮、紧凑的实时信息行、Agent / 屏幕 / 关闭显示器指示片。</em></td>
<td align="center"><em>设置 → 概览：实时机器状态、开机自启、语言——一个窗口管理一切，无需编辑 TOML。</em></td>
</tr>
</table>

![首次运行向导](docs/screenshots/onboarding.png)

*真正全新的安装会获得一次性的首次运行向导：诚实的只读机器扫描，没有任何隐蔽启用，可随时跳过。完成后它永远不会再次出现——升级而来的安装也永远不会看到它。*

## 功能一览

**电源控制——无驱动、无服务、无需管理员权限**

- **三种电源模式——Eco / Normal / Max**——在托盘弹出面板、悬浮小部件、热键或经典菜单中一键切换。传统电源计划*和* Windows 11 电源模式覆盖层会同时切换；对延迟敏感的调用在进程内、UI 线程之外执行。
- **诚实的有效状态。**外部电源计划变更（Windows 自身或其他工具所致）会在约 2 秒内通过文档记载的注册表通知被检测到——所有界面显示的都是机器实际运行的状态，而不是最后一次点击。
- **Agent 模式**——会禁用空闲睡眠和合盖睡眠，同时显示器仍可按需关闭以节省电能。Agent 模式不会覆盖明确的电源按钮操作。**屏幕常亮**——显示器永不熄灭。两个开关都会持久保存、在启动时重新生效、在首次写入前捕获原始系统状态，并在关闭时恢复原状——序列中任何位置的崩溃都不会把应用自己写入的值误认为用户数据。
- **立即关闭显示器**——显示器即刻熄灭，而一切继续运行；菜单项、面板按钮、小部件指示片和热键均可触发。
- **电源按钮与合盖动作**——完整的文档记载动作范围，接通电源/使用电池分支相互独立，与 Windows 自身的粒度一致——此外还有 **Windows 根本无法做到的自定义合盖行为**：循环切换电源模式、切换到指定模式、运行用户命令，或原生缺失的*关闭显示器*。
- **按应用电源自动化**（可选启用）：形如「game.exe 在前台 → Max」的规则，遵循刻意严格的契约——仅在前台切换时生效，其间绝不重复强制，任何手动选择立即胜出，受规则约束的应用离开前台时恢复先前的模式。
- **节能模式同步**——Eco 会启用 Windows 11 节能模式，Max 会关闭它，Normal 则不做任何改动；每次切换仅应用一次，绝不违背用户意愿强制执行。

**睡眠与电池取证**

- **睡眠耗电测量**，以毫瓦时为单位，附带仅追加的日志、从 Power-Troubleshooter 事件日志导入的唤醒来源取证，以及尊重电池固件量化精度的诚实统计——没有测得下降的会话会报告为*未测得下降*，绝不作为零耗电的证明。
- **主动电池续航日志**——记录从拔掉充电器到重新接通的会话，包含总时长/活跃/睡眠/未观测时间，以及按分钟记录的功率、亮度、CPU、前台应用和电源模式上下文，并提供加权活跃放电速率。容量归因刻意保持保守：应用覆盖缺口和跨越睡眠的分钟链会被排除，而不会伪装成按应用或按模式的精确瓦特测量。
- **睡眠守护**——可选地将长时间无人看管的睡眠升级为休眠：挂起时布防一次性唤醒计时器、用户在场否决、唤醒循环抑制，以及在功能完全关闭时精确恢复原始 `RTCWAKE` 策略。
- **一键修复**——启用休眠、切换快速启动、在实际适用之处设置 `PlatformAoAcOverride`——每一项都经过能力检测，只需一次交互式 UAC 同意，并可对对应设置精确回滚。硬件边界（完全关机状态下的耗电、仅 12V 充电）会在 UI 中*解释说明*，而不是暗示可以修复。

**MiniBook X 硬件养护**——可选的、严格需用户授权的服务

- **实时机器遥测**——电池百分比/健康度/损耗/循环次数、充放电功率、CPU 负载/频率/温度、封装功率、风扇转速与占空比——在面板和设置概览中展示。
- **RAPL 功率限制与风扇策略控制**，通过版本化白名单 IPC 协议传入特权服务，该服务仅加载哈希锁定、经签名验证的 PawnIO 模块。写入前捕获 baseline、读回验证、拒绝外部写入冲突、经验证恢复出厂状态，均由代码强制实施——「已验证」具体涵盖哪些内容，请参阅[硬件服务章节](#硬件控制服务-第-9-轮架构-第-11-轮加固部署)与 [`docs/HW_VALIDATION_VERDICT.md`](docs/HW_VALIDATION_VERDICT.md)。
- **驱动中心**——设备健康扫描并解释问题代码、显卡驱动风险评估，以及经过验证的下载渠道（Microsoft Update Catalog，载荷经 SHA-256 校验；工厂驱动包通过厂商自己的门户解析）。下载在任何安装决定之前先经验证；安装始终是单独的、经明确同意的步骤。
- **实验性 60 Hz 显示器配置文件**——使用面板的出厂时序，并要求内置面板为唯一活动显示器。由独立进程处理 15 秒试用，并在超时后尝试恢复 50 Hz。详情与诚实的限制见[显示器章节](#显示器刷新率配置文件-实验性-windows-chuwi-minibook-x)。

**日常品质**

- **面板中的快捷系统控制**——Wi-Fi/蓝牙开关、亮度与音量滑块，每一行仅在机器实际具备该能力时才出现。
- **全局热键**——按键捕获式录制，冲突检测涵盖内部重复和其他应用占用的组合；每个绑定初始为空。
- **英文与俄文界面**，自动检测系统区域设置。
- **设计上即支持屏幕阅读器无障碍**——小部件通过 accesskit 暴露完整的控件树，且面板/设置的每项功能都在原生托盘菜单中有一份副本，该菜单由 Windows 自己以无障碍方式渲染。
- **ThrottleStop 助手**——配置用户*自己安装的* ThrottleStop，使其隐形启动。绝不下载、绝不捆绑，每次运行只需一次经同意的 UAC 提权。
- **程序化生成的图标**——项目中不存在任何第三方图像资源。
- **小巧而安静**——单一可执行文件，体积优化的发布构建，空闲 CPU 实测为零，诊断日志仅追加、始终保持 KB 级大小。

以上一切均已包含在当前构建中。确切的机制、否定性证据与测量链见下方深入章节和 `AGENT_LOG.md`——本项目把「已测试」视为需要拿出凭证的主张。

## 下载与安装 (Windows)

发布版本提供 [Inno Setup](https://jrsoftware.org/) 安装程序，例如 `minibook-toolkit-0.19.0-setup.exe`。它仅为当前用户安装——无需管理员权限，无 UAC 提示：

- 文件安装到 `%LOCALAPPDATA%\Programs\minibook-toolkit`，
- 「开始」菜单快捷方式位于 `Programs\MiniBook Toolkit`，
- 标准的按用户卸载注册（Windows 设置中的「已安装的应用」）。

安装程序刻意**不**创建开机自启项：MiniBook Toolkit 在设置窗口中自行管理 `Run` 注册表键（默认开启，可自我修复），因此决定权留在用户可见的开关上，而不是隐藏的安装步骤中。

**SmartScreen 说明。**二进制文件未经过代码签名（没有证书——这是一个零预算的净室项目），因此 Windows SmartScreen 和部分浏览器会在首次下载/运行时显示警告（「Windows 已保护你的电脑」/「未知发布者」）。这对未签名软件来说属于正常现象，并非被篡改的迹象：如需确认，可核对随发布版公布的 SHA-256，或从源码自行构建——构建只需要 rustup 和 MinGW binutils，见下文。如果项目将来获得证书，可能会重新考虑签名。

**Smart App Control 限制。** 当 Windows Smart App Control 处于强制模式时，未签名且没有信誉记录的可执行文件可能会被直接阻止，而不只是显示警告。这不仅影响安装程序，也会影响开发机上刚编译生成的 Rust build script。系统没有受支持的按应用例外机制；在项目获得受信任的代码签名之前，这类系统可能会完全拒绝运行发布版本。这是已知的分发限制——安装程序不会试图绕过该保护。

支持使用标准 Inno Setup 开关（`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`）进行静默自动化。如果在安装、更新或卸载时 MiniBook Toolkit 正在运行，安装程序会先精确地强制终止属于其自身安装的进程——优雅关闭是不可能的，因为应用把窗口关闭重新定义为退回托盘；而强制终止是安全的，因为应用的文件写入是原子/即时刷新的，被打断的电源设置序列可以通过其持久化备份恢复。机器上位于别处的第二个 MiniBook Toolkit 副本绝不会被触碰。交互式卸载会询问是否同时删除配置；默认选项（否）会保留 `%APPDATA%\minibook-toolkit\config.toml`，其中包括原始电源设置的崩溃恢复备份。如果希望在卸载前让系统完全恢复原状，请先在 MiniBook Toolkit 内关闭持久化功能——把两个睡眠守护阈值都设为零以恢复 RTCWAKE 备份，并移除已安装的显示器刷新率配置文件（EDID override 位于注册表中，卸载后仍会保留）；卸载程序在移除程序之后无法再执行这些应用层的收敛步骤。

## 从 power-mode 0.10.x 升级

MiniBook Toolkit 是同一个净室产品在第 11 轮更名后的名称，安装程序刻意沿用现有的 Windows AppId，因此 Windows 会把这次更名视为同一条升级/卸载链，而不是两个应用。新文件安装到 `%LOCALAPPDATA%\Programs\minibook-toolkit`；安装成功后，安装程序会移除旧的 `%LOCALAPPDATA%\Programs\power-mode` 可执行文件、卸载程序文件和「开始」菜单快捷方式，同时不触碰外来的用户文件。

数据迁移是无损且崩溃安全的，而不是简单重命名用户的唯一副本。首次启动时，应用会把 `%APPDATA%\power-mode` 树状合并到 `%APPDATA%\minibook-toolkit`：

- 已存在的目标文件永远优先——迁移绝不覆盖更新的状态；
- 目录递归合并，源文件仅在目标字节已刷新并验证后才被删除；
- 冲突的幸存文件保留在旧目录树中，而不是被悄悄销毁；
- 状态文件保持原有名称和字节内容不变；唯一有意改名的文件是 `power-mode.log` → `minibook-toolkit.log`；
- HKCU 自启项 `PowerMode` 在新值写入完成后变为 `MiniBookToolkit`；
- 三个 Windows 电源计划就地重命名为 `MiniBook Toolkit Eco/Normal/Max`，保留其现有 GUID、备份键和全部电源设置内容。

迁移过的用户属于升级，而非首次运行：当检测到旧状态被迁移时，首次运行向导会被自动抑制。

可选的硬件服务无法静默迁移，因为服务控制理所当然地需要提权。设置 → 硬件会检测到孤立的旧版 `power-mode-hw` 注册，并提供一个明确的迁移/修复按钮。部署过程会停止/移除旧注册，按同样的树状合并规则迁移 `%ProgramData%\power-mode` 服务状态，并安装经过第 11 轮加固的服务。其 SCM 可执行文件是位于 `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe` 的暂存副本，绝不是用户可写的应用安装副本。

## 电源模式的工作原理

### Windows

模式切换不使用驱动、服务、MSR 访问或管理员权限。（单独的、由用户明确发起的睡眠修复和诊断重试路径可以请求一次正常的 UAC 同意；普通的模式切换绝不会。）首次启动时，应用会幂等地把出厂「平衡」电源计划复制三份：

- `MiniBook Toolkit Eco`
- `MiniBook Toolkit Normal`
- `MiniBook Toolkit Max`

`Normal` 保持为「平衡」的克隆，用作回滚/参考配置文件。Eco 和 Max 通过文档记载的 `powercfg` 设置进行定制。具体来说，Eco 禁用处理器睿频（`PERFBOOSTMODE = 0`），Max 启用激进睿频（`PERFBOOSTMODE = 2`）。AC 和 DC 两个设置分支都会被写入。这些计划内容写入仅在计划缺失或其 GUID 与 MiniBook Toolkit 配置中记录的 GUID 不匹配时执行；正常启动和正常模式切换不会重写这些计划。

Windows 有两个相关但不同的电源控制：

1. 传统的活动电源计划，以及
2. 现代的 Windows 11 **电源模式**覆盖层，见 设置 → 系统 → 电源和电池。

模式切换会同时更新两者。传统计划通过 `powrprof.dll` 的 `PowerSetActiveScheme` 在进程内激活（备有隐藏的 `powercfg /setactive` 回退路径），覆盖层则通过 `PowerSetUserConfiguredACPowerMode` 和 `PowerSetUserConfiguredDCPowerMode` 写入，使接通电源和使用电池的行为保持一致：

| MiniBook Toolkit | 传统电源计划 | Windows 11 覆盖层 |
|---|---|---|
| Eco | `MiniBook Toolkit Eco` | 最佳能效 (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
| Normal | `MiniBook Toolkit Normal` | 平衡 (`00000000-0000-0000-0000-000000000000`) |
| Max | `MiniBook Toolkit Max` | 最佳性能 (`ded574b5-45a0-4f42-8737-46345c09c238`) |

`powrprof` 入口点在运行时通过 `LoadLibraryA`/`GetProcAddress` 解析；不使用驱动、服务、MSR 访问、管理员提权、`windows-sys` 依赖或捆绑的微软代码。切换执行被移到短生命周期的工作线程上，使托盘和小部件在 Windows 电源服务处理调用期间保持响应。其余控制台子进程（`powercfg`、hook shell）均以 Win32 `CREATE_NO_WINDOW` 标志启动，避免 GUI 进程弹出闪烁的控制台窗口。

机器特定的验证测量记录于 [`AGENT_LOG.md`](AGENT_LOG.md)。

### Agent 模式与屏幕常亮 (Windows)

两个开关彼此独立，也独立于三种电源模式。两者都存储在配置文件中，并在每次应用启动时重新生效。

**Agent 模式**结合两种机制：

1. `SetThreadExecutionState` 配合 `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`，应用于应用的长寿命 UI 线程。执行状态（execution state）是每线程状态，如果从短寿命的电源工作线程之一应用，线程退出时断言就会悄悄丢失；放在进程生命周期的线程上是有意为之。该断言是动态的：进程退出时 Windows 会自动释放它，即使崩溃也不例外，因此不会有任何泄漏。`ES_SYSTEM_REQUIRED` 阻止空闲睡眠。Away mode 是对外部发起的睡眠（屏幕关闭、系统继续运行）的尽力而为语义；它无法远程验证，并如实记录在案。
2. 在隐藏的 `SUB_BUTTONS` 电源子组中持久写入 `LIDACTION = 0`（「不采取任何操作」），因为合盖是执行状态无法拦截的硬件按钮。这些值会为 AC 和 DC 写入全部三个 `MiniBook Toolkit *` 计划——使行为在模式切换后依然存活——外加一个正在使用的外来活动计划。首次写入前，原始的按计划值会被捕获到配置中（`windows.lid_backup`——自 schema 版本 2 起为与自定义合盖行为共享的统一表）；关闭开关会把它们写回并清除备份。备份条目一旦捕获就绝不被覆盖，因此序列中任何位置的崩溃都不会把应用自己写入的零误认为用户数据；启动收敛会完成或重新应用配置所描述的状态。写入通过 `powercfg` 在工作线程上以 `CREATE_NO_WINDOW` 进行，随后重新激活活动计划，使更改立即生效。

**屏幕常亮**纯粹是 `SetThreadExecutionState` 加上 `ES_DISPLAY_REQUIRED`（外加 `ES_SYSTEM_REQUIRED`，因为睡眠的机器无法保持显示器开启）。不写入任何持久电源设置，因此无需恢复任何内容。

**立即关闭显示器**广播 `WM_SYSCOMMAND`/`SC_MONITORPOWER`（lparam 为 2）——文档记载的立即关闭显示器——而不使系统睡眠。

验证机器是经典的 S3（`Standby (S3)`）系统；其固件不支持 `Standby (S0 Low Power Idle)`，因此不涉及 Modern Standby 语义。行为验证链（显示器空闲超时实验与电源设置通知监视）记录在 `AGENT_LOG.md` 中。

### 电源按钮动作 (Windows)

设置窗口管理按下物理电源按钮时 Windows 的行为（隐藏 `SUB_BUTTONS` 电源子组中的 `PBUTTONACTION`）：**系统默认**、**不采取任何操作** (0)、**睡眠** (1)、**休眠** (2)、**关机** (3) 或**关闭显示器** (4)——完整的文档记载 0–4 范围，已在验证机器上确认可写。接通电源和使用电池**按分支独立**配置，与 Windows 自身电源选项的粒度一致；每个分支的动作都会写入全部三个 `MiniBook Toolkit *` 计划，使行为在模式切换后依然存活，并重新激活活动计划使更改立即生效。

用户态无法拦截按钮按下本身；产品只管理随之而来的、文档记载的电源管理器动作。多次点击或按压模式行为在 Windows 上不可能实现，长按无论如何配置都仍然是固件/EC 强制关机。按压电源按钮时的自定义应用定义动作在第 7 轮中设计并实验评估过（「系统动作 = 关闭显示器，应用捕获显示器状态转换并改为运行自定义行为」），结论是**不可实现**：即使显示器电源状态发生了肉眼可见的变化，`GUID_CONSOLE_DISPLAY_STATE` 通知在六个实验变体中也从未投递到仅消息窗口或顶层窗口；而补充的 `NtPowerInformation` 显示器状态查询在当前 Windows 11 上返回 `STATUS_INVALID_PARAMETER`——完整的否定性证据在 `AGENT_LOG.md` 中，探针源码（`examples/displaystate_probe.rs`）作为实验文档保留在仓库中。

`系统默认`不是硬编码索引：它是恢复/不受管理状态。首次受管写入前，原始的按计划 AC/DC 值会被捕获到配置的 `windows.power_button_backup` 中（一旦捕获绝不覆盖），选择系统默认会把它们写回。备份仅在成功恢复后清除，启动收敛会完成被打断的恢复——与 Agent 模式合盖处理相同的崩溃安全编排。无法读取原始值的计划绝不会被写入。

### 合盖动作 (Windows)

两个相互独立的层，均在设置窗口中配置：

**原生合盖动作**（`LIDACTION`，同一个隐藏的 `SUB_BUTTONS` 子组）：系统默认、不采取任何操作 (0)、睡眠 (1)、休眠 (2) 或关机 (3)，同样有独立的接通电源/使用电池分支，写入全部三个 MiniBook Toolkit 计划。这里刻意**没有关闭显示器选项**：在 Windows 11 26H2 上，`powercfg` 会把合盖的索引 4 作为格式错误拒绝（实测）——请使用下方的自定义行为实现。

**自定义合盖行为**——Windows 根本无法做到的事情，基于文档记载的 `GUID_LIDSWITCH_STATE_CHANGE` 电源设置通知在用户态实现（注册已在启动时验证；物理合盖事件遵循文档记载的语义）：

- **不采取任何操作**——为完整性而设的显式无操作；
- **循环切换电源模式**——每次盖上盖子都会按 Eco → Normal → Max 顺序推进；
- **切换到指定模式**——盖上盖子总是选择一个已配置的模式；
- **运行命令**——盖上盖子执行用户 shell 命令（与 hook 一样使用 `CREATE_NO_WINDOW`）；
- **关闭显示器**——原生缺失的动作，通过文档记载的 `SC_MONITORPOWER` 广播实现。

任何活动的自定义行为都会在每个受管计划中把原生合盖动作强制为不采取任何操作，使两者绝不叠加；原始值首先被捕获到统一的 `windows.lid_backup` 表中，并在功能解除管理时恢复——这正是 Agent 模式共享的同一张备份表，因此两种保护可以共存并干净地恢复。自定义行为仅在 MiniBook Toolkit 自身运行时有效（它们是用户态功能，设置文本中如实如此说明）。

### 睡眠/电池守护 (Windows)

第 8 轮增加了一个以检测驱动的睡眠耗电功能。它探测平台能力（`powercfg /a`、休眠状态、快速启动、电池存在性以及相关电源设置），绝不硬编码 MiniBook 的修订版或型号。同一份代码区分经典 S3 机器与 S0 Low Power Idle/Modern Standby 机器；修复行仅在其前提条件实际适用时显示。

**耗电测量。**一个隐藏的顶层电源广播窗口把挂起/恢复端点同步记录到配置目录中 `sleep-journal.jsonl` 的仅追加 JSON Lines 中。挂起条目在机器可能冻结之前就已刷新落盘。电池端点使用内核的电池容量读数（mWh），而不是整数百分比。Power-Troubleshooter 提供程序的 EventID 1 被导入作为取证历史，因为一条事件同时包含两个端点和唤醒归属；格式错误的行/事件会被计数并隔离，而不是靠猜测。滚动耗电按时长/能量加权，接通电源和电量回升的会话不计入电池耗电平均值，分类为休眠的会话不计入 S3 耗电统计，`NoMeasuredDrop` 绝不作为零耗电的证明呈现，因为容量寄存器是量化的。

**升级。**`hibernate_after_sleep_minutes_ac` 和 `hibernate_after_sleep_minutes_dc` 可独立配置；零表示永不。默认为接通电源 0、使用电池 120 分钟。当 MiniBook Toolkit 正在运行并观察到 `PBT_APMSUSPEND` 时，它会同步地为配置的期限布防一个一次性的进程本地唤醒计时器，然后写入持久日志条目。恢复后，它等待一个短暂的宽限窗口，关联 Power-Troubleshooter 事件，在可用时使用直接的等待线程证据，并仅在期限于无人看管的情况下届满时才休眠。恢复前后附近的任何用户恢复广播或键盘/鼠标输入都会取消升级。无用户输入的从休眠唤醒会以 `preserve_hibernate_intent` 重新休眠，因为用户态在布防计时器时无法知道将进入 S3 还是 S4；守护自身的休眠会一次性抑制重新布防，防止 睡眠→唤醒→休眠→唤醒 循环。每个决定都以稳定的机器可读 action/reason 键记入日志。

Windows 仅根据活动计划的 `RTCWAKE` 设置允许进程唤醒计时器（`0` 禁用、`1` 启用、`2` 仅重要计时器；普通应用计时器需要 `1`）。守护启用时，MiniBook Toolkit 首先捕获原始的按计划 AC/DC 值，写入所需的值，并在启动时收敛崩溃/被打断的序列。完全禁用（两个阈值均为零）时，备份会被恢复且仅在成功后才清除；备份绝不会被更新的 MiniBook Toolkit 自身状态覆盖。

**活动工作边界。**不存在文档记载的免提权 Windows API 可以枚举其他应用的电源可用性请求。`powercfg /requests` 在验证机器上需要管理员权限，而解析其本地化文本会很脆弱；非文档的原生替代方案不适合用于安全关键的用户级决定。因此守护刻意把用户在场作为唯一的自动否决，而不是假装知道某个下载或后台任务是否重要。休眠会保留应用会话，但网络传输和计算在机器休眠期间不会继续；需要无人值守任务的用户应将相应阈值保持为零。这一取舍是明确说明的，而不是藏在虚假的活动检测器背后。

**取证与报告。**弹出面板汇总平均耗电、守护状态/激活次数以及明确反事实的预估节省；设置显示最近的会话，外加 `powercfg /lastwake`、`/waketimers` 和 `/devicequery wake_armed` 的原始诊断文本，标注为 Windows 输出。详细报告按钮首先尝试免提权运行 `powercfg /sleepstudy` 和五秒的 `powercfg /energy` 跟踪。仅当能力探测肯定地证明 S0 Low Power Idle 不可用时才跳过 Sleep Study；未知探测结果不会被改标为不支持，因此仍会尝试只读报告。如果报告生成失败，MiniBook Toolkit 会通过正常的 UAC 提示询问，并通过同一可执行文件中的封闭助手操作重试。报告输出路径固定在配置目录的 `reports` 子目录下，而非由调用方控制；成功生成的 HTML 文件会在默认浏览器中打开；不支持的 Sleep Study 会如实报告为不支持，而不是伪造。

**一键修复。**休眠被禁用时可以启用；快速启动可以双向切换；`PlatformAoAcOverride=0` 仅在具有 S0 Low Power Idle 且没有经典 S3 的机器上提供。每个改变状态的修复都会读取原始状态、持久保存到配置中、请求一次交互式 UAC 同意、在同一可执行文件的短生命周期副本中执行封闭操作，并读回结果。回滚恢复该修复控件的精确原始状态——包括 AoAc 注册表值原本不存在的情况——并且绝不会把 MiniBook Toolkit 自己写入的值重新捕获为用户的原始值。休眠可用性和快速启动 DWORD 是相关但独立记录的控件；回滚不是对无关依赖设置的全机快照。当微软文档记载的 `Require use of fast startup` 管理员策略启用时，该行会显示此 override，且不提供徒劳的本地关闭写入；已有的回滚仍可恢复备份的本地 DWORD。除此之外，MiniBook Toolkit 自身始终保持免提权运行。

**硬件边界。**机器完全关机状态下的电池耗电和仅 12V 充电行为是硬件/平台属性。MiniBook Toolkit 可以测量并诚实地解释它们；软件无法修复它们，UI 也如实说明，而不是暗示相反。

### ThrottleStop 助手 (Windows)

ThrottleStop 是 TechPowerUp 出品的独立免费软件。它不是开源软件，因此这个净室 MIT 仓库绝不下载、捆绑、复制或重新实现它。MiniBook Toolkit 提供的是对用户已安装的 ThrottleStop 进行配置：托盘 → 设置 → **配置 ThrottleStop 隐形启动**会在用户自己的 `ThrottleStop.ini` 中设置「Start minimized」和「Minimize on close」选项，使后续启动不显示窗口和任务栏按钮——只有托盘图标——关闭窗口时最小化而不是退出。

事实与边界：

- 这些选项位于 `ThrottleStop.ini` 中十六进制掩码 `Options1..Options4` 的位 `0x80`（「Start minimized」）和位 `0x800`（「Minimize on close」）。此映射仅针对 **ThrottleStop 9.7** 验证过，包括静态和行为两方面（验证证据在 `AGENT_LOG.md` 中）；常量已在 `src/throttlestop.rs` 中参数化，以便未来的 ThrottleStop 版本可以重新验证和调整。
- ThrottleStop 退出时会重写其 ini，因此在它运行时编辑该文件是不可靠的。助手因此执行 停止 → 修补 → 重启 循环，并保留修补前 ini 的同级备份副本。当这些位已经正确时，文件不会被重写（`changed=false`），但仍会重启，使最终状态保持一致。
- ThrottleStop 通常以**提权**运行。普通的 MiniBook Toolkit 进程无法可靠地停止或重启它，因此该操作被委托给同一 MiniBook Toolkit 二进制文件的短生命周期副本，通过 ShellExecute `runas` 启动——每次运行一次交互式 UAC 同意，无 UAC 绕过、无服务、无令牌操纵。MiniBook Toolkit 自身做任何其他事情都不需要提权。
- 检测扫描按用户 winget 软件包布局（`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`）；其他安装位置可以在配置中通过 `windows.throttlestop_path` 显式设置。
- 请勿在本仓库或其发布产物中再分发 `ThrottleStop.exe` 或其驱动文件。

### 节能模式同步 (Windows)

Windows 11 有一个系统级**节能模式**（快速设置磁贴，节电模式的后继者），它独立于传统电源计划和电源模式覆盖层。MiniBook Toolkit 将它与三种模式同步：切换到 **Eco 会开启节能模式**，切换到 **Max 会关闭它**，而 **Normal 完全不管理它**。该偏好可按模式配置（`[modes.eco]`/`[modes.normal]`/`[modes.max]`，`es_preference = "on" | "off" | "none"`）。

语义与边界，如实说明：

- 该偏好**在每次成功模式切换时精确应用一次**。没有持续强制的循环：用户之后手动翻转节能模式绝不会被覆盖，直到下一次模式切换。MiniBook Toolkit 不与用户对抗。
- 当微软文档记载的组策略「Enable Energy Saver to Always Be On」（`HKLM\Software\Policies\Microsoft\Power\EnergySaver`，`EnableEnergySaver`）生效时，写入会被刻意跳过并记录事实，因为在该策略下用户级写入毫无意义。
- 每次应用都会通过三个独立渠道读回应用前状态并记录，因此日志显示的是系统实际行为，而不是写入所期望的结果。

写入路径使用**未文档化**的 Windows Notification Facility 状态发布（`ntdll!RtlPublishWnfStateData`，状态名 `0x41C6013DA3BC3075`，载荷 u32 LE 1 = 开 / 2 = 关）——与 Windows 快速设置磁贴执行的是同一机制，也是生产应用 G-Helper 在实际环境中所依赖的同一互操作事实。没有复制任何第三方代码；状态名和载荷编码是系统互操作事实。由于该 API 未文档化，它可能在未来 Windows 构建中改变；失败模式是良性的（记录一个非零 NTSTATUS，其他所有功能不受影响）。读取渠道和完整风险分析记录在 `src/energysaver.rs` 和 `AGENT_LOG.md` 中。

Linux 没有系统级节能模式接口；该偏好会被解析，但在那里不起作用。

### 显示器刷新率配置文件 (实验性, Windows, CHUWI MiniBook X)

MiniBook X 的面板出厂刷新率为 50 Hz。设置 → 显示提供一个可选的 60 Hz 配置文件，严格根据面板**自身的出厂时序**构建（1200×1920 位于 1272×2174 总像素内，重新定时到 50 和 60 Hz）——绝不提供第三方或计算出来的时序，因为这台机器的面板在开发过程中曾在一个计算的「精确」模式上显示出可见的条纹。

整个过程刻意封闭：

1. **资格实时检查。**页面通过文档记载的 `QueryDisplayConfig` API 读取活动显示器拓扑，要求出厂 CHUWI MiniBook X（U300）面板是**唯一**活动路径——当第二个显示器被镜像或扩展时，安装和试用控件会被禁用，而恢复用的移除路径保持可用，使外接显示器的用户始终能回到出厂状态。
2. **安装是明确的两步点击操作**，通过同一二进制的短生命周期 UAC 同意副本执行。它在面板自己的设备实例下写入单个 `EDID_OVERRIDE` 块，如果那里已存在任何 override 则拒绝，重启显卡适配器，然后重新验证写入的字节——若验证失败则自行回滚该 override。驱动重启会让**所有**连接的屏幕短暂黑屏。
3. **Try 60 Hz** 在确认后关闭 Toolkit。请保持内置显示器为唯一活动显示器。一个独立的 Windows 对话框给您 15 秒时间决定。如果画面不稳定，请选择 **Revert to 50 Hz**。若无应答，守护进程会尝试恢复 50 Hz。**This session only** 不设置启动偏好，但 Windows 可能自行记住该模式。**After reboots too** 让 Toolkit 在启动时恢复 60 Hz；登录时恢复需要开机自启。Toolkit 会自动重新打开。
4. **Remove the Toolkit profile** 会核对注册表布局和前两个时序描述符是否与已知 Toolkit 配置文件一致，而不是比对整个 EDID。它会移除识别出的 override 并请求重启驱动。若要切回 50 Hz，请先使用 **Return to stock 50 Hz**。

诚实的限制：EDID override **在重启和卸载后依然保留**，直到从 设置 → 显示 中移除；如果想要完全出厂状态的系统，请在卸载前移除它。显示器模式属于固件/驱动领域，任何结果都无法保证——如果面板在 60 Hz 下显示条纹或闪烁，请还原到 50 Hz，移除配置文件，如果画面仍然异常，请执行完全关机（保存工作后 Shift + 关机）。其余见限制列表。

### Linux

后端调用 `powerprofilesctl`：

- Eco → `power-saver`
- Normal → `balanced`
- Max → `performance`

运行时依赖为 `power-profiles-daemon` / `powerprofilesctl`。

## 技术栈

- Rust，edition 2021
- `tray-icon` / `muda` 用于跨平台托盘
- `eframe` / `egui` 配合 `glow` 渲染器用于悬浮小部件
- `dirs` 和 `toml` 用于平台配置
- `winreg` 仅在 Windows 上用于按用户 Run 键和只读/修复注册表访问
- Windows 上运行时绑定的 Win32 `powrprof` FFI，用于电源计划和覆盖层激活；使用 `std`/`core` FFI 实现，无额外 crate

发布配置使用 `opt-level = "z"`、thin LTO、单代码生成单元、`panic = "abort"` 和符号剥离。体积优先于峰值 UI 渲染速度，因为应用是事件驱动的，计算量微不足道。

## 构建

### Windows 环境要求

项目面向 `stable-x86_64-pc-windows-gnu`，**不需要 Visual Studio**。
但它确实需要 `PATH` 上一套足够完整的 MinGW binutils，
而这是一个真实的、容易被忽略的要求：

1. 安装带 GNU 工具链的 rustup：

   ```powershell
   rustup install stable-x86_64-pc-windows-gnu
   ```

2. **rustup 自带的 MinGW 目录本身并不够用。**
   它附带了 `dlltool.exe`、`ld.exe` 和 `gcc`，但**没有 `as.exe`**。
   `dlltool` 在生成 `windows_x86_64_gnu` 导入库时会在运行时调用
   汇编器，因此在全新的机器上链接步骤会以
   `dlltool ... CreateProcess` 错误失败。你需要完整的 binutils 安装——
   MSYS2 的 `mingw-w64-x86_64-binutils` 包是标准来源。

   要么安装 [MSYS2](https://www.msys2.org/) 并运行
   `pacman -S mingw-w64-x86_64-binutils`（其 `C:\msys64\mingw64\bin`
   随后包含所需的一切），**或者**使用仓库脚本，它无需 MSYS2 安装
   直接从 `repo.msys2.org` 下载完全相同的软件包，并解压到被 git
   忽略的 `target\tools\`：

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
   ```

   该脚本只使用 Windows 内置的 `tar.exe`（可读取 zstd 压缩的
   pacman 软件包）并缓存已下载的软件包，因此重复运行开销很小。
   这正是开发机器上使用的配置；精确的软件包版本和运行时 DLL
   依赖分析记录在 `AGENT_LOG.md` 中。脚本还会编译微小的直通
   预处理器垫片（`scripts/rcpp-shim.rs`），它是 GNU `windres`
   在没有 C 编译器的机器上所需的，以便嵌入 Windows 版本资源
   （文件属性 → 详细信息）；没有它构建仍然成功，只是没有版本元数据。

3. 在 `PATH` 上同时具备 cargo 和 binutils 的情况下构建：

   ```powershell
   $env:PATH = "$PWD\target\tools\rcpp-shim;" +
     "$env:USERPROFILE\.cargo\bin;" +
     "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
     $env:PATH
   cargo build --release
   ```

   使用完整 MSYS2 安装时，用 `C:\msys64\mingw64\bin` 替代
   `target\tools\...` 路径。任何已经能解析 `as.exe`/`dlltool.exe`
   的 shell 只需要：

   ```powershell
   cargo build --release
   ```

单一可执行文件为：

```text
target\release\minibook-toolkit.exe
```

### Linux 编译检查

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

原生 Linux GUI 构建可能额外需要平台栈所需的系统开发库。该 crate 选择纯 Rust 的 KSNI 托盘后端，因此 `tray-icon` 本身不需要 GTK 开发库。

## 运行

```powershell
.\target\release\minibook-toolkit.exe
```

应用是托盘进程。它不需要终端或管理员提权。

## 测试与资源生成

```powershell
cargo test
cargo run --release --example generate_icons
```

该示例用运行时使用的同一矢量几何重新生成 `assets/` 中的 PNG 文件。

## 配置

默认配置路径遵循平台配置惯例。在 Windows 上通常是：

```text
%APPDATA%\minibook-toolkit\config.toml
```

示例：

```toml
schema_version = 8
autostart = true
show_widget = false
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

# 睡眠/电池守护升级阈值，单位为分钟。零表示永不。
hibernate_after_sleep_minutes_ac = 0
hibernate_after_sleep_minutes_dc = 120

# 按分支的电源按钮和原生合盖动作。系统默认表示
# 不受管理：不写入任何内容，任何已备份的原始值都会被恢复。
power_button_action_ac = "system_default"
power_button_action_dc = "system_default"
lid_action_ac = "system_default"
lid_action_dc = "system_default"

# 自定义合盖行为（用户态，在 MiniBook Toolkit 运行时生效）：
# system_default / do_nothing / cycle_modes / switch_mode / run_command /
# display_off。lid_custom_mode 是 switch_mode 的模式标识，
# lid_custom_command 是 run_command 的 shell 命令。
lid_custom_action = "system_default"
lid_custom_mode = "normal"
lid_custom_command = ""

# 面板和小部件渲染哪些实时数据项。全部默认为 true。
# 详细的电池/GPU/内存行仅限面板；紧凑的小部件
# 保持其有意缩小的电池 + CPU 摘要。
[display]
battery_percent = true
watts = true
time_remaining = true
cpu_load = true
cpu_freq = true
battery_details = true
gpu = true
memory = true
effective_state = true
hardware_telemetry = true

# 按模式的节能模式同步。所示为默认值；"none" 表示
# 该模式从不触碰系统节能模式。
[modes.eco]
es_preference = "on"

[modes.normal]
es_preference = "none"

[modes.max]
es_preference = "off"

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."
# 当 ThrottleStop.exe 未安装在按用户 winget 软件包布局中时的
# 可选显式路径。仅作检测覆盖；绝不捆绑。
# throttlestop_path = "C:\\Tools\\ThrottleStop\\ThrottleStop.exe"
# 当 Agent 模式或自定义合盖行为把 LIDACTION 强制为零，
# 或受管原生合盖动作生效时自动填充；等待恢复的
# 原始按计划 AC/DC 合盖值。通常不存在/为空。
# [windows.lid_backup]
# 05923c5a-.... = [1, 1]
# 受管电源按钮动作同理。
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]
# Agent 模式持久睡眠超时写入同理。
# [windows.agent_sleep_backup]
# 05923c5a-.... = [900, 600]
# 睡眠守护需要普通唤醒计时器期间的原始按计划 RTCWAKE AC/DC 值。
# 通常不存在/为空。
# [windows.rtcwake_backup]
# 05923c5a-.... = [1, 0]
# 显示器刷新率配置文件状态，由 设置 → 显示 管理，通常不存在。
# boot_hz = 60 仅在 Toolkit 启动时重新应用已确认的刷新率——
# Windows 也可能自行记住上次的模式。
# [display_unlock]
# installed_family = "factory"
# confirmed_rates = [60]
# boot_hz = 0
# 睡眠修复的精确写入前原始值。这些字段由 UI/助手协议管理，
# 通常不存在。AoAc 对用于区分
# 「不存在备份」和「注册表值原本就不存在」。
# remediation_hibernate_original_enabled = false
# remediation_fast_startup_original_enabled = true
# remediation_aoac_original_present = true
# remediation_aoac_original_value = 0

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hook 是可选的用户控制的 shell 命令，在成功的模式切换后执行。它们是 OEM 工具或高级实用程序的扩展点。在 Windows 上，hook shell 以 `CREATE_NO_WINDOW` 启动，因此 hook 不会打开闪烁的控制台窗口。（MiniBook Toolkit 自身的硬件访问仅通过下文所述的、单独且明确授权门控的第 9 轮硬件服务存在——绝不通过 hook，绝不免提权，绝不静默。）

无效的 TOML 不会被静默忽略：它会被移存为 `config.toml.bad` 并使用默认值。

### 配合 ThrottleStop 使用 hook

上文描述的助手涵盖常见情况——让已有的 ThrottleStop 安装隐形启动。如果需要，按模式的进程编排仍可通过 hook 使用：自行安装 ThrottleStop，把它的配置保留在它自己的 `ThrottleStop.ini` 中，让 MiniBook Toolkit 在模式变化时启动或停止那个独立的安装。

示例（自行调整路径并选择模式）：

```toml
[hooks]
# 选择 Eco 时启动用户独立的 ThrottleStop 安装。
on_eco = "start \"\" \"C:\\Tools\\ThrottleStop\\ThrottleStop.exe\""

# 在其他模式下停止它。`exit /b 0` 让已经退出的进程
# 成为无操作，而不是 hook 失败。
on_normal = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
on_max = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
```

说明：

- 这只是进程编排的示例，不是推荐的热或电压配置文件。
- hook 与 MiniBook Toolkit 自身一样免提权运行。从 hook 启动或结束一个提权运行的 ThrottleStop 受 Windows 权限限制；助手功能中经同意的提权帮手正是因这一边界而存在。无人值守提权请在 MiniBook Toolkit 之外使用官方任务计划程序说明。

## 硬件控制服务 (第 9 轮架构, 第 11 轮加固部署)

第 9 轮为 Chuwi MiniBook X（Intel U300）增加了一个可选的、严格授权门控的硬件控制层。它作为单独的特权 Windows 服务存在，在架构上与托盘应用隔离：

```
无特权托盘 UI  →  带 ACL 的命名管道（严格的版本化白名单协议）
              →  minibook-toolkit-hw 服务  →  签名的 PawnIO 驱动  →  EC / MSR
```

安全属性，由代码强制实施，而非仅靠文档：

- **没有任何任意硬件访问穿过管道。**协议是版本化操作的固定白名单，带长度受限的严格成帧；管道 DACL 授予 SYSTEM/Administrators 完全访问权、经身份验证的本地用户读写权，远程客户端被拒绝。格式错误的输入会关闭连接。
- **仅加载哈希锁定、经签名验证的上游 PawnIO 模块。**驱动强制的签名验证经过现场否定测试：翻转一个比特的模块 blob 会以 `STATUS_INVALID_SIGNATURE (0xC000A000)` 被拒绝。
- **前置组件 bootstrap 是显式、固定版本且只需一次同意的。**点击 Deploy 后，先在非特权进程中下载恰好两个固定的上游构件——PawnIO 2.2.0 安装程序和 0.2.12 签名模块归档——验证其 SHA-256，并只解出 `IntelMSR.bin`、`LpcACPIEC.bin` 以及上游 `COPYING` 声明。随后的一次 UAC 提示会运行封闭的 helper 操作：它把用户本地 staging 目录视为敌意输入，重新验证每个载荷字节；只有在驱动服务不存在时才安装 PawnIO；绝不升级/降级/修复/移除已有 PawnIO 安装；写入加固后的模块副本并部署服务。PawnIO 被视为共享内核驱动，之后也不会由 MiniBook Toolkit 删除。准确 URL 和哈希是 `src/hwbootstrap.rs` 中的常量；完成状态不会轻信 helper 输出，而是通过 SCM 状态、精确的服务/协议身份、最终模块哈希和 capabilities 往返独立验证。
- **RAPL 功率限制**（按模式的 PL1/PL2/窗口，用户可配置）实现了任何写入前一次性捕获出厂 baseline、每次写入的读回验证、外部写入冲突拒绝（ThrottleStop 运行时直接拒绝写入）、重置/关闭时经验证恢复出厂状态，以及恢复后重新验证。损坏的 baseline 证据会禁用写入，而不是被覆盖。
- **风扇控制**（Auto/Quiet/Balanced/Performance 策略类别——原始占空比在控制器之上的任何层面都无法表示）实现了完整的所有权架构：在首次硬件写入前写入持久的 create-new 所有权标记、对恰好一个控制位的读-改-写、占空比写入限定在已验证集合内（零或 20–88，第 13 轮现场确认）、绝不进入未验证低速区间的 +2/−1 有界斜坡、由独立 MSR 封装温度驱动的热紧急覆盖（绝不只靠 EC 字节）、读回验证的写入、检测到外部写入时释放而非对抗、传感器丢失或不变量违反时 fail-closed 释放、带 `release_pending` 证据的有界幂等释放、启动时对孤立状态的协调，以及对外来所有权的明确用户确认的受监督恢复流程。电源转换在睡眠前的电源事件预算内释放，并在恢复后重新验证。
- **控制器之下的纵深防御：**无论上层请求什么，服务侧 EC 写入路径仅将恰好两个寄存器列入白名单；MSR 写入路径仅列入恰好一个。
- **第 11 轮部署加固：**服务控制管理器（SCM）绝不执行用户可写应用目录中的副本。部署把运行时映像暂存在 `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`，将服务注册指向该处，经同意移除服务时再次删除运行时映像，并在一个无法删除的旧注册会导致两个代理争抢同一硬件时拒绝部署。
- **键盘背光是诚实的否定结果：**调查确定其控制位于仅在姊妹平台 N150 上验证过的 I2EC 内部存储器中，即使只读观察也需要 SuperIO 配置写入，而允许这些操作的出厂签名模块对生产环境来说过于宽泛。该能力报告 `NotProbed` 并附带原因，而不是假装支持。

**离线/手动构件回退。**下载必须是显式的，但不一定非要由应用本身完成。如果机器无法访问 GitHub，可在其他环境下载完全相同的固定文件，核对 `src/hwbootstrap.rs` 中的哈希，把它们以 `PawnIO_setup.exe` 和 `release_0_2_12.zip` 为名放入 `%TEMP%\minibook-toolkit-pawnio-bootstrap`，然后点击 Deploy。哈希匹配的缓存文件会被复用；不匹配的文件会被删除或拒绝。如果已经安装 PawnIO，则不需要安装程序文件。

**0.18.0 的验证边界。**单 UAC bootstrap 已在一台已安装 PawnIO 2.x 的 U300 上以 repair/update 路径完成实机验证：固定安装程序正确地没有运行，最终模块哈希一致，服务二进制被替换为 0.18.0，SCM/module/IPC 验证通过。完全没有 PawnIO 的首次安装仍是唯一未测试的分支。

**验证状态，如实说明：**特权硬件路径在更名前已在 MiniBook X 上现场验证；完整证据矩阵在 `docs/HW_VALIDATION_VERDICT.md` 中。PawnIO 签名强制、MSR 遥测、RAPL 写入/读回/恢复、ThrottleStop 冲突拒绝、EC 读取、服务生命周期以及风扇所有权/斜坡/释放机制全部通过了受控的上机验证。持续风扇控制如实为**部分/受平台争抢**：当固件热管理在验证期间重新夺回控制时，控制器正确地拒绝对抗、释放所有权、验证自动控制并报告了该事件。第 11 轮改变了服务的身份和部署路径。更名后的安装/更新/卸载链随后在生产机器上得到实证验证（第 25 轮，证据在 `AGENT_LOG.md` 中）：全新静默安装、对外来副本的精确路径保护、覆盖运行中程序更新时的终止与逐位精确的载荷恢复、完全清理的静默卸载全部通过。两条路径仍然诚实地未经验证：旧版 power-mode 迁移（需要在验证机器上已不存在的更名前暂存安装）和交互式向导页面 UX。

## 限制与已知问题

- 三个 `MiniBook Toolkit *` 计划之外的 Windows 模式检测是一种展示层面的启发式。点击某个模式总是执行显式切换。
- Agent 模式、屏幕常亮和立即关闭显示器是为 Windows 实现的。在 Linux 上，开关会被持久化但当前没有效果；logind inhibitor 锁是自然而然未来的实现。
- 物理合盖路径无法远程证明：盖上盖子需要有人在机器旁。第 7 轮证明的是除物理按压之外的完整链条：启动时成功注册 `GUID_LIDSWITCH_STATE_CHANGE`、广播解析器逐字节精确的单元测试、按分支原生动作和强制不采取任何操作的解析在所有计划中应用并读回，以及完整的备份/恢复循环把每个计划——包括一个外来的不相关计划——恢复到其精确原始状态（完整证据在 `AGENT_LOG.md` 中）。端到端合盖行为本身遵循文档记载的 `powercfg`/电源设置通知语义。
- `ES_AWAYMODE_REQUIRED` 被无错误地锁存，但其真实效果（把外部发起的睡眠转换为关闭显示器运行）无法在不故意让机器睡眠的情况下验证，而远程会话中这是不可恢复的。
- 物理电源按钮无法在远程验证会话中按下。已证明的是每个支持的值在每个 MiniBook Toolkit 计划中的 `PBUTTONACTION` 设置均被外部读回；实际按压行为遵循文档记载的 Windows 语义，长按无论如何配置都仍是固件/EC 强制关机。
- 电源按钮动作、合盖动作和 ThrottleStop 助手是 Windows 功能；它们的菜单项在 Linux 上被禁用。在 Linux 上，电源按钮和盖子由 systemd-logind 管理（`/etc/systemd/logind.conf` 中的 `HandlePowerKey`/`HandleLidSwitch`），这需要以 root 编辑系统配置文件——按设计超出此工具的用户级范围。
- 瓦数读数是电池固件的充放电估计，不是实时系统功率计。在第 7 轮机器上实测（Windows 11 26H2，Intel U300）：接通电源时，该值是充电控制器遥测，仅当容量寄存器跳动时阶梯式更新——以 7+ W 充电时约每 15–30 秒一次，满电涓流区每几分钟一次——且在 20 秒压力窗口内不响应接通电源时的 CPU 负载。零值或无方向读数表示「固件未报告」，此时会隐藏显示而不是展示误导性的零。放电路径无法远程测量（机器在被观察时始终接通电源）；符号处理遵循文档记载的语义且基于绝对值，因此无论哪种固件惯例都能正确渲染。设置 UI 本身在开关旁附有这一注意事项的简短形式。
- 按压电源按钮时的自定义应用定义动作在当前 Windows 上不可实现：第 7 轮实验（记录在 `AGENT_LOG.md`，探针源码保留在 `examples/displaystate_probe.rs`）表明，即使显示器电源状态发生变化，`GUID_CONSOLE_DISPLAY_STATE` 通知也从未投递，因此设计的「捕获显示器关闭转换」机制没有事件来源。多次点击或按压模式的电源按钮行为仍如以前一样不可能。
- ThrottleStop 助手的 ini 位映射仅针对 ThrottleStop 9.7 验证，与其他版本使用前必须重新验证。每次运行需要一次交互式 UAC 同意，无法无人值守运行。自动检测覆盖按用户 winget 软件包布局；其他安装位置需要 `windows.throttlestop_path`。
- 睡眠/电池守护仅为 Windows 实现。它只能为 MiniBook Toolkit 运行时观察到的睡眠转换布防升级；导入事件日志可以重建历史，但无法追溯布防计时器。唤醒计时器是尽力而为的平台机制，要求计划的 `RTCWAKE` 策略允许普通计时器，且不是精确的实时保证。
- 守护唯一的自动工作保留否决是用户输入/恢复证据。如上文所述，不存在可靠的文档记载免提权全局活动工作查询；下载和计算在休眠期间不会继续，因此无人值守任务的用户应将相应阈值设为零。
- 耗电精度受电池固件容量量化和更新节奏限制。没有测得容量下降的会话被诚实地标记为未测得下降，而不是零功耗。
- Sleep Study 本质上是 Modern Standby 报告，在验证机器的经典 S3 配置上预期不可用或为空。Energy 报告是真实的短时内核诊断跟踪，最好在空闲时运行；它可能需要一次 UAC 同意，打开生成的 HTML 取决于机器的浏览器关联。
- 睡眠修复写入是罕见的显式动作，不是持续强制。每项都需要交互式 UAC 同意；AoAc 修复还需要重启才能生效。回滚恢复记录的写入前状态，但无法撤销用户已经执行的重启。
- 完全关机时的电池耗电和仅 12V 充电是硬件/平台边界，不是 MiniBook Toolkit 能修复的软件缺陷。
- 第 8 轮验证刻意保守：解析器、日志重建、决策、备份映射和助手序列化经过单元测试，早期受控实验验证了唤醒/休眠升级证据链。对完成的 UI 驱动修复/回滚流程的最终用户批准受控测试仍在待办；它记录在 `AGENT_LOG.md` 中，而不是被悄悄视为完成。
- 硬件控制需要受支持的 Windows U300 配置文件。现场测试覆盖了风扇接管和释放，不保证对抗固件干预的持续控制。见 `docs/HW_VALIDATION_VERDICT.md`。
- 显示器刷新率配置文件仅限 Windows，且限于识别出的出厂 CHUWI MiniBook X（U300）面板。其 `EDID_OVERRIDE` 注册表数据**在重启和卸载后依然保留**，直到从 设置 → 显示 中移除——重新安装工具包并使用移除仍是受支持的清理路径。显示器模式是固件/驱动领域：工具包验证它写入的内容并提供带自动 50 Hz 回退的受保护试用，但**没有硬件安全保证**——可见伪影意味着停止测试、还原 50 Hz 并移除配置文件。
- 更新托盘应用不会替换 `%ProgramData%` 中暂存的硬件服务映像；服务更新和移除是 设置 → 硬件 中单独的授权门控步骤。
- Linux 在此工作区有编译覆盖，但没有运行时硬件验证。
- 重新登录后的自启路径会被创建且可检查，但完整的重启/重新登录验证不属于开发机器测试的一部分，除非 `AGENT_LOG.md` 中明确注明。
- 悬浮小部件使用 OpenGL（`glow`）窗口。非常老旧或损坏的 OpenGL 驱动可能阻止它打开；托盘仍是主要界面。在此 Windows/winit 组合上，通过视口构建器请求的初始窗口大小和位置在创建时会被丢弃；MiniBook Toolkit 在启动后重新应用两者，这经过实证验证，但可能与异常的多显示器 DPI 设置相互作用。
- 节能模式同步通过未文档化的 WNF 状态发布写入。它与快速设置磁贴执行的是同一机制，并已被 G-Helper 在实际环境中验证，但微软可能不另行通知就更改它；失败会被记录，且绝不会破坏模式切换本身。文档记载的 `GetSystemPowerStatus` `SystemStatusFlag` 不反映接通电源时现代节能模式的启用（在验证机器上实测），因此产品改为读取注册表 override 和内核有效状态渠道。
- Eco 的节能效果取决于机器自身的节能模式配置（亮度权重等）；MiniBook Toolkit 只翻转系统状态，不定义节能模式做什么。
- Windows 验证机器上实测的空闲内存处于边缘：50.09 MiB 私有内存（82.8 MiB 工作集），略高于严格的 50 MiB 产品目标，尽管空闲 CPU 实测为零。这一点在 `AGENT_LOG.md` 中透明记录。
- 无障碍是刻意分层的：小部件通过 accesskit 向屏幕阅读器暴露完整控件树（实测），而弹出面板和设置窗口是 egui *子视口*，eframe 0.38 根本不为它们初始化无障碍适配器（`init_accesskit` 仅为根视口运行——已在框架源码中验证）。因此，面板和设置的每项功能都在原生托盘菜单中有副本，该菜单由 Windows 自己以无障碍方式渲染；屏幕阅读器用户不会失去任何功能，只失去自定义窗口的呈现形式。
- MiniBook Toolkit 计划是忠实的自定义副本，不是出厂 Windows 计划逐字节相同的克隆（例如出厂「平衡」保持不同的亮度）；外部切换到外来计划会诚实地显示为自定义状态。

## 路线图

- 在一个或多个 Linux 发行版上进行运行时验证。
- 可选的切换失败原生 Windows 通知。
- 在用户批准的受控电源测试下，对正常 S3 升级分支和修复回滚进行运行时验证。
- 更多界面语言（本地化基础设施是数据驱动的）。

## 作者

由 [geladons](https://github.com/geladons) 构建并维护，是净室、MIT 许可的社区项目——与 AI 智能体迭代开发，在一台真实的 CHUWI MiniBook X（U300）上验证；完整的测量日志在 [`AGENT_LOG.md`](AGENT_LOG.md) 中。

## 许可证

MIT。见 [`LICENSE`](LICENSE)。
