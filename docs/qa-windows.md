# Windows 验收记录

初次记录：2026-11-07，最近补充：2026-11-08。代码基线：`master@cd3d538`。本次改动保留在工作区，
未提交、未推送。Windows 本机自动回归通过；尚未满足全部正式交付门槛。
按用户要求，已停止隔离沙盒测试，不再启动模拟环境。

## 本次实现

- 文本保存按目标串行化，以原始字节 SHA-256 检查外部改动及其他标签保存。
  原子替换前再检查一次；编码无法表示新增字符时阻止写盘并提供 UTF-8 副本。
  保存完成只确认快照版本，保存期间继续编辑仍显示未保存。
- 逐侧编码重开覆盖 UTF-8、UTF-16/32、GB2312 / GBK、GB18030、Big5、
  Shift JIS、Windows-1252。GB2312 标签使用兼容 GBK 解码器。普通保存保留
  原编码、BOM 和换行；默认忽略 LF/CRLF/CR 风格，可切换为严格比较，也可逐侧转换。
  文本与只读十六进制视图之间可切换，未保存的原标签保留。
- 目录使用独立会话和扫描版本；过期行 ID 拒绝执行。两侧实际类型和路径分别保存，
  文件与目录同名显示冲突。分页传输树和扁平列表，不完整扫描禁用写入。
  复制和回收站操作确认实际路径，结束后刷新一次。
- ZIP/TAR 共用路径校验，限制 20 万条与实际解压 4 GiB；
  7-Zip 先检查清单，链接、特殊路径或无法确认的条目拒绝解包。
  归档临时目录在最后一个引用标签关闭后释放。
- 文档版本缓存快照与行索引，80 ms 防抖，每会话一个计算在途、一个最新请求待处理。
  过期结果不可发布或用于合并。搜索在可取消 worker 中执行，滚动按帧同步，
  行内装饰仅计算视口。4 MiB 或 10 万行进入显示性能模式，保留编辑、合并和保存。
- 首页、标签栏和工作区重做；默认双输入、按需第三输入、最近比较直接打开；
  差异导航可收起。浅色纸白、深色石墨、青色强调，沿用本地字体和 SVG 图标。
  第二次命令行启动按调用方目录解析相对路径，并复用现有窗口。

## 已执行的检查（2026-11-07）

环境：Windows 11 26H2，WebView2 / EdgeDriver 156.0.4314.58，Rust 1.95，
Node.js 24.19，Git 2.56，Mercurial 6.3.2，7-Zip 26.05。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo clippy --locked --offline --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test --locked --offline --workspace` | 107 通过，0 失败；包含桌面后端 |
| `npm test`，位于 `apps/desktop` | 2 通过，0 失败 |
| `npm run tauri build`，位于 `apps/desktop` | Release / NSIS 构建通过 |
| 本机 Tauri WebDriver | 11 组流程通过，0 失败 |
| Git / Mercurial / 7-Zip 实际命令 | 本机通过；Git/Hg 状态与文本差异、7z 解包 |
| 原生 Windows 文件选择与资源管理器拖放 | 已实跑并成功打开双栏差异 |
| 英文浅色 / 中文深色 / WebView2 150% 布局 | 通过；150% 使用 CDP 设备缩放 |
| Windows 原生系统 DPI 150% | 未验证 |
| 安装 → 升级 → 启动 → 卸载完整链路 | 未完成；隔离测试已停止 |
| macOS / Linux 本机运行及包验收 | 未验证；保留三平台构建与核心测试 CI |
| 远程 CI | 未运行；工作区无 Git 远程 |

Rust 回归覆盖保存冲突、快照后继续编辑、旧编辑版本、UTF-16 代理项边界、
BOM/EOL 和混合换行、编码不可表示、失效目录行 ID、目录会话隔离、
文件/目录冲突、解包越界和限额、三方冲突、CLI 输出与退出码。
新增大文件快速路径与 Myers 对照，并检查移动行仍按插入/删除对齐。
六种 VCS 的原有解析、能力和 Git 命令测试保留；其余四种 VCS 未做本机集成验收。

WebDriver 驱动真实 Windows WebView2，覆盖首页输入、编辑/撤销/搜索、
切标签状态、单实例相对路径、保存冲突与恢复、GB2312 解码、严格换行、
无法保存 emoji 时原文件不变及 UTF-8 副本选项、二进制、目录复制/回收站、
归档引用生命周期、图片差异、Git/Hg、三方合并、`.meldcmp` 和最近记录。
原生文件框和资源管理器拖放使用相同界面版本、核心快速路径加入前的构建实测；
最终构建另完成全部 WebDriver 流程。

## 复跑方式

先构建 Release，并准备与已安装 WebView2 版本一致的 EdgeDriver 和
`tauri-driver`。步骤参考 [Tauri 官方 WebDriver 文档](https://v2.tauri.app/develop/tests/webdriver/example/webdriverio/)。
驱动工具可以放在工作区 `.tmp/qa-tools`，无需全局安装。

```powershell
cargo test --locked --workspace
cd apps/desktop
npm ci
npm test
npm run tauri build
cd ../..
node scripts/qa/desktop-windows.mjs target/release/codecomparison.exe .tmp/qa-tools/bin/tauri-driver.exe .tmp/qa-tools/edge-157.0.4341.42/msedgedriver.exe .tmp/qa-change-release
```

套件创建临时输入和 WebView 用户目录，目录复制、删除和仓库命令只操作这些样本。
在独立的非输入 Windows 桌面运行时，先完成前端构建，再从仓库根目录执行以下命令。将 EdgeDriver 路径换成本机 WebView2 的匹配版本。每轮指定新的输出目录，留存报告和截图。后台测试结束后自动释放测试进程、样本和临时配置。

```powershell
cargo build --locked --release -p codecomparison --features windows-qa,tauri/custom-protocol --bin codecomparison
python scripts/qa/desktop-webdriver-background.py target/release/codecomparison.exe .tmp/qa-tools/bin/tauri-driver.exe .tmp/qa-tools/edge-158.0.4370.45/msedgedriver.exe .tmp/qa-background-round-1
```

本机原始报告位于 `.tmp/qa-final/rust-release.log`、
`.tmp/qa-final/build-release.log`、`.tmp/qa-final/desktop-release/webdriver.json`，
同目录保存桌面截图。[性能记录](perf.md)包括全部原始样本路径。

## 交付状态（2026-11-07）

10 万行单侧编辑端到端 P95 从 424.66 ms 降至 190.98 ms，后台从 159 ms
降至 11 ms。10 MiB 打开、比较、目录扫描、滚动、RSS、NSIS 体积在本轮预算内。
热启动 P95 为 1585.77 ms，超过 1500 ms；完整安装链路与原生高 DPI 检查尚未完成，
因此当前构建标为候选版，不标为“Windows 全量验收通过”。

| 本机构建 | SHA-256 |
| --- | --- |
| 基线便携程序 | `DD73C07F0451E97ED806F0397D964F414ABC7B2287EDC69689606D770B7ACE98` |
| 性能测量构建便携程序 | `E64E537C5D96F6F0A90C24A71EDE317403A6A80E9B4230EB585AAFA643D27D88` |
| 性能测量构建 NSIS | `BDC9AC2F741DF49053128A12E7594A83799B60B7BCC9BDE88F0D04BC641D663E` |

Tauri 的安装载荷与便携程序有不同的 PE bundle 标记。保留的安装验证脚本
按 NSIS 内嵌载荷核对安装文件，不把便携程序的哈希当作安装文件哈希。

## 目录列表外观改版补充（2026-11-07）

同日按用户反馈优化目录列表：行高由 22 px 调整为 36 px，文件夹使用金色
图标和加粗名称；代码、图片、归档和链接使用对应 SVG 图标。缺失侧保留名称，
冲突按各侧实际类型显示。树形缩进只影响名称，大小和日期列固定对齐。
目录路径分为侧别、名称和完整路径；状态筛选显示数量，窄窗保留状态符号。
平铺模式把相对路径放在名称下方，分页及虚拟列表继续保留。

- 前端 TypeScript / Vite 构建、2 项前端测试通过。
- 更新后的 Release / NSIS 构建通过；本机 WebView2 原有 11 组回归全部通过。
- 本机额外检查通过：明暗主题、真实 960×600 双栏与三栏窗口、平铺路径、
  缺失侧名称、展开后元数据列对齐、330 文件分页和滚动；可见行 DOM 数保持在 90 以下。
- 本轮没有启动沙盒，没有改动 Rust 引擎，也没有重测上表所列性能预算。

原始回归位于 `.tmp/qa-folder-regression/webdriver.json`，目录视图检查和截图
位于 `.tmp/qa-folder-after-release/`，构建日志为
`.tmp/qa-folder-build-release-retry.log`。

| 更新后本机构建 | SHA-256 |
| --- | --- |
| 候选便携程序 | `C8C7F80B819111AA1EC518B53807E869E9087E6AE74A339F7A40703DB124DF4E` |
| 候选 NSIS | `F3D4A73C9B52D25B40A9C3E9756EB1F1AFD2C17A93B6ACF22398785171C39BC2` |

## 2026-11-08：差异段操作与目录状态

两栏之间增加曲线差异带和逐段双向复制箭头，三方视图提供本地/远端到结果的
箭头。直接作用于点击的段，无需预先选择顶部导航项。保留编辑器撤销，拦截
过期差异、旧标签编辑器和只读目标；连续点击不能应用失效块。相同内容不会
产生多余的未保存标记。修复段复制在无末尾换行时的追加、删除和 Unicode 偏移。

目录状态的名称、背景、边条、符号、筛选按钮统一配色：新增绿色、修改蓝色、
缺失橙色、类型冲突紫色、读取错误玫红色，明暗主题分别调色。
修复缺失计数和筛选：单侧条目同时属于新增与缺失，计数包含文件和目录，
并且仅统计本次比较的有效侧。后端保留原独占文件计数以兼容旧调用。

本轮使用同机 Windows WebView2 / EdgeDriver **157.0.4341.42**，Release / MSVC。
WebView2 已由前次的 156 自动更新，新旧性能不能直接归因于代码变化。

| 本轮检查 | 结果 |
| --- | --- |
| Rust fmt / Clippy（所有目标，警告视为错误） | 通过 |
| Rust workspace，包含桌面后端 | 108 通过，0 失败 |
| 前端测试 | 8 通过，0 失败；含穷举小范围行拼接、末尾换行、Unicode、可见块和按钮范围 |
| TypeScript / Vite、Release / NSIS 构建 | 通过；NSIS 4.32 MiB |
| 最终 Release 的真实 WebView2 回归 | 14 组通过，0 失败；驱动日志无错误 |
| 段箭头位置、自动换行、真实 960×600 窗口 | 通过；首个箭头中心与对应行偏差小于 4 px |
| 10 万行、每 97 行一个修改、连续滚动 70 次 | 通过；可见控件最多 2 个箭头、1 条带，双栏漂移 0 px |
| 明暗主题的新增/修改/缺失/类型冲突 | 实际条目文字、背景、边条颜色均不同；边条与状态文字颜色一致 |
| 双栏/三栏、平铺、330 文件分页与虚拟滚动 | 通过；元数据对齐偏差小于 1 px，可见行小于 90 |

14 组回归增加逐段复制的目标检查、双向撤销、只读控制、快速重复点击、末行
插入/删除、三方分别取本地/远端，以及目录实际状态配色、缺失筛选和操作后
计数刷新；此前编码、保存、归档、图片、VCS、最近记录和多标签流程继续通过。
测试只操作临时样本，本轮没有启动沙箱或模拟环境。

原始报告：`.tmp/qa-change-release/webdriver.json`；额外几何与滚动检查：
`.tmp/qa-change-geometry-release/`；目录布局与配色截图：
`.tmp/qa-change-folder-release/`；Rust 日志：`.tmp/qa-change-rust-final.log`；
构建日志：`.tmp/qa-change-build-release.log`。本轮性能复测见 [perf.md](perf.md)。

| 本轮候选构建 | SHA-256 |
| --- | --- |
| 便携程序 | `9BECF3E330DBB4C00881D94DF81265309C922DFAF98A327950F8E06012C078D2` |
| NSIS | `A18DBD95834EEF2B86EFB6F443695CE647DA0DFE6BC1FD2C2A64FB21ABAA54E9` |

本轮热启动 P95 1439 ms 满足预算，但 10 万项目录首次扫描 11578 ms 超出
8000 ms 门槛，后续扫描 P95 5588 ms。完整安装/升级/卸载链路、Windows 原生
150% DPI、非 Windows 本机运行仍未完成验收。因此仍为候选版；本轮没有把
WebView 设备缩放当作原生系统 DPI 验收。

## 2026-11-08：箭头外观精修

按反馈去掉段操作按钮常驻的方形底色和描边，改为实心 SVG 方向箭头。
悬停使用柔和圆形底色及 1 px 方向反馈，键盘聚焦使用清晰圆环；遵循减少动画
设置。点击区域从 22×22 调整为 24×24，更新按钮排布间距，保持命中区不重叠、
不超出连接栏。复制、撤销、只读和过期段保护保持原有逻辑。

- TypeScript / Vite、Release / NSIS 构建通过；8 项前端回归通过。
- 最终 Release 的 14 组真实 WebView2 回归全部通过，驱动错误日志为空。
- 额外检查通过：明暗主题、默认/悬停/键盘焦点外观、Tab → Enter 段复制和撤销、
  自动换行、真实 960×600 窗口、10 万行滚动。设备缩放 150% 由原回归套件覆盖。
- 70 次滚动：连接带几何读取 P95 0.1 ms，同步处理 P95 0.2 ms，双栏漂移 0 px；
  可见控件最多 2 个箭头、1 条连接带。未重跑完整性能表或安装链路，保留候选状态。

报告和截图：`.tmp/qa-arrow-polish-release/`、
`.tmp/qa-arrow-polish-geometry-release/`；构建日志：
`.tmp/qa-arrow-polish-release-build.log`。前一份完整性能测量程序保存在
`.tmp/qa-change-release/measured-build.exe`，对应安装包为同目录的
`measured-build-setup.exe`。

| 精修后候选构建 | SHA-256 |
| --- | --- |
| 便携程序 | `6A8B8E8262E0204818E3D87C4FC85A9D8A320F42E0AB829E6777B0A54D5AEAC7` |
| NSIS | `A5179CE9068F5A2DEBBA6772DA89EA55D12DCF430597B786A2DBF6E73C881F7D` |
