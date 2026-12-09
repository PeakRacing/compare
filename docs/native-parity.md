# GPUI 原生版功能对照

## Windows 候选版验收总览（2026-12-09）

当前普通便携 EXE 与 NSIS 清单中的载荷摘要已重新核对。下表的「通过」只覆盖该行列出的操作。实窗和性能记录使用带验证入口的 Release 构建，普通便携版、各次 QA 构建以及历史前台验收的二进制摘要分别保存在对应记录中。

| 范围 | 验收结果与证据 |
|---|---|
| 首页、最近记录、单实例 | 通过。GPUI 首页 28 项；Windows 双进程按顺序打开八个标签，核对最终双栏、最近记录、合并输出和 17 份输入。[首页回归](../.tmp/home-replacement-native.log) · [启动转发](../.tmp/native-drive-grouped/result.json) |
| 文本与三方合并 | 通过所列场景。100% 实窗检查行对齐、差异词颜色；三方实窗验证行旁采纳、撤销、重做及结果文件外部修改后的恢复。[像素结果](../.tmp/foreground-acceptance/full/pixel-results.json) · [合并结果](../.tmp/dec8-native-merge-recovery-2/result.json) |
| 格式与保存 | 通过。文本和十六进制切换保留草稿与撤销；GB2312 编码损失可取消并重试另存 UTF-8；双标签冲突保留草稿。[二进制导航](../.tmp/dec8-hex-draft-save/hex-navigation.json) · [保存恢复](../.tmp/dec8-save-unicode/result.json) |
| 目录与归档 | 通过所列场景。两侧新增与缺失配色及筛选；父标签关闭后成员继续可读，末个子标签关闭后释放解包目录。[浅色目录](../.tmp/dec8-folder-colors/zh-CN/light/rows.json) · [深色目录](../.tmp/dec8-folder-colors/zh-CN/dark/rows.json) · [归档生命周期](../.tmp/native-drive-archive-protection/archive-tabs.json) |
| 图片与版本库 | 图片缩放、平移及标签恢复有 12 月 7 日实窗记录。六种客户端本地仓库验收通过；SSH/HTTPS 远程认证未测。[图片实窗](../.tmp/native-image-pan-final-1207/image-zoom.json) · [版本库逐项记录](#2026-12-08-六种版本库客户端本地实测) |
| 回归与交付物 | Windows 根工作区 333 项、原生主程序 492 项、对齐宿主 5 项、前端 93 项通过。Tauri WebDriver 最近一次实跑通过 26 项。12 月 9 日的普通 NSIS 载荷与便携 EXE 一致；隔离安装验收通过 12 项，包含首次安装的快捷方式防覆盖。[根工作区](../.tmp/windows-workspace-dec9.log) · [原生主程序](../.tmp/native-current-full.log) · [对齐宿主](../.tmp/aligned-current-full.log) · [前端](../.tmp/current-tauri-frontend.log) · [WebDriver](../.tmp/home-replacement-webdriver/webdriver.json) · [安装验收](../.tmp/qa-native-parity/native-install-0927cbf2cad749f09c0e05a806b15e0a/result.json) |
| 性能 | 同机启动、打开、编辑、滚动与内存门槛通过。1 万文件对热扫描 P95 为 444 ms，10 万对为 3,228 ms；该目录实验保留系统缓存。[同机预算](../.tmp/paired-home-dec8/desktop-budget.json) · [后台初算](../.tmp/paired-format-dec8/backend.json) · [扫描样本](../.tmp/folder-scan-content-1207/scan.json) |

系统冷启动等待用户通知重启窗口。新配色在物理 150% 下的逐字像素、清空系统缓存后的目录扫描，以及当前修订的 macOS/Linux 桌面实窗仍为未验证。12 月 5 日已实测资源管理器拖放、拼音输入、物理 150% 下复制和保存；这些结果对应当时的构建。当前工作树未配置 Git 远端，CI 配置变更尚无本次远端运行记录。[前台输入](../.tmp/foreground-a379cc1442144d89a8e46f013aeb01e0/verification.json) · [物理 150%](../.tmp/physical-dec5-150/result.json)

### Windows 行对齐像素回归（2026-12-08）

对既有 100% Windows 实窗截图增加故障对照。保持文字和差异颜色，将右栏第一行或填充空行之后的共同文本下移一个物理像素。浅色和深色各验证末行空白、左侧多一行、右侧多一行三种情况，六次均触发对应的行对齐断言。相同截图在原坐标通过逐字颜色和基线检查。此轮回放使用已有截图，未重新采集 150% 画面。[六组回放结果](../.tmp/replay-row-alignment-dec8.json)

### Windows 保存比较文件的换行兼容性（2026-12-08）

Tauri 的 bundle 配置与 GPUI 的 NSIS 都未登记 `.meldcmp` 系统默认文件关联。应用接受位置参数和 `--comparison-file`；资源管理器双击时启动哪个应用取决于用户自己的文件关联。

2026-12-09 已重新构建包含快捷方式防覆盖修复的 Windows x64 普通 NSIS（11,166,652 字节），并通过 7-Zip 流式提取验证载荷与便携 EXE 的 SHA-256 完全一致。使用同一份 NSIS 源码、独立测试目录和临时 HKCU 键实跑 12 项安装检查，覆盖首次安装遇到同名快捷方式时保留原文件、注册失败回滚、带锁升级和卸载、拒绝降级以及卸载后的注册项和快捷方式清理。以不同的 QA 载荷代表旧版本。临时用户文件和本机已有的原生设置文件均通过保留检查。[普通安装包清单](../.tmp/native-shortcut-preserve-candidate/package.json) · [12 项安装验收](../.tmp/qa-native-parity/native-install-0927cbf2cad749f09c0e05a806b15e0a/result.json)

Windows Release 的 GPUI 工作区回归从保存对话框写出会话，再通过位置参数重新打开带 BOM、纯 CR 分行及多行 URI 的双栏会话。测试读取新标签页本身，核对两侧实际路径、编辑器文本、栏名及解码器，并验证自动解码侧在文件改成 UTF-16LE 后能重新识别。相同用例覆盖普通双栏、三方合并及 CRLF 多行 URI，共四种场景。[工作区恢复回归](../.tmp/meldcmp-native-restore.log)

修复后的 Windows 原生主程序 Release 回归 492 项通过，11 项按默认配置忽略。独立对齐宿主 5 项通过，包含接近第十万行的双栏 Unicode 编辑、三方空行与真实空行区分、自动换行和撤销。2026-12-09 在 Windows 主机的临时目录成功创建 NTFS 联接点，目录预览、保存复核和批量比较限额三项专项全部通过。随后执行一次完整的根工作区回归，333 项通过、0 项失败、19 项按默认配置忽略。[原生主程序](../.tmp/native-current-full.log) · [对齐宿主](../.tmp/aligned-current-full.log) · [联接点专项](../.tmp/current-junction-dec9.log) · [Windows 工作区全量](../.tmp/windows-workspace-dec9.log)

本次共享导入器修复了 CR 分行的 `.meldcmp` 被误报为缺少比较类型的问题。Windows 回归从磁盘读取带 BOM 的纯 CR 及混合换行文件，核对两侧路径、中文标签、文本视图与解码器。另用本机 Meld 附带的 GIO 对 CR 分行样本完成双向 URI 交换，读取了两个不同的原始文件。[配置与文件导入测试](../.tmp/meldcmp-eol-tests.log) · [Meld GIO 实测](../.tmp/meldcmp-eol-gio.log)

修复已编入 Windows x64 Release。便携 EXE 为 51,687,936 字节，与 7-Zip 从 11,167,879 字节的普通 NSIS 中提取的载荷摘要一致。临时目录安装测试从上一版载荷升级，完成 8 项检查，覆盖升级中断回滚、带锁卸载和用户文件保留。本轮使用无窗口版本命令验证已安装程序启动，交互与性能记录仍对应此前的 QA 构建。[新版清单](../.tmp/native-meldcmp-eol-package-x64/package.json) · [安装验收](../.tmp/qa-native-parity/native-install-49b083467ea84f4888bfcceeb3be6953/result.json)

### Linux x64 核心与文件读写（2026-12-08）

Ubuntu 上单实例专项 4 项通过，包含真实子进程转交中文路径、标签与输出文件名，并核对并发启动和残留套接字恢复。原生无窗口全套首次实跑为 463 项通过、2 项失败、7 项忽略。失败涉及跨主机 dev 构建找不到默认箭头图标，以及 Linux 的 C 字符分类导致 HTML/XML 中文标签无法自动补全。当前工作树已为 Linux 启用调试构建资源嵌入，并在 Tree-sitter 解析期间使用线程局部 UTF-8 字符分类。两项均加入 Linux CI。2026-12-09 修复后的 Linux x64 测试程序已成功链接，WSL 启动命令尚未产生专项或全量测试结果。[单实例](../.tmp/linux-gpui-instance.log) · [修复前完整结果](../.tmp/linux-gpui-suite.log) · [修复后构建](../.tmp/linux-gpui-fixed-dec9-build.log)

当前工作树已链接为可运行的 Linux x64 GPUI ELF（Cargo dev 配置）。Windows 主机上使用 Zig 的 `x86_64-linux-gnu.2.39` 目标匹配 Ubuntu 24.04 的 glibc；从 Ubuntu 镜像获取 `libxkbcommon-x11-0` 和 `libxcb-xkb1`，按本机 APT 清单验证 SHA-256 后解包到工作区。Ubuntu WSL2 加载该 ELF，`ldd -r` 未报告缺失依赖或未定义符号。[构建日志](../.tmp/linux-gpui-noble.log) · [装载与启动日志](../.tmp/linux-gpui-launcher.log)

Unix CI 在成功链接后运行 `python3 ../../scripts/check-native-launcher.py target/debug/ccmp-native-preview`（从原生工作区执行），按进程退出码与输出检查帮助、版本及缺少输出路径的错误。Windows Release EXE 与 Linux x64 dev ELF 均已通过。Linux 实窗和 macOS 执行结果待验。

当前 GPUI 原生工作区通过 Linux x64 全目标编译检查，包含主程序与测试代码。Windows 主机使用 Zig 编译目标端 C/C++ 依赖，执行 `cargo check --locked --offline --all-targets --target x86_64-unknown-linux-gnu --manifest-path apps/native-prototype/Cargo.toml`，退出码 0。该检查不链接或启动 GPUI 窗口，Linux 实窗仍为未测。[编译日志](../.tmp/linux-gpui-current.log)

共享服务启用全部功能后，Ubuntu WSL2 在 Linux 临时文件系统上通过 123 项库测试和 5 项文件会话测试。覆盖原生 UTF-8 与网页 UTF-16 增量编辑后相同的 BOM 和混合换行、失效版本与只读目标的段复制拦截、旧标签保存冲突、替换前目录符号链接被改指，以及归档成员另存或关闭后的独立释放。默认跳过的 3 项为十六进制导航、尾部索引与十万项目录分页手动基准。Linux 本机构建与复跑命令为 `cargo test --locked -p ccmp-service --all-features --lib --test text_sessions`。[共享服务实跑](../.tmp/linux-ccmp_service-feebd24e0274574f.log) · [文档会话实跑](../.tmp/linux-text_sessions-e64b2499dedfd263.log)

目录比较在 Ubuntu WSL2 的 Linux 临时文件系统上通过 38 项，涵盖大小写匹配、Unicode 排序、符号链接替换以及扫描限制。配置通过 27 项，最近记录通过 2 项。另用 Ubuntu 系统 GIO 和 Windows 安装的 Meld 自带 GIO 分别完成双向 URI 交换，验证中文、空格、分号、井号、百分号及末尾点不会使两个文件混淆。Linux CI 已加入系统 GIO 回归。[目录](../.tmp/linux-ccmp_fs-ed851e4971369169.log) · [配置](../.tmp/linux-ccmp_config-7312276208f76b43.log) · [最近记录](../.tmp/linux-recent_decoders-9d24b9f0e587523d.log) · [Linux GIO](../.tmp/linux-meld_gio-2fdc16e1756c7aaf.log) · [Windows GIO](../.tmp/win-gio-current-dec8.log)

当前工作树使用 Rust 1.99.1 和 Zig 在 Windows 上交叉链接为 Linux x64 ELF，再由本机 Ubuntu WSL2 执行。差异与合并核心 51 项通过，文件读写 22 项通过，零失败、零跳过。覆盖行内差异、三方合并、编码、混合换行和原子替换。此项运行范围为两个库。在有 Rust 的 Linux 主机，等价入口为 `cargo test --locked -p ccmp-core -p ccmp-io --lib`。[交叉构建](../.tmp/linux-core-dec8.log) · [核心测试](../.tmp/linux-core-dec8-run.log) · [文件读写测试](../.tmp/linux-io-dec8-run.log)

相同环境还执行了 12 项 Linux CLI 端到端回归。每项通过子进程调用 Linux 版 `ccmp`，覆盖严格换行比较、显式解码、二进制尾部差异、冲突退出码、合并输出和断开输出管道。普通 Cargo 入口为 `cargo test --locked -p ccmp-headless --test cli`；跨主机执行时，可以在运行测试程序的环境中通过 `CARGO_BIN_EXE_ccmp` 指定目标机上的 CLI 绝对路径。同一套用例在 Windows 上也通过。[Linux 实跑](../.tmp/linux-cli-dec8-run.log) · [Windows 实跑](../.tmp/cli-native-path-dec8.log)

### 2026-12-08 六种版本库客户端本地实测

Windows 临时仓库中，Bazaar 3 项、CVS 4 项、Darcs 3 项、Mercurial 1 项通过。Subversion 共享服务的 2 项和 GPUI 工作区的 1 项通过，Git 工作区的 3 项通过。共 17 项，涉及本地提交、分支间同步、按路径操作、重命名来源及冲突恢复，覆盖的操作因客户端而异。SSH/HTTPS 远程认证仍需单独验证。显式运行共享 Subversion 测试时，Cargo 现在会在遗漏 `repositories` 功能时报告用法错误，避免零项通过。Linux CI 已配置运行该服务测试及原生工作区专项。[四种客户端](../.tmp/vcs-clients-dec8.log) · [Subversion 服务](../.tmp/svn-service-dec8.log) · [Subversion 工作区](../.tmp/svn-workbench-dec8.log) · [Git 工作区](../.tmp/git-workbench-dec8.log)

### 2026-12-08 首页替换已打开的双栏输入

双栏比较回到首页、两个外侧槽已有输入时，批量拖入另一对目录会替换左右槽。旧 Tauri 行为会把第二个新目录放进中间槽，同时保留旧右侧。Windows WebView2 从保存的归档与目录比较进入三槽首页，向中间拖入两个目录后，逐项核对打开的根路径和数量。实窗套件 26 项通过，前端 93 项通过，GPUI 首页工作区 28 项通过。[WebDriver 记录](../.tmp/home-replacement-webdriver/webdriver.json) · [前端回归](../.tmp/home-replacement-dec8-tests.log) · [原生首页回归](../.tmp/home-replacement-native.log)

### 2026-12-08 单实例路径修复后的安装验收

普通 x64 NSIS 包为 11,162,531 字节。用 7-Zip 独立读取包内暂存的主程序，其 SHA-256 与 51,688,448 字节的便携 EXE 一致。用同一载荷和旧版真实 EXE 在工作区临时目录、独立 HKCU 键及临时快捷方式目录验证，11 项检查通过，覆盖安装、升级、回滚、拒绝降级、锁定文件保护和卸载后的用户文件保留。安装后的启动检查使用无窗 `--version`。[安装记录](../.tmp/qa-native-parity/native-install-e9ce08c2ef284593aa08830d6d3a9c93/result.json) · [普通安装包清单](../.tmp/native-drive-release-x64/package.json)

### 2026-12-08 单实例转发保留启动目录

Windows x64 后台实窗中，第二个进程从含中文、空格和 emoji 的临时目录启动，以同盘相对路径指定已保存比较、合并输出和一个文本输入。原窗口顺序打开八个标签，最终文本栏和最近记录都指向发送方目录。合并输出的 UTF-8 BOM、CRLF 和冲突标记符合预期，17 份输入的原始字节通过复核，两个进程正常退出。该场景已纳入 `scripts/qa/native-background.py` 的分组启动用例。[实窗结果](../.tmp/native-drive-grouped/result.json) · [双进程命名管道回归](../.tmp/native-drive-ipc.log) · [原生回归](../.tmp/native-drive-full.log)

### 2026-12-08 目录变更后的写入复核

目录覆盖确认用例在 Windows 临时树里用另一个文件替换目标子文件，同时保留名称、内容、创建时间和修改时间。旧版接受了原确认，新版拒绝写入。原生 Release 回归 492 项通过，11 项默认跳过。[修复前复现](../.tmp/overwrite-identity-before.log) · [共享服务覆盖用例](../.tmp/overwrite-identity-service.log) · [原生回归](../.tmp/native-overwrite-identity.log)

共享服务的 `document::tests::staged_save_checks_the_selected_directory_link_before_replacement` 在 Windows 宿主单独通过。它在临时文件已写好时重定向目录联接，分别覆盖普通保存、另存到已有文件和另存到新路径。三个场景均保留草稿，原目录与新目录都保持测试前的内容，草稿可另存到独立路径。本机根 Cargo 工作区格式与 Clippy 全目标检查通过，Tauri 前端回归 92 项通过。[Clippy 日志](../.tmp/workspace-clippy-dec8.log) · [前端测试](../.tmp/frontend-dec8-regressions.log)

Windows x64，Rust 1.99.1 MSVC。对照仓库当前 Tauri 工作树的实际行为。原生版保持独立构建；以下是阶段性结果。

### 2026-12-08 保存的三方比较使用冒号分隔 INI 键值

两版共用的读取器支持 `type: Merge`、`uris: ...` 和原有等号写法。Windows WebView2 实窗从保存的配置重新打开三方比较，核对左右栏文字“中文”和“R!”、GB2312 和 UTF-16BE 解码选择，以及三栏标题。原生工作区测试还核对了分行 URI、自动栏按修改后的 UTF-16LE BOM 重新识别、三栏顺序和标签。路径内的等号可保留。[WebView2 实窗结果](../.tmp/meldcmp-dec8-single/webdriver.json) · [原生工作区回归](../.tmp/meldcmp-dec8-native.log) · [共享配置回归](../.tmp/config-meldcmp-dec8.log)

### 2026-12-07 双栏文字笔画与行对齐

原样本像素测试支持 `--reported-case --require-dpi 144`。它对每次截图核对 Win32 窗口 DPI、所在显示器的系统缩放比例、GPUI 帧缩放和图像的物理尺寸，将读数写入对应测试配置目录的 `physical-dpi.json`。在当前 100% 显示器上，要求 96 DPI 时明暗主题均通过，要求 144 DPI 时首帧返回 96 DPI 并终止。12 月 5 日的物理 150% 通过记录覆盖复制与保存，新版逐词笔画在 150% 下仍待实测。[96 DPI 像素结果](../.tmp/foreground-acceptance/physical-96/pixel-results.json)

Windows x64 非前台桌面以 Release 视觉验证构建运行，窗口为 960×600，缩放为 100%。原报告的两行文本中，左右首行在两种主题下均占 y=184 至 191 的相同像素行。浅色主题的差异字形笔画分别测得 `#570019` 与 `#003918`，深色主题分别为 `#FFDAE1` 与 `#D0FFDC`。共同前缀保留原底色，左侧第二行“你好”着色，右侧空行无词块着色。将一侧的词级颜色或单个“好”字的底色从画面移除，回归均检出。23 个实窗场景通过，包含双侧补行、Rust 语法着色、可见范围及单侧编辑。原样本可用 `python scripts/qa/native-text-paint.py --reported-case <视觉验证版.exe> <新输出目录>` 单独复跑。[原样本像素记录](../.tmp/foreground-acceptance/reported/pixel-results.json) · [全部实窗记录](../.tmp/foreground-acceptance/full/pixel-results.json)

### 2026-12-07 目录刷新后保留缺失栏的条件

选中缺失栏后重新扫描时，GPUI 核对同一行其他栏的实际路径和条目类型。输入保持一致时保留选区；来源变成同名目录时清除选区。组件回归验证了旧选择不能触发复制，重新选中并确认实际路径后可以复制新目录。在三目录 Windows 实窗中选中缺失的中栏，将左侧文件换成同名目录后刷新，旧操作栏随选区消失，中栏磁盘路径仍然缺失。[修复前复现](../.tmp/folder-missing-before.log) · [原生 Release 回归](../.tmp/folder-missing-after.log) · [三目录实窗](../.tmp/folder-replaced-source-desktop/rows.json)

### 2026-12-07 十六进制页内导航与粘贴地址

十六进制与 ASCII 复制直接借用所选栏的原始字节切片。组件回归核对正向跨行复制、反向选到较短文件末尾、切换复制格式以及源文件原字节。Windows Release 内存基准用两个 8 MiB 文件交替执行两条路径各 24 次，并先比对两份 ASCII 输出。转换耗时中位数从 30.81 ms 降到 16.49 ms，P95 从 36.05 ms 降到 17.77 ms。计时止于字符串生成，不含系统剪贴板传输。[原始样本](../.tmp/hex-page-address-1207/copy-samples.json) · [测量程序](../.tmp/hex-page-address-1207/copy-bench.rs)

未选中任何行时，滚动后第一次执行「下一处」从当前 128 行页的起点寻找差异。四项十六进制组件回归通过。Windows 原生实窗滚动至首个可见地址 0x110，点击「下一处」定位到同页的 0x10。带 BOM 和尾部不换行空格的地址成功定位到最后一个字节 0x803，0x804 越界被拒绝。[实窗记录](../.tmp/hex-native-current-verified/hex-navigation.json)

Tauri WebView2 实窗滚过页首差异后找回地址零，又用带相同空白字符的地址定位到 0x1F，验证左右两栏的十六进制和 ASCII 字节光标。桌面套件共 26 项通过。[WebDriver 实窗结果](../.tmp/hex-tauri-current-verified/webdriver.json)

### 2026-12-07 图片差异统计与缩放百分比

Windows 原生实窗打开两张 40 × 20 PNG，逐像素核对差异图只有一个变更，同时从窗口读取到 `1 / 800 different pixels (0.13%)`。原有实窗测试曾接受 `0.12%`。新回归以 Tauri 的 JavaScript 舍入结果检查精确中点及中点邻近值。图片编辑区的 Ctrl 滚轮事件回归另核对了从 125% 缩小至 112.5% 时显示 113%。[实窗记录](../.tmp/image-percent-1207/image-zoom.json)

### 2026-12-07 中文双栏的行对齐与词级颜色

Windows x64、100% 缩放，中文界面按原反馈打开两份 CRLF 文本。首行共同前缀 `IME-` 保留行底色，左侧 `LEFT` 和第二行“你好”显示红色词底，右侧 `RIGHT` 显示绿色词底，右侧空行没有词底。像素回归逐字母检查色差并核对左右基线。对同一组实窗帧分别移除左栏、右栏和单个“好”字的词底，三个负对照均触发预期断言。完整套件 23 项通过。[中文实窗](../.tmp/row-word-verified-1207/eof-alignment-light-txt.png) · [像素结果](../.tmp/row-word-verified-1207/pixel-results.json)

### 2026-12-07 目录和归档根的识别与复用

Windows 系统选择框已验证两种方向。用两个 ZIP 打开的会话通过目录选择框补入中间目录；用两个目录打开的会话通过归档选择框补入 ZIP，选中时的文件类型筛选为 Archives。两次均从实际列表读取左、中、右各自独有的文件名，并核对最近比较记录中的三个完整路径。用例加入 Windows CI 现有的首页实窗回归。[系统选择框验收记录](../.tmp/saved-roots-1207/native-picker/result.json)

从保存的 Folder 会话进入「添加输入」时，GPUI 恢复「目录与归档」模式。Windows 原生工作区回归写入并打开两份同类型根的会话，分别验证两个归档之间加入普通目录、两个目录之间加入归档；两种情况下都核对了三个根的完整路径顺序和原标签仍然存在。[原生 Release 测试结果](../.tmp/saved-roots-1207/native-tests.log)

目录扫描记录每个实际解包的输入位置，两版据此显示归档或文件夹图标，并在补第三项时恢复原类型。WebView2 实窗打开一份同时引用 ZIP 文件和以 `.zip` 结尾的普通目录的会话，核对两侧图标类型、首页选择框及补入中间目录后的三栏顺序。GPUI 回归另从正在使用的解包区选择目录或文本，验证两种临时输入都无法通过「添加输入」带入下一组比较。[WebView2 实窗图](../.tmp/archive-roots-1207/webview2-verified/archive-three-roots.png) · [WebView2 回归](../.tmp/archive-roots-1207/webview2-verified/webdriver.json) · [原生回归](../.tmp/archive-roots-1207/native-tests.log)

### 2026-12-07 三方文本比较保留文件类型选择和源栏设置

在 GPUI 和 Tauri 中显式选择三方文本比较后，可以直接读取带图片、归档或会话后缀的文本。GPUI 回归先把 `.meldcmp` 文本放入中间槽，再补入 `.png` 和 `.zip` 文本，逐栏核对本地、结果、远端的内容。Tauri 从双栏补第三份文件时按源文档继承手动解码设置和只读锁。Windows WebView2 实窗把右栏设为严格 GB2312 并锁定，再加入中间的 `.meldcmp`，验证远端栏显示“中文”、保留 GB2312 和锁定状态，磁盘仍为原来的四个字节。[WebView2 实窗](../.tmp/merge-inputs-1207/webview2/webdriver.json) · [原生回归](../.tmp/merge-inputs-1207/native-tests.log)

### 2026-12-07 首页就地切换比较模式

自动识别打开文本后，从「添加输入」切到「文本」，再返回「自动」，两次都复用原标签和编辑器。Release 回归核对了标签 ID、中文草稿和撤销结果。Windows 实窗另用键盘编辑左栏，经两次模式切换后点「撤销」和「全部保存」，核对两个源文件的字节，再补第三份文件并正常关闭窗口。[实窗记录](../.tmp/draft-mode-1207/final/result.json) · [原生 Release 回归](../.tmp/draft-mode-1207/native-tests.log)

GPUI 首页可直接选择自动、文本、目录与归档、图片或十六进制。切换时保留各槽位的原始输入；已选类型与目标模式不兼容时，在首页提示并保留当前模式。Windows 后台实窗从中间槽选入 ZIP，依次验证图片模式被拒绝、文本模式接收普通文件、归档模式打开按归档筛选的系统文件框，以及取消后保留该 ZIP。另从右侧先选文件打开双栏，再补中间文件，核对三栏内容。WebView2 回归使用不同的文件分别验证十六进制打开和文本编辑后的标签恢复，共 24 项通过。[原生文件框](../.tmp/home-modes-1207/native-verified/result.json) · [中英文焦点回归](../.tmp/home-modes-1207/focus/result.json) · [WebView2 结果](../.tmp/home-modes-1207/webview2-verified/webdriver.json)

### 2026-12-07 首页路径别名和 Unicode 文件名

两版首页在后台解析本次输入和保留槽位的实际路径，以识别同一目标的多种写法。显示与打开仍沿用用户选择的路径。Windows WebView2 实窗覆盖了中间槽保留带 `..` 的路径、右槽拒绝同一文件的另一种大小写和分隔符写法、随后添加其他文件成功打开，以及一次拖入重复的两项时保持空槽。实窗还分别创建了文件名以 U+0130 和 U+0069 U+0307 开头的两个文件，核对两栏各自的内容。这两个文件的名称转换成小写后相同。[WebView2 实窗回归](../.tmp/home-alias-1207/verified/webdriver.json) · [原生工作区回归](../.tmp/home-alias-1207/native-final.log)

### 2026-12-07 从中间槽位开始选择图片和归档

在自动模式下，中间槽位放入归档后，其他空槽位的 Windows 文件选择框按归档类型筛选。GPUI 和 Tauri 选择框从解包模块读取同一份扩展名列表，包括 `.tar.gz`、`.tgz` 和 `.7z`。旧 GPUI 对话框实测选中 `All Files (*.*)`，新版选中 `Archives`。Tauri 实窗还验证了中间槽位放入图片后右槽筛选图片，而替换唯一已有的图片或归档时可选择所有文件。取消后保留原输入。[旧原生框](../.tmp/home-filters-1207/before/dialog-checks.json) · [新原生框](../.tmp/home-filters-1207/native/result.json) · [WebView2 实窗](../.tmp/home-filters-1207/webview2/webdriver.json)

### 2026-12-07 已打开的双栏中编辑后重绘词级差异

Windows 实窗从两侧首行相同的 `RIGHT` 开始，在左编辑器键入 `X`。测试等待左文档版本从 1 变为 2、右文档仍为 1，并且对应差异已绘制，再从实际帧读取颜色。普通布局和含对齐空白行的布局均在同一高度检出左侧六个字符的红色高亮与右侧五个字符的绿色高亮。测试另以同样的键盘编辑关闭词级颜色作为对照，并核对保存前的两个磁盘文件、点击「全部保存」后的两份文件字节。23 个实窗场景通过，本次缩放为 100%。[编辑后画面](../.tmp/live-text-1207/verified/live-edit-projected.png) · [逐项像素结果](../.tmp/live-text-1207/verified/pixel-results.json)

前台实机项目的最近一次验证为 12 月 5 日：真实拼音提交、资源管理器拖放及系统物理 150% 缩放均已通过，随后恢复至 100%。当时的 150% 样本检查了差异块操作和保存；本次逐词颜色场景在当前版本的物理 150% 下尚未复测。系统冷启动仍等待重启窗口。[实机记录与所测版本](#2026-12-05-前台实机验收)

### 2026-12-07 目录中的文件类型图标

原生目录列表现在识别仅有后缀的文件名，例如 `.PNG`，并为 `.tgz`、`.apk` 等归档显示归档图标。WebView2 将没有后缀的 `png` 显示为普通文件。旧版原生实窗在左栏 `.PNG` 上未检出图片图标色；新版在中英文、明暗主题的左右两栏均检出图片和归档图标色。WebView2 实窗核对了三个文件名在两栏的图标类型。[旧版断言](../.tmp/icon-parity-1207/before/en/light/rows.json) · [原生实窗](../.tmp/icon-parity-1207/native/zh-CN/light/folder.png) · [WebView2 回归](../.tmp/icon-parity-1207/webview2/webdriver.json)

### 2026-12-07 行对齐后的词级颜色与目录标记

Windows 实窗在 100% 缩放下通过 21 个绘制场景。另用同一画面的已关闭高亮帧，分别替换左栏或右栏，保留文字、行底色和对齐位置。浅色与深色下，纯文本和开启语法着色的 Rust 文件均能检出丢色的具体栏位，八次故障注入全部触发预期断言。[像素记录](../.tmp/folder-participants-1207/text/pixel-results.json) · [浅色双栏](../.tmp/folder-participants-1207/text/left-extra-light-txt.png) · [深色源码](../.tmp/folder-participants-1207/text/left-extra-dark-rs.png)

三目录比较中，将一个已标记文件从左侧复制到缺失的中栏后，标记仍有效。随后从应用外把中栏文件移到右栏，刷新会清除旧标记，避免用它打开另一组文件。Windows 实窗用临时二进制文件验证了两个步骤和文件内容。[目录实窗记录](../.tmp/folder-participants-1207/after/rows.json)

### 2026-12-07 从首页、命令行和会话打开特殊名称

自动识别现支持文件名为 `.PNG` 的图片和文件名为 `.MELDCMP` 的会话。命令行单独打开名称以 `.meldcmp` 结尾的 Git 目录时，两版均进入版本库视图。旧原生程序的实窗记录显示，直接比较图片时进入了十六进制视图，打开会话时进入了版本库视图。新原生程序在一次单实例转交中先直接打开两张图片，再按会话指定的相反顺序重新打开，并核对八个标签的类型、最近记录、合并输出和原文件字节。WebView2 实窗从同类会话打开图片，检出 1 个差异像素，并验证了带后缀的 Git 目录能显示实际修改文件。[旧原生程序](../.tmp/suffix-routing-1207/before/native-background.json) · [新原生程序](../.tmp/suffix-routing-1207/native-verified/native-background.json) · [WebView2 实窗](../.tmp/suffix-routing-1207/tauri-verified/webdriver.json)

### 2026-12-07 长视口中的词级高亮

在 944×4001 的真实 Windows 客户区内显示 180 行替换，旧原生版左右各有 160 行显示词级颜色，底部 20 行缺色。普通双栏与需要补齐行的双栏均可复现。新版按 Tauri 的规则，每个替换段最多计算左右视口合计 400 个不同的行偏移，并在各段之间共享 100,000 个 UTF-16 单位预算。两个视口涉及的差异段以文档顺序遍历一次。两组实窗均在两栏检出 180 行对应的词级颜色，基线逐行一致。此用例已加入 Windows CI 的像素检查。[旧帧计数](../.tmp/tall-inline-1207/before/counts.json) · [新版实窗](../.tmp/tall-inline-1207/verified/tall-projected.png) · [21 项像素结果](../.tmp/tall-inline-1207/verified/pixel-results.json)

### 2026-12-07 对齐视图中的差异文字可读性

补齐行视图以前将语法前景色直接绘制在红绿词级底色上。对旧帧增加字形对比度检查后，浅色和深色的六个 Rust 源码场景失败。变更词现在使用主题正文颜色，同一行的其余文字保留语法色。Windows 实窗的 19 个场景均通过；每侧单独核对字形与词底色的对比度、词底色的红绿方向和范围，以及对应行的基线。投影视图的浅色 Rust 样本中，左右字形对比度分别为 5.14∶1、4.97∶1，深色为 3.61∶1、3.08∶1。数据取自 100% 缩放的实际绘制帧。[逐项结果](../.tmp/inline-glyph-1207/pixel-results.json) · [浅色实窗](../.tmp/inline-glyph-1207/left-extra-light-txt.png) · [深色实窗](../.tmp/inline-glyph-1207/projected-dark-rs.png)

### 2026-12-07 命令行比较与三方输入解码

两个桌面 EXE 均通过独立进程的帮助、版本及无效 UTF-16 参数检查。配套的 `ccmp merge` 可以分别指定三份输入的编码，默认自动识别；写出的合并文件沿用 UTF-8、LF。真实 CLI 测试用 GB2312、无 BOM 的 UTF-16LE 和 UTF-8 合并，逐字节检查输出并核对 JSON；解码失败时旧输出保留。`ccmp diff --binary` 改用两块 64 KiB 缓冲区。两份约 64 MiB 的临时文件预热后交叉测量 10 次，Windows 进程峰值工作集最大值从 133.29 MiB 降至 5.80 MiB，端到端耗时中位数从 68.14 ms 降至 43.94 ms。[逐次采样](../.tmp/cli-parity-1207/samples.json) · [CLI 与文件读写回归](../.tmp/cli-parity-1207/tests.log)

### 2026-12-07 图片滚轮、开关状态与重新载入

Tauri 的图片区域接管 Ctrl 或系统修饰键加滚轮，纯横向事件保持倍率，纵向事件以上一次倍率为起点。WebView2 用例关闭同步后在右栏派发可取消的滚轮事件，核对 100%、110%、99% 及浏览器默认事件已取消。两版均向辅助功能接口公开同步缩放和像素差异的开关状态。原生 Windows 实窗在两栏分别平移后往返标签，再反转磁盘右图的蓝色通道并重新载入。两栏的 32×32 像素样本与预期逐字节相同，适应窗口后切回 100% 时，两栏均回到原点。[原生实窗结果](../.tmp/image-wheel-reload-1207/native-verified/image-zoom.json) · [重载后画面](../.tmp/image-wheel-reload-1207/native-verified/pan-reloaded.png) · [Tauri 桌面回归](../.tmp/image-wheel-reload-1207/tauri/webdriver.json)

### 2026-12-07 目录筛选后的键盘焦点与操作目标

Tauri 的目录列表在选中项被筛掉或滚出渲染范围时，为当前渲染的第一条文件或目录行保留 Tab 入口。实窗验证先选中相同文件，再仅显示缺失项，按 Tab 进入剩余文件行时删除按钮保持禁用。原生版的错误与类型冲突筛选按钮仅在扫描发现其中一种情况时出现。中英文、明暗主题实窗验证了隐藏条目不能删除，恢复筛选后焦点回到原文件的右侧。三目录实窗另核对无异常时隐藏两个按钮，以及后续复制确认中的实际目标路径。[Tauri WebView2 回归](../.tmp/folder-filter-focus-1207/tauri/webdriver.json) · [原生中文深色实窗](../.tmp/folder-filter-focus-1207/native-rows/zh-CN/dark/rows.json) · [三目录实窗](../.tmp/folder-filter-focus-1207/native-three/rows.json)

上述目录改动的 22 项原生专项均已运行，包含 20 项常规回归及两项默认跳过的用例。[目录专项](../.tmp/folder-filter-focus-1207/native-folder-tests.log) · [键盘复制及回收还原](../.tmp/folder-filter-focus-1207/recycle.log) · [十万项分页](../.tmp/folder-filter-focus-1207/paging.log)

### 2026-12-07 Unicode 行内着色边界

两版共用八组 UTF-16 范围样本，覆盖中文、梵文元音符号、希腊组合符、emoji、字母数字、FEFF 和 NEXT LINE。原生编辑器先计算 UTF-8 字节范围，测试再转换到 CodeMirror 的 UTF-16 坐标逐项比较。Rust 1.99.1 下的原生分类与本机 JavaScript Unicode 17.0 正则逐一比对全部 1,112,064 个 Unicode 标量，差异为零。Windows 像素用例在共享的 KEEP 后放置组合符，核对两侧只给后面的 LEFT 和 RIGHT 着色。[两版共用样本](../tests/fixtures/inline-unicode.json) · [字符分类结果](../.tmp/native-unicode-span-1207/classification.json)

### 2026-12-07 密集替换行中的共同词

旧原生 EXE 在密集替换行中把共同词 `KEEP` 也涂成变更色。Windows 像素回归在左栏坐标 (126, 303) 检出了误色。现在原生版与 Tauri 都按单对行裁去公共前后缀，剩余两侧词数的乘积在 250,000 以内时精确匹配，重复词有多种匹配时优先跳过左词。原生实现用位向量储存匹配长度的增量。修复后 18 个实窗场景通过，新增断言同时核对 KEEP 的四个字符和紧随其后的变更词。[修复后画面](../.tmp/native-common-word-1207/frames/after-dense-words.png) · [像素回归数据](../.tmp/native-common-word-1207/frames/pixel-results.json)

### 2026-12-07 密集差异的词级底色

原生版以前在一行有 128 个着色片段或一侧视口累计 512 个片段后截断结果。现在完整保留进入可见行和字符预算的词级范围。两版用五行、每行 140 个中文词核对范围。Windows 实窗另在这些行后放置英文替换和中文对空行，核对底色、着色宽度和左右基线。18 个像素场景通过；本轮缩放为 100%。[密集差异截图](../.tmp/native-dense-words-1207/frames/after-dense-words.png) · [实测像素](../.tmp/native-dense-words-1207/frames/pixel-results.json) · [普通便携程序](../.tmp/native-dense-words-1207/CodeComparison.exe)

### 2026-12-07 Windows 原生应用完整测试清单

本次复测在 100% 缩放下完成 17 个文本实窗像素场景，逐场记录左右词级底色和字形所在的像素行。四组单侧去色负对照均触发预期的颜色断言。Windows CI 保存汇总数据和代表帧，失败时额外保存原始帧。[像素数据](../.tmp/text-color-report-1207/pixel-results.json) · [中文补齐行](../.tmp/text-color-report-1207/left-extra-light-txt.png)

同一份 Release 测试程序先通过 472 项常规用例，再运行默认跳过的全部 11 项。4 项系统集成用例使用真实 Mercurial、Subversion 和 Windows 回收站，验证了移动文件、冲突和替换文件、回收与恢复、未保存草稿保留。其余 7 项基准覆盖大目录分页和首屏、批量缩进、语法导航、10 MiB 差异块复制及 10 万行双栏编辑。[默认回归](../.tmp/native-search-options-save-1207/all-native-tests.log) · [系统集成回归](../.tmp/native-extra-1207/functional.log) · [基准日志](../.tmp/native-extra-1207/benchmarks.log)

双栏编辑基准每轮每种显示模式运行 20 次编辑、70 次滚动，第二轮反转顺序。精确对齐模式两轮的编辑到测试绘制 P95 分别为 14.92、14.95 ms；滚动同步处理 P95 分别为 0.0028、0.0030 ms。编辑基准以虚拟时钟推进 80 ms 防抖，未测 Windows 实际呈现时间。[逐次采样](../.tmp/native-extra-1207/text.json)

### 2026-12-07 单栏查找选项与替换

GPUI 查找面板向 Windows UI Automation 公开大小写、全词和正则三个按钮的开关状态。英文浅色和中文深色实窗用左栏 `a.b A.B a.bx aXb`、右栏 `a.b` 验证逐项启用后的命中数为 3、2、1、2。全部替换后左栏为 `Z A.B a.bx Z`，右栏原样保留；一次撤销恢复原文，保存后的两侧文件摘要与初始值相同。同一组输入在 Tauri 所用的 CodeMirror 命令层得到相同结果，开启只读后仍可查找且拒绝替换。[英文实窗](../.tmp/native-search-options-save-1207/en/editor.json) · [中文实窗](../.tmp/native-search-options-save-1207/zh-CN/editor.json) · [文件校验](../.tmp/native-search-options-save-1207/result.json)

### 2026-12-07 中文目录写入冲突提示

两版均为确认期间条目发生变化、目标出现、确认失效、文件与目录类型冲突提供中文提示。GPUI 实窗覆盖目标从无到有、已有目标被外部改写两种情况，读取提示并逐字节检查文件。Tauri WebView2 实窗覆盖已有目标被外部改写，21 项桌面回归全部通过。[原生中文提示](../.tmp/native-folder-warning-bilingual-1207/zh-CN/rows.json) · [Tauri 实窗回归](../.tmp/tauri-folder-warning-1207/webdriver.json)

### 2026-12-07 十万文件的状态筛选与翻页

共享目录服务按扫描版本、父目录和状态筛选缓存最近一个宽目录的匹配行 ID，平铺索引独立保留。Windows x64 Release 在一侧根目录创建 100,000 个空文件，另一侧为空。每页 256 行，40 个位置交替运行建索引路径和逐行过滤路径，计时后逐项核对文件名。下表包括第一次建立索引的样本。[原始计时](../.tmp/folder-paging-1207/tree-flat.log)

| 列表 | 逐行过滤中位数 / P95 | 使用索引中位数 / P95 | 首次建立索引并返回一页 |
|---|---:|---:|---:|
| 树形子项 | 122.75 / 174.5 µs | 32.7 / 47.7 µs | 339.9 µs |
| 平铺文件 | 164.8 / 235.6 µs | 36.15 / 50.2 µs | 507.9 µs |

此样本打开目录服务用时 248 ms，共测一次。双侧非空文件的内容扫描、页面传输和界面绘制需分别测量。27 项目录服务功能回归通过。

### 2026-12-07 三栏目录复制的确认路径

覆盖确认打开后，Windows 实窗回归从应用外改写右侧文件，并恢复其原修改时间，文件长度也与原来相同。点击旧确认后，应用保留新内容，Windows UI Automation 能读取重新扫描和确认的提示。重新扫描、检查路径并再次确认后才完成复制。目录服务 Release 功能测试 27 项通过，10 万文件的分页基准未在此轮运行。[实窗记录](../.tmp/native-three-root-stale-1207/rows.json)

Windows UI Automation 实测发现确认框的来源和目标标签名称为空。修正标签值后，回归从确认框读取完整的中文文件路径，再检查取消、新建目标、覆盖已有文件和刷新后的三栏状态。另用只在左侧存在的二进制文件验证复制到中间后逐字节一致，右侧仍然缺失。[实窗验收记录](../.tmp/native-three-root-fixed-1207/rows.json) · [初始三栏截图](../.tmp/native-three-root-fixed-1207/folder.png)

### 2026-12-07 图片标签切换后恢复视图

在 Windows 打开两组图片后往返切换，WebView2 回归核对每组自己的缩放比例、左右滚动位置和像素差异视图，并验证点击「适应窗口」后两侧平移归零。本轮 20 项 WebDriver 用例全部通过。GPUI 实窗另行验证首组左右分别为 156% 和 125%，第二组保持适应窗口，返回首组可恢复差异图。GPUI 另用 1024×768 坐标渐变图按 100% 显示，左右分别拖动 (63, 41) 和 (39, 57) 像素。切换至另一组的差异图并返回后，逐栏核对 32×32 区域，均与拖动后的位置完全一致。适应窗口再回到 100% 后，两栏恢复原点。[大图实窗记录](../.tmp/native-image-pan-final-1207/image-zoom.json) · [切回后的实窗](../.tmp/native-image-pan-final-1207/pan-restored.png)[Tauri 实窗记录](../.tmp/tauri-image-tab-restore-1207/webdriver.json) · [GPUI 实窗记录](../.tmp/native-image-tab-restore-1207/image-zoom.json)

### 2026-12-07 命令行目录自动比较与部分标签

Tauri 的目录启动路径现在处理 `-a` / `--auto-compare`，与原生版一样先打开目录和可比较的差异文件，再处理后续 `--diff` 分组。两版文本比较均支持只传一部分 `-L` 标签。Windows WebDriver 通过第二个进程向已运行的窗口提交两个目录和后续文本组，检查只产生目录、两个不同文件及最后文本组四个新标签；最后一组左侧使用提供的中文标题，右侧显示文件名。[实窗报告](../.tmp/tauri-auto-folder-1207/webdriver.json) · [GPUI 分组回归](../.tmp/native-grouped-launch-1207.log)

### 2026-12-07 最近比较的全部十条记录

两个桌面界面的「最近」菜单可打开全部十条历史比较；首页继续显示前六条。读取已有记录时，两版都按模式与有序路径去重，较新的手动解码选择优先。原生工作区回归在 960×600 测试窗口内点击菜单，用方向键打开第十项，核对文件名、严格 GB2312 解码后的中文正文及重开后的历史顺序。[原生回归](../apps/native-prototype/src/workbench_tests.rs) · [前端历史回归](../apps/desktop/tests/recent.test.mjs)

### 2026-12-07 传统编码保存的字符保真

Shift_JIS 编码器会接受日元符号，但该字节重新解码会成为反斜杠。共享保存服务现在对传统编码转换的输出分块解码，与待保存文本逐字节比较；发生字符替换时返回现有编码损失提示。回归验证了原文件和草稿仍然保留、另存 UTF-8 可保留日元符号与 CRLF，以及长文本第二个缓冲区内的字符替换也能被检测。[编码测试](../crates/ccmp-io/src/lib.rs) · [保存回归](../crates/ccmp-service/src/document.rs)

### 2026-12-07 分段压缩的 TAR 归档

同一份 TAR 可以分段压缩为多个连续的 gzip、bzip2 或 xz 流。旧实现读取 gzip 样本时成功返回一个文件，实际归档包含两个。共享解包器现在连续读取各段，整包共用一次条目和解压字节计数。Windows Release 回归覆盖三种格式，分别在条目之间和文件正文中间分段，核对提取数和文件内容；另验证恰好用尽预算可以成功，累计条目或字节超限时拒绝下一个文件。[解包与回归用例](../crates/ccmp-archive/src/lib.rs)

### 2026-12-06 目录列表的中英文状态与实窗配色

在 960×600 的 Windows 原生窗口中，分别验证简体中文和英文的浅色、深色主题。截图逐格取样区分相同、差异、新增、缺失、类型冲突五种底色；Windows UI Automation 同时核对行名、每侧实际类型、状态与底部计数。仅启用缺失筛选时，左侧新增且右侧缺失的条目仍可见。所选文件在磁盘上变成目录后，重扫会撤销旧删除目标。四组通过。此项验证了 UI Automation 可见的名称和键盘焦点，实际读屏软件的语音输出仍待验证。[中文浅色](../.tmp/native-folder-bilingual-1206/zh-CN/light/folder.png) · [中文深色](../.tmp/native-folder-bilingual-1206/zh-CN/dark/folder.png) · [中文深色检查记录](../.tmp/native-folder-bilingual-1206/zh-CN/dark/rows.json)

### 2026-12-06 已有双栏比较追加第三个输入

原生工作区从最近记录或命令行打开双栏后，可以返回首页追加第三个输入。若两条路径和顺序与首页已选内容一致，就复用原槽位。目录回归先填右槽、再填中槽，随后通过命令行重新打开同一对目录，最后向左槽添加第三个目录，逐一核对三栏根路径。文本回归另行核对原标签中的草稿、磁盘原文，以及新三方标签远端的 GB2312 解码和只读状态。[工作区用例](../apps/native-prototype/src/workbench_tests.rs)

### 2026-12-06 行对齐与差异词颜色的联合验收

Windows 非前台桌面以同一份源码的 Release 验证构建完成 17 个实窗像素场景。负对照复用开启和关闭词级高亮时的真实帧，仅替换一栏，保留整行底色、字形和对齐。浅色、深色各检查左右两栏，四次均由对应栏的缺色断言检出。截图检查纳入 Windows CI。[测试脚本](../scripts/qa/native-text-paint.py) · [浅色左侧多行](../.tmp/word-layer-scene-check-1206/left-extra-light-txt.png) · [深色右侧多行](../.tmp/word-layer-scene-check-1206/right-extra-dark-txt.png)

### 2026-12-06 首页三个输入槽与自动比较

Tauri 首页与原生版一样默认显示三个输入槽。Windows WebView2 用例从右侧开始，随后添加中间文件，验证自动打开双栏；再从双栏追加左侧文件，验证中间文件成为三方结果。另一次从中间开始，批量拖入两份文件后核对三栏实际内容。目录样本验证中间选择目录后文件按钮禁用、混入文件时原选择保留，以及三个目录按槽位顺序自动打开。本轮通过 18 项 WebDriver 检查，拖放事件由测试程序投递到非前台窗口。[首页截图](../.tmp/three-slot-auto-home-1206/home-light-en.png) · [实窗报告](../.tmp/three-slot-auto-home-1206/webdriver.json)

### 2026-12-06 Meld 会话中的本地文件路径

共享读取器接受 `FILE:///C:/…`、`FiLe:/C:/…` 和使用 localhost 的本地文件 URI。Windows 回归调用本机 Meld 的 GIO 读取普通写法与混合大小写写法，两次均核对了两个临时文件的实际字节，包括一个以点结尾的文件名。原生工作区另行导出并重开双栏和三方会话，核对各栏正文、手动 GB2312 与 UTF-16BE，以及自动识别的 UTF-16LE。十六进制和版本库会话重开用例也通过。[GIO 互读用例](../crates/ccmp-config/tests/meld_gio.rs) · [工作区回归](../apps/native-prototype/src/workbench_tests.rs)

### 2026-12-06 按指定格式读取文件

首页指定文本或十六进制模式后，两版均将归档、图片和已保存比较当作普通文件读取。自动模式继续按类型打开。原生首页回归从中间和右侧分别选择输入，检查实际文本、十六进制视图及最近记录。Tauri 的 Windows WebView2 回归用含中文的临时样本检查两栏正文，并逐字节核对十六进制首行。[原生首页用例](../apps/native-prototype/src/home_tests.rs) · [WebView2 结果](../.tmp/explicit-file-format-webview-1206/webdriver.json)

### 2026-12-06 从中间或右侧槽位开始比较

Tauri 首页允许中间和右侧两份输入直接组成双栏比较。批量拖入时，按文件顺序填入空槽；只有单份输入使用指针所在槽位作为替换目标。WebView2 回归向真实窗口发送 Tauri 拖放事件，检查双栏实际显示的内容，并验证先选中间结果文件、再向同一槽位拖入两份文件后，本地、结果和远端三栏的内容及顺序。GPUI 工作区回归也从同一槽位接收两次拖放，检查自动打开的合并标签及三个路径。本次未操作资源管理器。[Windows WebDriver 报告](../.tmp/home-batch-slot-order-1206/webdriver.json) · [GPUI 工作区测试](../apps/native-prototype/src/home_tests.rs)

### 2026-12-06 粘贴长文本查找

普通查找现在可以接收超过 4096 个 UTF-8 字节的搜索词。使用包含中文、emoji、括号和加号的 6659 字节样本，在 CodeMirror、Tauri 全栏查找 worker 和原生共享服务中核对匹配位置。区分大小写时命中一处，忽略大小写时命中两处。原生测试同时检查替换后的完整文本。此次验证覆盖查找逻辑，未测系统剪贴板操作。[Tauri 回归用例](../apps/desktop/tests/search-literal.test.mjs) · [原生服务回归](../crates/ccmp-service/src/text_tools.rs)

### 2026-12-06 不等长替换段的行对齐和词级颜色

同一替换段两侧行数不同时，原生版与 Tauri 版此前只给成对的行计算词级底色。现在多出的行与空文本比较。Windows 实窗在浅色和深色主题中分别打开纯文本和 Rust 样本，验证左侧或右侧多出的“你好”得到本侧底色，对侧补齐位置保持空白，后续共同文本回到同一基线。八个新增场景通过；原有九个像素场景也通过。[左侧多一行](../.tmp/unequal-word-colors-1206/left-extra-light-txt.png) · [右侧多一行](../.tmp/unequal-word-colors-1206/right-extra-dark-rs.png) · [Windows 像素回归脚本](../scripts/qa/native-text-paint.py)

Tauri 的 Windows WebView2 套件也已纳入这两个方向的浅色实窗回归。用 WebDriver 打开两份临时文本，读取两栏共同文本的位置，要求高度偏差不超过 1 CSS 像素。再从截图中取出“你好”字框的像素，与同一行词尾外的底色比较，检查左侧偏红、右侧偏绿。桌面套件本轮 15 项通过。[实窗报告](../.tmp/tauri-word-pixels-embedded-1206/webdriver.json) · [左侧样本](../.tmp/tauri-word-pixels-embedded-1206/word-color-left.png) · [右侧样本](../.tmp/tauri-word-pixels-embedded-1206/word-color-right.png)

### 2026-12-06 双栏查找的键盘导航与状态反馈

全栏查找通过 Windows UI Automation 提供本地化匹配状态。在英文浅色和简体中文深色窗口中分别输入无匹配的词，再查找左右栏各出现一次的 `first`。Windows 实窗读取到两个匹配，连续按 F3 后依次读取 1/2、2/2、1/2，Esc 关闭查找框。测试与现有最小化恢复及键盘焦点用例一同进入 Windows CI。[中文窗口记录](../.tmp/find-navigation-1206/zh-CN/editor.json) · [英文窗口记录](../.tmp/find-navigation-1206/en/editor.json)

### 2026-12-06 十六进制比较切换格式后的地址与空状态

用 Windows UI Automation 验证同一标签在文本与十六进制之间切换时重新读取磁盘字节。样本从跨页长度缩为左侧 3 字节、右侧 2 字节后，核对最后一个可选地址以及两侧原始字节；随后清空两个临时文件，核对空状态提示和地址、翻页、差异导航按钮。原先“两个文件均为空”的提示未进入 UI Automation 控件树，已补充状态角色和本地化名称。[实窗操作记录](../.tmp/hex-reopen-short-fixed/hex-navigation.json)

### 2026-12-06 图片刷新后的差异图

Windows 后台实窗回归从显示中的差异图刷新两份 40×20 图片，在实际渲染帧上逐像素匹配整张差异图。单个指定像素不同、800 个像素全部不同、完全相同三组通过，状态栏计数与画面一致。中间将右图改为 41×20，窗口显示两侧实际尺寸、返回并排视图并禁用差异图按钮；恢复同尺寸后可以重新进入差异图。[实窗记录](../.tmp/image-mask-frame-1206/image-zoom.json)

### 2026-12-06 三方合并的跨屏冲突导航与保存

在 960×600 的 Windows 原生窗口中，用 UI Automation 检查相隔 80 行共同文本的两处冲突。“下一冲突”依次显示第一段、第二段并回到第一段，各次跳转均检查目标行旁箭头。第一处采用远端并保存，第二处采用本地，再撤销、重做并保存。两次保存逐字节核对了三份文件，结果栏保留 UTF-8 BOM、CRLF 和无末尾换行，两侧源文件内容保持一致。脚本使用非前台 Windows 桌面及临时文件，纳入已有的 Windows 三方合并 CI 步骤。[实窗操作记录](../.tmp/merge-two-conflicts-mixed-1206/result.json)

### 2026-12-06 回收文本后从编辑器另存草稿

使用 Windows 回收站验证带未保存中文和 emoji 编辑的 CRLF 文件。原件还原后，在左栏点“另存为”并由 GPUI 测试平台指定新路径，再通过编辑器输入并保存。测试检查了原件、对侧文件和新副本的字节，以及新副本可写。文件操作使用真实临时文件，文件选择使用测试平台。该专项已加入 Windows CI。本轮另行复跑了真实 Mercurial 移动与 Subversion 冲突处理；原生工作区默认回归 465 项通过、11 项默认跳过，对齐编辑器示例 5 项通过。[工作区日志](../.tmp/native-full-post-folder-1206.log) · [对齐编辑器日志](../.tmp/native-aligned-host-full-1206.log)

### 2026-12-06 从第二个进程打开已保存的比较

Windows 实窗用相对路径 `--comparison-file "恢复 #1.meldcmp"` 打开已保存的比较。调用者和主窗口使用不同的工作目录，会话文件带 UTF-8 BOM，两个文件 URI 分行存储。实测左右路径顺序正确，左栏恢复为 GB2312，输入 emoji 后保存会保留原件，另存 UTF-8 可完整写出中文和 emoji。另两组用例复核了外部修改和跨标签保存冲突。[三组实窗结果](../.tmp/qa-native-parity/relative-saved-forward/result.json)

### 2026-12-06 归档比较与标签关闭

Windows 实窗通过真实 7-Zip 打开两份归档并批量比较两个中文文件。关闭父标签后，两个子标签均能继续查看，输入无法修改只读内容。最后一个子标签关闭后，两处解包目录均已释放，最近记录仅包含原始归档。第二份归档含加密成员时，错误提示包含归档路径和成员名，已解包的第一份也会清理。标签关闭按钮的提示与无障碍名称包含对应比较的标题。[实窗验收记录](../.tmp/qa-native-parity/native-archive-tabs/final/archive-tabs.json)

### 2026-12-06 目录重扫后的选中项

确认复制到选中的缺失栏位后，选区保留在新文件上。确认回收选中的文件后，如果另一侧仍有同名文件，选区保留在原栏的缺失单元格，删除操作停用。旧版在 Windows 回收站专项中因选区丢失失败。修复后目录视图常规回归 19 项通过，另行通过真实回收站复制、删除及还原专项，确认了还原文件内容和同目录其他文件。该专项已列入 Windows CI。[便携 EXE](../.tmp/folder-write-selection-1206/portable/CodeComparison-Native-0.1.0-x64-portable.exe)

重扫会按选中侧的实际路径和条目类型恢复选择。同一行另一侧由文件变成目录时，仍可继续操作原先选中的文件。如果选中侧的文件被同名目录替换，则清除选择，删除按钮停用。切换状态筛选复用同一扫描的标记集合，重新扫描后再按路径匹配新的行 ID。

Windows 实窗在明暗主题下核对颜色、筛选和操作状态。旧版可复现替换目录继承原文件选择。新版首轮深色窗口在功能断言通过后发生一次 5 秒退出超时，随后连续四轮、共八个窗口均正常退出。原生 Release 默认回归 464 项通过，11 项默认跳过。[浅色实窗记录](../.tmp/qa-native-parity/folder-side-verified/stability-3/light/rows.json) · [深色实窗记录](../.tmp/qa-native-parity/folder-side-verified/stability-3/dark/rows.json) · [测试日志](../.tmp/qa-native-parity/folder-side-verified/native-tests.log)

### 2026-12-06 Git 单侧删除与双方重命名

双方把同一文件改成不同名字时，Git 在原路径仅保留共同祖先。打开该行会用双栏比较共同祖先和当前工作区。如果原路径仍然缺失，右栏为空且只读。单侧删除与另一侧修改的冲突使用三栏，中央为实际工作副本，缺失的一侧为空。读取版本内容时使用同一次索引查询返回的对象 ID。

四组 Windows 实窗回归覆盖双方重命名、本地删除、远端删除和普通内容冲突。每组从版本库列表按 Enter，逐栏读取编辑器内容，退出后复核工作区和索引。双方重命名用例另检查原路径仍然缺失、两个新路径字节完整。[双方重命名](../.tmp/qa-native-parity/git-deleted-stages/both-renamed/git-conflict.json) · [本地删除](../.tmp/qa-native-parity/git-deleted-stages/local-deleted/git-conflict.json) · [远端删除](../.tmp/qa-native-parity/git-deleted-stages/remote-deleted/git-conflict.json)

### 2026-12-06 版本库冲突状态与文件操作

Git 尚未合并的路径显示“冲突”，解决并暂存后才显示“已暂存”。原生工作区的行菜单和选中项工具栏共用操作规则。Git 冲突提供标记解决，SVN 冲突使用 SVN 的解决命令；新增和未跟踪文件提供添加，缺失文件提供移除。

Windows 实窗从含中文与空格的 Git 冲突行按 Enter，逐栏核对本地、带冲突标记的工作副本及远端内容，并确认退出后 Git 的三个索引阶段和磁盘文件均保持原样。已暂存的正常重命名仍可从列表打开。使用真实 Mercurial 和 SVN 的工作区测试另行通过，覆盖移动文件、属性冲突及离线读取替换前的 BASE。[冲突操作与三栏内容](../.tmp/qa-native-parity/git-conflict-verified/action-check/git-conflict.json) · [重命名实窗](../.tmp/qa-native-parity/git-conflict-verified/rename/git-rename.json) · [Release 测试记录](../.tmp/qa-native-parity/git-conflict-verified/native-tests.log)

### 2026-12-06 双栏行内差异与长中文行

普通文本及对齐视图共用左删红、右增绿的词级底纹。原生版此前按两行合计 4 KiB 截断，中文行会比 Tauri 更早失去着色。现按两行合计 8,000 个 UTF-16 单元计算上限，排除行尾分隔符。中文和 emoji 在上限处及超限后的标记均已与 Tauri 的 `wordRanges` 对照。

Windows 实窗用带 720 个相同汉字后缀的 Rust 行复现了旧版本开关高亮时底纹像素完全相同。修正后，浅色、深色、普通布局和对齐布局中的纯文本及 Rust 共八组通过。像素回归同时检查左右基线、单次字形绘制、变更词底色和着色范围；Rust 对齐样本等到两栏实际绘制本次语法结果再采样。[深色对齐截图](../.tmp/qa-native-parity/inline-long-syntax-frame/projected-dark-rs.png) · [Release 测试记录](../.tmp/qa-native-parity/inline-contrast/full-regression.log) · [Windows 便携程序](../.tmp/qa-native-parity/inline-contrast/CodeComparison-Native-0.1.0-x64-portable.exe)

### 版本库列表与 Git 重命名比较

Windows 实窗用含中文和空格的旧名和新名验证了已暂存重命名。提交、索引和工作副本分别保存不同内容。从版本库列表用 Home 选中条目时，UI Automation 读取到新旧路径、重命名和已暂存状态；按 Enter 后，左栏与 HEAD 的旧路径内容一致，右栏与新路径的工作副本一致。关闭窗口后再次核对三份原始字节。[实窗记录](../.tmp/qa-native-parity/f-git-rows/check/git-rename.json) · [Windows 便携程序](../.tmp/qa-native-parity/f-git-rows/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

### 2026-12-05 十六进制差异导航与末页

Windows 实窗使用长度为 2052 和 2051 字节的文件，在第 1 页及不足一行的第 2 页各放置一处差异。工具栏前后导航和循环、末页按钮状态、有效末字节 0x803，以及越界地址 0x804 的提示与恢复均通过。按 End 后，Windows UI Automation 报告焦点落在 0x800 行，左侧四字节、右侧三字节及一字节差异均与磁盘样本相符。读屏行标签仅在辅助技术启用时为可见行计算；退出后两份文件均逐字节保持原样。[实窗记录](../.tmp/qa-native-parity/f-hex-navigation/verified/hex-navigation.json) · [Windows 便携程序](../.tmp/qa-native-parity/f-hex-navigation/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

### 2026-12-05 像素差异图中的双栏缩放设置

打开像素差异图后仍可调整并排视图的适应窗口、100%、放大、缩小和同步缩放。Windows 实窗用 40×20 的两张 PNG 验证了 1 个不同像素；在差异图中关闭同步并调整为左 156%、右 125%，切回并排后比例保持。当前缩放和像素统计也通过 Windows UI Automation 提供。[实窗记录](../.tmp/qa-native-parity/f-image-zoom/verified/image-zoom.json) · [Windows 便携程序](../.tmp/qa-native-parity/f-image-zoom/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

### 2026-12-05 目录行与键盘焦点

目录筛选按钮和底部状态栏现按当前树形或扁平视图使用同一份状态统计。单侧文件同时计入存在侧的新增和另一侧的缺失。Windows 浅色及深色实窗均验证了底部“新增 1、缺失 1”，通过系统辅助功能逐个关闭其他状态后只剩该单侧文件，恢复全部状态后原有行重新出现。[浅色记录](../.tmp/qa-native-parity/f-folder-count/result/light/rows.json) · [深色记录](../.tmp/qa-native-parity/f-folder-count/result/dark/rows.json) · [当前便携程序](../.tmp/qa-native-parity/f-folder-count/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

960×600 的 Windows DirectX 实窗回归现同时覆盖浅色和深色。测试用 UI Automation 定位六个实际单元格，从帧中采样背景，核对普通文件、修改、新增、另一侧缺失及文件／目录类型冲突的颜色。两种主题下均验证了修改偏蓝、新增偏绿、缺失偏橙、类型冲突偏紫，以及键盘切换栏位后的焦点。可运行 `python scripts/qa/native-folder-rows.py <windows-visual-qa.exe> <新输出目录>` 复查。[浅色窗口](../.tmp/qa-native-parity/f-folder-row/paint/light/folder.png) · [深色窗口](../.tmp/qa-native-parity/f-folder-row/paint/dark/folder.png)

两侧和三侧目录比较按参与比较的栏位计算整行状态。原生树表向辅助技术提供行名、层级及目录展开状态，键盘选择栏位时同步活动单元格。Windows UI Automation 从实际窗口读取了相同、修改、新增及文件与目录类型冲突的行名，并核对两侧实际类型与缺失状态。按 End 和右方向键后，系统分别报告同一行左侧和右侧单元格获得键盘焦点。此项验证覆盖无障碍接口，未采集讲述人语音。[实窗结果](../.tmp/qa-native-parity/f-folder-row/keyboard/rows.json) · [便携 EXE](../.tmp/qa-native-parity/f-folder-row/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

### 2026-12-06 对齐空行旁的词级底色

在 `IME-LEFT\r\n你好` 与 `IME-RIGHT\r\n` 的比较中，左侧第二行“你好”曾缺少词级底色。此前的像素回归只检查首行。本次将第二行的中文、对侧空行和词尾以外的位置加入同一项 Windows CI 检查。新增断言在旧版实窗图上失败，在修复后的普通文本和 Rust 样本、浅色和深色、常规和补齐行视图共 8 组实窗对照上通过。[浅色结果](../.tmp/inline-empty-row-fixed-1206/eof-alignment-light-txt.png) · [深色结果](../.tmp/inline-empty-row-fixed-1206/projected-dark-rs.png)

两侧各增加一行 51,000 个字符的差异时，先前会耗尽当前视口的字符预算，后面的短行也失去词级底色。两版现在都只对实际进入词级比较的行扣除字符预算。Windows 原生像素回归检查长行后的英文、中文及对侧空行，CodeMirror 用例另检查两侧首个可见行不同的情况。[Windows 实窗图](../.tmp/after-oversized-row-1206/after-oversized-row.png)

### 2026-12-05 文件末尾两行错位修复

行内高亮的视觉回归覆盖普通视图、带补齐行的视图和明暗主题。每组导出默认设置、显式开启和关闭高亮的 Windows DirectX 帧，逐侧检查词级红绿底色及覆盖宽度、同一字形的高度和重影。此前配图沿用了性能测试的关闭高亮选项；新版测试能检出旧图缺色。该回归已加入 Windows CI。[默认浅色截图](../.tmp/qa-native-parity/inline-dec5-default/eof-alignment-light.png) · [默认深色截图](../.tmp/qa-native-parity/inline-dec5-default/eof-alignment-dark.png)

旧候选消除了文字重影，但将右栏的 `IME-RIGHT` 排在左栏“你好”旁。修正后的比较结果将两栏第一行配成一段，将“你好”和右栏末尾空行配成另一段；双方各自的行号和复制范围一致。用原样本对两段分别做双向复制，四种操作通过。Windows DirectX 像素回归测得左右首行同一字母的变化区域都从 y=184 到 y=192（不含），额外插入行的对齐视图也通过了单字形重影回归。[当前便携 EXE](../.tmp/qa-native-parity/f-row-match/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [当前实测画面](../.tmp/qa-native-parity/f-row-match/verified/eof-alignment.png) · [原生工作区回归](../.tmp/row-match-tests.log)

### 2026-12-05 对齐视图正文与行号重影修复

对齐视图接管显示时，原生编辑器继续注册键盘和输入法处理器，并裁掉自身的绘制内容。使用含中文和 CRLF 的两行样本在 Windows 非输入桌面导出 DirectX 帧，检查两栏行号和正文。另以两个仅相差一个等宽字母的样本比对右栏整幅画面，变化范围为 8×8 像素。[实测画面](../.tmp/qa-native-parity/f-aligned-paint/after.png) · [修复版便携 EXE](../.tmp/qa-native-parity/f-aligned-paint/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

像素回归需 Windows、Python 和 Pillow。从仓库根目录执行，最后一个参数指定新的结果目录。

```powershell
cargo build --locked --release --manifest-path apps/native-prototype/Cargo.toml --features windows-visual-qa
python scripts/qa/native-text-paint.py apps/native-prototype/target/release/ccmp-native-preview.exe .tmp/glyph-check
```

### 2026-12-05 前台实机验收

在 Windows 资源管理器中将临时文件 A-left.txt、B-right.txt 分别拖入首页中间、右侧槽位，当前便携版自动打开了按此顺序排列的双栏比较。在左栏第二行逐键输入 `nihao`，真实拼音候选框显示“你好”；空格提交，保存后左文件为 UTF-8 字节 `494d452d4c4546540d0ae4bda0e5a5bd`，右文件保持初始字节。此次验证使用主机当前启用的输入法，未判定厂商。[文件与验收记录](../.tmp/foreground-a379cc1442144d89a8e46f013aeb01e0/verification.json)

3440×1440 显示器通过系统设置实际从 100% 切换至 150%。同源码 QA 程序通过 144 DPI 实测，核对了窗口和显示器缩放、差异块操作以及保存字节。随后恢复 100%，96 DPI 用例再次通过。系统冷启动按用户要求等待重启窗口。[实际 150%](../.tmp/physical-dec5-150/result.json) · [恢复后的实际 100%](../.tmp/physical-dec5-restored-100/result.json)

### 2026-12-05 最近比较的编码恢复

当前便携程序已完成 Windows 安装专项。使用上一候选的真实载荷、旧版测试版本号 0.0.0 和当前版本 0.1.0，在固定临时路径与唯一 HKCU 测试键下完成 11 项检查。覆盖安装、原位升级、阻止降级、锁定文件时回滚、快捷方式及注册项、启动和卸载后保留用户文件与设置。普通模式 NSIS 候选为 11,133,301 字节；使用 7-Zip 从中提取出的主程序与当前便携 EXE 的 SHA-256 一致。普通模式安装到用户日常目录未执行。[安装测试结果](../.tmp/qa-native-parity/native-install-f289b63409dc45b9933cbe0824667f70/result.json) · [NSIS 候选](../.tmp/qa-native-parity/f-history-recovery/nsis-x64/CodeComparison-Native-0.1.0-x64-setup.exe) · [载荷与安装包摘要](../.tmp/qa-native-parity/f-history-recovery/nsis-x64/package.json)

Windows 非输入桌面另行通过四项工作区回归，覆盖 10 万行双栏的对齐及映射滚动布局、运行中打开 10 MiB 和分组启动。分组用例从第二个进程向已有窗口转交请求，在最终文本比较完成布局时读取实际标签序列，依次核对三侧目录、二进制、归档目录、图片、Git 仓库、三方合并、双栏文本，并确认只有最后一项处于活动状态。合并输出逐字节符合 UTF-8 BOM、CRLF、中文、emoji 和预期冲突标记；另外 16 个输入文件的摘要和日常配置摘要均匹配。[窗口回归与标签记录](../.tmp/desktop-dec5-native-tabs/native-background.json)

从本轮源码另行构建两套启用 QA 的 Release，在非输入 Windows 桌面完成两轮交叉测量。GPUI 热启动、10 MiB 打开、10 万行编辑到对应帧 P95 分别为 551.58、207.34、104.42 ms。10 万行主进程 RSS 最高 146.93 MiB，整棵进程树 Private Bytes P95 为 140.94 MiB。后续前台验收已覆盖真实拼音输入、资源管理器拖放和物理 150% 缩放，系统冷启动等待重启窗口。[同机 A/B 和原始样本](perf.md#matched-windows-desktop-ab-december-5)

同日补测了新旧配置混读。先复现了未知比较类型使整个设置文件读取失败，再验证原生版按条目恢复有效记录。用例覆盖未知类型、空条目、缺少路径、整个历史字段类型错误，以及保留字体大小、有效记录顺序和磁盘上的原配置字节。工作区重启用例在列表开头插入未知类型，并实际打开后续双栏和三方记录。配置回归 29 项通过，另有 1 项默认跳过；工作区最近记录回归 8 项通过。[当前便携 EXE](../.tmp/qa-native-parity/f-history-recovery/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [配置测试](../.tmp/native-history-recovery-config.log) · [工作区测试](../.tmp/native-history-recovery-workspace.log)

原生配置现在按栏读取显式 `auto` 和手动解码器，沿用已保存比较文件的编码名称解析。历史记录含无法识别或类型错误的可选编码字段时，仍能恢复路径、比较模式和其余配置。工作区重启测试验证从最近记录恢复双栏与三方比较，并核对自动识别的 UTF-16LE、手动 EUC-CN 与 UTF-16BE 的实际文本。配置测试通过 28 项，另有 1 项依赖已安装 Meld 的互读测试默认跳过；原生最近记录专项通过 8 项。[配置回归](../.tmp/native-recent-auto-config.log) · [工作区回归](../.tmp/native-recent-auto-decoders.log)

[Windows x64 便携程序](../.tmp/qa-native-parity/f-recent-profile/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) 为 51,552,256 字节，SHA-256 为 `FF5EFC46A4EE691B35AF1E992422C38FC227F16277B3BFE69791C02843DC8741`。

### 2026-12-05 密集 HTML 结构导航

Tree-sitter 分片解析主动让出执行权时暂停计算解析预算，重新调度后继续使用原解析栈。C/C++ 两种语法仍共用剩余预算。新增用例在第一次让出后延迟再次调度至原截止时间之后，检查解析能恢复且可取消。3 万个脚本标签的首次导航、两处 Unicode 编辑和语法树修复用例随默认套件通过。Windows Debug 默认并行与 Release 双测试线程各通过 460 项，各默认跳过 11 项。另跑 Release 后台基准 20 次，初次解析并导航中位数 / P95 为 398.954 / 417.757 ms，编辑后为 37.560 / 42.124 ms。[Debug 回归](../.tmp/native-parser-budget-debug.log) · [Release 回归](../.tmp/native-parser-budget-release.log) · [后台基准](../.tmp/native-parser-budget-html-perf.log)

[Windows x64 便携 EXE](../.tmp/qa-native-parity/f-parser-budget/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)，51,531,776 字节，SHA-256 为 `FC7DD57DC5AE41D990F49A83A1EE627C2386DA1BF537F748EE6630F3A7FC4037`。版本输出为 `CodeComparison Native 0.1.0`。实窗和整机性能对照待测。

### 2026-12-05 Windows x64 首页输入选择候选版

自动模式按其余已选槽位限制输入类型。替换唯一输入可以切换类型，取消选择保留原路径。自动模式分别接受目录组和归档组，显式“目录与归档”模式支持混合。当前源码的 Windows Debug 首页专项通过 19 项。[首页测试日志](../.tmp/native-home-picker-replacement.log)

[原生便携 EXE](../.tmp/qa-native-parity/f-home-picker/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) 为 Windows x64 GUI Release，51,531,264 字节，SHA-256 为 `E34B3371E49262B7FD6DD6619196604F2EF783B3B1ABBB6F862229228A95BFC1`。直接运行该文件验证了版本输出、语法许可输出和无效 Unicode 启动参数的错误退出码。当前 EXE 的实窗操作和整机性能 A/B 待测。[Release 构建日志](../.tmp/native-home-picker-release.log)

同一源码状态下，原生 Release 默认回归 459 项通过、11 项默认跳过，测试线程数为 2。另跑对齐编辑器探针 5 项通过，Tauri 前端 83 项通过，共享 Rust 工作区（含 Tauri 后端和 CLI）309 项通过、18 项默认跳过。Windows 联接点用例需要普通进程权限。另行使用真实 Mercurial 验证了共享适配器的复制及重命名，以及原生工作区打开已移动文件。[原生 Release](../.tmp/native-home-picker-release-tests.log) · [对齐探针](../.tmp/home-picker-aligned-host.log) · [前端](../.tmp/native-home-picker-frontend.log) · [共享工作区](../.tmp/home-picker-shared-tauri-windows.log)

原生 Debug 默认并行运行时，密集 HTML 首次结构导航出现一次选区未扩展，458 项通过、1 项失败、11 项默认跳过。同一 Debug 测试程序单跑此项通过。Release 默认套件中该项通过；另用 3 万个脚本标签做 20 次 Release 后台抽样，初次解析并导航的中位数 / P95 为 388.916 / 416.652 ms，编辑后复用为 35.451 / 37.701 ms。并行 Debug 失败原因尚未确认。[Debug 完整输出](../.tmp/native-home-picker-workspace.log) · [单项复跑](../.tmp/native-dense-html-recheck.log) · [Release 原始采样](../.tmp/native-home-picker-html-perf.log)

### 2026-12-02 Windows x64 候选版验收

本次便携 EXE 的 SHA-256 为 `231A4D1A2391DFB1A1B0BD4826702664FB35474A4F0D8426B6DE0C50E262E8C1`。目录列表按侧显示实际条目的图标，扁平列表的无障碍标签包含相对路径。[便携 EXE](../.tmp/qa-native-parity/f-folder-icons/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

| 项目 | 结果 | 验证范围 |
| --- | --- | --- |
| Windows 原生 Release | 通过 | 468 项工作区用例和 5 项对齐编辑器用例。默认运行通过 462 项，另行执行其余 11 项。[默认回归](../.tmp/native-folder-tests.log) · [真实 Hg/SVN](../.tmp/native-folder-vcs-tests.log) · [分页和编辑基准](../.tmp/qa-native-parity/f-folder-icons/specialized.log) · [回收站恢复](../.tmp/qa-native-parity/f-folder-icons/recycle.log) · [磁盘目录首屏](../.tmp/qa-native-parity/f-folder-icons/first-page.log) |
| Tauri 前端回归 | 通过 | 当前工作树运行 `npm --prefix apps/desktop test`，83 项通过，0 项跳过。[运行日志](../.tmp/qa-native-parity/f-folder-icons/frontend.log) |
| 真实磁盘目录 | 通过（本次采样） | 每档 6 次。每侧 1 万 / 10 万文件的后台完整扫描最慢分别为 0.86 / 4.19 秒；GPUI 测试窗口首次绘制中位数为 23.1 / 11.8 ms。文件刚生成，冷缓存扫描另待测量。 |
| 当前便携 EXE 的桌面验收 | 未测项 | 新版目录列表的实窗可读性与读屏效果、系统冷启动。拖放、拼音组合输入与物理缩放已于 12 月 5 日补测。 |

在 10 万个仅左侧存在的文件上过滤「新增」，Release 共享服务以 40 个页偏移交替测试两种取页方式，每页 256 项，并校验总数、页长和首项名称。索引取页中位数 / P95 为 0.041 / 0.093 ms，逐项过滤为 0.208 / 0.278 ms。计时范围从服务收到分页调用到返回该页。[原始 80 次计时](../.tmp/qa-native-parity/f-folder-icons/service-folder-release.log)

### 目录状态的可读性

当前 Windows x64 Release 的目录列表专项覆盖浅色和深色主题、文件和目录、选中及悬停状态。文件名文字与对应行背景的最低计算对比度为 4.65:1。新增、差异、缺失、错误和类型冲突分别使用绿、蓝、橙、红、紫，并附带符号及本地化文字。专项也核对了每侧实际文件名、缺失标识和无障碍标记。此数值来自界面实际使用的配色函数。[四项回归结果](../.tmp/qa-native-parity/f-darcs/folder-states.log)

### 首页三槽位的自动比较

Windows x64 Release 的首页专项共 18 项通过。从中间槽位先拖入目录，再往左侧拖普通文本文件，会出现输入错误，中间已选目录保留。随后把第二个目录放到右侧会自动打开双目录比较。从双目录比较返回补选左侧目录后，会按左、中、右的槽位顺序打开三目录比较。专项也覆盖第二项仍在扫描时补第三项、拒绝无效第三项后恢复双栏，以及切换标签后丢弃过期的选择结果。这些测试走 GPUI 事件和工作区，资源管理器的系统拖放入口另待实测。[首页专项结果](../.tmp/qa-native-parity/f-darcs/home.log)

### Darcs 工作区状态与本地同步

Windows 使用官方 Darcs 2.16.3 验证。干净仓库返回空列表，未跟踪文件可以直接添加。重命名后再修改会合并为一行，比较时读取原路径的已记录版本。带空格和中文的路径经过实际添加及内容读取测试。临时本地克隆还验证了提交、放弃修改、拉取、推送和移除，移除结果通过再次克隆核对。SSH 和 HTTPS 认证另待验证。将客户端加入 PATH 后可复跑 `cargo test --locked --offline -p ccmp-vc --test darcs -- --ignored`；中文路径用例要求客户端所在区域设置可表示中文。[实仓测试记录](../.tmp/qa-native-parity/f-darcs/actions.log)

### CVS 待更新状态

共享适配器将 CVS 的 `U` 和 `P` 都映射为“待更新”。两套界面允许比较仓库版本，并保留仓库级更新入口；行内操作会隐藏放弃本地修改、移除等命令。状态解析保留路径两端的空格。读取 `CVS/Tag` 时仅移除一个类型前缀。

Windows 上使用 MSYS2 CVS 1.11.23 创建临时本地仓库和两份检出。在第二份检出提交后，第一份检出能同时列出待更新项和名称带前导空格的未跟踪项，并读取远端新内容。扫描和读取完成后核对了第一份检出的文件字节。将 CVS 和 Windows 下的 `cygpath` 加入 PATH 后可复跑 `cargo test --locked --offline -p ccmp-vc --test cvs -- --ignored`。[实仓回归](../crates/ccmp-vc/tests/cvs.rs)

另外两项 Windows 实仓回归覆盖添加、提交、放弃修改、移除、检出间更新和冲突解决。文件名仅差前导空格的两个文件通过逐字节核对。发生重叠修改后，CVS 会将冲突写入工作区并返回退出码 1；状态刷新会列出冲突，保留文件内容。编辑和提交解决结果后，从第二份检出读取了新版本。[CVS 写操作及冲突回归](../crates/ccmp-vc/tests/cvs.rs)

### 从分行保存的 .meldcmp 恢复比较

两个界面使用的解析器现在支持 INI 缩进续行。导入保留 URI 顺序、转义的分号和逐栏解码器；首位或中间的空 URI 会在分派工作区前报错，列表末尾的单个分隔符仍可读取。原生无窗专项分别恢复单行双栏、单行三栏和分行三栏，检查自动识别 UTF-16LE、手动 GB2312 和 UTF-16BE 的实际编辑器内容。另以本机 Meld GIO 双向验证现有文件 URI 的兼容性。[修复前的两项失败](../.tmp/qa-native-parity/f-meldcmp-uris/before.log) · [原生恢复专项](../.tmp/qa-native-parity/f-meldcmp-uris/native-saved.log) · [Meld GIO 互读](../.tmp/qa-native-parity/f-meldcmp-uris/gio.log)

### 目录列表中的展开与标记控件

每个目录的展开按钮向辅助技术提供实际相对路径及展开状态，批量比较的文件复选框提供实际相对路径及勾选状态。无窗测试读取 GPUI 写入 AccessKit 节点的角色、名称和状态，覆盖含中文的路径与两种状态。读取或比较失败的行现在也会在悬停提示中保留扫描错误，即使扫描已经取得大小或修改时间。目录相关回归 21 项通过，2 项默认跳过。[目录测试日志](../.tmp/qa-native-parity/f-folder-marker-states/folder-tests.log)

### Mercurial 复制和移动后的版本对照

Windows x64 便携版已包含此修复。原生工作区测试从真实 Mercurial 仓库打开移动后的文件，分别核对左栏的旧文件名、只读属性、已提交中文，以及右栏的新文件名、可编辑属性和工作区中文。共享工作区及 Tauri 后端回归 294 项通过，8 项默认跳过。[便携 EXE](../.tmp/qa-native-parity/f-hg-copy-release/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [产物校验值](../.tmp/qa-native-parity/f-hg-copy-release/verified.json) · [原生工作区专项](../.tmp/qa-native-parity/f-hg-copy-release/workbench-hg.log) · [共享工作区回归](../.tmp/qa-native-parity/f-hg-copy-release/workspace-windows.log)

共享适配器读取 Mercurial 记录的复制来源。打开复制或移动后的目标文件时，两版可用来源路径读取已提交的内容。移动操作仍保留 Mercurial 报告的原路径移除记录。Windows 临时仓库用例从同一文件创建一份副本，再移动并修改原文件，核对两个目标条目的来源及其旧版本的原始二进制字节。复跑命令为 `cargo test --locked -p ccmp-vc --test mercurial -- --ignored`。[实仓测试](../crates/ccmp-vc/tests/mercurial.rs) · [测试日志](../.tmp/qa-native-parity/hg-copy-regression.log)

### Bazaar 工作副本与重命名文件

Windows 共享适配器实仓回归现覆盖 Bazaar 分支间拉取、提交、推送和分歧拒绝。两个本地分支分别提交同一文件后，推送返回失败及命令输出，双方提交内容经逐字节核对仍各自保留。本轮 Bazaar 3 项、CVS 4 项、Darcs 3 项通过；均使用临时本地仓库，验证范围不含网络认证。[Bazaar 日志](../.tmp/bazaar-branches-final-1206.log) · [CVS 与 Darcs 日志](../.tmp/cvs-darcs-host-1206.log)

12 月 2 日从当前源码复跑 Windows x64 Release。原生主程序 456 项通过、10 项默认跳过，独立对齐测试 5 项通过，Tauri 前端 83 项通过。独立样例已改用对齐显示行的可见差异查询接口，重新验证了接近第 10 万行的插入段、两侧坐标和 Unicode 编辑。[原生主程序日志](../.tmp/qa-native-parity/f-bazaar-status/native-current-regression.log) · [独立对齐日志](../.tmp/qa-native-parity/f-bazaar-status/aligned-current-fixed.log) · [前端日志](../.tmp/qa-native-parity/f-bazaar-status/tauri-current-tests.log)

两版共用的适配器现在按 `bzr status --short` 的三列标志识别新增、修改、缺失、移除和重命名，保留文件名前导空格。读取重命名前的内容时，从指定版本按旧路径取原始字节。真实临时仓库覆盖了中文新名称、原路径被未跟踪文件占用、以及旧版本包含非 UTF-8 字节的情况。[实测记录](../.tmp/qa-native-parity/f-bazaar-status/integration.log) · [集成测试](../crates/ccmp-vc/tests/bazaar.rs)

Windows 实测了两种客户端。原版 Bazaar 2.7.0 在临时目录中通过状态与重命名读取、单文件添加、放弃修改和移除两项实仓回归。测试调用共享适配器处理文件名 `--中文 file`，逐字节核对放弃修改后恢复的二进制内容，并确认同目录的另一份文件仍未被跟踪、内容完整。验证使用原版源码、CPython 2.7.18 x64 和 pywin32 228，通过测试目录中的命令入口转发原始参数。复跑时在 PATH 中提供可用的 `bzr`，运行 `cargo test --locked -p ccmp-vc --test bazaar -- --ignored`。[Windows 实仓日志](../.tmp/qa-native-parity/f-bazaar-writes/actions.log) · [回归源码](../crates/ccmp-vc/tests/bazaar.rs)

Breezy 3.3.25 以 `bzr` 命令名运行时，通过前述状态与历史内容测试；其 Windows 单文件 `add` 和 `remove` 仍有仓库相对路径解析问题。

本轮 Windows 工作区与 Tauri 后端回归共 294 项通过、7 项默认跳过，另行启用的 Bazaar 实仓回归 1 项通过。新版原生 Release EXE 为 49,300,480 字节，已核对版本输出与 SHA-256。[工作区日志](../.tmp/qa-native-parity/f-bazaar-status/workspace.log) · [实仓日志](../.tmp/qa-native-parity/f-bazaar-status/bazaar-final.log) · [便携 EXE](../.tmp/qa-native-parity/f-bazaar-status/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [校验值](../.tmp/qa-native-parity/f-bazaar-status/portable-verified.json)

### 首页三个槽位与 Windows 文件选择器

首页的文件、目录和移除按钮在无障碍名称中包含所属槽位。系统文件选择器实窗回归从右侧选择文件，验证目录入口随之收起；随后取消中间槽位的选择，右侧输入保留。选取左侧文件后自动打开双栏，文件路径和首行顺序与槽位一致。从双栏点击“添加输入”并补选中间文件后自动进入三方合并，三个编辑器分别显示左侧文件、中间结果文件和右侧文件的实际内容。测试核对了临时文件原始字节和用户设置。[实窗结果](../.tmp/qa-native-parity/f-home-system-picker/three-slot-run/result.json) · [保存对话框回归](../.tmp/qa-native-parity/f-home-system-picker/save-run/result.json) · [便携 EXE](../.tmp/qa-native-parity/f-home-system-picker/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

### Windows 实际显示缩放与窗口 DPI 切换

Windows 枚举到一台 3440×1440、100% 缩放的显示器。960×600 的原生测试窗口报告 96 DPI，窗口所在显示器也报告 100%。实窗验证了打开与关闭差异抽屉时编辑区宽度保持稳定、点击栏间箭头复制指定差异段、保存后逐字节核对两侧文件。指定实际 144 DPI 运行时，验收程序检测到 96 DPI 后退出。[显示器记录](../.tmp/qa-native-parity/f-current-dpi/monitors.json) · [实际 100% 通过记录](../.tmp/qa-native-parity/f-current-dpi/physical-100-verified/result.json) · [实际 150% 环境检查](../.tmp/qa-native-parity/f-current-dpi/physical-150.log)

另行向后台窗口发送 144 DPI 消息，分别覆盖打开文件前切换，以及存在未保存编辑时切换。差异箭头的点击区域宽度从 24 变为 36 个物理像素，草稿跨切换保留，之后操作的差异段及保存字节均正确。Windows 在消息前后均报告窗口为 96 DPI，实际 150% 显示器验收仍待运行。[窗口消息回归](../.tmp/qa-native-parity/f-current-dpi/message-transition/result.json)

### 双栏保存遇到 Windows 文件占用

从锁定的依赖和当前源码构建原生测试程序，Windows x64 回归通过 456 项，0 项失败，10 项默认跳过。双栏用例在两侧分别插入中文，持有左侧文件的 Windows 句柄并禁止替换。调用工作区的“全部保存”后，右侧成功写入，左侧原始 CRLF 文件完整，编辑器保留草稿并报告左侧失败。解除占用后再次全部保存，只有左侧写盘；右侧随后发生的外部修改得到保留。两栏最终均无未保存标记。[双栏专项](../.tmp/qa-native-parity/f-native-lock-recovery/focused.log) · [原生完整回归](../.tmp/qa-native-parity/f-native-lock-recovery/native-full.log)

另用同源码的 GPUI QA Release 在 960×600、100% 缩放的独立后台 Windows 桌面跑通三条保存流程：外部修改后重载、GB2312 无法表示 emoji 时通过系统对话框另存 UTF-8、两标签编辑同一文件时的覆盖保护。三个窗口均正常退出，用户设置校验通过。[实窗核验记录](../.tmp/qa-native-parity/f-native-lock-recovery/window-save/result.json)

### Windows 文件短暂占用与 WebDriver 工作流

一次后台 WebView2 回归中，文件末尾的 Unicode 差异段已正确复制，保存时 Windows 返回错误 5，磁盘仍是旧内容。日志无法确定当时哪个进程占用了文件。共享保存层现对替换阶段的 Windows 错误 5、32、33 做有界重试，延时合计最多 120 ms。每次尝试前重新校验原始摘要和路径绑定；成功保存的常规路径没有新增等待。Windows 文件句柄回归覆盖短暂占用解除后成功写盘，以及等待期间发生外部编辑时保留外部内容。[保存回归](../.tmp/qa-native-parity/f-save-sharing/focused.log)

后台 WebDriver 的归档用例改为双击侧栏文件名。两次分别从新配置运行，14 个工作流每轮全部通过。覆盖正常和冲突保存、Unicode 文件尾、差异块的复制与撤销、编码切换、目录写入、归档临时目录生命周期、图片、Git、Mercurial、三方合并和最近记录。150% 项使用 WebView 设备比例模拟。后台桌面入口和构建命令见 [Windows QA](qa-windows.md)。[首轮实窗结果](../.tmp/qa-native-parity/f-save-sharing/webdriver-1/webdriver.json) · [第二轮实窗结果](../.tmp/qa-native-parity/f-save-sharing/webdriver-2/webdriver.json) · [原生便携 EXE](../.tmp/qa-native-parity/f-save-sharing/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe)

### 共享后端、命令行与 Windows 外部工具

当前工作树使用 `cargo test --locked --offline --release --workspace --target x86_64-pc-windows-msvc` 复跑，292 项通过，0 项失败，6 项默认跳过。其中 7 项 CLI 测试直接启动 `ccmp`，检查二进制统计、GB2312 与 UTF-8 对照、换行选项、差异输出和三方合并退出码。另有 7 项 Tauri 后端测试。工作区与原生应用使用独立的 Cargo 清单。[工作区日志](../.tmp/qa-native-parity/f-backend-regression/workspace.log)

另行通过 7 项 Windows 专项。Meld 使用安装版 GIO 往返读写文件路径；Subversion 使用真实本地仓库验证工作副本、冲突和替换文件的 BASE 内容，覆盖服务与原生标签。三项回收站用例验证共享层的文件与目录恢复、原生文本删除后保留草稿，以及目录比较内复制和回收后的状态。上述测试仅操作临时样本。[Meld](../.tmp/qa-native-parity/f-backend-regression/meld.log) · [Subversion 服务](../.tmp/qa-native-parity/f-backend-regression/svn-service.log) · [原生版本库](../.tmp/qa-native-parity/f-backend-regression/svn-native.log) · [共享回收站](../.tmp/qa-native-parity/f-backend-regression/recycle-service.log) · [文本回收](../.tmp/qa-native-parity/f-backend-regression/recycle-native-file.log) · [目录回收](../.tmp/qa-native-parity/f-backend-regression/recycle-native-folder.log)

### 十六进制地址跳转

原生地址栏与 Tauri 均接受普通十六进制地址和带 `0x` 或 `0X` 的地址。输入 `+10`、`0X+10`、空前缀、全角数字或文件末尾之外的地址时，原生窗口显示错误，保留输入框原文和先前选中的行。Windows 原生回归通过 455 项，默认跳过 10 项，Tauri 前端回归通过 83 项。[原生回归](../.tmp/qa-native-parity/f-hex-address/native-full.log) · [Tauri 地址校验对照](../.tmp/qa-native-parity/f-hex-address/tauri-address-cases.json)

### 2026-12-01 同机性能复测

两版以当前工作树重建 Release，在后台 Windows 桌面进行了两轮交叉采样。原生版热启动 P95 为 640 ms，打开 10 MiB 为 221 ms，10 万行单侧编辑到新差异可见为 108 ms，均通过对应门槛。10 万行双栏的进程树 Private Bytes P95 从 Tauri 的 344.45 MiB 降到 140.63 MiB。测试使用正常 Windows 文件缓存。受控冷启动、系统中文输入法、资源管理器拖放和物理屏幕 150% 缩放仍需独立验收。[完整数据、样本及口径](perf.md#windows-desktop-comparison-2026-12-01)

### Windows 命令行分组打开目录差异

原生启动参数 `-a left right --diff before.txt after.txt` 按命令顺序打开目录、目录内可配对的差异文件和最后的文本组。旧实现在目录文件列表返回前切换标签，实测应打开四个标签时只打开两个。新回归核对了全部四个标签的顺序和最终活动标签。Windows x64 原生回归通过 454 项，默认跳过 10 项。[便携 EXE](../.tmp/qa-native-parity/f-grouped-auto-compare/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [校验记录](../.tmp/qa-native-parity/f-grouped-auto-compare/portable-verified.json) · [回归日志](../.tmp/qa-native-parity/f-grouped-auto-compare/native-full.log)

### Windows 比较视图中的双向文字

Windows 对齐视图中的 Ctrl+Alt+↑/↓ 可按列在相邻的逻辑行添加光标。目标行可见时，工作区按实际绘制位置命中字符，跳过当前行折行和两侧的补白，保留已有选区。专项验证了同时插入及一次撤销。目标几何不可用时仍由 GPUI 处理。Windows 原生回归通过 455 项，默认跳过 10 项。[当前便携 EXE](../.tmp/qa-native-parity/f-vertical-carets/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [校验记录](../.tmp/qa-native-parity/f-vertical-carets/portable-verified.json) · [原生回归](../.tmp/qa-native-parity/f-vertical-carets/native-full.log)

另行核对了 Tauri 普通文本窗格的 CodeMirror 状态配置。使用实际窗格扩展、换行历史、搜索和快捷键创建状态，提交两个光标后只保留主光标。此前把所有 GPUI 内部多选区均列为 Tauri 功能对齐的必要条件，超出了该配置实际提供的行为。[配置探针](../.tmp/qa-native-parity/f-vertical-carets/tauri-pane-probe.mjs) · [结果](../.tmp/qa-native-parity/f-vertical-carets/tauri-pane.json)

Windows 工作区现在也为已知的普通文本多选区处理左右移动与 Shift 扩选。无双向文字的文档直接读取 Rope 的相邻字符簇。专项回归覆盖差异对齐视图内 Alt 点击后移动次要光标，以及普通视图 Ctrl+D 选中多处、跨中文和 emoji 扩选、切换到差异对齐视图、替换和撤销。原生回归通过 453 项，默认跳过 10 项。[本轮便携 EXE](../.tmp/qa-native-parity/f-multicaret-release/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [产物校验](../.tmp/qa-native-parity/f-multicaret-release/portable-verified.json) · [原生测试](../.tmp/qa-native-parity/f-bidi-provider/native-logical-multi-full.log)

上一候选的 Windows x64 单文件已包含独立行坐标与多光标保存修复，大小 49,257,984 字节。原生回归通过 452 项，失败 0 项，默认跳过 10 项；Tauri 前端通过 83 项。本轮未做同机性能复测和实窗验收。[独立行坐标候选](../.tmp/qa-native-parity/f-independent-release/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [产物校验](../.tmp/qa-native-parity/f-independent-release/portable-verified.json) · [原生回归](../.tmp/qa-native-parity/f-independent-release/native-full.log) · [Tauri 回归](../.tmp/qa-native-parity/f-independent-release/tauri-tests.log)

差异连接带现在可以分别查询两侧的显示行范围，包括折行后的范围，以及一侧在文件末尾只剩插入点的情况。测试验证了不同高度的两侧连接带和可见操作箭头。建立这套行映射时的源码通过 451 项原生回归，默认跳过 10 项。[行映射](../apps/native-prototype/src/alignment_rows.rs) · [连接带几何](../apps/native-prototype/src/geometry.rs) · [回归记录](../.tmp/qa-native-parity/f-bidi-provider/native-pane-geometry.log)

包含 Ctrl+S 与 F5 多光标修复的 Windows x64 单文件已构建。默认 Windows 临时目录下的原生测试通过 450 项，默认跳过 10 项。目录确认用例核对实际父目录与精确文件名。Mercurial 用例在含空格和 `#` 的目录创建本地仓库，用文件 URL 指定远端并实跑拉取、提交和推送。[当前便携 EXE](../.tmp/qa-native-parity/f-shortcut-release/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [产物校验](../.tmp/qa-native-parity/f-shortcut-release/portable-verified.json) · [原生回归](../.tmp/qa-native-parity/f-bidi-provider/native-paths-full.log)

源码中的多光标选区现在可跨 Ctrl+S 保存与 F5 重算保留。工作区回归用三个光标跨希伯来文、中文和 emoji 扩选，依次执行两条快捷键，再移动光标，校验左栏选区的数量与活动端。原生测试使用仓库内临时目录，通过 450 项，默认跳过 10 项。下列便携版生成于这次快捷键修复之前。[选区回归](../apps/native-prototype/src/aligned_view.rs) · [完整测试日志](../.tmp/qa-native-parity/f-bidi-provider/native-shortcut-workspace-full.log)

本轮 Windows x64 Release 单文件为 49,249,280 字节，SHA-256 为 `270AD8F055CF558F0DEF20EC4F01DD6C2C3E2A745F75E288108AD65190B61EB3`。已核对 PE 架构并运行版本与语法许可命令。双向文字桥接函数使用独立的静态链接声明，优化构建下的四项 DirectWrite 排版、命中与栅格化测试通过。[便携 EXE](../.tmp/qa-native-parity/f-bidi-release/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [构建日志](../.tmp/qa-native-parity/f-bidi-release/rebuild.log) · [校验记录](../.tmp/qa-native-parity/f-bidi-release/portable-verified.json) · [专项测试](../.tmp/qa-native-parity/f-bidi-release/provider-tests.log)

开启差异对齐时，可见的混合方向行使用 DirectWrite 排版。关闭差异对齐时，每栏按自己的显示行绘制双向文字，滚动条、差异背景和点击位置也使用该栏坐标。同步滚动通过同一差异段的公共行位置换算到对侧。开启自动换行时，同一逻辑段落的各个屏幕行共享一份排版；断行使用已挂载编辑器的折行位置。鼠标命中、跨方向选区、查找命中和行内差异高亮都读取这份排版的坐标。文本以原始 UTF-8 顺序保存在编辑器中。视口内未改变的行可复用排版和纹理，移出缓存的纹理会从图集中移除。[工作区绘制](../apps/native-prototype/src/aligned_view/bidi_row.rs) · [排版接口](../apps/native-prototype/src/bidi_layout.rs)

原生专项覆盖希伯来文与拉丁字母混排时的真实工作区几何、阿拉伯文与 emoji 字素边界，以及 100% / 150% 缩放的离屏绘制。Tauri 侧用 CodeMirror 生成视觉移动的对照结果。关闭对齐的双栏用例覆盖不同逻辑行数和折行数、跨方向点击扩选，以及带 31 行插入的双栏滚动。两种缩放的实窗交互和同机性能对照仍待验证。[工作区回归](../apps/native-prototype/src/aligned_view.rs) · [光标对照](../apps/desktop/tests/editor-bidi.test.mjs)

在上述视图中，主光标的左右方向键按视觉顺序穿过希伯来文、阿拉伯文和数字。Shift 加方向键保留选区锚点。方向交界处的一个文档偏移可以对应两个屏幕位置，点击时记录所在文字段，后续按键从该处继续。只有用到视觉移动时才建立文字段和字素索引。五组 CodeMirror 固定样本逐键验证了主光标和选区，包括组合符、emoji 与空行；另有同一偏移两次点击后继续移动的工作区回归。[实现](../apps/native-prototype/src/aligned_view/bidi_motion.rs) · [双向文字专项结果](../.tmp/qa-native-parity/f-bidi-provider/bidi-motion.log)

对工作区掌握完整范围的多光标选区，左右方向键分别从各自的视觉位置移动，Shift 扩选保留每个锚点。反向选区的光标绘制在活动端。可见行复用绘制时使用的文字段索引，视口外的选区按逻辑段落计算。仅在框架内部维护、无法读取全部范围的光标仍由原生编辑器处理。回归覆盖同一行与视口外的三个选区，并校验同时替换、保存、一次撤销和再次保存后的 BOM / CRLF 文件字节。[多光标实现](../apps/native-prototype/src/aligned_view/bidi_multi.rs) · [双向文字专项](../.tmp/qa-native-parity/f-bidi-provider/bidi-multi.log)

Windows 工作区在加载时记录一个需要双向排版的字符位置。编辑时按 UTF-8 增量更新这个位置；删除该字符后，如当前编辑没有提供新的位置，才重新检查提交后的文本。普通代码仍走原有渲染路径。无补白专项覆盖双栏、三方合并结果、撤销与重做、自然折行，以及关闭对齐后两栏高度不同的布局。[增量检查](../apps/native-prototype/src/bidi_presence.rs) · [专项测试](../.tmp/qa-native-parity/f-bidi-provider/bidi-no-padding.log)

本轮 Windows x64 原生回归通过 450 项、0 项失败、10 项默认跳过，其中 18 项双向文字专项全部通过。Tauri 前端回归通过 83 项。[Windows 回归](../.tmp/qa-native-parity/f-bidi-provider/native-multi-full.log) · [Tauri 回归](../.tmp/qa-native-parity/f-bidi-provider/tauri-multi.log)

可在 Windows 原生工作区运行 `cargo test --manifest-path apps/native-prototype/Cargo.toml --locked bidi`，Tauri 对照可在 `apps/desktop` 下运行 `node --test tests/editor-bidi.test.mjs`。

折行专项在 620 和 800 像素宽的工作区核对续行像素、鼠标字节位置、跨方向选区和跨折行的 Shift 扩选。窗口或字体变化时会复核可见行的起止字节，即使折行总数相同也能识别已过期的排版缓存。在临时 UTF-8 BOM / CRLF 文件上剪切选中字符并保存后，只有所选字符的字节被移除；撤销并再次保存，恢复原始文件的全部字节。11 项双向文字专项全部通过。Windows x64 原生常规回归通过 443 项、0 项失败、10 项默认跳过；Tauri 前端通过 83 项。[折行专项](../.tmp/qa-native-parity/f-bidi-provider/bidi-wrap.log) · [Windows 完整回归](../.tmp/qa-native-parity/f-bidi-provider/native-wrap-full.log) · [Tauri 完整回归](../.tmp/qa-native-parity/f-bidi-provider/tauri-wrap.log)

曾在工作区测试之后复现文字绘制挂起。移除线程局部的 COM 工厂引用后，四项专项串行通过，并以两个测试线程重复八轮通过。Windows x64 原生常规回归通过 436 项，默认跳过 10 项；Tauri 前端通过 83 项。本轮沿用已有依赖构建测试程序，便携 Release 仍为上一版。[Windows 回归结果](../.tmp/qa-native-parity/f-bidi-provider/native-fixed-full.log) · [专项重复结果](../.tmp/qa-native-parity/f-bidi-provider/bidi-repeat.log) · [Tauri 前端](../.tmp/qa-native-parity/f-bidi-provider/tauri-tests.log)

### 混合语法查找、跨行换行与比较视图

HTML 等混合语法文件的单栏整词查询随主光标所在的语言更新。连续导航跨越语法区域时，每一步使用新位置的规则。光标在相同类别内移动时复用搜索结果。不同查询、文档版本或边界规则不会复用旧结果。10 万行 CSS、HTML 用例保留普通文本匹配，并验证移动光标不触发语法重算。[CodeMirror 对照](../apps/desktop/tests/search-regex.test.mjs) · [原生实现](../apps/native-prototype/src/search_workspace.rs)

在 JavaScript 和 Python 文件中，正向与反向跨行选区的 Enter、Shift+Enter 按起始行计算缩进。一次撤销恢复选区和文字。用例校验保存与撤销后保存的 UTF-8 BOM、CRLF、CR、LF 字节。[对照样本](../tests/fixtures/editor-multiline-enter.json) · [原生回归](../apps/native-prototype/src/structure/newline.rs)

目录底栏在选中条目或写入期间继续显示扫描总数、耗时和错误，区分扫描不完整。完整统计可悬停查看，选中时列表高度保持一致。图片透明区域使用棋盘背景，每种主题复用纹理，绘制限制在视口和图像的交集内。像素差异计数沿用两版共享的 RGB 规则。[目录底栏](../apps/native-prototype/src/folder_view.rs) · [透明背景](../apps/native-prototype/src/image_view.rs)

Windows x64 原生常规回归通过 432 项，默认跳过 10 项。25 项专项均通过，真实 Subversion 工作副本和两项 Windows 回收站用例另行补跑通过。Tauri 前端通过 78 项，Linux x64 原生应用、测试和示例通过交叉编译检查。[原生专项](../.tmp/qa-native-parity/f-command-parity/native-targeted.log) · [原生全量](../.tmp/qa-native-parity/f-command-parity/native-full.log) · [Subversion](../.tmp/qa-native-parity/f-command-parity/native-svn.log) · [回收站](../.tmp/qa-native-parity/f-command-parity/native-recycle-host.log) · [Tauri 前端](../.tmp/qa-native-parity/f-command-parity/tauri-frontend.log) · [Linux 编译](../.tmp/qa-native-parity/f-command-parity/linux-native-check.log)

本轮 Windows x64 Release 便携程序为 49,062,912 字节。已核对架构、无窗版本和许可证输出及 SHA-256。[便携 EXE](../.tmp/qa-native-parity/f-command-parity/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [校验记录](../.tmp/qa-native-parity/f-command-parity/portable-verified.json)

NSIS 安装程序为 10,534,315 字节，实际提取的载荷与本轮便携程序 SHA-256 一致。同一载荷在临时目录和独立的当前用户注册表键通过 10 项安装回归，覆盖安装、升级、无窗启动、降级拦截、失败回滚、卸载与用户文件保留。同机启动、编辑和占用数据仍对应此前的源码快照。[安装 EXE](../.tmp/qa-native-parity/f-command-parity/windows-setup/CodeComparison-Native-0.1.0-x64-setup.exe) · [安装校验](../.tmp/qa-native-parity/f-command-parity/installer-verified.json) · [安装回归](../.tmp/qa-native-parity/native-install-6c0e0fe3edb74d9d89ad14211a00a751/result.json) · [此前同机数据](perf.md#matched-windows-release-december-1)

混合从左到右和从右到左文本的视觉光标与选择仍需对齐。CodeMirror 对 `let שלום = x;` 中 UTF-16 偏移 6 的光标，视觉左移到 7、右移到 5。GPUI Windows 字形路径按累计宽度记录字形位置，编辑器左右移动使用逻辑字符位置。后续验收须同时核对绘制、点击定位、视觉方向键与双向选区。[CodeMirror 实测](../.tmp/qa-native-parity/f-command-parity/codemirror-bidi-reference.json) · [DirectWrite 字形回调](../apps/native-prototype/vendor/gpui-pre-windows-0.3.12/src/direct_write.rs)

独立 Windows DirectWrite 探针返回相同的视觉顺序，混合范围包含 3 个选区片段。附加探针核对同一逻辑边界两侧的坐标、阿拉伯文组合字符、emoji ZWJ、折行及固定行高。Direct2D 在 96 和 144 DPI 的内存位图上绘制同一排版结果，着色字形位于对应的选区范围。应用内的绘制和编辑仍待接入，实际显示缩放另待实机验收。[基本坐标](../.tmp/qa-native-parity/f-command-parity/directwrite-bidi-reference.json) · [边界与折行](../.tmp/qa-native-parity/f-bidi-windows-geometry/result.json) · [离屏绘制](../.tmp/qa-native-parity/f-bidi-windows-geometry/raster-result.jsonl)

### 保存并关闭、整词替换与版本库确认

原生版在依次保存标签前，复核各栏的文档 ID、版本、路径和编辑快照。操作期间新出现或变化的草稿仍保留在编辑器，停在需要复核的标签。其它关闭请求无法替换正在执行的确认。未确认的版本库放弃修改和删除预览会随标签切换撤销，迟到的预览不能复现；已确认的操作继续执行并核对目标快照。[关闭回归](../apps/native-prototype/src/workbench_tests.rs) · [版本库回归](../apps/native-prototype/src/repository_view_tests.rs)

单栏整词查找和替换使用当前语法的单词边界，例如 CSS 的 `-` 和 JavaScript 的 `$`。混合文件取该轮搜索开始时主光标所在的语言，切换匹配项时沿用同一组规则。另存为导致路径变化后刷新当前单栏整词匹配。纯文本、大文件模式及全窗搜索保留各自原有规则。原生版与 CodeMirror 共用中英文、emoji、字面量和正则用例。[对照样本](../tests/fixtures/editor-search-words.json) · [原生查找回归](../apps/native-prototype/src/search_workspace.rs)

本轮 Windows x64 原生常规回归 427 项通过，默认跳过 10 项，新增的 6 项均通过。另有 2 项回收站用例在 Windows 宿主补跑通过。共享服务在 Windows 宿主通过 118 项，默认跳过 1 项。Tauri 前端 76 项、后端 7 项通过，生产前端构建通过。[原生专项](../.tmp/qa-native-parity/f-workspace-behavior-parity/native-targeted.log) · [原生全量](../.tmp/qa-native-parity/f-workspace-behavior-parity/native-full.log) · [宿主回收站](../.tmp/qa-native-parity/f-workspace-behavior-parity/native-recycle-host.log) · [共享服务](../.tmp/qa-native-parity/f-workspace-behavior-parity/service-tests-host.log) · [Tauri 前端](../.tmp/qa-native-parity/f-workspace-behavior-parity/tauri-frontend.log) · [Tauri 后端](../.tmp/qa-native-parity/f-workspace-behavior-parity/tauri-backend-current.log) · [前端构建](../.tmp/qa-native-parity/f-workspace-behavior-parity/tauri-frontend-build.log)

该轮 Windows x64 Release 便携程序为 49,059,840 字节，已验证架构、SHA-256、版本和语法许可证输出。同机性能与安装回归沿用下述已标明版本的记录。[该轮便携 EXE](../.tmp/qa-native-parity/f-workspace-behavior-parity/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携程序校验](../.tmp/qa-native-parity/f-workspace-behavior-parity/portable-verified.json)

### Windows 三方合并无障碍验证

使用上一轮带 `windows-qa` 特性的 Release 在独立的非输入 Windows 后台桌面运行。960×600、100% 缩放、启用对齐时，两侧采纳按钮的 UI Automation 边界均在各自栏间。通过 Invoke 激活后，本地侧采纳整块含插入行，远端侧采纳替换块，各可单次撤销，远端采纳可重做。保存只写结果，保留 UTF-8 BOM、CRLF 和无末尾换行，两个输入文件字节保持一致。另行验证程序正常退出及常用设置保持原样。物理指针和实际 150% 缩放另待验收。[探针](../scripts/qa/native-merge.py) · [实窗记录](../.tmp/qa-native-parity/f-workspace-behavior-parity/real-merge-uia-recheck/result.json)

### 文本回收确认与安装回归

两版的文本回收确认现在使用共享服务的一次性编号。打开确认框前记录所选目录项和实际文件的身份；确认时复核文档版本、路径、文件身份和原始字节摘要。源路径被替换成同名同字节的新文件时，原文件和替换件都保留。预览只读取路径和身份，全文摘要复核在用户确认后执行。两版都按顺序完成预览，只向当前标签展示最新匹配的结果。[共享实现](../crates/ccmp-service/src/document/trash_confirmation.rs) · [共享回归](../crates/ccmp-service/src/document/trash_confirmation_tests.rs) · [原生专项](../.tmp/qa-native-parity/f-document-trash-identity/native-targeted.log)

原生常规回归通过 421 项。10 项默认跳过，其中两项回收站用例已在 Windows 宿主终端补跑通过。真实文本文件成功回收并还原，另存副本保留草稿、Unicode 和原换行风格，旁栏原件保持完整。共享服务常规回归含宿主目录联接用例共 118 项通过。Tauri 前端 75 项、后端 7 项通过，前端生产构建和 Linux x64 全目标编译检查通过。Unix 链接替换用例通过 Linux 目标编译检查。[原生全量](../.tmp/qa-native-parity/f-document-trash-identity/native-full.log) · [宿主回收站](../.tmp/qa-native-parity/f-document-trash-identity/native-recycle-host.log) · [共享服务](../.tmp/qa-native-parity/f-document-trash-identity/service-tests.log) · [宿主联接](../.tmp/qa-native-parity/f-document-trash-identity/service-junction-host.log) · [Tauri 前端](../.tmp/qa-native-parity/f-document-trash-identity/tauri-frontend.log) · [Tauri 后端](../.tmp/qa-native-parity/f-document-trash-identity/tauri-backend.log) · [Linux 原生编译](../.tmp/qa-native-parity/f-document-trash-identity/linux-native-check.log) · [Linux 共享服务测试编译](../.tmp/qa-native-parity/f-document-trash-identity/linux-service-tests-host-check.log)

同一源码构建并校验的 Windows x64 Release 便携 EXE 为 49,005,568 字节。端到端性能数据仍对应上一候选，真实资源管理器拖放、系统中文输入法、实际 150% 缩放、受控冷启动和冷盘扫描仍待验收。[便携 EXE](../.tmp/qa-native-parity/f-document-trash-identity/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-document-trash-identity/portable-verified.json) · [此前同机数据](perf.md#matched-windows-release-december-1)

本候选的 NSIS 安装 EXE 为 10,519,650 字节，内含程序的 SHA-256 与便携版一致。使用该载荷完成独立目录和当前用户临时登记的 10 项安装回归，涵盖升级、降级拦截、失败回滚、无窗版本启动、卸载和用户文件保留。[NSIS 校验](../.tmp/qa-native-parity/f-document-trash-identity/installer-verified.json) · [安装回归](../.tmp/qa-native-parity/native-install-59d353380843458d81a3011108182628/result.json)

### 差异导航、文件确认与版本库提交

双栏差异和三方冲突导航滚动到选中的差异，各栏保留原有选区及方向。连续导航从已选差异继续，手动移动光标后从新位置继续。差异段操作仍使用明确选中的块。「转到行」继续定位光标。回归区分了三个栏位的反向 Unicode 选区、选中段操作、长插入对齐和显式行定位。[导航与选区回归](../.tmp/qa-native-parity/f-merge-file-vc-parity/native-targeted.log)

重载和移入回收站的确认框默认聚焦取消。Tab 在确认框内循环，Esc 先取消当前确认。关闭后恢复原焦点、原草稿以及已打开的查找和差异导航。版本库提交说明仅用去除首尾空白的结果检查是否为空，交给适配器时保留原输入。在真实临时 Git 库用 `commit.cleanup=verbatim` 校验提交对象里的 UTF-8 字节。[文件与提交回归](../.tmp/qa-native-parity/f-merge-file-vc-parity/native-targeted.log)

Windows x64 原生常规回归通过 419 项，9 项默认跳过。Tauri 通过前端 73 项和后端 7 项，生产前端构建通过。Linux x64 原生全目标编译检查通过。[原生全量](../.tmp/qa-native-parity/f-merge-file-vc-parity/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-merge-file-vc-parity/tauri-frontend.log) · [Tauri 后端](../.tmp/qa-native-parity/f-merge-file-vc-parity/tauri-backend.log) · [前端构建](../.tmp/qa-native-parity/f-merge-file-vc-parity/tauri-frontend-build.log) · [Linux 编译](../.tmp/qa-native-parity/f-merge-file-vc-parity/linux-native-check.log)

Release 便携 EXE 为 48,979,456 字节，NSIS 安装 EXE 为 10,514,359 字节。安装包载荷 SHA-256 与便携程序一致。当前载荷在独立目录与临时当前用户注册表键通过 10 项安装检查，覆盖安装、升级、降级拦截、回滚、无窗版本启动及卸载，保留用户文件。[便携 EXE](../.tmp/qa-native-parity/f-merge-file-vc-parity/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-merge-file-vc-parity/portable-verified.json) · [NSIS 校验](../.tmp/qa-native-parity/f-merge-file-vc-parity/installer-verified.json) · [安装登记与文件验证](../.tmp/qa-native-parity/native-install-304cee8179204f4eb46d2fe355ed32a1/result.json)

同机 Release 复测使用独立非输入 Windows 桌面，记录两版的启动、打开、编辑到画面、滚动和进程树占用。原生版打开 10 MiB 的 P95 为 216.05 ms，10 万行编辑到画面为 104.67 ms，进程树 Private Bytes 为 157.71 MiB，均优于本轮 Tauri 参考。真实资源管理器拖放、系统中文输入法、实际 150% 缩放以及受控冷启动和冷盘扫描仍待验收。[同机数据与样本](perf.md#matched-windows-release-december-1)

### 十六进制、图片适应窗口与最近比较

十六进制视图支持点击选择字节，使用 Shift+点击或 Shift+方向键跨行选取。选择范围和所在栏会高亮，可复制十六进制或 ASCII 的显示内容，文件保持只读。图片、动图和像素差异图的适应窗口行为与 Tauri 一致，小图居中按原尺寸显示，大图等比缩小，显式缩放仍可放大。[十六进制实现](../apps/native-prototype/src/hex_view.rs) · [图片实现](../apps/native-prototype/src/image_view.rs) · [专项回归](../.tmp/qa-native-parity/f-comparison-state-parity/native-targeted.log)

交互式打开进行中时，可在顶栏或首页改选最近比较。上一请求的迟到文档会被释放，最后选中的比较才会打开，当前已打开标签和编辑草稿继续保留。命令行分组和目录批量打开沿用各自的队列顺序。[会话实现](../apps/native-prototype/src/workbench.rs) · [新旧请求回归](../.tmp/qa-native-parity/f-comparison-state-parity/native-targeted.log)

Windows x64 原生常规回归通过 416 项，9 项默认跳过。Tauri 前端 73 项、后端 7 项通过。归档、版本库、配置和 CLI 合计 47 项通过，另行通过安装版 Meld 的互读测试。Git、Mercurial 和 7-Zip 用例调用了本机程序。Linux x64 原生全目标编译检查通过。[原生全量](../.tmp/qa-native-parity/f-comparison-state-parity/native-full.log) · [互操作回归](../.tmp/qa-native-parity/f-comparison-state-parity/interop-suite.log) · [Meld 互读](../.tmp/qa-native-parity/f-comparison-state-parity/meld-gio.log) · [Tauri 后端](../.tmp/qa-native-parity/f-comparison-state-parity/tauri-backend.log) · [Tauri 前端](../.tmp/qa-native-parity/f-comparison-state-parity/tauri-frontend.log) · [Linux 编译](../.tmp/qa-native-parity/f-comparison-state-parity/linux-native-check.log)

固定样本的 Windows x64 Release 共享后端复测中，1 万行和 10 万行初算 P95 分别为 1.93 ms 和 0.87 ms。10 MiB 解码、注册和初算合计 P95 为 34.69 ms，10 万行单侧编辑加重算 P95 为 3.51 ms。[样本与计时边界](perf.md#shared-text-backend-recheck)

同一源码的 Windows x64 Release 便携 EXE 为 48,968,704 字节。已核验 PE 架构、版本、语法许可证输出及 SHA-256。当前候选的实机系统交互与两版端到端耗时待验收。[便携 EXE](../.tmp/qa-native-parity/f-comparison-state-parity/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-comparison-state-parity/portable-verified.json)

该候选在独立目录和当前用户临时登记下通过 10 项 NSIS 测试，覆盖安装、升级、降级拦截、失败回滚、无窗版本启动、卸载及用户文件保留。前后载荷的 SHA-256 与相应便携 EXE 一致。[安装与卸载验证](../.tmp/qa-native-parity/native-install-7df4b4a4ced74788ad15a70e5a349509/result.json)

### 安全回收、目录确认与补丁分页

原生版和 Tauri 共用的 Windows 删除服务现在要求系统回收项。诊断在受限进程中复现了旧接口返回成功、原路径消失且回调未提供回收项。新实现向 Shell 请求回收，在删除前回调拒绝缺少回收标记的操作，并用删除后的回收项确认成功。C 盘与 F 盘受限测试核对了普通文件、目录及其子文件的身份与内容。F 盘宿主测试验证文件与目录实际进入回收站并成功还原，原生目录的键盘复制、确认回收和还原专项也通过。[修复前回调](../.tmp/qa-native-parity/f-windows-recycle-result/recycle-result.json) · [F 盘拒绝保护](../.tmp/qa-native-parity/f-windows-recycle-result/guarded-fs-f.log) · [C 盘拒绝保护](../.tmp/qa-native-parity/f-windows-recycle-result/guarded-fs-c.log) · [宿主还原](../.tmp/qa-native-parity/f-windows-recycle-result/fs-recycle-host.log) · [原生目录专项](../.tmp/qa-native-parity/f-windows-recycle-result/native-recycle-host.log)

原生目录在覆盖或删除确认期间暂停筛选、选行和扫描设置。确认和取消恢复列表焦点。关闭活动标签后返回最近使用的比较，关闭后台标签时保留当前比较。统一补丁预览按约 256 KiB 分页，可查看完整结果；翻页留在模态预览内，复制和保存仍使用完整快照。专项检查了尾页中文和 emoji、逐页重建全文、只读及键盘焦点。[新增专项](../.tmp/qa-native-parity/f-windows-recycle-result/native-targeted.log) · [原生全量](../.tmp/qa-native-parity/f-windows-recycle-result/native-full.log)

Windows x64 原生常规回归通过 412 项、9 项默认跳过，另行通过原生回收站专项。Linux x64 原生应用、测试及示例通过离线编译检查。同一源码的 Release 便携 EXE 为 48,925,184 字节，已核验 PE 架构、版本和语法许可证输出。当前候选的真实资源管理器拖放、系统中文输入法、实际 150% 缩放及端到端性能仍待验收。[原生全量](../.tmp/qa-native-parity/f-windows-recycle-result/native-full.log) · [Linux 编译](../.tmp/qa-native-parity/f-windows-recycle-result/linux-native-check.log) · [便携 EXE](../.tmp/qa-native-parity/f-windows-recycle-result/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-windows-recycle-result/portable-verified.json)

目录核心和共享服务分别通过 41 项和 115 项常规回归，包含在宿主终端补跑的 3 项目录联接用例。两项需要系统回收站的专项分别核验了文件系统服务和原生工作区。Tauri 后端重新编译并通过 7 项回归，前端通过 73 项。[目录核心](../.tmp/qa-native-parity/f-windows-recycle-result/fs-tests.log) · [共享服务](../.tmp/qa-native-parity/f-windows-recycle-result/service-tests.log) · [目录联接](../.tmp/qa-native-parity/f-windows-recycle-result/junction-fs-host.log) · [共享服务联接](../.tmp/qa-native-parity/f-windows-recycle-result/junction-service-host.log) · [Tauri 后端](../.tmp/qa-native-parity/f-windows-recycle-result/tauri-backend.log) · [Tauri 前端](../.tmp/qa-native-parity/f-windows-recycle-result/tauri-frontend.log)

### 启动路由、首页输入与版本库输出

命令行将成组的目录与归档交给目录比较。归档和普通文件成组时，按文件实际内容打开文本或十六进制视图。双输入带 `--auto-merge` 时沿用 Tauri 的文件比较路由。五组混合命令验证了归档与二进制文件、双归档、目录与归档、三方文本和带参数的双输入，修复前同一命令只打开三组。[修复前回归](../.tmp/qa-native-parity/f-launch-archive-routing/launch-before.log) · [通过记录](../.tmp/qa-native-parity/f-launch-archive-routing/native-targeted.log)

首页一次加入两个或三个输入时优先填空槽。空槽不足时按当前比较的栏位顺序替换，原比较标签仍可打开。重复路径或与保留输入类型不匹配时，保留之前的输入。版本库更新和推送的长输出默认显示开头和末尾，可按约 64 KiB 一页查看完整内容或一次性复制。测试检查了中段中文和 emoji、CRLF、所有页重建原文和新结果恢复预览。[专项回归](../.tmp/qa-native-parity/f-launch-archive-routing/native-targeted.log)

Windows x64 原生全量通过 410 项、9 项默认跳过。Tauri 前端 73 项、后端 7 项通过。Linux x64 原生应用、测试和示例通过离线编译检查。额外的回收站还原用例在受限进程中未找到 C 盘和 F 盘的已移动样本，旧候选在相同 F 盘测试下表现相同。宿主复验的自动权限审核超时，本次未确认宿主回收站行为。[原生全量](../.tmp/qa-native-parity/f-launch-archive-routing/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-launch-archive-routing/tauri-frontend.log) · [Tauri 后端](../.tmp/qa-native-parity/f-launch-archive-routing/tauri-backend.log) · [Linux 编译](../.tmp/qa-native-parity/f-launch-archive-routing/linux-native-check.log) · [F 盘回收站诊断](../.tmp/qa-native-parity/f-launch-archive-routing/native-recycle.log)

同一源码的 Windows x64 Release 便携 EXE 为 48,924,160 字节，PE 架构、版本和语法许可证输出均已核验。当前候选的资源管理器拖放、系统中文输入法、实际 150% 缩放及端到端耗时待验收。性能记录保留了此前拖放与偏好设置候选的同机 Release 对照。[便携 EXE](../.tmp/qa-native-parity/f-launch-archive-routing/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-launch-archive-routing/portable-verified.json) · [同机性能样本](perf.md#matched-windows-release-after-drop-and-preferences-changes-november-30)

### 归档手动刷新

原生版与 Tauri 的目录手动刷新会重新读取来源归档。调整筛选规则复用当前解包内容。重新解包和扫描完成后一起发布新内容和扫描版本，过期目录项无法打开新比较，已经打开的子比较仍可读取原来的内容。来源损坏、被移除或刷新被取消时，保留上次成功的结果。回归覆盖 ZIP、TAR 和普通目录混合比较、刷新期间更改筛选、旧子比较的只读状态和临时目录清理。[修复前复现](../.tmp/qa-native-parity/f-archive-refresh-probe/before.log) · [共享回归用例](../crates/ccmp-service/src/folder/archive_refresh_tests.rs) · [原生目录回归](../.tmp/qa-native-parity/f-archive-refresh/native-targeted.log)

Windows x64 原生全量通过 406 项、9 项默认跳过。目录核心通过 40 项、共享文档和目录服务通过 115 项，各有 1 项默认跳过，其中 3 项 Windows 目录联接用例在具备联接创建权限的宿主进程中重跑通过。Tauri 后端 7 项、前端 73 项通过，生产前端构建完成。[原生全量](../.tmp/qa-native-parity/f-archive-refresh/native-full.log) · [目录联接](../.tmp/qa-native-parity/f-archive-refresh/junction-fs-host.log) · [服务联接](../.tmp/qa-native-parity/f-archive-refresh/junction-service-host.log) · [Tauri 后端](../.tmp/qa-native-parity/f-archive-refresh/tauri-backend.log) · [Tauri 前端](../.tmp/qa-native-parity/f-archive-refresh/tauri-frontend.log) · [前端构建](../.tmp/qa-native-parity/f-archive-refresh/tauri-frontend-build.log)

同一源码的 Windows x64 Release 便携 EXE 为 48,889,344 字节，PE 架构、版本和语法许可证输出通过核验。Windows 实窗、系统输入法、实际缩放及两版同机端到端性能仍待验收。[便携 EXE](../.tmp/qa-native-parity/f-archive-refresh/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-archive-refresh/portable-verified.json)

### 定位与版本库键盘导航

「转到行」可和全栏、单栏查找同时打开。宽窗并排放置两个浮层，窄窗纵向排列，编辑器视口大小保持稳定。鼠标与键盘可独立操作两者。Esc 关闭当前有焦点的工具，Enter 在定位原栏跳转，其他查询仍保留。回归覆盖 540×600 和 960×600、点击另一浮层、UTF-16 列、错误输入与焦点归属。[定位与查找专项](../.tmp/qa-native-parity/f-goto-and-repository/native-text-tools.log)

版本库列表禁用根目录属性行及错误行的比较操作。Tab 跳过这些按钮，仍可聚焦已删除文件的比较。有效按钮获得焦点后可按 Enter 或空格打开比较。20 项定位、查找与版本库专项通过，Windows 原生全量通过 405 项、9 项默认跳过，Tauri 前端 73 项通过。[专项回归](../.tmp/qa-native-parity/f-goto-and-repository/native-goto-and-repository.log) · [原生全量](../.tmp/qa-native-parity/f-goto-and-repository/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-goto-and-repository/tauri-frontend-full.log)

同一源码的 Windows x64 Release 便携程序为 48,868,352 字节，已核对 PE 架构、版本和语法许可证输出。新交互通过无窗回归，Windows 实窗和实际缩放仍待验收。[便携 EXE](../.tmp/qa-native-parity/f-goto-and-repository/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-goto-and-repository/portable-verified.json)

全栏查找与各编辑栏的查找可以同时打开。全栏保留浮层，单栏查找随各自编辑栏显示在底部。F3、替换和 Esc 按当前焦点或点击的查找栏分发。换栏时，单栏查询随底层文档移动。后台刷新通过查询实例和文档版本确定接收方，只重新计算受到编辑影响的查找。全栏与单栏高亮各自保留，每栏只测量一次可见范围，命中仍按页读取。24 项专项覆盖 540×600 双栏布局、在途查询换栏、切标签、960×600 三方布局，以及结果栏替换和两源栏只读。Windows 原生全量通过 402 项、9 项默认跳过，Tauri 前端通过 73 项。[用例](../apps/native-prototype/src/search_workspace/concurrent_tests.rs) · [专项回归](../.tmp/qa-native-parity/f-concurrent-find/native-search-final.log) · [原生全量](../.tmp/qa-native-parity/f-concurrent-find/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-concurrent-find/tauri-frontend-full.log)

同一源码生成并校验了 Windows x64 Release 便携 EXE，大小 48,864,256 字节。新版查找面板的 Windows 实窗与实际缩放验收仍待执行。[便携 EXE](../.tmp/qa-native-parity/f-concurrent-find/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [构建日志](../.tmp/qa-native-parity/f-concurrent-find/portable-build.log) · [便携校验](../.tmp/qa-native-parity/f-concurrent-find/portable-verified.json)

同一源码通过 Linux x64 离线全目标编译检查，实机运行仍待验收。[Linux 编译](../.tmp/qa-native-parity/f-concurrent-find/linux-native-check.log)

全栏查找在点击编辑器后保留查询和命中，编辑器正常接收焦点。单栏已开启正则查找时，再按 Ctrl+F 遇到 `[` 等无效选区会保留当前查询、替换文字和命中。有效选区和字面查找仍可填入新查询。专项核对了另一栏中的命中、编辑器焦点和正则与字面模式。[修复前复现](../.tmp/qa-native-parity/f-find-and-repository/find-outside-before.log) · [专项回归](../.tmp/qa-native-parity/f-find-and-repository/find-and-repository-targeted.log)

版本库文件对比的栏标题显示实际路径及「空文件」或「缺失」状态。工作副本一侧以实际载入时的状态为准，比如扫描后恢复的零字节文件仍可编辑。临时 Git 仓库检查了新文件、已删除文件和恢复文件的两侧文字、只读状态及磁盘字节。Windows 原生全量通过 399 项、9 项默认跳过，Tauri 前端通过 73 项。[Git 专项](../.tmp/qa-native-parity/f-find-and-repository/find-and-repository-targeted.log) · [原生全量](../.tmp/qa-native-parity/f-find-and-repository/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-find-and-repository/tauri-frontend-full.log)

查找与版本库阶段的 Windows x64 Release 便携程序为 48,855,552 字节，PE 架构、版本和语法许可证输出均已核对。[便携 EXE](../.tmp/qa-native-parity/f-find-and-repository/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [构建日志](../.tmp/qa-native-parity/f-find-and-repository/portable-build.log) · [便携校验](../.tmp/qa-native-parity/f-find-and-repository/portable-verified.json)

原生 JSON-LD 的语法导航和扩选在新增 15 组共享样本中与 CodeMirror 一致。样本覆盖嵌套三元表达式、冒号前的逗号表达式、跨行与嵌套模板、转义符，以及缺失冒号或闭合符的草稿。导航和缩进使用同一流式分词。Windows 原生全量通过 397 项、9 项默认跳过，Tauri 前端通过 73 项。[共享样本](../tests/fixtures/editor-stream-navigation.json) · [修复前对照](../.tmp/qa-native-parity/f-jsonld-drafts/baseline-compare.log) · [原生全量](../.tmp/qa-native-parity/f-jsonld-drafts/native-full-final.log) · [Tauri 前端](../.tmp/qa-native-parity/f-jsonld-drafts/tauri-frontend-final.log)

同一源码的 Windows x64 Release 便携 EXE 为 48,855,040 字节，PE 架构、版本和语法许可证输出均已核对。此前的 NSIS 和后台实窗性能记录对应下方的拖放与目录偏好阶段。[便携 EXE](../.tmp/qa-native-parity/f-jsonld-drafts/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [便携校验](../.tmp/qa-native-parity/f-jsonld-drafts/portable-verified.json)

同一源码通过 Linux x64 离线全目标编译检查。Linux 实机运行仍待验收。[编译日志](../.tmp/qa-native-parity/f-jsonld-drafts/linux-native-check.log)

三栏行旁采纳、撤销与结果栏安全写入通过无窗回归。Windows 后台探针通过 UI Automation 复核两栏间按钮的实际边界、采纳、撤销、重做和实际落盘字节，结果见本文顶部。探针通过 `--executable` 接收带 `windows-qa` 特性的程序，通过 `--output` 指定新的测试目录。[实窗探针](../scripts/qa/native-merge.py) · [无窗回归](../.tmp/qa-native-parity/f-jsonld-drafts/native-full-final.log)

原生偏好设置中的文本正则在离开输入区或点击「完成」时应用。Enter 可在多行输入框中换行，另有按钮导入逗号分隔规则。无效表达式保留上一组生效规则并标明错误行，Esc 放弃尚未提交的草稿。Windows 原生应用全量回归通过 397 项、9 项默认跳过，Tauri 前端通过 73 项。[修复前复现](../.tmp/qa-native-parity/f-text-filter-commit/native-filter-before.log) · [偏好专项](../.tmp/qa-native-parity/f-text-filter-commit/native-filter-after.log) · [原生全量](../.tmp/qa-native-parity/f-text-filter-commit/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-text-filter-commit/tauri-frontend-full.log)

文本正则阶段生成了 Windows x64 Release 便携 EXE，大小 48,857,600 字节，PE 架构、版本和语法许可证输出均已核对。NSIS 安装与实窗性能记录对应下方的拖放与目录偏好阶段。[便携 EXE](../.tmp/qa-native-parity/f-text-filter-commit/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [构建日志](../.tmp/qa-native-parity/f-text-filter-commit/portable-build.log) · [便携校验](../.tmp/qa-native-parity/f-text-filter-commit/portable-verified.json)

工作区拖放的后台打开请求绑定来源标签和导航版本。切到其他标签后，迟到的打开结果或错误提示不再改变当前界面。回归覆盖有效输入、文件缺失、切离再切回，并核对两份草稿与标签数量。另测正常拖放、.meldcmp、分组启动和目录选项更改。[旧版复现](../.tmp/qa-native-parity/f-drop-and-preferences/native-workflow-before.log) · [专项回归](../.tmp/qa-native-parity/f-drop-and-preferences/native-workflow-after.log)

全局偏好中的目录排除规则可通过 Enter、失焦、应用按钮或「完成」提交。相同规则不会重复扫描，未提交的输入法文字不会写入配置。回归核对活动目录的扫描版本、排除结果和持久化配置。Windows 原生全量 396 项通过、9 项默认跳过，Tauri 前端 73 项通过。[原生全量](../.tmp/qa-native-parity/f-drop-and-preferences/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-drop-and-preferences/tauri-frontend-full.log)

拖放与全局目录偏好阶段生成了 Windows x64 便携 EXE 与 NSIS 安装 EXE。两者的程序载荷校验值一致，临时目录中的安装、升级、回滚与卸载共 10 项检查通过。[便携 EXE](../.tmp/qa-native-parity/f-drop-and-preferences/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [NSIS 安装 EXE](../.tmp/qa-native-parity/f-drop-and-preferences/windows-installer/CodeComparison-Native-0.1.0-x64-setup.exe) · [安装回归](../.tmp/qa-native-parity/f-drop-and-preferences/installation-verified.json)

同一源码通过 12 个 Windows 后台实窗场景，覆盖大文本与分组启动、安全保存、焦点与 DPI。首次焦点测试读到已被换帧替换的 UI Automation 节点。探针在原时限内重取该节点后，英文浅色和中文深色两组通过。主机显示缩放为 100%，144 DPI 场景使用窗口消息。同机复测的 GPUI 热启动、打开 10 MiB 文本和 10 万行编辑 P95 分别为 566.40、205.74 和 104.68 ms。[工作区](../.tmp/qa-native-parity/f-drop-and-preferences/real-background/native-background.json) · [安全保存](../.tmp/qa-native-parity/f-drop-and-preferences/real-save/result.json) · [焦点](../.tmp/qa-native-parity/f-drop-and-preferences/real-focus-retry/result.json) · [DPI](../.tmp/qa-native-parity/f-drop-and-preferences/real-dpi/result.json) · [性能数据](perf.md#matched-windows-release-after-drop-and-preferences-changes-november-30)

目录比较的排除规则在按 Enter、离开输入框或关闭扫描设置时应用。切换忽略大小写、忽略链接和浅比较会自动重扫。相同设置不会重复扫描，手动刷新仍会重新读取目录。扫描期间继续调整时，后端保留最后一组选项。无窗回归在修复前复现了失焦后扫描版本不变，修复后核对筛选结果、扫描次数、规则发布和取消后续扫。[修复前](../.tmp/qa-native-parity/f-folder-option-intake/native-blur-before.log) · [目录与编辑器专项](../.tmp/qa-native-parity/f-folder-option-intake/native-workflow-first-pass.log)

双栏的差异段复制与三方合并的「采用本地／远端」优先作用于导航中选中的差异段。未选中时，使用光标所在的差异段，再回退到第一处差异。执行前核对目标、版本、只读和输入法状态。用例实际点击工具栏按钮，并验证只修改指定段和单次撤销。只读栏另存后恢复输入的行为在普通视图和精确对齐视图均通过回归，写入副本保留 CRLF，源文件字节保持一致。[原生全量](../.tmp/qa-native-parity/f-folder-option-intake/native-full.log)

Windows 原生全量 394 项通过、9 项默认跳过，Tauri 前端 73 项通过。重新运行的命令行与配置用例共 26 项通过。另用本机 Meld 自带的 GIO 库检查了含中文、标点和末尾点文件名的 .meldcmp 路径往返。[命令行与配置](../.tmp/qa-native-parity/f-folder-option-intake/config-cli-tests.log) · [Meld GIO](../.tmp/qa-native-parity/f-folder-option-intake/meld-gio.log) · [Tauri 前端](../.tmp/qa-native-parity/f-folder-option-intake/tauri-frontend-full.log)

目录设置与工具栏阶段的 Windows x64 Release 便携 EXE 为 48,827,392 字节，NSIS 安装 EXE 为 10,487,235 字节。两者的程序载荷校验值一致，临时目录与独立 HKCU 登记的 10 项安装、升级、回滚和卸载检查通过。[便携 EXE](../.tmp/qa-native-parity/f-folder-option-intake/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [NSIS 安装 EXE](../.tmp/qa-native-parity/f-folder-option-intake/windows-installer/CodeComparison-Native-0.1.0-x64-setup.exe) · [校验记录](../.tmp/qa-native-parity/f-folder-option-intake/portable-verified.json) · [安装回归](../.tmp/qa-native-parity/f-folder-option-intake/installation-verified.json)

最新原生源码通过 Linux x64 离线全目标编译检查。另在真实 Windows 回收站运行目录专项，核对确认对象、复制和删除后的扫描版本、回收站还原及相邻文件的字节。[Linux 编译](../.tmp/qa-native-parity/f-folder-option-intake/linux-native-check.log) · [Windows 回收站](../.tmp/qa-native-parity/f-folder-option-intake/folder-recycle.log)

JSON-LD 的语法光标移动、扩选和词元选择已接入流式索引。导航与缩进共用分词器，缓存能在跨行注释编辑后恢复。该阶段两版共用 12 组导航样本，并各自验证 4 组长行边界，覆盖嵌套、关键词、Unicode、注释、续行字符串和常见缺值草稿。普通 JSON 的对象导航同时通过回归。Windows 原生全量 390 项通过、9 项默认跳过，Tauri 前端 73 项通过。[导航样本](../tests/fixtures/editor-stream-navigation.json) · [修复前复现](../.tmp/qa-native-parity/f-jsonld-navigation/native-navigation-before.log) · [原生全量](../.tmp/qa-native-parity/f-jsonld-navigation/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-jsonld-navigation/tauri-frontend-full.log)

JSON-LD 导航阶段的 Windows x64 Release 便携 EXE 为 48,825,344 字节，NSIS 安装 EXE 为 10,484,528 字节。两份程序的载荷校验值一致，版本与许可输出通过检查。以首页修复版为升级起点，临时目录与独立 HKCU 登记的 10 项安装、升级、回滚和卸载检查全部通过。[便携 EXE](../.tmp/qa-native-parity/f-jsonld-navigation/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [NSIS 安装 EXE](../.tmp/qa-native-parity/f-jsonld-navigation/windows-installer/CodeComparison-Native-0.1.0-x64-setup.exe) · [便携校验](../.tmp/qa-native-parity/f-jsonld-navigation/portable-verified.json) · [安装回归](../.tmp/qa-native-parity/f-jsonld-navigation/installation-verified.json)

同一份原生源码在 Windows 宿主使用 Zig 完成 Linux x64 的锁定离线全目标编译检查，覆盖应用、测试和例程。Linux 实机运行仍待验收。[Linux 编译检查](../.tmp/qa-native-parity/f-jsonld-navigation/linux-native-check.log)

首页只有一个已选输入时，可以把不同类型的输入拖到同一个槽位，直接替换并按新类型选择后续输入。其他已选槽位参与类型校验，发生冲突时保留当前选择。16 项首页专项覆盖了中间槽位从文件换为目录、其他槽位拒绝混用以及按槽位顺序自动比较。Windows 原生全量通过 388 项，0 项失败，9 项默认跳过。[首页专项](../.tmp/qa-native-parity/f-home-slot-type/home-tests.log) · [原生全量](../.tmp/qa-native-parity/f-home-slot-type/native-full.log)

首页修复阶段的 Windows x64 Release 便携 EXE 为 48,798,208 字节，NSIS 安装 EXE 为 10,479,596 字节。两者的程序载荷校验值相同，10 项临时目录安装、升级、回滚和卸载检查通过。[便携 EXE](../.tmp/qa-native-parity/f-home-slot-type/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [NSIS 安装 EXE](../.tmp/qa-native-parity/f-home-slot-type/windows-installer/CodeComparison-Native-0.1.0-x64-setup.exe) · [构建日志](../.tmp/qa-native-parity/f-home-slot-type/portable-build.log) · [便携校验](../.tmp/qa-native-parity/f-home-slot-type/portable-verified.json) · [安装回归](../.tmp/qa-native-parity/f-home-slot-type/installation-verified.json)

原生版的 JSON-LD 换行和重缩进按容器开头的位置计算。数组或对象的开头与内容同处一行时，后续内容对齐到开头之后一列，闭合符对齐到开头。回车、下方插入空白行和选区重缩进使用共用规则，覆盖嵌套容器、Tab、中文、emoji、注释与撤销。对照样本同时核对普通 JSON。回归在修复前复现失败，修复后通过。Windows 原生全量 387 项通过、9 项默认跳过，Tauri 前端 72 项通过。[对照样本](../tests/fixtures/editor-stream-indent.json) · [修复前](../.tmp/qa-native-parity/f-jsonld-indent/native-regression-before.log) · [原生全量](../.tmp/qa-native-parity/f-jsonld-indent/native-full.log) · [Tauri 前端](../.tmp/qa-native-parity/f-jsonld-indent/tauri-frontend-full.log)

包含 JSON-LD 修复的 Windows x64 Release 便携 EXE 为 48,797,696 字节。PE 架构、版本输出、语法许可输出和 SHA-256 校验通过。[便携 EXE](../.tmp/qa-native-parity/f-jsonld-indent/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [构建日志](../.tmp/qa-native-parity/f-jsonld-indent/portable-build.log) · [校验记录](../.tmp/qa-native-parity/f-jsonld-indent/portable-verified.json)

同一构建的 NSIS 安装 EXE 为 10,478,539 字节。解出的载荷与便携 EXE 校验值一致，临时目录与独立 HKCU 登记的 10 项安装检查通过。升级、失败回滚、卸载与快捷方式均在本机验证，用户样本字节保持一致。[NSIS 安装 EXE](../.tmp/qa-native-parity/f-jsonld-indent/windows-installer/CodeComparison-Native-0.1.0-x64-setup.exe) · [校验记录](../.tmp/qa-native-parity/f-jsonld-indent/package-verified.json) · [安装回归](../.tmp/qa-native-parity/f-jsonld-indent/installation-verified.json)

七类主要入口均已接入。原生源码已覆盖当前 Tauri 语言注册表中的文件扩展名和特殊文件名规则，回归清单含 236 个样本。11 月 25 日映射到 F 盘的 USB 设备上，每侧 1 万和 10 万文件的首次全内容扫描分别耗时 42.37 秒和 306.19 秒。11 月 26 日确认 F 盘为 NVMe，在该盘新建的同等规模样本首次扫描分别耗时 389 ms 和 2.919 秒。创建样本后保留了 Windows 缓存，受控冷盘扫描仍待验收。[文件名样本](../tests/fixtures/editor-language-defaults.json) · [历史 USB 目录计时](perf.md#first-use-directory-scans-on-the-f-usb-volume-november-25) · [11 月 26 日 F 盘 NVMe 计时](perf.md#batched-windows-directory-enumeration-november-26)

专门验证输入法结束消息修复的 GPUI 便携 EXE 为 48,804,352 字节。使用锁定依赖和 Windows x64 Release 的 `opt-level=3`。应用的 64 个代码生成单元先输出 LLVM 中间文件，再由同一 Rust 工具链的 LLD 单线程执行 ThinLTO 和链接。两阶段分别耗时 63.8 秒和 253.4 秒，完整构建用时 5 分 22 秒。程序通过 PE 架构、无窗版本输出、语法许可输出和 SHA-256 检查。编译依赖记录包含输入法结束消息模块，导入表包含对应的三个 Win32 接口序号。[GPUI 便携 EXE](../.tmp/qa-native-parity/f-ime-release-split/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe) · [构建日志](../.tmp/qa-native-parity/f-ime-release-split/portable-build.log) · [版本和 SHA-256](../.tmp/qa-native-parity/f-ime-release-split/portable-verified.json) · [导入表核对](../.tmp/qa-native-parity/f-ime-release-split/ime-imports.json) · [Rust LTO 链接方式](https://doc.rust-lang.org/rustc/linker-plugin-lto.html)

11 月 28 日生成的 Tauri Windows x64 参考 Release 为 17,458,176 字节，使用默认 Release 配置和 `tauri/custom-protocol`。验收记录同时列出当时的 GPUI 候选，两份程序均核对了 PE 架构、版本、大小和 SHA-256。[Tauri 参考 EXE](../.tmp/qa-native-parity/f-current-paired-release/CodeComparison-Tauri-0.1.0-x64.exe) · [Release 构建](../.tmp/qa-native-parity/f-current-paired-release/tauri-release.log) · [构建输入和校验值](../.tmp/qa-native-parity/f-current-paired-release/release-inputs.json)

输入法结束消息修复后的当前源码用缓存依赖和分段链接重编了 Windows x64 测试程序。输入法专项通过。默认原生回归以三个测试线程通过 387 项，0 项失败，9 项默认忽略，用时 179.98 秒。另行运行的真实回收站用例通过，检查了键盘复制、确认对象、刷新状态、还原和相邻文件内容。[当前全量回归](../.tmp/qa-native-parity/f-ime-release-split/native-full.log) · [输入法专项](../.tmp/qa-native-parity/f-ime-release-split/ime-focused.log) · [当前真实回收站流程](../.tmp/qa-native-parity/f-ime-release-split/native-recycle.log)

先前的 Windows x64 快照通过 742 项自动回归，涵盖原生应用 383 项、独立对齐 5 项、共享 Rust 275 项、Tauri 后端 7 项和前端 72 项。13 项默认忽略，其中另外运行的 3 项真实 Subversion 回归与 1 项 Meld GIO 往返通过，常规归档回归使用本机 7-Zip。[独立对齐](../.tmp/qa-native-parity/f-rope-edit-span/alignment.log) · [共享 Rust](../.tmp/qa-native-parity/f-rope-edit-span/workspace-core.log) · [目录联接](../.tmp/qa-native-parity/f-rope-edit-span/junction.log) · [服务联接用例](../.tmp/qa-native-parity/f-rope-edit-span/service-junctions.log) · [Tauri 后端](../.tmp/qa-native-parity/f-rope-edit-span/tauri-backend.log) · [Tauri 前端](../.tmp/qa-native-parity/f-rope-edit-span/frontend.log)

输入法候选的 NSIS 安装 EXE 为 10,480,621 字节，低于 20 MiB 门槛。用本机 7-Zip 提取的程序与便携 EXE 的 SHA-256 一致。该候选在 Windows 临时安装目录和独立 HKCU 项通过 10 项检查，覆盖应用登记、开始菜单快捷方式、升级、降级拦截、失败回滚、无窗版本启动和卸载。用户文件样本保持完好，临时登记已清理。[NSIS 安装 EXE](../.tmp/qa-native-parity/f-ime-release-split/bundle/CodeComparison-Native-0.1.0-x64-setup.exe) · [安装测试结果](../.tmp/qa-native-parity/f-ime-release-split/installation-verified.json) · [安装包校验值](../.tmp/qa-native-parity/f-ime-release-split/package-verified.json)

同一源码和优化方式构建的 QA Release 在 Windows 非输入桌面通过 12 个实窗场景。包括 10 万行的精确对齐和映射滚动、10 MiB 打开、分组命令转交、冲突与编码保存、英文浅色与中文深色的键盘焦点，以及 96 DPI 和两组 144 DPI 消息场景。DPI 用例验证了消息处理、差异箭头和草稿保留，实际显示器 150% 仍待验收。[QA 构建](../.tmp/qa-native-parity/f-ime-release-split/qa-build.log) · [工作区运行](../.tmp/qa-native-parity/f-ime-release-split/real-background/native-background.json) · [保存](../.tmp/qa-native-parity/f-ime-release-split/real-save/result.json) · [焦点](../.tmp/qa-native-parity/f-ime-release-split/real-focus/result.json) · [DPI](../.tmp/qa-native-parity/f-ime-release-split/real-dpi/result.json)

同机性能复测记录了每版 20 次热启动与打开、40 次编辑和 140 次滚动。新版 GPUI 热启动 P95 为 512.32 ms，打开 10 MiB 为 174.92 ms，10 万行单侧编辑到差异更新为 110.68 ms。10 万行双栏主进程 RSS 的实测最大值为 130.24 MiB。受控系统冷启动和冷盘扫描仍待验收。[新版同机性能记录](perf.md#matched-windows-release-retry-after-the-ime-fix-november-29)

正则过滤改动时，10 万行无过滤双栏用两版原生测试程序交叉运行。每版每种模式采集 160 次编辑和 560 次滚动。映射滚动下，编辑至测试绘制的 P95 从 26.36 ms 到 25.27 ms，精确对齐下从 28.75 ms 到 26.97 ms。同步滚动处理 P95 分别从 0.0057 ms 到 0.0040 ms、从 0.0073 ms 到 0.0059 ms。80 ms 防抖由测试时钟推进，计时范围止于无窗绘制。[十万行汇总与 SHA-256](../.tmp/qa-native-parity/f-filtered-diff-cache/native-ab-summary.json) · [正序逐次样本](../.tmp/qa-native-parity/f-filtered-diff-cache/native-ab-forward/) · [逆序逐次样本](../.tmp/qa-native-parity/f-filtered-diff-cache/native-ab-reverse/)

| Tauri 使用入口 | GPUI 候选已覆盖的操作 | 验证方式 |
| --- | --- | --- |
| 首页与多标签 | 三个可选或可拖入的位置，两项或三项自动打开。首张图片启用图片筛选，两张图片自动比较。支持最近记录、分组启动参数和 `.meldcmp`。切换标签保留草稿、光标和撤销历史，关闭时逐项确认未保存草稿 | 工作区无窗事件、临时文件、真实第二进程 |
| 双栏文本 | 分栏解码、忽略或严格比较换行、保存原编码和 BOM、搜索替换、差异导航、对齐、双向箭头、整份复制、折行选择、选中文字拖放和三击选行。旧差异或只读目标会拦截写入 | 文档服务、编辑器和独立对齐回归 |
| 三方合并 | 本地、结果、远端三栏，冲突定位、采用一侧、自动合并、撤销、保存结果及冲突恢复 | 临时文件读写和工作区事件 |
| 十六进制 | 二进制识别、逐字节差异、偏移定位、差异导航和分页。切回文本可恢复原草稿 | 格式切换、窄窗布局和键盘事件 |
| 目录与归档 | 树形和平铺、分页、状态筛选、同名异类、标记比较、复制与删除确认、从子标签返回。归档子标签持有解包目录 | 实际目录扫描和临时文件操作，归档服务及工作区回归 |
| 图片 | 双栏、适应、独立或同步缩放、拖动、首帧像素差异及长动图播放。放大后拖过分栏边界仍平移起始图 | 实际 GIF、APNG、WebP 解码，无窗指针和动画帧请求 |
| 版本库 | 状态筛选、按路径比较、暂存与撤销、提交、更新、推送及冲突处理。支持的动作依版本控制工具而定 | 六种适配器的命令和解析用例，另有本机 Git、Mercurial 和 Subversion 仓库用例 |

### 后台桌面验证

完整 GPUI 工作区通过独立设置和单实例通道在实际 Windows 的非输入桌面运行。直接启动和第二进程转交均打开了与 Tauri 字节相同的 10 万行双栏，两次各核对到 1,030 处替换。启动后转交 10 MiB 与空文件的用例验证了真实对齐行布局和 65,536 行删除。三项用例均检查编辑器文本、当前差异与实测布局、临时最近记录、输入文件和常规设置校验值，并确认采样进程退出。[原生后台数据](perf.md#full-gpui-workbench-on-the-background-desktop) · [复跑命令](../apps/native-prototype/README.md#windows-后台工作区回归)

分组启动用例复用同一个实际 Windows 窗口。第二个进程从含中文和 emoji 的工作目录转交相对路径，依次打开 `.meldcmp` 三侧目录、十六进制、ZIP 归档、图片、实际 Git 工作树、三方合并和带栏名的双栏文本。隔离配置记录了全部入口，继续完成最后双栏的差异绘制。合并仅写入指定输出，保留 UTF-8 BOM 和 CRLF，字节与预期冲突文本一致。应用正常退出，16 份输入及常规用户设置的 SHA-256 均未变化。[4 项后台用例结果](../.tmp/qa-native-parity/f-workflow-background/verified-exit/native-background.json)

本轮默认原生测试重新编译后运行，383 项通过，0 项失败，8 项默认忽略。另执行了映射和对齐的 10 万行无窗滚动与编辑诊断，测试时钟推进防抖。QA 程序在建立单实例连接前拒绝了无效的测试设置目录。[默认原生回归](../.tmp/qa-native-parity/f-native-background/after.log) · [无窗布局诊断](../.tmp/qa-native-parity/f-native-background/headless-layout-control.log) · [设置隔离检查](../.tmp/qa-native-parity/f-native-background/qa-guard.json)

11 月 29 日的 Tauri 和 GPUI QA Release 已完成同机启动、打开和占用对照。两轮各为每版采集 10 组样本，共验证 80 次会话正常退出。GPUI 复用配置启动 P95 为 721.34 ms，已启动时打开 10 MiB 为 236.56 ms，10 万行双栏的主进程 RSS 最大为 147.64 MiB。进程树 Private Bytes P95 为 157.26 MiB，Tauri 为 335.21 MiB。受控系统冷启动仍待验收。[同机数据与口径](perf.md#matched-windows-release-startup-open-and-memory-november-29)

同机编辑与滚动对照使用新一轮同源 Release，每版采集 40 次编辑和 140 次滚动。编辑到对应版本的差异可见 P95 为 GPUI 109.41 ms、Tauri 160.90 ms；同步滚动处理 P95 为 GPUI 0.0099 ms、Tauri 0.20 ms。每次编辑都核对两侧版本和实际显示的差异，每次滚动都核对两栏位置。这轮使用未折行等高替换行。4 个会话均回收，样本及日常配置校验值一致。Tauri 前端生产构建与 72 项测试通过。[同机数据与口径](perf.md#matched-windows-release-edit-and-scroll-timing-november-29) · [前端测试](../.tmp/qa-native-parity/f-paired-interactions/frontend-tests.log)

这批 QA 程序的启动回归首次出现 1 次 Tauri 在比较界面就绪前退出（`0xe0000008`）。用相同程序和新临时配置重跑两轮，8 次会话全部通过并正常退出。退出原因尚未定位。[首次记录](../.tmp/qa-native-parity/f-paired-interactions/startup-regression/samples.jsonl) · [重跑记录](../.tmp/qa-native-parity/f-paired-interactions/startup-regression-retry/summary.json)

### Windows 回收站确认的实际路径

实测 Windows Shell 会将普通路径中的 `entry.` 和 `entry ` 解析成同目录中的 `entry`。回收站库会先将 `\\?\` 路径转成普通路径。两版的共享回收站入口现在先检查前缀转换是否保留每个路径组件。遇到歧义时返回错误并保留两份文件。这套规则也供 `.meldcmp` 导出使用。尾点、尾空格及其所在目录的文本比较和保存可继续使用保留原名的路径。[Windows 路径规则](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file) · [Shell 实测](../.tmp/qa-native-parity/f-shell-recycle/shell-parser-verified.json) · [共享回收站入口](../crates/ccmp-fs/src/lib.rs)

Windows 后台桌面回归从目录会话预览 `entry.`，确认后核对普通文件和带尾点文件的原始字节、单次扫描刷新和旧确认失效。文本回归核对删除失败后仍保留草稿、编辑版本和原始文件。四个 Rust 套件共 191 项回归通过。另用系统回收站移动并还原普通的中文及 emoji 文件和目录，核对恢复内容及相邻文件。[目录、共享服务与系统测试](../.tmp/qa-native-parity/f-shell-recycle/windows-system-yoilj046/results.json) · [文本草稿回归](../.tmp/qa-native-parity/f-shell-recycle/shared-48hmi46v/trash-protects-draft.log) · [`.meldcmp` 回归](../.tmp/qa-native-parity/f-shell-recycle/shared-acigre1r/ccmp-config-tests.log)

### Windows 文件与目录选择器

首页的文件、目录、图片和版本库入口，以及文本栏的打开命令，统一使用所属窗口启动 Windows 系统选择器。应用提示显示在标题栏，确认按钮使用系统的「打开」或「选择文件夹」。单槽位使用单选，批量入口使用多选。图片模式继续使用共享解码服务的扩展名筛选。[文件选择实现](../apps/native-prototype/src/path_picker.rs) · [首页入口](../apps/native-prototype/src/home.rs)

非输入 Windows 桌面的 GPUI 测试宿主直接调用同一选择器模块。五种选择模式分别通过中英文标题、所属窗口、取消返回和进程正常退出检查，共 10 项。文件单选、两文件多选、目录单选和图片筛选另行核对了实际返回值。含中文和 emoji 的路径完整返回，样本文件字节一致。[标题与取消](../.tmp/qa-native-parity/f-owned-windows-picker/run-1dcc4694b18d45ba9141db2a21bdc61d/result.json) · [单选、文件多选与图片](../.tmp/qa-native-parity/f-owned-windows-picker/run-dc905dfe1a6444aaa76c4673fb08794d/result.json)

目录多选现已验证。后台测试改为在 Windows 选择器的列表项中按实际的显示名称定位临时目录，修正了先前的定位超时。未经改动的选择器在中英文标题下分别完成两目录和三目录选择，共 4 项。随后将返回的原始路径转交原生 QA 工作区，4 项均建立目录比较，最近记录的路径和顺序与所选结果一致。测试进程正常退出，输入及日常设置文件的校验值一致。另复跑了 15 项首页回归，包括首项放在中间、自动开启三侧比较、扫描期间追加第三项和切标签拦截过期结果。[实际多选](../.tmp/qa-native-parity/f-owned-windows-picker/known-folder-e2942feb807d4d37873785e4163c6ab1/result.json) · [实际工作区打开](../.tmp/qa-native-parity/f-owned-windows-picker/reopen-picked-1d780bdfea5d443cb478c742697e40a8/result.json) · [首页回归](../.tmp/qa-native-parity/f-owned-windows-picker/home-regression.log)

### 短文件多光标换行

同一次 Enter 中，256 字节以内文档的各光标共用 64 次分析检查。界面线程被系统暂停后恢复时，短 Python 块仍按各自的层级缩进。较长文档继续使用 3 ms 时间预算，大文件保留原有快速回退。新回归强制让时间预算到期，核对两处块开头、中文和 emoji 注释的语法判断，并验证各光标共用的检查额度会耗尽。[换行实现和回归](../apps/native-prototype/src/structure/newline.rs)

当前 Tauri 锁定的 CodeMirror 命令在两处块开头插入两格和四格缩进。GPUI 对照用例核对相同的文本及撤销行为。16 项换行专项通过，曾偶发失败的用例在 Release 编译期间连续 8 次通过。[CodeMirror 输出](../.tmp/qa-native-parity/f-python-enter-budget/tauri-codemirror-python.json) · [专项回归](../.tmp/qa-native-parity/f-python-enter-budget/newline-targeted.log) · [编译期间重复验证](../.tmp/qa-native-parity/f-python-enter-budget/python-during-release.log)

### 目录复制与删除的键盘确认

原生确认框和 Tauri 一样默认聚焦「取消」。Tab 和 Shift+Tab 在两个按钮之间循环，Enter 激活所聚焦的按钮，Esc 取消。确认或取消后焦点回到目录列表。切离标签会清除确认，晚到的预览无法抢回焦点。覆盖和回收站操作使用危险按钮样式，确认框继续显示该次操作的实际路径。[原生确认框](../apps/native-prototype/src/folder_view.rs) · [Tauri 确认框](../apps/desktop/src/FolderView.tsx)

13 项目录回归通过。另在 Windows 后台桌面执行真实复制和回收站操作。通过键盘覆盖右侧中文和 emoji 文件后，两侧状态均为相同；回收右侧后，状态更新为左侧新增、右侧缺失。用例核对覆盖的 UTF-8 BOM 和 CRLF、单次刷新、旧确认失效及原路径还原后的文件字节。[目录回归](../.tmp/qa-native-parity/f-folder-confirmation-focus/folder-tests-verified.log) · [实际回收与还原](../.tmp/qa-native-parity/f-folder-confirmation-focus/recycle-xnfgm1w7/result.json)

### Windows 输入法取消组字

Windows 输入法后端可能以空替换通知取消组字。原生工作区在组合期间保留被替换的原文快照和选区。取消时在同一编辑事务内恢复原文及选区方向。有明确文本的输入法提交仍进入文档和撤销历史。普通编辑和精确对齐视图共用每个编辑栏的组合状态。[Windows 输入法消息](https://learn.microsoft.com/en-us/windows/win32/intl/wm-ime-composition) · [原生输入适配](../apps/native-prototype/src/projected_input.rs)

修复前无窗用例复现了取消后丢失中文和 emoji。修复后的测试在两种视图中分帧更新组字，核对空替换和空标记取消、延迟到达的空替换、文档版本、反向选区、一次撤销及原文件的 BOM 和混合换行。11 项输入与编辑专项通过。[修复前复现](../.tmp/qa-native-parity/f-ime-cancel-selection/before.log) · [输入专项](../.tmp/qa-native-parity/f-ime-cancel-selection/ime-targeted.log)

同一 Windows 主机上的微软拼音对照确认，提交时会发送结果文本，取消时可能只发送 `WM_IME_ENDCOMPOSITION`。在独立 GPUI 编辑器中，原后端提交正常，收到单独的结束消息后仍保留预编辑文字和标记。测试用进程内的输入法 API 触发消息，候选词键盘操作仍待验收。[标准控件消息记录](../.tmp/qa-native-parity/f-windows-ime/ime-probe.json) · [GPUI 修复前](../.tmp/qa-native-parity/f-windows-ime/gpui-f14a9813/result.json) · [Windows 组字结束消息](https://learn.microsoft.com/en-us/windows/win32/intl/wm-ime-endcomposition)

应用输入适配层现在监听结束消息，并在 GPUI 窗口上下文中清理仍处于预编辑的原栏。已提交或已清除的组字会使排队的结束事件失效。独立实窗用同一输入适配层核对提交和取消，两组均通过。取消恢复了中文、相邻 emoji 和反向选区。完整原生应用通过 Windows x64 Release 编译检查。[应用侧消息处理](../apps/native-prototype/src/projected_input/windows_ime_end.rs) · [修复后实窗结果](../.tmp/qa-native-parity/f-windows-ime/gpui-fixed-30a0c47c/result.json) · [编译检查](../.tmp/qa-native-parity/f-windows-ime/native-check.log)

原生回归用例增加了有无行对齐时只收到结束消息的路径，检查文档版本、撤销与原文件字节。最初全量测试重编和测试目标的编译检查在 Windows 绑定库阶段遇到主机内存分配失败。[回归用例](../apps/native-prototype/src/aligned_view.rs#L3017) · [首次重编日志](../.tmp/qa-native-parity/f-windows-ime/native-test-build.log)

在 Windows 非输入桌面上，用双编辑器测试窗口接入生产的输入适配、UTF-8 增量和共享保存服务，四组微软拼音用例全部通过。反向选区取消、空光标取消、取消后立即切换右栏三组均保留既有草稿，文档版本停在 2。组字提交只新增一个版本。随后撤销、重做和保存均成功，逐字节保留 UTF-8 BOM、CRLF／CR／LF 和无末尾换行，右栏内容和文件校验一致。四个测试进程正常退出。[实窗四组结果](../.tmp/qa-native-parity/f-ime-workbench/run-8adf2dbe/result.json) · [双编辑器用例](../.tmp/qa-native-parity/f-ime-workbench/ime-draft-probe.rs)

重用缓存依赖后共享库成功重编。应用测试目标和正式 Release 首轮分别在编译和 LLVM 代码生成阶段遇到内存分配失败。后续分开执行代码生成和链接，完成了当前便携版、NSIS 安装版、输入法专项和默认原生回归。[首次应用测试重编](../.tmp/qa-native-parity/f-ime-workbench/direct-native-tests-build.log) · [首次 Release 构建](../.tmp/qa-native-parity/f-ime-workbench/portable-build.log) · [通过的分段构建](../.tmp/qa-native-parity/f-ime-release-split/portable-build.log) · [修复后原生回归](../.tmp/qa-native-parity/f-ime-release-split/native-full.log)

### 大文本组字提交和重载

原生版现在按 Rope 分块识别整份编辑快照中的变更范围，且只为实际写入的文本分配字符串。重载复用相同的范围计算。新增回归逐项对照字符遍历结果，覆盖中文、emoji、共享部分 UTF-8 字节的字符、BOM、混合换行、插入、删除和重分块。4 项适配层测试通过。[编辑差量实现](../apps/native-prototype/src/delta.rs) · [专项回归](../.tmp/qa-native-parity/f-rope-edit-span/after.log)

Windows x64 Release 在 10 MiB 样本上提取输入法中段改动的 P95 从 93.08 ms 降到 0.79 ms，重载时定位中段改动的 P95 从 61.60 ms 降到 3.06 ms。每种操作每版计时 80 次，范围从已有快照开始，到计算出具体改动为止。[性能口径和逐次数据](perf.md#comparing-chunked-editor-snapshots-november-28)

### 首页自动识别图片

自动模式可从任意槽位选入第一张图片，后续 Windows 选择器使用图片扩展名筛选。第二张图片就绪后自动打开图片对比。普通文件或多余图片在首页提示，保留已选输入。目录和归档可以成组比较，十六进制入口可同时选择图片和其他文件。[槽位与类型校验](../apps/native-prototype/src/home.rs) · [Windows 图片选择器](../apps/native-prototype/src/path_picker.rs)

15 项首页无窗回归通过。用例从中间槽位加入真实 PNG，验证拖入普通文件时保留选项、三张图片整批拒绝、错误修正后打开图片对比，并核对显式十六进制模式的独立选择行为。系统选择器的实际筛选显示仍待实窗验收。[修复前复现](../.tmp/qa-native-parity/f-auto-image-composer/before.log) · [首页专项](../.tmp/qa-native-parity/f-auto-image-composer/home-tests.log)

### 短 Markdown 文档粘贴链接

并行编译时，Windows 无窗回归曾出现将选中文字替换为网址的结果。编辑缓冲区在 1 KiB 以内时，粘贴现在按语法解析和节点遍历的检查次数限制工作量。较大的编辑缓冲区以 5 ms 为解析预算，超时后执行普通粘贴。[修复前全量回归](../.tmp/qa-native-parity/f-current-windows/native-full.log) · [粘贴实现](../apps/native-prototype/src/structure/markdown/paste.rs)

测试给 95 个共享 Markdown 样本传入已到期的时限，逐项对照 Tauri 的链接文本和选区。5 项专项通过，覆盖平台粘贴、菜单与按键、混合换行的撤销历史及较长文档的超时回退。[共享样本](../tests/fixtures/editor-markdown-paste.json) · [粘贴专项](../.tmp/qa-native-parity/f-markdown-paste-budget/after.log)

### Mercurial 状态与 Subversion 操作路由

共享适配器现在只请求 Mercurial 的变更和忽略项。干净文件从查询结果中省略，仓库中的中文和前导空格路径按原样用于筛选和打开。状态模板将 Mercurial 的本地编码转换为 UTF-8，并用 NUL 分隔条目。Tauri 的 `vc_action` 接受 Subversion 冲突行发出的 `resolve`，交给 GPUI 已使用的共享操作实现。[Mercurial 修复前复现](../.tmp/qa-native-parity/f-vc-status-actions/hg-before.log) · [Tauri 修复前复现](../.tmp/qa-native-parity/f-vc-status-actions/tauri-before.log)

Windows x64 重新构建后，10 项版本控制适配器测试、7 项 Tauri 后端测试和 9 项 GPUI 版本库测试通过。2 项共享服务工作副本用例和 1 项 GPUI 冲突处理用例使用本机 Subversion 通过。[版本库与 Tauri 后端](../.tmp/qa-native-parity/f-vc-status-actions/vc-and-tauri-backend.log) · [Subversion 工作副本](../.tmp/qa-native-parity/f-vc-status-actions/svn-live.log) · [GPUI 版本库](../.tmp/qa-native-parity/f-vc-status-actions/native-repository.log) · [GPUI Subversion](../.tmp/qa-native-parity/f-vc-status-actions/native-svn.log)

### 鼠标选择折行边界

在对齐模式下，单击折行行尾时光标停在该行。拖选经过同一文本偏移的下一行行首时，选区范围相同，光标切换到指针所在的行。反向 Shift 点击保留选区锚点。右键在选区外点中行尾时，菜单使用该行的光标位置。

实现复用 GPUI 公开的行尾移动与扩选动作，将折行位置交给原生编辑器记录。无窗用例在 640×600 的中文和 emoji 样本中检查两行共用的文本偏移、绘制坐标、下一次 End、拖选释放和右键菜单关闭后的光标。用例逐字节核对原文件。[修复前复现](../.tmp/qa-native-parity/f-wrap-pointer/before.log) · [28 项专项](../.tmp/qa-native-parity/f-wrap-pointer/after.log)

### 折行边界的光标位置

折行前一行的末尾和后一行的开头共用一个文本偏移。差异行对齐使用原生编辑器测得的光标行来绘制光标、返回文本输入位置和跟随滚动。按 End 或 Shift+End 时，光标留在当前显示行末。再按 End 跳到这一逻辑行的末尾。

Windows 无窗回归在 640×600 的对齐双栏中打开带中文和 emoji 的样本。修复前，End 后输入接口返回的位置比实际光标低一行。专项验证了实际绘制的光标、输入接口返回的矩形、相同字节位置的另一行起点，以及单次提交的替换和撤销。CodeMirror 参考用锁定版本的行边界命令和合成坐标单独核对。[修复前复现](../.tmp/qa-native-parity/f-wrap-caret/before.log) · [24 项专项](../.tmp/qa-native-parity/f-wrap-caret/after.log) · [CodeMirror 命令输出](../.tmp/qa-native-parity/f-wrap-caret/codemirror-wrap.json)

### 偏好与帮助的键盘焦点

打开偏好或帮助面板后，Tab 和 Shift+Tab 在面板内循环，关闭后恢复打开前所聚焦的控件。弹窗期间转交了新的比较请求时，关闭弹窗会将焦点交给当前工作区。偏好、帮助和未保存确认共用返回焦点的逻辑。

Windows 无窗回归从已有两组比较且包含草稿的工作区打开面板。修复前，Tab 导航可以离开偏好设置。修复后，正向和反向 Tab 均可到达面板控件，保存、新建、切换与关闭标签、整栏复制等快捷键在面板内不影响底下的比较。退出面板后用保存快捷键写入含中文和 emoji 的草稿，并逐字节核对 CRLF。[修复前复现](../.tmp/qa-native-parity/f-keyboard-dialogs/before.log) · [焦点及偏好专项](../.tmp/qa-native-parity/f-keyboard-dialogs/after.log)

后台真实窗口的回归复现了首页聚焦「比较」后用 F1 打开帮助、再按 Esc 时丢失焦点。修复后的全量回归增加了原控件和新标签两种恢复路径，未保存确认专项也已通过。[真实窗口复现](../.tmp/qa-native-parity/f-keyboard-focus/before/en/home.json) · [焦点专项](../.tmp/qa-native-parity/f-keyboard-focus/focused-tests.log) · [未保存确认专项](../.tmp/qa-native-parity/f-keyboard-focus/close-confirmation-test.log) · [复跑命令](../apps/native-prototype/README.md#windows-后台工作区回归)

修复后的 Windows Release 在 960×600、100% 缩放的非输入桌面上通过英文浅色与中文深色两组用例。每组通过 Win32 键盘消息和 UI Automation 核对 42 步，包括帮助内移焦、Esc 和 Enter 关闭后恢复原控件、偏好设置内的 Tab 循环，以及弹窗打开时转交新比较后聚焦双栏编辑器。临时文本与日常设置的校验值一致。同期后台 Release 通过四项工作区回归，覆盖 10 万行映射与精确对齐、10 MiB 打开和多模式分组启动。测试时连接的显示器使用 100% 缩放，150% 下的实际操作仍未验收。[实窗焦点结果](../.tmp/qa-native-parity/f-keyboard-focus/after-forwarding/result.json) · [后台工作区回归](../.tmp/qa-native-parity/f-keyboard-focus/background-smoke/native-background.json) · [显示器信息](../.tmp/qa-native-parity/f-keyboard-focus/monitors.json)

### Windows DPI 变更与差异箭头

在实际使用 100% 缩放的 Windows 主机上，以非输入桌面的 Release QA 窗口测试 96 DPI、打开比较前收到 144 DPI 消息、以及已有草稿时收到 144 DPI 消息。脚本先在两个临时进程间验证 Win32 对消息矩形参数的传递，再向测试窗口发送消息。144 DPI 下测试窗口使用 1440×900 的物理客户区，逻辑尺寸为 960×600。[DPI 消息](https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-dpichanged) · [复跑命令](../apps/native-prototype/README.md#windows-后台工作区回归)

三组用例均通过。差异抽屉开关保留双栏宽度。差异箭头的 UI Automation 边界由 24 个物理像素变为 36 个，按这些边界实际命中左右复制箭头时只写入指定差异段。比较打开后改变 DPI，未保存草稿继续保留，随后仍能点击当前差异并保存。三组窗口正常退出，日常设置校验一致。额外五项无窗回归验证了失效箭头、折行、撤销、抽屉和窄窗十六进制布局。[实窗结果](../.tmp/qa-native-parity/f-window-dpi/verified/result.json) · [无窗专项](../.tmp/qa-native-parity/f-window-dpi/geometry-targeted.log) · [UI Automation 物理坐标](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-screenscaling)

实际显示器改为 150% 后的视觉与系统交互仍待验收。

### 逐文件处理保存失败

GPUI 按原文档保留保存失败提示。交换左右栏后，提示随文档移动，恢复按钮仍作用于对应的文件。成功另存或重载只清除已处理文档的提示，取消另存或取消弃稿确认会保留原草稿和恢复入口。再次点击已经处理的提示不会重复执行操作。[错误处理与按钮](../apps/native-prototype/src/save_report.rs)

回归先让两栏文件在磁盘上同时变化，再保存两份草稿。修复前，左栏另存成功后右栏的恢复入口消失。修复后的用例交换左右栏，取消一次另存，编辑后重新另存，再取消并确认另一栏的重载。用例逐次检查原文件字节、带中文和 emoji 的副本、两份草稿和失效提示。[修复前复现](../.tmp/qa-native-parity/f-save-recovery/before.log) · [保存专项](../.tmp/qa-native-parity/f-save-recovery/after.log)

### Windows 安全保存的实际窗口回归

使用当前 GPUI Windows Release 的 QA 构建，在 960×600、100% 缩放的非输入桌面通过三组用例。脚本通过 Windows 文本输入消息输入中文和 emoji，用 UI Automation 操作保存和恢复入口，并核对落盘字节与编辑器内容。[汇总与构建校验值](../.tmp/qa-native-parity/f-real-save/all-cases/result.json) · [复跑命令](../apps/native-prototype/README.md#windows-后台工作区回归)

- 普通保存保留 UTF-8 BOM、CRLF、LF、CR 和无末尾换行。磁盘文件被外部修改后，保存拦截覆盖，取消仍保留原草稿。明确确认放弃草稿后，重载显示外部内容。[普通保存和外部修改](../.tmp/qa-native-parity/f-real-save/all-cases/conflict/result.json)
- 精确对齐视图中的 GB2312 文件无法保存 emoji 时，原件字节保留。实际系统另存对话框写出 UTF-8 副本，保留 CRLF，当前比较及最近记录指向新路径。[编码冲突和 UTF-8 副本](../.tmp/qa-native-parity/f-real-save/all-cases/encoding/result.json)
- 从第二进程打开同一文件的新比较并保存。切回旧标签后，旧草稿仍可见，保存被拦截。确认重载后，编辑器显示第二个标签已保存的内容，磁盘字节保持一致。[跨标签防覆盖](../.tmp/qa-native-parity/f-real-save/all-cases/tabs/result.json)

应用正常退出，对照文件及日常用户配置的校验值一致。另复跑五项无窗专项，覆盖保存时继续编辑、逐文件恢复、编码和重载确认期间再次编辑。[保存回归日志](../.tmp/qa-native-parity/f-real-save/save-contracts.log)

### 重载文件时保留编辑位置

重载到相同的文本时，GPUI 更新编码、BOM 和换行元数据，保留选区、撤销记录和两栏的当前视口。文本变化时，选区按替换范围映射，未变化的前缀或后缀中的选区会随文字保留。一次撤销恢复重载前的文本和选区，重做恢复重载后的结果。渲染按新文档的边界裁切原有滚动位置。后台标签完成重载时，当前标签的输入焦点和草稿继续保留。

11 项重载相关用例通过，涵盖普通双栏、差异对齐双栏、跨标签焦点、中文和 emoji、反向选区、BOM、混合换行与撤销重做。修复前的用例确认重载会清空选区。本机 Tauri 的 CodeMirror 对照核实了文本相同时保留选区。[修复前回归](../.tmp/qa-native-parity/f-reload-view/before.log) · [通过记录](../.tmp/qa-native-parity/f-reload-view/after.log) · [Tauri 对照](../.tmp/qa-native-parity/f-reload-view/tauri-selection.json)

### 补丁预览的键盘与复制

补丁预览将 Tab 和 Shift+Tab 的焦点留在预览内。打开预览时，比较快捷键暂停，避免整栏复制、保存和查找影响下面的比较。关闭预览后可继续使用快捷键。Windows 剪贴板无法完整保存嵌入的 NUL。含 NUL 的补丁会提示保存到文件，同时保留剪贴板原有内容。普通补丁复制后核对完整回读。GPUI 无窗回归验证了预览期间的按键、关闭后保存草稿、中文和 emoji，以及补丁导出的原始字节。[修复前复现](../.tmp/qa-native-parity/f-patch-dialog/before.log) · [补丁预览专项](../.tmp/qa-native-parity/f-patch-dialog/after.log)

### 安装登记与快捷方式

在 Windows 上使用工作区内的安装与快捷方式目录，以及独立的当前用户注册表键，验证与常规安装包相同的登记逻辑。修复前，快捷方式位置被目录占用时，安装器误报成功并留下程序文件。快捷方式被锁定时，卸载器也误报成功，并移除了程序。修复后，创建快捷方式失败会回滚安装和登记。卸载先在同一目录暂存快捷方式，遇到占用时返回失败并保留安装，后续环节失败时恢复快捷方式。测试结束后确认临时登记键已清除。[安装验证脚本](../scripts/qa/native-install.ps1) · [登记模式的 10 项用例](../.tmp/qa-native-parity/f-setup-registration/registration-qa.json) · [文件模式的 7 项用例](../.tmp/qa-native-parity/f-setup-registration/file-qa.json)

| Windows 验收项 | 当前判定 | 证据范围 |
| --- | --- | --- |
| 精确行对齐、行旁箭头、编辑与撤销 | **自动回归通过，双栏对齐与箭头通过后台实窗验证** | 双栏实窗检查了差异行布局、双向复制和落盘字节。两栏和三栏无窗用例覆盖坐标、点击目标、只读、失效结果与撤销。[工作区实窗](../.tmp/qa-native-parity/f-keyboard-focus/background-smoke/native-background.json) · [箭头实窗](../.tmp/qa-native-parity/f-window-dpi/verified/result.json) |
| 初次完整目录扫描 | **受控冷盘未测** | 旧 USB 设备上的每侧 10 万文件首轮全扫曾耗时 306.19 秒。当前 F 盘 NVMe 上，新建的每侧 1 万、10 万文件样本首轮分别用时 389 ms 和 2.92 秒。样本创建后沿用 Windows 缓存。[首轮与阶段计时](perf.md#batched-windows-directory-enumeration-november-26) |
| 实窗操作与可读性 | **部分通过** | 系统选择器、目录多选、键盘焦点、保存和冲突恢复通过 960×600、100% 下的后台实窗测试。144 DPI 消息下的布局、差异操作和草稿保留也已通过。12 月 5 日补测通过资源管理器拖放、拼音组合输入和物理缩放后的布局与差异操作。系统前台聚焦和目录列表的主观可读性另行验收。 |
| Windows 同机 A/B | **已重复采样，受控系统冷启动未测** | 两轮分别记录启动、打开、占用、编辑和同步滚动。打开 10 MiB 的两版成绩及编辑、滚动样本口径见性能记录。[性能预算与后台样本](perf.md) |

GB2312 阶段的 Linux x64 原生应用、测试和例程通过了 `cargo check --all-targets`，macOS ARM64 的共享服务启用全部功能和测试后通过编译检查。Windows 宿主使用目标 Rust 标准库和 Zig 跨编译 C/C++。macOS 的 GPUI 应用需要 Apple 宿主生成 Metal 着色器。本次归档改动已在 Windows 回归，两平台的最新版运行仍待验收。[Linux 原生检查](../.tmp/qa-native-parity/f-gb2312-strict/cross-linux-native.log) · [编译器包装器](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/zig-cross.rs) · [macOS 共享服务检查](../.tmp/qa-native-parity/f-gb2312-strict/cross-macos-service.log) · [macOS 原生检查](../.tmp/qa-native-parity/f-cross-native-check/aarch64-apple-darwin.log)

### 剪切选区时校验剪贴板

原生工作区的单选区与整行剪切都先写入剪贴板，再回读核对全文，确认完整后才删除文本。Windows 的纯文本剪贴板会把嵌入的 NUL 转为空格。包含 NUL 的内容在剪切时保留原文、选区和已有剪贴板内容，并显示提示。[剪切实现](../apps/native-prototype/src/line_commands/clipboard.rs) · [Windows 剪贴板转换](../apps/native-prototype/vendor/gpui-pre-windows-0.3.12/src/clipboard.rs#L180)

修复前的无窗回归使用包含中文、NUL 和 emoji 的 UTF-16LE 文件，复现了选区被删除。修复后的 8 项剪贴板回归覆盖普通双栏和精确对齐、键盘及菜单剪切、只读、撤销和重做，并逐字节核对写出的 UTF-8 BOM 和混合 LF／CRLF／CR。[修复前复现](../.tmp/qa-native-parity/f-selected-cut-safety/before.log) · [剪贴板专项](../.tmp/qa-native-parity/f-selected-cut-safety/after.log)

### 分开选择 GB2312 与 GBK

两版的分栏编码菜单可以分别选 GB2312、GBK 和 GB18030。GB2312 使用 EUC-CN 的字节表示，查表时只接受已分配的码位，包含 `A1 A4` 和 `A1 AA` 两个标点的对应规则。保存按所选字符集检查新内容，遇到仅 GBK 可表示的字符时保留草稿，可另存为 UTF-8。保存沿用每处 LF、CRLF、CR 的原有风格。已有 `.meldcmp` 与最近记录中的 `GB2312` 标签仍按历史 GBK 规则读取，新选的严格模式用 `EUC-CN` 保存。[共享编解码](../crates/ccmp-io/src/gb2312.rs) · [Web 编码兼容标签](https://encoding.spec.whatwg.org/#names-and-labels)

Windows Release 逐项比对了双字节区间的 8,836 对候选字节。严格模式的 7,445 个有效码位与 CPython 的 GB2312 映射一致，每一项均能重新编码回原字节。[映射回归](../crates/ccmp-io/src/gb2312.rs) · [旧编解码逐码位对照](../.tmp/qa-native-parity/f-gb2312-strict/baseline-codec-comparison.json) · [CPython 映射](https://github.com/python/cpython/blob/v3.13.0/Modules/cjkcodecs/mappings_cn.h)

共享文档服务回归核对了 GB2312 文件的混合换行写回和编码失败保护。原生无窗回归从分栏编码菜单进入严格模式，验证错误草稿可通过另存为 UTF-8 恢复；另有用例验证切换十六进制、重新打开比较和重启后保留分栏编码。[共享服务与 Tauri 后端](../.tmp/qa-native-parity/f-gb2312-strict/workspace-host.log) · [原生编码专项](../.tmp/qa-native-parity/f-gb2312-strict/native-encoding.log) · [原生全量](../.tmp/qa-native-parity/f-gb2312-strict/native-full.log)

用两份各 10 MiB 的共同字符集样本交错运行 GBK 和 GB2312，每份每种编码取 16 个样本，逐次核对重编码字节。混合代码样本的 GB2312 解码／编码 P95 为 42.04／34.70 ms，中文样本为 45.72／41.53 ms。计时包含换行转换，读取与写入发生在内存中。首次严格解码一个汉字测得 0.36 ms，包含生成查表数据。[原始样本与 SHA-256](../.tmp/qa-native-parity/f-gb2312-strict/codec-perf-summary.json) · [基准源文件](../.tmp/qa-native-parity/f-gb2312-strict/codec_perf.rs)

### 动图后续帧损坏时的首帧比较

Tauri 的像素对比通过共享解码器读取两张图片的首帧。GPUI 打开图片时同时准备动画播放，后续帧损坏曾导致整组图片无法打开。现在原生版会保留可以解码的首帧，并在该图片栏显示动画解码提示。差异图继续按首帧生成，指向提示可以查看解码错误。完整动图沿用原有的缓存和流式播放。[Tauri 像素比较](../apps/desktop/src-tauri/src/lib.rs) · [原生图片工作区](../apps/native-prototype/src/image_view.rs)

Windows 无窗用例使用首帧有效的截断 GIF 和同样像素的 PNG。修复前打开失败，修复后能在 960×600、150% 测试缩放下绘制原图和差异图，完整 256 个像素均一致。10 项图片回归涵盖这个用例、缩放、平移、动画暂停与循环、重新载入和切换输入。[修复前复现](../.tmp/qa-native-parity/f-image-first-frame-recovery/before.log) · [图片专项](../.tmp/qa-native-parity/f-image-first-frame-recovery/after.log)

### 打开归档时的取消与超时

原生工作区的「取消打开」已接入共享解包服务。ZIP 和 TAR 在读取数据块与处理成员时检查取消状态。7-Zip 在暂存归档、读取清单、解包和校验输出时也会检查取消。清单读取与解包各有 180 秒的进程等待上限。取消、等待超时或清单超限时终止并回收该辅助进程，未完成的临时解包目录由发起打开的服务清理。正在阻塞的文件系统调用返回后才会继续处理取消。[共享解包服务](../crates/ccmp-archive/src/lib.rs) · [目录会话入口](../crates/ccmp-service/src/folder.rs)

Windows 回归在读取有效 TAR 文件的成员途中发出取消。修复前仍会写完整个成员，修复后提前退出。专项还验证了清单输出上限、清单和解包两阶段的超时、取消已经启动的辅助进程，以及使用本机 7-Zip 解包普通归档。[修复前复现](../.tmp/qa-native-parity/f-archive-cancel/before.log) · [归档专项](../.tmp/qa-native-parity/f-archive-cancel/archive-tests.log)

### Subversion 工作副本的状态、对比与解决

两版共用 Subversion 的结构化状态。属性修改和变更集成员会出现在列表中，计划删除、磁盘缺失、替换和文件类型阻塞使用各自状态。正文冲突、属性冲突和树冲突进入冲突筛选。路径保留中文、emoji、空格、与号和 `@`，类型阻塞行可检查状态，文件操作不可用。[状态与 BASE 实现](../crates/ccmp-vc/src/svn.rs) · [Subversion 状态说明](https://svnbook.red-bean.com/en/1.8/svn.ref.svn.c.status.html)

普通文件读取工作副本的 BASE。替换文件通过 Subversion 的本地差异读取被删除节点的版本化字节，适用于删除后重新添加和带历史复制两种替换。工作副本保留原始文件时可离线读取。Windows 客户端无法直接按文件名定位时，使用所在目录记录的准确 URL 和修订号；带历史的替换文件在这个回退路径上会提示无法取得 BASE。普通文本或属性冲突可以打开 BASE 和工作副本两栏。「标记解决」对选中的条目采用当前正文和属性。[文档注册](../crates/ccmp-service/src/repository.rs) · [Subversion 本地差异](https://svnbook.red-bean.com/en/1.8/svn.ref.svn.c.diff.html)

Windows x64 上用 VisualSVN 发布的 Subversion 1.15.0 实跑临时工作副本。共享专项验证新增、更新、提交、属性修改、替换前字节、缺失和计划删除、中文及 emoji 路径、放弃修改和冲突处理。GPUI 无窗专项核对对比和标记解决，确认刷新后的旧行回调失效，再用键盘打开当前列表中的替换文件，核对只读 BASE 和可编辑的工作副本。[VisualSVN 命令行工具](https://www.visualsvn.com/downloads/) · [原始状态与变更集](../.tmp/qa-native-parity/f-svn-workcopy/before-svn-status.xml) · [共享专项](../.tmp/qa-native-parity/f-svn-replacement-r2/svn-live.log) · [GPUI 专项](../.tmp/qa-native-parity/f-svn-replacement-r2/svn-native.log)

混合修订回归把被替换文件停在 r1、父目录停在 r2、复制来源更新到 r3。隐藏临时仓库地址后，逐字节核对两种替换的旧内容，覆盖 UTF-8 BOM、混合换行、无末尾换行、GB2312、UTF-16、空文件和二进制。共享回归也检查了替换文件从版本库打开后的只读左栏和工作副本内容。[真实 SVN 探针](../.tmp/qa-native-parity/f-svn-replacement-r2/mixed-base-probe.json) · [修复前失败](../.tmp/qa-native-parity/f-svn-replacement-r2/before.log) · [修复后通过](../.tmp/qa-native-parity/f-svn-replacement-r2/svn-live.log)

普通 SVN 对比会额外读取一次本地工作副本元数据。Windows 在构建结束后对同一普通文件交错采样，每种路径记录 32 次。单独读取 BASE 的中位数与 P95 为 59.06／151.08 ms，加元数据查询后为 124.81／223.26 ms。计时范围是本地子进程、输出和 XML 解析。[原始样本](../.tmp/qa-native-parity/f-svn-replacement-r2/ordinary-base-idle-samples.json)

将 `svn` 和 `svnadmin` 放入当前终端的 PATH，从仓库根目录运行以下两项测试。测试各自创建临时本地仓库。

```powershell
cargo test --locked --release -p ccmp-service --features repositories --test subversion -- --ignored
cargo test --locked --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc --bin ccmp-native-preview subversion_conflict_and_replacement_open_base_pairs_from_the_repository_tab -- --ignored
```

### 长文件中少量同行替换

两版共用的 Histogram 比较可直接使用现有行索引处理等长文档中少量同行替换。引擎逐字节核对同一位置的相同行，并检查变更行是否可能与另一位置对齐。遇到跨行匹配、密集修改或无法验证的哈希时走原比较算法。既有的换行标签、同步点、正则过滤和末尾行范围随索引参与校验。[核心实现与回归](../crates/ccmp-core/src/lib.rs) · [核心专项回归日志](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/targeted.log)

Windows x64 同机 Release 对照中，普通 10 万行单侧编辑到后台差异就绪的 P95 从 13.24 ms 降至 4.02 ms。启用正则过滤时从 35.62 ms 降至 26.51 ms，加同步点和严格换行时从 35.52 ms 降至 25.77 ms。每个场景每版取 160 个样本。另在同一进程里逐项比对 192 组普通替换、移动行、重复行和密集修改的完整差异坐标与类型，结果一致。[口径、压力样本和原始数据](perf.md#sparse-replacements-in-the-existing-line-index-november-27)

GPUI 无窗对照使用 100,000 和 100,096 行的样本，两侧行数不同，走通用比较路径。每种显示模式每版采集 160 次编辑与 560 次滚动。映射滚动的编辑到测试绘制 P95 为 25.80 → 25.94 ms，精确对齐为 26.01 → 29.77 ms。80 ms 防抖由测试时钟推进。精确对齐实窗耗时仍待验收。[合并数据](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/native-headless-combined.json) · [正序原始数据](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/native-headless-ab/) · [逆序原始数据](../.tmp/qa-native-parity/f-sparse-replacement-diff-r2/native-headless-ab-reverse/)

### 单侧编辑后的行索引复用

双栏和三方的共享服务按当前文档版本提供索引。编辑后核对新旧正文首尾的字节，沿用其中完整行的哈希，并修正后段行起点。严格和忽略换行的比较共用正文和行索引，单改换行格式时只重建严格比较的标签。专项回归覆盖中文、emoji、末尾空行、多次 UTF-8 和 UTF-16 编辑后重算、换行格式切换、未更新索引时读取当前正文，以及拒绝过期版本。[核心实现与逐行校验](../crates/ccmp-core/src/lib.rs) · [版本与缓存回归](../crates/ccmp-service/src/document.rs) · [专项日志](../.tmp/qa-native-parity/f-incremental-line-index/index-tests.log)

Windows x64 的两份 Release 后端用同一台机器和固定 10 万行样本复跑。合并两个入口的普通单侧编辑，每版保留 640 次，P95 从 16.40 ms 降到 14.20 ms。启用正则过滤的 P95 从 36.04 ms 降到 33.72 ms。稳定降低 20% 的目标还需更多证据，实窗端到端计时尚待验收。[计时边界和原始数据](perf.md#incremental-line-indexes-after-edits-november-26)

当前原生版另用 10 万行和 960×600 的无窗测试平台复跑。映射滚动和精确对齐各保留 40 次编辑、140 次滚动。编辑至测试绘制的 P95 分别为 16.48 和 16.05 ms，同步滚动处理分别为 0.0032 和 0.0028 ms。80 ms 防抖由测试时钟推进。[原生无窗原始样本](../.tmp/qa-native-parity/f-incremental-line-index/native-headless.json)

### 严格换行差异的段复制

严格模式下，行旁箭头、双栏段菜单和三方的「采用一侧」在一次可撤销操作中复制所选文字及物理换行符，包含只有换行符不同的段。提交会复核文档版本和只读状态，更新目标的换行格式并重算差异。保存保留目标的编码、BOM 和段外分隔符。需要新建分隔符来连接段落时沿用目标栏的首选换行。如果复制的 CR 和 LF 会合并并吞掉一个相邻空行，界面会报错，原文保留。[共享准备与校验](../crates/ccmp-service/src/document/text_edit_endings.rs) · [GPUI 操作](../apps/native-prototype/src/file_commands.rs) · [Tauri 操作](../apps/desktop/src/App.tsx)

Windows 无窗回归覆盖中文和 emoji、增加和减少行数、双向复制、三方采用本地、只读、失效差异、撤销和重做。CodeMirror 事务经 JSON 传给共享服务后，将复制、撤销和重做的结果写入临时文件，每次均匹配预期字节。显式转换换行格式后，旧复制仍可撤销其文字，保存沿用新的格式。[GPUI 专项](../.tmp/qa-native-parity/f-strict-block-copy/native-targeted.log) · [CodeMirror 往返记录](../.tmp/qa-native-parity/f-strict-block-copy/strict-block-interop.json) · [共享服务回归](../.tmp/qa-native-parity/f-strict-block-copy/workspace-host.log)

### 文件末尾换行与整份复制

共享比较服务将严格模式中相邻的末行变化和该行末尾的显示空行合成一处差异。开启「忽略空行」时，复制仍带上末行的实际分隔符。双栏与三方选择一侧共用这套范围。Windows 专项覆盖有无末尾 LF／CR、混合风格、同步点、目标 UTF-8 BOM 及撤销重做。在 841 组小文件对照中，逐段复制后保存的字节均与源文件相同。[末尾换行复现与复测](../.tmp/qa-native-parity/f-strict-final-ending-r2/after.log) · [CodeMirror 往返记录](../.tmp/qa-native-parity/f-strict-final-ending-r2/interop.json) · [小文件样本结果](../.tmp/qa-native-parity/f-strict-whole-copy/corpus.log)

严格模式下，两版的「整份复制」同时复制正文和源文件的 LF、CRLF、CR 分布，保留目标编码和 BOM。只有换行符不同时，后台直接对比两份文本树，无需拼接整份文本字符串。换行变化仍记为一次可撤销的编辑。撤销恢复目标原选区和文件字节。Tauri 会先等该栏已提交的编辑到达后端，再复核标签、编辑器内容和两栏版本，防止过期的换行事务应用到新文本。忽略换行风格时沿用原有整份复制规则。

旧实现对正文相同的两栏执行整份复制后仍报告一处严格差异。新版在左向右的仅换行复制及右向左的正文与换行复制两种 GPUI 样本中，复制后严格差异清零，撤销和重做后的磁盘字节均符合预期。CodeMirror 的全文件事务通过 UTF-16 增量和同一份换行回执提交到共享服务，复制、撤销、重做均核对了实际文件字节。10 万行、约 10 MiB 的纯换行样本在三步中都没有传送正文增量。[修复前复现](../.tmp/qa-native-parity/f-strict-whole-copy/before.log) · [原生回归](../.tmp/qa-native-parity/f-strict-whole-copy/native-targeted.log) · [CodeMirror 往返记录](../.tmp/qa-native-parity/f-strict-whole-copy/interop.json) · [十万行字节校验](../.tmp/qa-native-parity/f-strict-whole-copy/large-interop.json)

### 严格换行的三方批量合并

三方视图显示的严格换行差异现可直接参与自动合并、按侧拉取和全部采用。自动合并会采纳两侧互不重叠的修改，对同一处不同的分隔符显示冲突标记。按侧拉取保留冲突，全部采用按所选侧重建结果。保存沿用结果文件的编码和 BOM。若相邻分隔符会在重读时合成一个，合并器可以调整自己生成的分隔符。两个分隔符都来自输入时会拒绝这次合并，原结果保留。[合并实现](../crates/ccmp-service/src/triple.rs) · [修复前复现](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/before.log)

GPUI 和 Tauri 将正文与换行变化一起记入撤销历史。连续执行自动合并和全部采用后，CodeMirror 用两次撤销和两次重做逐步保存，包含纯换行与正文加换行两种情况，12 步的字节均与预期一致。额外验证 2,000 次按侧采用、280 次无冲突自动合并，以及两种冲突标记的生成分隔符。[GPUI 专项](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/native-targeted.log) · [CodeMirror 往返记录](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/interop.json) · [组合样本](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/corpus.log)

Windows x64 Release 在已索引的纯换行样本上各测 24 次后台合并规划。每侧 1 万行、625 处差异的中位数为 8.40 ms，P95 为 9.65 ms。每侧 10 万行、6,250 处差异的中位数为 29.78 ms，P95 为 34.96 ms。两组另行保存并核对了结果字节。[原始样本](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/bench.log) · [基准程序](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/bench.rs) · [SHA-256](../.tmp/qa-native-parity/f-strict-bulk-merge-r2/bench-sha256.json)

### 混合换行的撤销与重做

CodeMirror 的撤销栈保留 Rust 返回的受影响分隔符记录。一次撤销合并多次编辑时，按相反顺序恢复这些分隔符，重做按原顺序应用。普通键入只传送 UTF-16 增量。明确转换换行格式或重载文件后，早期换行记录会随格式版本失效。同文本重载划分撤销边界，并保留既有文字撤销记录。共享服务在提交回放前校验版本、分隔符范围和结果行数。[前端记录](../apps/desktop/src/editorEndings.ts) · [Rust 回放](../crates/ccmp-service/src/document/text_edit_endings.rs)

带中文、emoji、UTF-8 BOM 和三种物理换行的临时文件经过连续删除、合并撤销、重做和再次撤销，随后在一个事务中修改两个不相邻的范围并重放。实际 CodeMirror 生成的 UTF-16 事务经 JSON 传给 Rust 文档服务，每一步都保存并核对原始字节。旧路径在首次撤销时改变了换行符，本版九步均匹配。GPUI 的原有混合换行撤销也在相同格式的样本上通过。[旧版本复现](../.tmp/qa-native-parity/f-web-mixed-ending-undo/before.log) · [往返应用记录](../.tmp/qa-native-parity/f-web-mixed-ending-undo/editor-history-interop.json) · [共享服务回归](../.tmp/qa-native-parity/f-web-mixed-ending-undo/service-tests.log)

在 10 万行混合换行样本的中部交替插入及删除一个换行符，各记录 4,096 次。在同一个 Windows Release 文档服务中，采集换行记录的 P95 为 2.7 微秒，直接编辑为 2.6 微秒。计时止于共享服务提交编辑。[性能样本](perf.md#recording-line-endings-for-undo-november-26)

### 光标附近的差异段操作

光标停在两段差异之间时，GPUI 和 Tauri 的差异段菜单按当前栏定位上一段和下一段。位于文档首尾时，菜单禁用不存在的方向。Tauri 的「反向复制」将右栏当前差异段应用到左栏，一次撤销可恢复编辑，并在操作后把焦点交给目标编辑器。GPUI 在菜单打开后复核差异版本和光标所在区间。无窗口回归覆盖正向选区的光标端、光标移动后拒绝旧操作、只读拦截和撤销。[GPUI 回归](../.tmp/qa-native-parity/f-adjacent-change-actions/native-menu.log) · [Tauri 前端回归](../.tmp/qa-native-parity/f-adjacent-change-actions/frontend.log)

### 复用同步点两侧的行索引

共享引擎直接借用同步点之间的行索引、文本和换行标签。比较无需复制各段的文本或重新计算行哈希。两种算法在 24,576 个固定用例中生成了相同的差异位置和类型校验值。样本包含换行标签、Unicode、空白、过滤规则、无效和交叉同步点。[复跑代码](../.tmp/qa-native-parity/f-borrowed-sync-segments/compare-corpus.rs) · [修复前校验](../.tmp/qa-native-parity/f-borrowed-sync-segments/corpus-before.log) · [修复后校验](../.tmp/qa-native-parity/f-borrowed-sync-segments/corpus-after.log) · [测量口径与数据](perf.md#reusing-line-indexes-between-sync-points-november-26)

### 同步点与严格换行比较

共享比较引擎按原始文档的行范围计算同步点之间的差异。两处同步点夹住单独的空行时，严格模式会比较该行的实际换行符类型。正则清空未终止行的内容后，引擎仍能区分这行与末尾换行产生的显示空行。三个新增回归覆盖 Histogram、Myers、差异坐标，以及使用磁盘样本的严格换行和空白行选项。[修复前复现](../.tmp/qa-native-parity/f-sync-blank-eol/before.log) · [修复后复测](../.tmp/qa-native-parity/f-sync-blank-eol/after.log) · [共享回归](../.tmp/qa-native-parity/f-sync-blank-eol/shared-tests.log)

共享比较和服务的测试代码通过 Linux x64 与 macOS ARM64 编译检查。Windows x64 用固定 10 万行文件交叉重测，普通单侧编辑到后台差异就绪的 P95 从 22.33 ms 到 23.29 ms，启用正则、同步点和严格换行时从 49.28 ms 到 51.86 ms。[Linux 检查](../.tmp/qa-native-parity/f-sync-blank-eol/cross-x86_64-unknown-linux-gnu.log) · [macOS 检查](../.tmp/qa-native-parity/f-sync-blank-eol/cross-aarch64-apple-darwin.log) · [测量口径和样本](perf.md#strict-line-endings-between-sync-points-november-26)

### Windows 子目录枚举与扫描完整性

共享扫描器会在枚举前校验已发现的子目录。Windows 用保留最终重解析点的方式打开目录，并从同一校验过的句柄分批读取条目，单侧遍历复用 64 KiB 缓冲区。标准枚举路径在打开子目录前检查当时的类型。按名称打开后续内容文件仍受文件系统并发改动影响。[目录枚举](../crates/ccmp-fs/src/directory.rs) · [目录写操作限制](../crates/ccmp-service/src/folder.rs)

在临时 NTFS 样本中，首页返回后把左侧原子目录移走，并用指向比较根外的联接替换它。旧结果收入了根外文件，且标为完整。修复后，根外文件未进入扫描结果，原件保留，结果标为不完整。多批次回归逐项比较文件名、条目类型、大小和修改时间。[修复前](../.tmp/qa-native-parity/f-folder-win32-enumeration/replaced-before.log) · [修复后](../.tmp/qa-native-parity/f-folder-win32-enumeration/replaced-after.log) · [39 项扫描器回归](../.tmp/qa-native-parity/f-folder-win32-enumeration/scanner-tests.log)

F 盘同机交叉对照中，每侧 10 万文件的枚举与开页预览 P95 从 395.08 ms 降到 322.81 ms，完整比较 P95 从 4,007 ms 到 3,775 ms。每侧 1 万项的嵌套样本全扫描 P95 从 419 ms 到 461 ms。原始样本记录了各阶段耗时，受控冷扫描仍待验证。[中位数与逐阶段测量](perf.md#batched-windows-directory-enumeration-november-26)

GPUI 无窗目录测试以相反起跑顺序交叉运行两轮。每版、每个规模保留 20 次重复打开。10 万项下，最初根列表绘制 P95 为 11.08 → 11.90 ms，首个确认差异绘制为 49.27 → 55.41 ms，完整结果绘制为 3,091 → 3,057 ms。1 万项下，完整结果绘制 P95 为 427.75 → 409.52 ms。每次核对各次预览和最终文件数与修改数。[无窗汇总、样本数与程序哈希](../.tmp/qa-native-parity/f-folder-win32-enumeration/headless-cross-over.json)

### 正则文本过滤的单侧编辑重算

两版共用的行索引会保存这一文档版本最近用过的一组正则、编译好的表达式及过滤后的行索引。单侧编辑后，比较直接复用另一侧的索引和已编译的规则。同步点分段读取过滤后的文本，保留原始范围的行数、末尾换行语义和各行换行标签。关闭过滤后会释放当前比较两个索引上的过滤缓存。[共享比较引擎](../crates/ccmp-core/src/lib.rs)

Windows x64 Release 用同一对 10 万行文件交叉运行四轮，每版每个场景记录 320 次。单侧 UTF-8 编辑到后台差异计算完成的 P95，启用正则时从 68.90 ms 降到 40.81 ms，增加同步点和严格换行时从 75.22 ms 降到 45.34 ms。无过滤对照从 20.69 ms 到 21.27 ms。计时覆盖共享服务。[中位数、原始样本与复跑命令](perf.md#recomputing-a-filtered-100000-line-comparison-november-26)

3 项新增 Windows 回归通过。用例核对未编辑侧与编译规则的复用、换规则和禁用规则后的缓存、带严格换行标签的同步点分段，以及编辑含 emoji 的文档后对旧版本的拦截。核心和共享服务的测试代码也通过 Linux x64 与 macOS ARM64 类型检查。[Windows 回归](../.tmp/qa-native-parity/f-filtered-diff-cache/workspace-host.log) · [Linux 检查](../.tmp/qa-native-parity/f-filtered-diff-cache/cross-x86_64-unknown-linux-gnu.log) · [macOS 检查](../.tmp/qa-native-parity/f-filtered-diff-cache/cross-aarch64-apple-darwin.log)

### 删除确认绑定磁盘对象

Windows 临时样本将原件移到另一位置，再创建内容、创建时间和修改时间相同的同名文件。旧版快照把两者判为一致，修复后拒绝该替换件。两版的目录回收站确认现在把所选项和子树的文件系统标识加入校验，包含筛选隐藏的条目。原生版版本库的本地删除确认也使用该快照。调用系统回收站前还会重新核对所选路径的身份。3 项 Windows 回归覆盖单个文件、目录内的隐藏项和调用回收站前的末次检查，确认原件和替换件均留在磁盘上。最后一次核对与系统移动之间仍有时间窗口。[修复前复现](../.tmp/qa-native-parity/f-folder-removal-identity/reproduce-before.log) · [修复后复测](../.tmp/qa-native-parity/f-folder-removal-identity/reproduce-after.log) · [Windows 回归](../.tmp/qa-native-parity/f-folder-removal-identity/workspace-host.log) · [共享目录确认](../crates/ccmp-service/src/folder.rs)

身份读取发生在操作预览和执行复核。Windows 以卷号和文件标识匹配，使用文件系统报告的 128 位标识，兼容只支持传统标识的文件系统。Linux 和 macOS 使用设备号和 inode，链接按链接本身记录。使用 Zig 提供跨目标 C 编译器后，共享目录后端以及启用 `folders,trash` 的服务和测试代码均通过 Linux x64 和 macOS ARM64 类型检查。两平台运行仍未测。[Windows 文件标识](https://learn.microsoft.com/en-us/windows/desktop/api/winbase/ns-winbase-file_id_info) · [Linux 检查](../.tmp/qa-native-parity/f-folder-removal-identity/check-service-zig-x86_64-unknown-linux-gnu.log) · [macOS 检查](../.tmp/qa-native-parity/f-folder-removal-identity/check-service-zig-aarch64-apple-darwin.log)

### 从磁盘重新载入后的撤销

GPUI 的普通重载现在沿用 Tauri 的文本恢复能力。被确认的版本和路径通过共享服务复核后，后台找出新旧文本的 UTF-8 变化区间。界面将差异写成一条原生撤销记录。重载版本与编辑器同步一次。同文本重载只安装新的文件格式、磁盘指纹和版本，保留原来的撤销记录。

第一次撤销恢复重载前的草稿，继续撤销能回到更早的编辑。恢复的草稿沿用本次读取的编码、BOM 与换行格式。重做回到已载入的文本时恢复该磁盘版本的完整混合换行表。Windows 原生专项逐步核对共享服务和编辑器内容，真实临时文件在撤销、重做后保存的原始字节也已核对。[Tauri 参考行为](../.tmp/qa-native-parity/f-reload-history/tauri-reference-reload.json) · [GPUI 重载专项](../.tmp/qa-native-parity/f-reload-history/native-reload.log) · [文本快照](../apps/native-prototype/src/delta.rs) · [混合换行恢复](../crates/ccmp-service/src/document/ending_history.rs)

### 差异段撤销与 Tauri 的大段复制

在文件末行输入「乙」，从另一栏复制「甲」，再输入「丙」。旧 Tauri 把相邻操作合成一条撤销记录，第一次撤销会同时移除三步编辑。差异段复制、删除、三方采纳和整份复制现在使用独立的 CodeMirror 撤销事务。一次撤销移除「丙」，再次撤销恢复「乙」。GPUI 用实际文档、差异和编辑器输入跑完三步撤销及重做，逐步核对编辑器与共享文档服务的内容。[Tauri 前后复现](../.tmp/qa-native-parity/f-block-copy-undo/tauri-undo-reproduction.json) · [前端专项](../.tmp/qa-native-parity/f-block-copy-undo/tauri-block-edits.log) · [GPUI 专项](../.tmp/qa-native-parity/f-block-copy-undo/native-targeted.log)

Tauri 的段复制和三方采纳沿用 CodeMirror 的 `Text` 分块切片来比较和应用内容。最后生成 Rust 编辑增量时转成字符串。两个实现用同一个独立撤销事务，在 Windows x64、Node 24.19.0 上交叉运行。每侧一个 10 MiB 差异段，每轮预热 5 次并保留 20 次。各次核对更新后的文档、增量位置和长度。

| 轮次 | 准备中位数 / P95 | 更新状态并提取字符串增量的总耗时中位数 / P95 |
| --- | --- | --- |
| 原字符串路径第一轮 | 2.95 / 3.86 ms | 14.42 / 25.56 ms |
| 分块切片第一轮 | 0.06 / 0.11 ms | 1.53 / 1.87 ms |
| 分块切片第二轮 | 0.04 / 0.06 ms | 1.09 / 1.48 ms |
| 原字符串路径第二轮 | 2.60 / 3.07 ms | 14.08 / 27.50 ms |

计时从准备差异增量开始，到 CodeMirror 状态更新并提取字符串增量为止。WebView2 绘制、JSON 传输和 Rust 服务提交另属于实窗验收。可在 `apps/desktop` 运行 `node ../../.tmp/qa-native-parity/f-block-copy-undo/tauri-block-copy-perf.mjs` 复跑。[基准代码](../.tmp/qa-native-parity/f-block-copy-undo/tauri-block-copy-perf.mjs) · [逐次采样](../.tmp/qa-native-parity/f-block-copy-undo/tauri-block-copy-perf.json)

### 大差异段的复制、删除和三方采纳

原生双栏复制、删除差异段，以及三方合并采纳一侧，都按参与操作的源、目标行计算字节跨度。两侧合计超过 128 KiB 时，在后台生成增量。切走标签会取消待应用的操作。提交前复核当前比较选项、文档版本、编辑器是否还有输入待提交及目标只读状态。通过复核后，由编辑器提交并保留原生撤销。小段在点击时直接执行。[双栏操作](../apps/native-prototype/src/file_commands.rs) · [三方采纳](../apps/native-prototype/src/merge_workspace.rs)

在当前 Windows Release 测试程序内，使用两份各含一个 10 MiB 差异段的文本，按同步、后台、后台、同步的顺序各跑 6 次。同步对照在处理函数内复用原来的增量生成和编辑器提交。分别记录处理函数内耗时，以及从调用工作区到测试执行器空闲的总耗时。编辑器最终提交仍在界面线程，测试未计实际窗口显示。

| 轮次 | 处理函数中位数 / P95 | 到测试执行器空闲的中位数 / P95 |
| --- | --- | --- |
| 同步第一轮 | 61.32 / 77.52 ms | 94.61 / 116.82 ms |
| 后台第一轮 | 0.0119 / 0.0194 ms | 83.40 / 86.29 ms |
| 后台第二轮 | 0.0085 / 0.0129 ms | 90.46 / 93.81 ms |
| 同步第二轮 | 51.91 / 56.31 ms | 83.76 / 87.33 ms |

专项回归覆盖等待期间编辑源栏或结果栏、锁定目标、离开再返回标签、Unicode、大段删除及撤销重做。用同一原生回归二进制运行 `large_block_copy_headless_perf --ignored --nocapture --test-threads=1` 可复跑采样。[专项回归](../.tmp/qa-native-parity/f-background-block-actions/native-targeted.log) · [计时原始样本](../.tmp/qa-native-parity/f-background-block-actions/block-copy-perf.json) · [基准源码](../apps/native-prototype/src/workspace_perf.rs)

### 目录覆盖复制在替换前复核目标

两版共用目录写入服务。确认时记录要复制的源树、对应的目标名称和文件原始字节摘要。单文件和递归复制都按确认清单读取源项，并在流式写入临时文件时核对源字节。替换每个目标前重新校验其内容、文件身份及路径。缺失目标以独占方式创建。发现变化会停止余下条目并返回刷新后的比较，已完成的子项按文件提交。最后一次校验与系统替换是连续的两次操作，外部程序在两次操作之间仍有竞争窗口。[目录写入服务](../crates/ccmp-service/src/folder.rs) · [暂存与替换](../crates/ccmp-fs/src/lib.rs)

Windows 库级回归覆盖暂存后改写目标、读文件句柄期间更换同名文件、源树加入未经确认的条目及复制前改写源内容。用例逐字节核对外部编辑、目录中已有的子项和临时文件清理。GPUI 的目录与归档专项也已复跑。[目录库回归](../.tmp/qa-native-parity/f-confirmed-folder-copy/folder-library.log) · [GPUI 专项](../.tmp/qa-native-parity/f-confirmed-folder-copy/folder-native-targeted.log)

### 跨标签的同步滚动和差异列表

同步滚动和差异列表开关与 Tauri 一样随窗口保留。双栏和三方工作区各自保留选中的差异、编辑光标和滚动位置，差异列表的焦点与滚动控件按需创建。专项在 960×600 无窗窗口中打开抽屉、切换双栏和三方标签、独立滚动一栏、重新启用同步滚动，并确认原文件字节保持一致。全窗查找的切标签回归也已复跑。[工作区专项](../.tmp/qa-native-parity/f-shared-text-controls/navigation-targeted.log)

在同一台 Windows 机器上，使用 100,000 和 100,096 行的固定双栏样本，按 ABBA 和 BAAB 交叉运行改动前后的两份原生 Release 测试程序。每版、每种模式包含 560 次滚动和 160 次编辑。计时覆盖无窗处理和绘制。80 ms 防抖由测试时钟推进。[汇总与 SHA-256](../.tmp/qa-native-parity/f-shared-text-controls/ab-summary.json) · [正序原始样本](../.tmp/qa-native-parity/f-shared-text-controls/ab-forward/) · [逆序原始样本](../.tmp/qa-native-parity/f-shared-text-controls/ab-reverse/) · [重跑脚本](../scripts/qa/native-edit-ab.py)

| 指标，单位 ms | 改动前中位数 / P95 | 改动后中位数 / P95 |
| --- | ---: | ---: |
| 映射滚动处理 | 0.0016 / 0.0035 | 0.0016 / 0.0028 |
| 精确对齐滚动处理 | 0.0023 / 0.0036 | 0.0024 / 0.0033 |
| 映射模式编辑到无窗绘制 | 14.76 / 22.41 | 14.47 / 21.61 |
| 精确对齐编辑到无窗绘制 | 15.14 / 23.49 | 14.83 / 21.37 |

### 保存替换前的目标路径复核

两版的普通保存、另存、恢复副本和导出共用同一写入顺序。暂存文件同步完成后，先复核原始字节摘要，再核对用户选中的路径是否仍解析为同一目标。目录链接在这段时间改指向时，原编辑内容留在原栏，普通保存和另存分别沿用各自的冲突处理入口。重载在读盘后也复核路径，移入回收站在提交操作前复核。[暂存与替换](../crates/ccmp-io/src/lib.rs) · [共享文档服务](../crates/ccmp-service/src/document.rs)

Windows 回归在临时 NTFS 目录中先写完暂存文件，再改变目录链接指向。旧校验只检查已解析目标的摘要，未报出路径变化。修复后，普通保存、覆盖已有副本与新建另存三种情况都保留两个目录的原始内容，清除暂存文件，并保留仍可另存的草稿。[修复前复现](../.tmp/qa-native-parity/f-write-target-binding/rebind-before.log) · [修复后工作区回归](../.tmp/qa-native-parity/f-write-target-binding/workspace.log)

### 关闭标签和窗口时复核草稿

原生关闭确认逐项显示未保存文件的名称、路径和栏位。退出时也会列出后台标签以及切到十六进制后保留的文本草稿。弹窗默认聚焦「取消」，Tab 在弹窗内循环，Esc 关闭提示。如果此时单实例转发打开了另一个标签，取消后焦点进入当前标签。[关闭工作流](../apps/native-prototype/src/workbench.rs) · [弹窗和焦点](../apps/native-prototype/src/preferences.rs)

确认时复核文件版本、路径和编辑器快照。原草稿有新编辑或出现新的未保存栏位时，更新清单并等待再次确认。Windows 无窗回归使用完整的按下和抬键事件触发按钮，覆盖上述两种变化、焦点恢复、后台十六进制草稿及保存冲突。确认放弃后只移除选中的标签，临时样本磁盘字节保持一致。[关闭专项](../.tmp/qa-native-parity/f-close-review/close-targeted.log) · [后台 GB2312 草稿](../.tmp/qa-native-parity/f-close-review/parked-close.log)

### Markdown 长行的列表和引用编辑

普通显示模式下，Markdown 超过 2 KiB 的单行同样支持 Enter 续写列表和引用，以及 Backspace 回退标记或多余空格。命令按标记所需的列数读取行首。检查长行空白、清除尾部空格和合并重编号改动时持续检查 5 ms 的编辑规划预算。超过 128 KiB 的文档在后台解析 Markdown 块，按版本积累 UTF-8 增量并复用解析树。缓存准备期间沿用普通换行和删除，结构编辑适用于单光标。[Markdown 编辑](../apps/native-prototype/src/structure/markdown_edit.rs) · [文档版本和解析任务](../apps/native-prototype/src/structure.rs)

本地 CodeMirror 对照涵盖约 7.8 KB 的有序列表、任务项、引用、延续段和代码围栏，以及约 183 KB 文档中的长行。改动前原生规划器有 6 项差异，改动后 7 项全部匹配。[CodeMirror 样本](../.tmp/qa-native-parity/f-markdown-long-lines/codemirror-reference.log) · [改动前](../.tmp/qa-native-parity/f-markdown-long-lines/native-before.log) · [改动后](../.tmp/qa-native-parity/f-markdown-long-lines/native-after.log)

Windows 无窗专项 5 项通过。工作区用例通过键盘事件核对重编号、光标、撤销和重做，并逐字节比对临时文件中的 BOM 与混合换行。[原生专项](../.tmp/qa-native-parity/f-markdown-long-lines/markdown-targeted.log)

### 目录扫描中的路径索引与排序

两版共用的扫描器在一次有序表查找中识别冲突并插入路径。已经按显示顺序排好的同级项沿用原顺序。混合大小写和 Unicode 名称继续按折叠后的名称排序，目录优先，同名用行 ID 决定先后。新增回归使用两侧临时目录，核对大小写设定、首屏和最终列表的顺序，以及同名文件与目录的呈现位置。[共享扫描器](../crates/ccmp-fs/src/lib.rs) · [目录回归](../.tmp/qa-native-parity/f-folder-child-order/scanner-tests.log)

F 盘固定样本的两轮对照中，每侧 10 万文件的最终索引中位耗时从 14.33 ms 降到 8.35 ms，完整热扫描 P95 从 3.40 秒降到 3.06 秒，首个已确认子目录 P95 从 38.62 ms 升到 50.63 ms。结果属于后台扫描，首次完整读取的预算仍待验收。[分阶段数据与原始样本](perf.md#folder-entry-lookup-and-ordering-november-26)

### 版本库命令结果与列表刷新

GPUI 在版本库命令退出后立即显示结果，允许查看输出和复制完整原文。成功提交只清除本次提交使用的草稿版本，命令或刷新期间输入的新草稿会保留。列表在后台刷新一次，完成前拦截旧行操作，失败时保留命令结果并提示重试。重新刷新成功后按路径恢复选中项。[GPUI 命令处理](../apps/native-prototype/src/repository_view.rs) · [Tauri 更新和推送](../apps/desktop/src/VcView.tsx)

9 项版本库专项通过。用例在临时 Git 仓库更新成功后暂停状态读取，核对输出可复制及旧行不能执行操作。再让状态读取失败，核对命令结果保留，并在修复索引后按路径恢复列表选中项。提交用例核对提交内容、刷新前的草稿确认和随后输入的新草稿。原有 Git 和 Mercurial 本地更新、推送、确认与恢复用例一并通过。[版本库专项](../.tmp/qa-native-parity/f-repository-command-report/repository-targeted.log)

10 万行无窗基准中，映射滚动和精确对齐的编辑至测试绘制 P95 分别为 23.51 ms 和 25.93 ms。同步滚动处理 P95 分别为 0.0035 ms 和 0.0040 ms。每种视图有 40 次编辑、140 次滚动，80 ms 防抖由测试时钟推进。[逐次样本](../.tmp/qa-native-parity/f-repository-command-report/headless.json)

### 目录批量比较的失败与取消

Tauri 在一次批量比较中按顺序打开文件，遇到打不开的一项时停止。GPUI 对齐这个行为，已打开的比较和草稿保留，失败项与尚未打开项的标记可回到目录后重试。点「取消打开」也停止本批次。独立提交的打开请求继续按队列执行。[Tauri 目录操作](../apps/desktop/src/FolderView.tsx) · [GPUI 打开队列](../apps/native-prototype/src/workbench.rs)

5 项 Windows 无窗专项通过。三侧临时目录包含同名文件和目录、缺失一侧的文件、无法作三方文本比较的二进制及后续文本。用列表按键标记四项后，核对前两项实际使用的路径，再核对批量停在二进制、标记可重试，以及返回来源目录后按原顺序完成。另一用例取消同一扫描中的第一批，独立提交的打开仍成功。筛选分页、切标签和返回源目录的原回归也通过。[三侧失败与重试](../.tmp/qa-native-parity/f-folder-batch-stop/folder_batch_stops_after_invalid_three_way.log) · [取消与独立打开](../.tmp/qa-native-parity/f-folder-batch-stop/cancelling_folder_batch_does_not_cancel.log) · [筛选与分页](../.tmp/qa-native-parity/f-folder-batch-stop/filtered_tree_keeps_ancestors.log) · [返回源目录](../.tmp/qa-native-parity/f-folder-batch-stop/return_to_source_folder_restores_its_list.log)

10 万行无窗复跑的编辑至测试绘制 P95 为 24.20 ms（映射滚动）和 26.10 ms（精确对齐）。同步滚动处理 P95 分别为 0.0037 ms 和 0.0055 ms。测试时钟推进 80 ms 防抖。[无窗逐次样本](../.tmp/qa-native-parity/f-folder-batch-stop/headless.json)

### 同一对文件另开文本或十六进制

Tauri 的「打开为十六进制」和「打开为文本」会新建标签。GPUI 在「比较」菜单为当前双栏文本和十六进制提供对应入口。另开时通过现有后台队列读取磁盘，分栏编码、栏名和文件访问权限随请求传递。源标签保留编辑器和已加载的十六进制快照。标签栏的格式按钮用于原位切换。快速离开源标签时，晚到的打开结果会被丢弃。[原生格式入口](../apps/native-prototype/src/pair_format.rs) · [比较菜单](../apps/native-prototype/src/workbench.rs) · [Tauri 格式入口](../apps/desktop/src/App.tsx)

4 项 Windows 无窗专项通过。通过实际比较菜单把含草稿的 GB2312 和 UTF-16BE 文本另开为十六进制，再把更新后的磁盘内容按原编码另开为文本。核对旧字节快照、草稿光标与撤销，并检查最近记录和 `.meldcmp` 的文本编码。另覆盖切标签后的晚到打开、磁盘文件缺失，以及关闭源目录和十六进制标签后归档文本继续只读，直到最后一个引用关闭才清理解包目录。[菜单和编码](../.tmp/qa-native-parity/f-separate-format-tabs/format_menu_opens_disk_comparisons.log) · [过期和读取失败](../.tmp/qa-native-parity/f-separate-format-tabs/separate_format_open_rejects_stale_actions.log) · [归档生命周期](../.tmp/qa-native-parity/f-separate-format-tabs/archive_named_files_in_a_folder.log) · [原位切换](../.tmp/qa-native-parity/f-separate-format-tabs/switching_format_keeps_dirty_gb2312.log)

本轮 10 万行无窗复跑中，映射滚动和精确对齐的编辑至测试绘制 P95 分别为 26.77 ms 和 20.84 ms，同步滚动处理分别为 0.0060 ms 和 0.0036 ms。测试时钟推进 80 ms 防抖。[无窗逐次样本](../.tmp/qa-native-parity/f-separate-format-tabs/headless.json)

### macOS 和 Linux 的编辑器键位

macOS 上接入了 Control 组合键的字符／行移动、带 Shift 的扩选、删除和翻页，以及 Command+Home／End 的文档首尾导航。Linux 上接入 `Ctrl+Shift+Z` 重做及 `Ctrl+Alt+↑/↓` 添加光标。组合键写入继续使用原编辑器的撤销事务，扩选通过公开键位表复用 Shift+方向键的动作。[原生键位](../apps/native-prototype/src/ui.rs) · [CodeMirror macOS 键位](../.tmp/qa-native-parity/f-platform-edit-keys/mac-keymap-oracle.jsonl) · [CodeMirror Linux 键位](../.tmp/qa-native-parity/f-platform-edit-keys/linux-keymap-oracle.jsonl)

macOS 的 `Ctrl+A/E` 按逻辑行移动，`Ctrl+Shift+E` 扩选到逻辑行尾。框架托管且位置未公开的额外光标沿用 GPUI 的显示行边界。按键在 Windows 的 GPUI 无窗平台重放，macOS 和 Linux 的系统键盘分发仍待实机验收。[逻辑行移动](../apps/native-prototype/src/line_motion.rs)

5 项无窗专项通过，覆盖普通和精确对齐视图中的 Unicode 移动、选择、删除、撤销、只读与查找焦点。新用例复现了折行多光标扩选后遗失对齐层副选区的问题，修复后核对了两处选区的方向和范围。当前 Windows 主机的离线依赖解析仍缺少 Linux 的 `accesskit_atspi_common` 和 macOS 的 `accesskit_macos`。[修复前复现](../.tmp/qa-native-parity/f-platform-edit-keys/multi-selection-before.log) · [移动和多光标专项](../.tmp/qa-native-parity/f-platform-edit-keys/line-motion-final.log) · [注释专项](../.tmp/qa-native-parity/f-platform-edit-keys/comment-key-final.log)

10 万行无窗复跑中，映射滚动和精确对齐的编辑至测试绘制 P95 分别为 20.29 ms 和 23.30 ms，同步滚动处理分别为 0.0053 ms 和 0.0052 ms。测试时钟推进 80 ms 防抖，实窗端到端耗时仍待测。[无窗逐次样本](../.tmp/qa-native-parity/f-platform-edit-keys/headless.json)

### 大文本打开与不完整目录扫描

共享解码器成段处理常见文本的 CRLF 和 CR，解码时直接统计行数。混合换行仍记录每一处的原始风格，满足严格比较与保存需要。Windows Release 同机交叉测试保留每种样本每版 80 个数据点。约 10 MiB 的 CRLF 和混合换行样本从读取到首轮后台差异的 P95 分别由 72.32 ms 降至 43.14 ms、由 68.96 ms 降至 47.82 ms。自动回归检查 39,062 组换行、中文、emoji 和行边界组合。[性能记录与复跑命令](perf.md#opening-text-with-crlf-and-mixed-line-endings-november-26) · [共享解码器](../crates/ccmp-io/src/lib.rs)

首轮后台比较的 P95 在 1 万和 10 万行样本上分别为 2.89 ms 和 8.21 ms。10 万行 GPUI 无窗复跑中，映射滚动和精确对齐的编辑至测试绘制 P95 分别为 21.47 ms 和 17.53 ms，同步滚动处理分别为 0.0033 ms 和 0.0031 ms。测试时钟推进 80 ms 防抖，实窗端到端计时待测。[后台原始数据](../.tmp/qa-native-parity/f-newline-open/current-text-backend.json) · [无窗原始数据](../.tmp/qa-native-parity/f-newline-open/current-native-headless.json)

Windows 回归用临时文件的独占锁造成真实的内容读取失败，确认目录会话报告错误并拒绝其他项目的复制、删除。释放锁并重扫后，旧行 ID 仍会被拒绝，新行可以重新预览并复制。[工作区回归](../.tmp/qa-native-parity/f-newline-open/workspace.log)

### 版本库筛选与 Git 暂存确认

版本库保留上次选中的文件。刷新时按路径重新定位，重新显示相应状态后恢复选中。隐藏的行无法从旧按钮或键盘触发比较、暂存和移除。筛选隐藏待确认的目标时，对应提示会撤回。[版本库视图](../apps/native-prototype/src/repository_view.rs)

Git 的「放弃工作区修改」和「移除」同时复核工作区文件及本路径的暂存记录。记录包含暂存对象、模式和冲突阶段。暂存记录变化会使旧确认失效，无关文件的暂存可以照常进行。Git 路径按原名处理。[暂存记录读取](../crates/ccmp-vc/src/lib.rs)

7 项版本库无窗专项通过，使用实际临时 Git 和 Mercurial 仓库。用例覆盖过滤后刷新导致行号变动、隐藏行的旧暂存回调、后台确认返回时目标已隐藏，以及正在显示的确认被撤回。Git 用例在工作区字节不变的情况下替换含方括号和中文路径的暂存对象，验证旧确认会保留工作区与暂存内容。重新预览后，仅暂存另一文件，已确认的放弃和移除可继续执行。[筛选旧版复现](../.tmp/qa-native-parity/f-repo-filter-selection-before-targeted.log) · [暂存旧版复现](../.tmp/qa-native-parity/f-repo-index-confirm-before-targeted.log) · [修复后专项](../.tmp/qa-native-parity/f-repo-filter-confirm-final-targeted.log)

### 校验第三个输入时复用双栏扫描

首页已开始双栏比较时，选择器和输入校验与原扫描并行。结果先于选择返回时，工作区会暂存结果。取消选择会打开原双栏。类型校验失败时，首页明确提示当前要求的类型，保留两个已选路径；原双栏就绪后可通过「返回比较」打开。第三项校验成功才取消旧请求并打开三栏。[选择逻辑](../apps/native-prototype/src/home.rs) · [结果提交](../apps/native-prototype/src/workbench.rs)

14 项首页无窗专项通过。测试控制双栏结果在选择器仍打开时返回，核对取消和错误类型两种情况沿用原目录会话 ID。选择有效第三项时，旧会话被释放且只打开一个三栏标签。另核对待校验队列末尾的错误输入仍保留已经就绪的文本双栏，以及目录规则更新后加入第三项的顺序。[旧版复现](../.tmp/qa-native-parity/f-home-third-intake-before-targeted.log) · [修复后专项](../.tmp/qa-native-parity/f-home-third-intake-final-targeted.log)

### 保存时固定各栏版本

原生版收到「保存」或「保存全部」后先固定各栏的文本版本和 Rope 快照，再交给后台逐栏写入。排队时可以继续编辑。文件只写入保存时的快照，后续输入留在编辑器中并继续标为未保存。后台仍按目标路径串行化写入，保留原编码、BOM 和换行并复核文件摘要。文档在排队时已被重新载入或另存到其他路径，旧请求会被拒绝。[原生保存入口](../apps/native-prototype/src/main.rs) · [共享文档服务](../crates/ccmp-service/src/document.rs)

带 UTF-8 BOM 和 CRLF／CR 混合换行的两份临时文本用于复现。修复前，点击「保存全部」后输入的字被写入当次文件。修复后，第一次保存保留原 BOM、换行和当时的中文及 emoji，第二次保存才写入后续编辑。共享服务用例验证同一版本号另存到不同路径后，旧请求不会使文档回到原路径。[修复前复现](../.tmp/qa-native-parity/f-save-request-before-targeted.log) · [修复后专项](../.tmp/qa-native-parity/f-save-request-final-targeted.log)

### 首次目录扫描期间更新规则

首次打开目录时修改大小写、符号链接、排除规则或浅比较设置，原生版会撤掉旧规则的预览，请求取消当前扫描。后台返回后，在原先的位置按最后一组规则重新打开。扫描继续使用原来的输入路径和发起位置。进行中的重新打开仍可取消。日期格式和权限列只更新显示。[偏好分发](../apps/native-prototype/src/preferences.rs) · [打开队列](../apps/native-prototype/src/workbench.rs)

Windows 回归覆盖直接目录比较、自动识别和 `.meldcmp` 导入。修复前，在第一批根条目到达前修改规则，旧扫描返回 3 个文件条目，最后选择的规则应只留下 1 个。修复后核对了最后的过滤和大小／修改时间设置。另以已完成的旧扫描模拟晚到结果，检查其会话释放、后续启动命令的顺序、手动取消，以及补第三个目录优先于双栏重扫。6 项无窗专项通过。[修复前回归](../.tmp/qa-native-parity/f-initial-folder-rules-before-targeted.log) · [修复后专项](../.tmp/qa-native-parity/f-initial-folder-rules-final-targeted.log)

### 块注释与行编辑快捷键

Windows 原生版的 `Alt+A` 调用块注释。macOS 用 `Ctrl+A` 移到逻辑行首，`Ctrl+Shift+A` 切换块注释。语法无块注释规则或该栏只读时，`Ctrl+Shift+A` 从原锚点扩选到逻辑行首。本机 CodeMirror 键位分发复核了可写、只读、有无注释规则的八个组合。[CodeMirror 结果](../.tmp/qa-native-parity/f-platform-edit-keys/mac-control-a-oracle.jsonl) · [编辑器绑定](../apps/native-prototype/src/line_commands.rs)

macOS 的 `Ctrl+K` 删除到行末，在行尾时可以连接下一行。`Ctrl+O` 在光标处换行并将光标留在上方。`Ctrl+T` 交换光标两侧的字符簇，跨行时保留参与交换的分隔符风格。提交复用原生编辑事务及混合换行元数据检查。常规键入沿用原来的编辑路径。

Windows 无窗回归重放同一组 macOS 键位，在普通和精确对齐视图检查 16 组样本、选区、一次撤销和重做。另用临时文件核对 UTF-8 BOM、混合 LF／CRLF／CR、只读和查找焦点。20 项原生编辑专项通过，Tauri 前端从实际安装的 CodeMirror 执行同一批样本。macOS 实窗键盘分发仍待验证。[共享样本](../tests/fixtures/editor-caret-keys.json) · [原生专项](../.tmp/qa-native-parity/f-editor-keys-final-targeted.log) · [Tauri 前端](../.tmp/qa-native-parity/f-editor-keys-tauri-frontend.log)

### 版本库文件操作确认

在原生版的版本库视图中，选择「放弃修改」或「移除」后，后台记录实际路径、文件是否存在及原始字节摘要。弹出的确认显示这次读取对应的绝对路径。执行前再次读取，发现内容变化或原先缺失的文件重新出现时取消操作，并刷新版本库状态。同一确认按钮的回调只对应一次预览。[版本库视图](../apps/native-prototype/src/repository_view.rs) · [共享文件快照](../crates/ccmp-service/src/folder.rs)

版本库确认复用目录比较的流式摘要。对目录读取子项，对符号链接记录链接目标。摘要在预览和确认阶段后台读取。Windows 临时 Git 仓库回归把文件改写成同样长度，并还原原来的修改时间。修复前确认覆盖了新内容。修复后保留同长改写及重新出现的文件，重新预览后可以继续操作。[修复前回归](../.tmp/qa-native-parity/f-vc-confirm-before-targeted.log) · [版本库专项](../.tmp/qa-native-parity/f-vc-confirm-after-targeted.log)

### 顶栏快捷键与命令行顺序

顶栏和标签栏有键盘焦点时，保存全部、查找、差异导航、转到行、自动合并和交换或复制文件仍作用于当前文本标签。比较区内继续使用编辑器的快捷键优先级。移入回收站先显示实际路径与确认。帮助和偏好等覆盖面板接管焦点时会拦截保存与删除快捷键。回归检查了当前双栏写盘、未激活标签的草稿、单栏与全栏查找、Esc、差异导航及删除预览。[快捷键绑定](../apps/native-prototype/src/ui.rs) · [工作区分发](../apps/native-prototype/src/workbench.rs) · [修复前回归](../.tmp/qa-native-parity/f-window-actions-before-shortcuts.log) · [通过记录](../.tmp/qa-native-parity/f-window-actions-verified-shortcuts.log)

再次启动收到 `@blank` 时，按启动请求的顺序完成更早的打开，再显示新的三槽位首页。首页清空旧输入及输入类型，并丢弃前一轮文件选择器晚到的结果。之前打开的标签及草稿可以继续使用。[首页状态](../apps/native-prototype/src/home.rs) · [修复前回归](../.tmp/qa-native-parity/f-window-actions-before-blank.log) · [通过记录](../.tmp/qa-native-parity/f-window-actions-verified-blank.log)

命令行中的自动合并会先以可撤销的方式应用结果，完成指定文件的保存后再启动后续 `--diff`。因此下一组可以直接使用前一组的输出路径。写盘失败会保留合并草稿与错误记录，队列仍会继续。Windows 回归使用中文结果路径和 emoji 文本，同时核对初始结果文件的原始内容。[合并与保存入口](../apps/native-prototype/src/merge_workspace.rs) · [修复前回归](../.tmp/qa-native-parity/f-window-actions-before-merge-grouped.log) · [通过记录](../.tmp/qa-native-parity/f-window-actions-verified-grouped.log)

Windows x64 自动回归共 634 项通过，0 项失败。原生应用无窗测试 332 项，独立对齐 5 项，共享 Rust 与 Tauri 后端 236 项，Tauri 前端 61 项。另有 8 项手动或诊断用例默认跳过。[原生全量](../.tmp/qa-native-parity/f-window-actions-verified-native.log) · [独立对齐](../.tmp/qa-native-parity/f-window-actions-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-window-actions-rust-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-window-actions-tauri-frontend.log)

另行复跑 10 万行、960×600 的无窗诊断，两种视图的滚动同步处理 P95 为 0.0024～0.0060 ms，滚动后测试平台绘制为 3.32～4.60 ms，编辑到测试平台绘制为 20.00～23.63 ms。测试时钟推进 80 ms 防抖。实窗呈现和两版同机性能对照待测。[原始样本](../.tmp/qa-native-parity/f-window-actions-headless.json)

### 三击选行

普通和精确对齐视图都支持三击选择整行。已折行的任一片段都指向原文的同一行，行尾存在换行时也会选中。按住第三次点击拖动，以整行向上或向下扩选。按住 Shift 时从当前选区的锚点扩选。普通视图复用现有编辑器的可见坐标和拖动事件，精确对齐视图仍使用差异投影中的真实文本行。[普通视图](../apps/native-prototype/src/mapped_pointer.rs) · [精确对齐](../apps/native-prototype/src/aligned_view/pointer.rs)

改动前的 Windows 无窗回归复现了普通视图漏选换行。当前回归在两种视图分别开启和关闭自动折行，核对空行、无末尾换行、中文和 emoji、双向拖选、Shift 扩选、剪切和撤销后的保存字节。另以 Tauri 当前安装的 CodeMirror 核对六组手势的选区结果。CodeMirror 对照使用固定的命中坐标。[修复前回归](../.tmp/qa-native-parity/f-triple-click-before.log) · [原生专项](../.tmp/qa-native-parity/f-line-selection-targeted.log) · [CodeMirror 对照](../.tmp/qa-native-parity/f-triple-click-codemirror.json)

Windows x64 原生全量无窗回归通过 329 项，6 项手动基准默认跳过。Tauri 前端回归通过 61 项。原生首页的 10 项专项包含三项逐个填满后自动打开、类型不匹配和打开失败保留已选路径。[原生全量](../.tmp/qa-native-parity/f-line-selection-native.log) · [Tauri 前端](../.tmp/qa-native-parity/f-line-selection-frontend.log) · [首页专项](../.tmp/qa-native-parity/f-automatic-third-home-final.log)

同一 10 万行样本在 960×600 无窗平台上交叉运行两轮。滚动同步处理 P95 为 0.0037～0.0053 ms，滚动触发绘制为 2.74～3.87 ms，单侧编辑到测试平台绘制为 18.74～25.74 ms。测试时钟推进 80 ms 防抖，实窗与同机对照待测。[原始数据](../.tmp/qa-native-parity/f-line-selection-headless.json)

### 编辑栏之间拖放文字

普通编辑和精确对齐视图都支持从已选文字开始拖放。同栏默认移动。Windows 按住 Ctrl、macOS 按住 Option 可以复制。拖到另一栏会复制，并在目标栏选中新放入的文字。只读栏仍可作为复制来源。目标必须是可写栏中的有效文本位置。对齐空白、拖出编辑区、失去窗口激活和源选区失效均不会提交编辑。[拖放实现](../apps/native-prototype/src/line_commands/text_drag.rs) · [对齐坐标](../apps/native-prototype/src/aligned_view/pointer.rs)

提交走原生编辑器的撤销事务。同栏移动保留所涉文本的混合换行。跨栏复制采用目标栏的换行设置。较长的移动或混合换行方案在后台准备，写入编辑器前再检查源选区和目标文档。回归用普通及精确对齐视图核对实际鼠标事件、选区方向、撤销和重做以及保存后的文件字节，并用当前安装的 CodeMirror 状态核对移动和复制结果。[原生专项](../.tmp/qa-native-parity/f-text-drag-final-targeted.log) · [CodeMirror 对照](../.tmp/qa-native-parity/f-text-drag-codemirror.json)

文字拖放候选的 GPUI Windows x64 应用无窗回归 328 项通过，另有 6 项手动或诊断用例默认跳过。[原生全量日志](../.tmp/qa-native-parity/f-text-drag-native.log)

10 万行、960×600 无窗测试以相反顺序交叉运行两轮，每种视图每轮滚动 70 次、单侧编辑 20 次。两种视图的滚动同步处理 P95 为 0.0028～0.0069 ms，滚动触发的测试窗口绘制为 2.32～3.55 ms，编辑到测试窗口绘制为 16.26～26.16 ms。测试使用专用构建并虚拟推进 80 ms 防抖，只记录测试平台上的 CPU 路径，实窗呈现与同机 A/B 仍待验证。[无窗测试原始数据](../.tmp/qa-native-parity/f-text-drag-headless.json)

### 首页三个输入槽位

GPUI 首页常驻三个槽位，每个可单选或拖入，任何一格都可以先填。首个有效输入决定接收普通文件或目录与归档。类型不匹配时保留已选路径并在首页提示。两项按槽位从左到右比较，三项文本进入本地、结果、远端三栏，三项目录或归档进入三栏目录比较。宽窗将三个槽位并排，窄窗垂直排列。[首页布局](../apps/native-prototype/src/home_view.rs) · [选择与比较逻辑](../apps/native-prototype/src/home.rs)

逐个选择与整组导入都按有效输入数量自动开始。一次加入一对会填两侧，把中间留给结果文件。双栏文本或目录的「添加输入」返回该组路径，选入第三项后新开三栏。原双栏标签保留草稿和撤销历史。目录扫描期间首页继续显示选择框和根条目预览，补第三项可取消旧扫描。打开失败时保留输入，修正后可重试。

双文件自动识别文本、二进制或图片。图片与十六进制视图支持双栏。版本库及强制文本、图片或十六进制入口集中在「比较」菜单。目录工具栏的「选择目录…」也进入同一套三槽位表单。

14 项 Windows x64 专项回归通过，覆盖从右侧或中间先填、文件与目录校验、逐个选择和批量拖放、扫描时补第三项、失败重试、返回原双栏及撤销历史。测试使用 GPUI 的无窗事件与文件选择响应，核对了 960×600 和 540×450 的选择区布局。[首页与工作区专项](../.tmp/qa-native-parity/f-home-auto-final-targeted.log)

### 目录复制保留目标名称

两版的整目录复制在「忽略大小写」模式下沿用目标已有的每一级目录名和文件名。例如把 `MODULE/README.md` 复制到含有 `Module/ReadMe.md` 的目录时，只更新 `Module/ReadMe.md` 的内容。目标独有文件保留，源侧独有文件用源名称创建。区分大小写时，整目录覆盖预览会将不同拼写却占用同一目标路径的条目标为冲突。[共享确认服务](../crates/ccmp-service/src/folder.rs) · [复制实现](../crates/ccmp-fs/src/lib.rs)

确认核对最终目标的真实名称和内容。预览后改名，即使仅更改大小写，也会使原确认失效。确认时不存在的文件使用不覆盖写入，目录使用独占创建，保护复制期间出现的新条目。回归在真实 Windows 临时目录中核对文件名和字节。[修复前复现](../.tmp/qa-native-parity/f-folder-copy-case-before.log) · [共享服务与后端回归](../.tmp/qa-native-parity/f-folder-copy-case-workspace.log) · [GPUI 目录专项](../.tmp/qa-native-parity/f-folder-copy-case-native-targeted.log)

含目录复制修复的 Windows x64 候选通过 625 项常规回归，包括原生应用 323 项、独立对齐 5 项、Rust 工作区与 Tauri 后端 236 项、Tauri 前端 61 项。另有 8 项手动或诊断用例默认跳过。[GPUI 全量](../.tmp/qa-native-parity/f-folder-copy-case-native.log) · [独立对齐](../.tmp/qa-native-parity/f-folder-copy-case-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-folder-copy-case-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-folder-copy-case-frontend.log)

### 长动图逐帧播放

GIF、APNG 和 WebP 超过 256 帧或单侧 8 Mi 像素的预解码预算时，打开阶段保留首帧，随后按需解码。预算约束预解码缓存，多帧缓存的 RGBA 像素最多占 32 MiB，独立首帧和播放时的解码器缓冲按图片实际尺寸保留。每栏至多预取一帧，像素差异用首帧。进入差异图或窗口失焦时暂停换帧。隐藏标签会释放解码器，再次显示时从原位置继续。恢复时后台重建当前循环的合成画面，较后位置可能需要顺序解码较多帧。[共享解码服务](../crates/ccmp-service/src/raster.rs) · [原生播放调度](../apps/native-prototype/src/image_view/stream.rs)

100 帧、1280×720 的 GIF 样本上，初始预解码 P95 从 448.24 ms 降到 54.56 ms。该计时从已读入 GIF 字节及元数据后开始，到首帧预览准备结束，未包含窗口呈现和后续帧。[测试条件和原始样本](perf.md#initial-preview-decoding-for-long-animations-november-25)

Windows x64 通过 622 项常规回归，包括原生应用 323 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 233 项、Tauri 前端 61 项。另有 8 项手动或诊断用例默认跳过。新增用例核对 GIF 超过 256 帧后的像素、有限循环、定位恢复和预取取消；APNG／WebP 逐帧合成结果与缓存路径一致。原生无窗回归还核对标签恢复和关闭后停止解码。[图片专项](../.tmp/qa-native-parity/f-stream-animation-native-targeted.log) · [原生全量](../.tmp/qa-native-parity/f-stream-animation-native.log) · [独立对齐](../.tmp/qa-native-parity/f-stream-animation-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-stream-animation-workspace-host.log) · [Tauri 前端](../.tmp/qa-native-parity/f-stream-animation-frontend.log)

### 大目录状态筛选与翻页

两版的状态筛选作用于整个已扫描的目录。服务在分页前确定匹配项，首屏可直接显示原列表排在末尾的差异。树形列表保留包含匹配项的父目录，平铺按每行实际状态处理。同一条目同时是新增和缺失时，选中两个状态也只显示一行。分页偏移和定位均使用相同的筛选顺序。[共享分页服务](../crates/ccmp-service/src/folder.rs) · [Tauri 列表](../apps/desktop/src/FolderView.tsx)

筛选沿用现有扫描版本及行 ID。标记、已展开目录和 GPUI 原有的选中恢复仍可使用。原生版的续页控件也绑定状态筛选，Tauri 丢弃旧筛选的异步响应。回归覆盖深层差异、两页以上的匹配、无匹配、失效扫描版本、状态去重和取消筛选后的选中恢复。[原生目录工作区](../apps/native-prototype/src/folder_view.rs) · [Rust 后端回归](../.tmp/qa-native-parity/f-folder-state-page-workspace.log) · [Tauri 前端回归](../.tmp/qa-native-parity/f-folder-state-page-frontend.log)

每侧 10 万文件的已扫描样本上，取到首批 256 条差异由 200 次后台取页降为 1 次，P95 从 12.81 ms 降至 0.24 ms。无类型冲突时由 391 次降为 1 次，P95 从 26.02 ms 降至 0.09 ms。密集的「相同」筛选涉及的取页次数从两次降到一次，P95 从 0.11 ms 变化为 0.22 ms。结果逐行核对顺序和 ID。计时从完成扫描后开始。[性能记录](perf.md#status-filtered-paging-after-a-100000-file-scan-november-25)

Windows x64 通过 619 项常规回归，包括原生应用 322 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 231 项和 Tauri 前端 61 项。另有 8 项手动或诊断用例默认跳过。Tauri 前端生产构建通过。[原生应用](../.tmp/qa-native-parity/f-folder-state-page-native.log) · [独立对齐](../.tmp/qa-native-parity/f-folder-state-page-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-folder-state-page-workspace.log) · [前端测试](../.tmp/qa-native-parity/f-folder-state-page-frontend.log) · [前端构建](../.tmp/qa-native-parity/f-folder-state-page-front-host-build.log)

### 文本重载和弃改确认

原生版的弃改确认绑定到受影响栏的编辑器快照、文档版本和路径。提示出现后继续输入，旧确认会失效，草稿留在原栏。修改另一栏仍可确认当前栏的操作。输入法还在组字时会先保留当前输入。编辑器与文档服务失去同步后，仍可明确确认重载并继续编辑。[原生重载](../apps/native-prototype/src/main.rs)

重载取得文档 I/O 锁后检查预期版本和实际路径，读盘后在装回结果前再核对一次。等待期间的编辑和另存到不同路径都能使旧请求失效，另存即使沿用同一个编辑版本也会检查路径。[共享文档服务](../crates/ccmp-service/src/document.rs)

Windows x64 通过 601 项常规回归，包括原生应用 318 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 218 项和 Tauri 前端 60 项。新增 3 项原生用例和 2 项共享服务用例，覆盖旧确认按钮、中文和 emoji、组字、尚未送达的编辑事件、失去同步后的重载恢复、等待 I/O 锁期间的编辑，以及保持版本号的另存操作。原生测试使用 Release 配置和 `-C opt-level=1 -C codegen-units=16 -C llvm-args=-import-instr-limit=0`，本轮用于验证行为。[原生专项](../.tmp/qa-native-parity/f-guard-reload-native-lto-targeted.log) · [原生回归](../.tmp/qa-native-parity/f-guard-reload-native-lto.log) · [独立对齐](../.tmp/qa-native-parity/f-guard-reload-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-guard-reload-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-guard-reload-frontend.log)

### 动图的像素比较

同一张 APNG 可以包含独立的静态封面和动画帧。Tauri 的像素差异图现在和原生版一样使用动画首帧。红色封面、蓝色首帧和绿色次帧的 2×1 样本与蓝色静态图对照时，原先的 Tauri 读法会标出两个差异像素，统一规则后的结果为零。Tauri 后端取得首帧后结束迭代。普通 PNG 和 WebP 在判断动画属性后继续使用同一个解码器。[PNG 规范](https://www.w3.org/TR/png-3/) · [共享样本](../tests/fixtures/apng-default-image.png) · [像素核对](../.tmp/qa-native-parity/f-apng-fixture-pixels.log) · [解码服务](../crates/ccmp-service/src/raster.rs)

Windows x64 共通过 604 项常规回归，其中原生应用 318 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 221 项、Tauri 前端 60 项。新增用例验证独立封面的 APNG、静态 PNG 与 WebP 的像素一致性，以及 Tauri 图片差异入口的输出。[原生回归](../.tmp/qa-native-parity/f-apng-native.log) · [GPUI 图片专项](../.tmp/qa-native-parity/f-apng-native-targeted.log) · [独立对齐](../.tmp/qa-native-parity/f-apng-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-apng-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-apng-frontend.log)

### 图片方向与像素差异

JPEG、PNG 和 APNG 的图片尺寸、预览及差异图使用同一显示方向。GPUI 在生成绘制帧前应用方向。Tauri 将原始图像字节交给 WebView2，界面尺寸和差异图用共享服务计算。APNG 在画布合成后变换方向，保留各帧延时与播放次数。使用原有的图片解码器。[显示方向标准](https://www.w3.org/TR/css-images-3/#the-image-orientation) · [Chromium 的 PNG 解码器](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/image-decoders/png/png_image_decoder.cc) · [共享图片服务](../crates/ccmp-service/src/raster.rs)

未修复时，带 90° 方向的 JPEG 被报告为 32×16 像素。修复后两版都按 16×32 计算，与事先旋正的参考图比较时为零差异。PNG 用例逐一检查 8 种有效方向和无效方向值。两版分别使用同一份 APNG 样本核对预览尺寸、首帧差异与遮罩尺寸。[修复前回归](../.tmp/qa-native-parity/f-image-orientation-before.log) · [APNG 样本](../tests/fixtures/apng-exif-rotation.png) · [原生专项](../.tmp/qa-native-parity/f-image-orientation-native-targeted.log) · [Tauri 后端](../.tmp/qa-native-parity/f-image-orientation-workspace.log)

Windows x64 共通过 617 项常规回归，包括原生应用 322 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 230 项和 Tauri 前端 60 项。另有 8 项手动或诊断用例默认跳过。1200 万像素 JPEG 的无标签解码 P95 为 46.83 ms，带 90° 方向标签的解码和旋转 P95 为 94.80 ms。[原生回归](../.tmp/qa-native-parity/f-image-orientation-native.log) · [独立对齐](../.tmp/qa-native-parity/f-image-orientation-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-image-orientation-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-image-orientation-frontend.log) · [JPEG 计时](perf.md#jpeg-display-orientation-november-25)

### 动图播放次数和刷新

原生版按 GIF、APNG 和 WebP 的循环规则播放。没有循环扩展的 GIF 播放一次，扩展中的正数表示首遍后的重复次数。APNG 和 WebP 的正数直接表示总播放次数。指定次数完成后停在最后一帧。值为零的循环扩展保持无限播放。[GIF 解码规则](https://github.com/google/wuffs/blob/main/std/gif/decode_gif.wuffs) · [PNG 规范](https://www.w3.org/TR/png-3/) · [WebP 容器规范](https://developers.google.com/speed/webp/docs/riff_container)

两栏共用一个定时器，按最近的换帧时间唤醒。进入差异图、切到其他标签或窗口失焦会暂停，返回后按先前进度继续。正常刷新或换入新图时，新输入从首帧开始。单侧更换保留另一侧的进度。小于或等于 10 ms 的帧间隔按 Chromium 的 100 ms 规则处理。小动图的绘制复用缓存帧。[原生图片工作区](../apps/native-prototype/src/image_view.rs) · [播放状态](../apps/native-prototype/src/image_view/playback.rs) · [Chromium 帧间隔规则](https://chromium.googlesource.com/chromium/src/%2B/HEAD/third_party/blink/renderer/platform/graphics/deferred_image_decoder.cc)

Windows x64 通过 607 项常规回归，包括原生应用 319 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 223 项和 Tauri 前端 60 项。样本包含无循环扩展的 GIF、有限及无限 GIF、帧后循环扩展和有限 APNG／WebP。无窗图片回归核对两栏各自的帧索引、最早换帧的时间、停留末帧、差异图和后台暂停以及重新载入。WebP 混合帧颜色按实测允许一档舍入，播放次数和帧索引精确核对。[原生回归](../.tmp/qa-native-parity/f-finite-playback-native.log) · [图片专项](../.tmp/qa-native-parity/f-finite-playback-native-targeted.log) · [独立对齐](../.tmp/qa-native-parity/f-finite-playback-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-finite-playback-workspace-verified.log) · [Tauri 前端](../.tmp/qa-native-parity/f-finite-playback-frontend.log)

### 文本过滤规则与末行差异

原生版的比较工作区和偏好设置都提供「按逗号应用」，可粘贴 Tauri 的逗号分隔规则。默认应用逐行读取正则，保留 `\d{2,4}` 和 `[甲,乙]` 中的逗号。输入校验通过后保存独立规则，重开时按行显示。无效规则在当前输入位置提示，保留先前生效的配置。[比较工作区](../apps/native-prototype/src/text_commands.rs) · [偏好设置](../apps/native-prototype/src/preferences.rs) · [规则校验](../crates/ccmp-service/src/text_tools.rs)

共享比较器按原始逻辑行范围计算差异。无换行末行被规则清空后，另一侧的新增内容仍作为同一行替换。修复前的回归显示旧结果拆成插入和删除。优化后的两栏共用一次正则编译，未发生内容变化的一侧复用现有行索引。每侧 10 万行的三组后台基准 P95 分别下降 63.6%、44.4% 和 27.5%。[修复前回归](../.tmp/qa-native-parity/f-text-filter-before-exact.log) · [核心回归](../.tmp/qa-native-parity/f-text-filter-core.log) · [性能记录](perf.md#text-filters-with-100000-lines-per-side-november-25)

Windows x64 通过 612 项常规回归，包括原生应用 321 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 226 项和 Tauri 前端 60 项。原生专项通过界面应用规则，核对过滤后末行的差异块复制与撤销，并用临时配置验证跨标签应用及重开。另有 8 项手动或诊断用例默认跳过。[原生专项](../.tmp/qa-native-parity/f-text-filter-native-verified-targeted.log) · [原生回归](../.tmp/qa-native-parity/f-text-filter-native-verified.log) · [独立对齐](../.tmp/qa-native-parity/f-text-filter-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-text-filter-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-text-filter-frontend.log)

### 多级目录排除规则

多级排除规则按路径段保留花括号选项，例如 `{src,lib}/{Debug,Release}/{cache,build}/`。每个路径段只测试本段选项，`**` 仍可匹配零级或多级路径。规则需要在分支中改变路径分隔符时，继续按原有语法解析。Tauri 和 GPUI 使用同一套匹配器。[实现](../crates/ccmp-fs/src/patterns.rs)

12,005,760 组新旧判定一致。16 组二选一路径规则的准备 P95 从 143.52 ms 降到 0.008 ms。该样本测量规则处理，目录读取另有计时。[规则性能数据](perf.md#independent-alternatives-in-directory-paths-november-25)

真实临时目录回归确认，被多级规则筛除的子树不进入首屏结果，也不占扫描条目上限。Windows x64 共通过 596 项常规回归，包括原生应用 315 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 216 项、Tauri 前端 60 项。[原生回归](../.tmp/qa-native-parity/f-brace-path-native.log) · [独立对齐](../.tmp/qa-native-parity/f-brace-path-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-brace-path-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-brace-path-frontend.log)

### 编辑器的 Tab 焦点导航

Windows 上用 `Ctrl+M` 切换当前栏的 Tab 焦点导航。打开后，`Tab` 和 `Shift+Tab` 移到下一个或上一个控件。交换左右栏时，模式随原编辑器移动。还可以按 `Esc` 后在两秒内临时用 Tab 离开编辑区。超时或在同一栏按其他非修饰键后恢复原有缩进行为。显式打开焦点导航时，`Esc` 保留该模式。帮助面板列出两种按法。[键盘处理](../apps/native-prototype/src/selection_history.rs) · [本机 CodeMirror 参考](../.tmp/qa-native-parity/f-tab-focus-codemirror.log)

三项无窗专项覆盖普通与对齐视图的焦点迁移、两栏状态隔离、撤销、同一文件重载和新文件替换。重载保留该栏模式，新输入使用默认模式。Windows x64 共通过 594 项常规回归，包括原生应用 315 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 214 项和 Tauri 前端 60 项。另在本机 Meld GIO 验证了带中文、保留字符及尾点的文件 URI 往返。[焦点专项](../.tmp/qa-native-parity/f-tab-focus-verified-targeted.log) · [原生全量](../.tmp/qa-native-parity/f-tab-focus-native.log) · [独立对齐](../.tmp/qa-native-parity/f-tab-focus-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-tab-focus-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-tab-focus-frontend.log) · [Meld GIO](../.tmp/qa-native-parity/f-tab-focus-meld-gio.log)

10 万行双栏无窗专项通过。两轮各以映射滚动和精确对齐的相反顺序运行，每种模式每轮采集 70 次滚动和 20 次编辑。960×600、关闭折行时，同步滚动处理 P95 为 0.0023–0.0035 ms，滚动绘制 P95 为 2.17–3.08 ms，编辑到绘制 P95 为 16.58–22.20 ms。计时通过测试时钟推进 80 ms 防抖。Windows 实窗端到端性能仍待验收。[原始样本](../.tmp/qa-native-parity/f-tab-focus-headless.json)

### 目录排除规则的输入与恢复

GPUI 和 Tauri 的目录排除输入都支持逗号分隔。`*.{log,tmp}`、`*.[a,b]` 和 `表\,格.txt` 各保留为一条规则。已有的 `*.log` 继续按文件名匹配。`build/` 会跳过任意层级下同名目录。`src/**/cache/` 会跳过根目录下 `src` 内各层的 `cache` 目录。`*` 在路径规则中只匹配同一级名称，`**` 可匹配多级路径。两版都沿用已有的排除设置格式，重开比较时仍可采用保存的规则。[共用输入样本](../tests/fixtures/folder-exclusions.json) · [匹配实现](../crates/ccmp-fs/src/patterns.rs)

被排除的目录在扫描器进入子树前移除。首批预览与完整结果使用相同的规则，排除项不会消耗条目上限。两版在目录打开时应用当前偏好，正在扫描时修改规则会保留最新设置。[目录扫描器](../crates/ccmp-fs/src/lib.rs)

TypeScript 和 Rust 在 25,000 组包含多层括号、转义、中文、emoji 和多种换行符的输入上输出一致。另以递归参考实现核对 171,360 组路径匹配。GPUI 的两个专项分别验证在目录列表按 Enter 应用规则，以及只重扫当前标签并保留后台扫描。Windows x64 通过 592 项常规回归，包括原生应用 313 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 214 项、Tauri 前端 60 项。常规计数未包含手动专项。Tauri 前端生产构建通过。[规则对照](../.tmp/qa-native-parity/f-path-exclusions-parser-probe.log) · [GPUI 专项](../.tmp/qa-native-parity/f-path-exclusions-targeted.log) · [GPUI 全量](../.tmp/qa-native-parity/f-path-exclusions-native.log) · [对齐回归](../.tmp/qa-native-parity/f-path-exclusions-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-path-exclusions-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-path-exclusions-front.log) · [前端构建](../.tmp/qa-native-parity/f-path-exclusions-frontend-build-host.log)

### 上一轮文件名排除规则与扫描性能

每次扫描先准备文件名排除模式。首屏探查、各侧遍历与最终列表共用这组模式。忽略大小写时，每个文件名的标准化结果同时用于筛选和匹配路径。星号匹配改为迭代处理。普通名称、前缀和后缀使用字符串匹配。[共享目录扫描器](../crates/ccmp-fs/src/lib.rs)

在 1,344,800 组包含字符类、转义、花括号、中文、emoji 和大小写选项的对照中，新旧匹配器结果一致。目录库 27 项回归通过，包括首屏与最终结果的一致性、连续星号、取消扫描、条目上限及两侧实际路径。[匹配对照](../.tmp/qa-native-parity/f-folder-glob-differential.log) · [扫描回归](../.tmp/qa-native-parity/f-folder-glob-fs-tests.log)

Windows x64 通过 588 项常规回归，包括原生无窗 313 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 211 项、Tauri 前端 59 项。目录库用例包含在共享 Rust 计数中。[原生回归](../.tmp/qa-native-parity/f-folder-glob-native.log) · [独立对齐](../.tmp/qa-native-parity/f-folder-glob-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-folder-glob-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-folder-glob-front.log)

同一 Release 配置在 F 盘现有每侧 10 万文件样本上交叉运行。开启排除规则的全内容重复扫描 P95 从 2.93 秒降到 2.42 秒，枚举 P95 从 710 ms 降到 188 ms。两版每轮都找到 500 处差异，测量后复核了样本字节。[性能记录](perf.md#reusing-directory-exclusion-patterns-november-25)

### 编辑器组合字符删除

单光标的 Delete 和 Backspace 按 Tauri 所用的 CodeMirror 规则处理组合重音、带连接符的 emoji、国旗和异体字选择符。Delete 会带上后随的组合标记。Backspace 可以逐个撤去重音标记，并按参考规则处理组合 emoji。普通字符使用原生按键处理。组合删除直接定位 UTF-8 字节范围，作为一次原生撤销操作提交。[共享样本](../tests/fixtures/editor-character-delete.json) · [删除范围实现](../apps/native-prototype/src/character_delete/clusters.rs)

对照 1,114,112 个码位的扩展字符属性和 153,508 组删除范围，结果与仓库锁定的 CodeMirror 一致。独立 Release 测量在 4,300,000 字节的纯 ASCII Rope 中检查 100,000 个删除位置，每组中位数 7.49 ms、P95 10.70 ms。计时覆盖范围检查。[对照与计时](../.tmp/qa-native-parity/f-character-delete-differential.log)

26 组共享用例在 Tauri 的 CodeMirror 及原生普通、差异对齐视图运行，检查删除后文本、光标、撤销和重做。另用 UTF-8 BOM 与混合 CRLF／CR／LF 样本，验证只读保护以及删除、保存、撤销并再次保存后的原始字节。Windows x64 共通过 586 项常规回归，含原生无窗 313 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 209 项、Tauri 前端 59 项。Tauri 前端生产构建通过。[按键与写盘专项](../.tmp/qa-native-parity/f-character-delete-targeted.log) · [原生回归](../.tmp/qa-native-parity/f-character-delete-native.log) · [对齐](../.tmp/qa-native-parity/f-character-delete-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-character-delete-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-character-delete-front.log) · [前端构建](../.tmp/qa-native-parity/f-character-delete-frontend-build-host.log)

### 编辑器 Esc 与查找面板

在文本栏中按 Esc，单选区收回到光标位置，多选区先保留主选区。单栏查找打开时，先关闭当前栏的查找面板。全窗查找打开且焦点在编辑器中时，先处理选区，再关闭查找。普通编辑器和差异对齐视图都通过中文和 emoji、反向选区、选区撤销及原文件字节检查。[编辑器事件](../apps/native-prototype/src/ui.rs) · [Esc 回归](../.tmp/qa-native-parity/f-escape-targeted.log)

Windows x64 共通过 583 项常规回归，包括原生无窗 311 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 209 项、Tauri 前端 58 项。原生套件有 6 项需显式运行的专项，本轮未计入。[原生回归](../.tmp/qa-native-parity/f-escape-native.log) · [对齐](../.tmp/qa-native-parity/f-escape-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-escape-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-escape-frontend.log)

### 当前目录应用新规则

在「偏好」修改忽略大小写、忽略链接、浅比较或排除规则时，当前打开的目录自动重扫。浅比较使用新的时间容差。重扫中再次修改会取消旧扫描，只保留最后一组规则。取消在当前读盘操作返回后的检查点生效，已提交的复制与删除继续完成。取消的扫描保留上次发布的版本和列表，最终扫描完成后按路径恢复仍存在的选中项、标记和视口位置。新扫描会使旧的复制或删除预览失效。后台标签切回时复用原扫描，下一次手动刷新使用新默认值。ISO 时间与权限列更改即时显示。[目录工作区](../apps/native-prototype/src/folder_view.rs) · [共享刷新](../crates/ccmp-service/src/folder.rs) · [偏好](../apps/native-prototype/src/preferences.rs)

Windows x64 通过 582 项常规回归，包括原生应用 310 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 209 项、Tauri 前端 58 项。另单跑了其中 23 项目录与归档用例。回归检查取消时保持已发布的目录版本、后台标签的缓存、显示偏好与扫描规则的区分、最终过滤规则生效，以及旧写入预览作废。F 盘 10 万文件样本的后台取消延迟见[性能记录](perf.md#cancelling-an-active-directory-scan-on-f-november-25)。[目录与归档专项](../.tmp/qa-native-parity/f-cancel-rescan-targeted.log) · [原生回归](../.tmp/qa-native-parity/f-cancel-rescan-native.log) · [对齐](../.tmp/qa-native-parity/f-cancel-rescan-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-cancel-rescan-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-cancel-rescan-front.log)

### 三方合并日志

记录自动合并、按侧批量合并和结果文件保存的状态。每条记录出现时，自动展开所属标签的底部日志，后台标签收到记录时仍保留当前工作区。每个合并标签保留最近 200 条带时间的记录。面板可关闭或清空，复制时按记录出现的顺序输出。[记录逻辑](../apps/native-prototype/src/merge_workspace.rs) · [工作区底部面板](../apps/native-prototype/src/ui.rs)

Windows x64 通过 580 项常规回归，其中原生应用 309 项、独立对齐 5 项、共享 Rust 和 Tauri 后端 208 项、Tauri 前端 58 项。原生套件另外单跑了其中 8 项三方合并用例。日志回归检查 960×600 布局、点击关闭后记录保留、200 条留存边界、后台合并标签隔离，以及自动合并输出、保存冲突、另存恢复及复制和清空。[合并专项](../.tmp/qa-native-parity/f-merge-log-parity-merge-tests.log) · [原生回归](../.tmp/qa-native-parity/f-merge-log-parity-native-regression.log) · [对齐](../.tmp/qa-native-parity/f-merge-log-parity-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-merge-log-parity-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-merge-log-parity-front.log)

### 取消目录的首次扫描

打开比较期间，工作区工具栏提供「取消打开」。离开发起比较的页面也会取消该页面已经失效的操作。共享扫描器在读取目录条目、打开文件和读取数据块时检查取消状态，归档解包也会在读取数据块时检查。取消会移除预览，只有完成的扫描才可能登记为可写会话。处理完取消请求后继续打开队列中的下一项。[归档取消细节](#打开归档时的取消与超时)

Windows x64 共通过 579 项常规回归，包括原生版 308 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 208 项、Tauri 前端 58 项。新增用例点击工具栏按钮，验证迟到的目录结果被释放、下一组文本正常打开。切换标签测试确认旧预览取消、未保存的编辑保留。另有两项后端测试分别验证扫描工作停止和会话未登记。[原生回归](../.tmp/qa-native-parity/f-folder-cancel-native-regression.log) · [对齐](../.tmp/qa-native-parity/f-folder-cancel-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-folder-cancel-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-folder-cancel-front.log)

### 图片缩放和动图

两侧分别保留缩放倍率。从「适应窗口」使用滚轮或工具栏缩放时，从该栏上次的倍率继续。Ctrl+滚轮只调节倍率，普通滚轮仍可平移。动图使用 GPUI 的帧调度，替换图片时从首帧开始，切到像素差异图后停止请求后续帧。像素差异按首帧计算，解码超过帧数或像素预算时仍可比较首帧。[图片工作区](../apps/native-prototype/src/image_view.rs)

Windows x64 通过 576 项常规回归，包括原生应用 307 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。图片专项 6 项覆盖缩放、平移、动图帧调度、差异图、刷新和失败恢复。动图回归检查无窗布局是否请求后续帧，Windows GPU 呈现和高 DPI 仍待验收。[图片专项](../.tmp/qa-native-parity/f-image-parity-final-targeted.log) · [原生回归](../.tmp/qa-native-parity/f-image-parity-final-regression.log) · [对齐](../.tmp/qa-native-parity/f-image-parity-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-image-parity-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-image-wheel-front.log)

另有 6 项无窗专项通过。两轮 10 万行双栏编辑到差异绘制 P95 为 18.99 和 16.68 ms，80 ms 防抖由测试时钟推进。F 盘每侧 10 万文件的第一次打开在 569 ms 画出首个确认差异，完整扫描用时 421.04 秒，其中目录遍历 61.66 秒，内容比较 359.27 秒。后五次完整扫描 P95 为 2.74 秒。各轮沿用 Windows 当时的缓存，首次耗时为单次样本。[双栏逐次计时](../.tmp/qa-native-parity/f-image-parity-final-headless.json) · [目录和其他专项](../.tmp/qa-native-parity/f-image-parity-final-diagnostics.log)

### 跨标签的全窗查找

全窗查找的输入和选项随窗口保留。用 Ctrl+Tab 切换时，打开的查找面板跟到当前文本标签，并按该标签的文档版本重新查找。关闭面板后重新打开会取回上次的输入和选项。切换到二进制视图时暂停查找，回到文本视图后恢复。切换或关闭标签会取消旧标签的结果和导航任务。[查找状态](../apps/native-prototype/src/search_workspace.rs) · [标签切换](../apps/native-prototype/src/workbench.rs)

原生键盘回归通过输入后立即切换标签、关闭再打开查找面板、以及关闭当前标签后三个操作，核对每一步的实际选中范围。[回归输出](../.tmp/qa-native-parity/f-window-search-final-tab.log)

Windows x64 原生 Release 套件通过 305 项常规测试，另有 6 项手动专项。查找相关的 20 项通过了专项验证，Tauri 前端的 58 项回归通过。常规原生用例使用 Windows 系统临时目录存放样本，构建和报告位于 F 盘。[原生套件](../.tmp/qa-native-parity/f-window-search-final-regression-system-temp.log) · [查找专项](../.tmp/qa-native-parity/f-window-search-final-search.log) · [Tauri 前端](../.tmp/qa-native-parity/f-window-search-front.log)

### 查找、替换与键盘操作

各文档分别保留查找词、替换文字与匹配选项，交换左右栏时仍跟随原文档。全窗查找保留自己的条件。关闭单栏查找面板后，F3、Shift+F3、Ctrl+G 和 Ctrl+Shift+G 仍可在当前文档定位。后台按当前文档版本查找下一处或上一处，面板关闭时跳过结果列表和高亮计算。切换标签或更改文档时取消旧定位。

用选区发起查找时沿用 CodeMirror 的 100 个 UTF-16 单元上限，并将选中的换行转义为 `\n`。用新选区生成查找词时清空替换文字，保留匹配选项。替换框回车执行一次替换命令，写入受文档版本和只读状态检查约束，并可通过编辑器撤销。[实现](../apps/native-prototype/src/search_workspace.rs) · [查找专项 19 项](../.tmp/qa-native-parity/f-search-parity-search.log)

Windows x64 共通过 573 项常规回归，包括原生应用 304 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。原生应用套件使用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0` 编译，样本写入 F 盘项目临时目录。[原生应用](../.tmp/qa-native-parity/f-search-parity-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-search-parity-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-search-parity-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-search-parity-front.log)

六项无窗专项通过，覆盖目录首屏、目录分页、批量缩进、语言导航和 10 万行双栏。960×600、关闭折行且开启精确对齐时，两轮同步滚动处理 P95 为 0.0049 ms、0.0059 ms，滚动绘制 P95 为 4.50 ms、3.94 ms，编辑到绘制 P95 为 20.22 ms、25.51 ms。80 ms 防抖由测试时钟推进。F 盘 10 万文件样本的第一处已确认差异在首轮 38.22 ms 时显示，全内容扫描在 21.64 秒完成，随后五轮为 2.97–3.44 秒。各轮使用 Windows 当时的文件缓存。[双栏原始样本](../.tmp/qa-native-parity/f-search-parity-headless.json) · [六项专项输出](../.tmp/qa-native-parity/f-search-parity-diagnostics.log)

### GSS、Stylus、Textile、Jade／Pug 与 Nginx

这些格式已支持着色、语法移动和扩选。GSS、Stylus 和 Nginx 接入回车与选区重缩进。Jade 和 Pug 共用解析器，覆盖属性、插值和嵌入 JavaScript。Nginx 沿用 Tauri 的完整路径规则，可识别 Nginx 目录下的 `site.conf` 等配置文件。[共享回归样本](../tests/fixtures/editor-legacy-modes.json)

全量对照使用当前 Tauri 锁定的 CodeMirror 模式，共 2,413 份文档、42,237 段语法标记、903,972 组移动与扩选序列和 5,703 处行首缩进，全部一致。另用 939 份 GSS、Stylus、Textile 和 Jade／Pug 样本以及 Nginx 专项复查未闭合的标记、中文、emoji 与跨行状态。涉及 UTF-16 代理对内部的参考偏移投影到有效的 Unicode 字符边界。[全量对照](../.tmp/qa-native-parity/f-nginx-final-full-audit.log) · [样式与模板压力对照](../.tmp/qa-native-parity/f-last-modes-stress-final.log) · [Nginx 专项](../.tmp/qa-native-parity/f-nginx-audit.log)

Windows x64 通过 570 项常规回归，包括原生应用 301 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。原生回归验证 70 个树解析入口和 166 个流式解析入口，覆盖清单全部 236 个样本。应用测试使用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0`。工具隔离环境影响了临时目录的路径解析。同一份测试程序在普通 Windows 进程中使用 F 盘临时目录后通过，包括目录确认和本机 Git、Mercurial 用例。7-Zip 安装路径已核对，共享归档套件通过。[原生回归](../.tmp/qa-native-parity/f-nginx-final-native-host.log) · [独立对齐](../.tmp/qa-native-parity/f-nginx-final-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-nginx-final-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-nginx-final-front.log)

10 万行双栏的无窗专项通过。在 960×600、关闭折行且开启精确对齐时，两轮同步滚动处理 P95 为 0.0031 ms 和 0.0035 ms，滚动绘制 P95 为 2.14 ms 和 2.54 ms，编辑到绘制 P95 为 17.49 ms 和 16.03 ms。80 ms 防抖由测试时钟推进。实窗性能项目仍待验收。[原始样本](../.tmp/qa-native-parity/f-nginx-final-headless.json)

另外四项专项通过，覆盖 10 万项目录平铺分页、3 万行重缩进、9 万行流式导航索引和密集 HTML 的导航。目录分页专项使用内存条目。[专项输出](../.tmp/qa-native-parity/f-nginx-final-diagnostics.log)

### CoffeeScript、Crystal、LiveScript、SAS、VB.NET 和 VBScript

新增六个文件名关联，支持语法着色、移动和扩选。CoffeeScript、Crystal、LiveScript、VB.NET 和 VBScript 加入回车缩进与选区重缩进。两版共用的样本包含 CoffeeScript 的制表宽度和多行字面量、Crystal 的插值与宏、LiveScript 正则、SAS 的 DATA 步骤与 Unicode、Visual Basic 的大小写和分支缩进。[共享样本](../tests/fixtures/editor-legacy-modes.json)

全量对照使用 Tauri 当前加载的 CodeMirror 模式。2,149 份文档中的 36,990 段语法标记、774,915 组移动与扩选序列、5,056 处缩进均一致。另用 978 份文档压力检查六种新增语言，涉及 UTF-16 代理对内部的参考位置均投影到有效的 Unicode 字符边界。[全量对照](../.tmp/qa-native-parity/f-final-scripts-full-audit.log) · [压力对照](../.tmp/qa-native-parity/f-final-scripts-stress.log)

Windows x64 通过 570 项常规回归，包含原生应用 301 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项和 Tauri 前端 58 项。原生测试使用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0`，写盘样本位于 Windows 临时目录。[原生回归](../.tmp/qa-native-parity/f-final-scripts-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-final-scripts-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-final-scripts-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-final-scripts-front.log)

10 万行双栏的无窗专项通过。960×600、关闭折行且开启精确对齐时，两轮滚动绘制 P95 为 3.47 ms 和 2.36 ms，编辑到绘制 P95 为 16.62 ms 和 16.48 ms。测试时钟推进 80 ms 防抖，真实窗口端到端对照待验收。[原始样本](../.tmp/qa-native-parity/f-final-scripts-headless.json)

### Erlang、Julia、Perl 等语言的编辑支持

本轮补齐 Erlang、Julia、Perl、Dylan、Oz、mIRC、IDL 和 Puppet 的着色、跳转与扩选，增加 11 个文件名关联。Erlang、Julia 和 Oz 同步接入回车及重缩进。用例涵盖 Erlang 的 `when` 与分支、Julia 的嵌套注释及类型参数、Perl 的 heredoc 与替换、Dylan 的多行注释、Oz 的声明签名、mIRC 的脚本区段、IDL 的双引号转义和 Puppet 的变量插值。

1,890 份文本中的 31,480 段语法标记、678,147 组跳转与扩选序列、4,047 处缩进与仓库锁定的 CodeMirror 一致。另用 1,297 份文本压力检查新增格式，包含未闭合的字面量和 Unicode 代理对边界。共享回归输入可用 `node scripts/qa/editor-legacy-fixtures.mjs` 生成。[共享样本](../tests/fixtures/editor-legacy-modes.json) · [全量对照](../.tmp/qa-native-parity/f-extended-legacy-full-audit.log) · [压力对照](../.tmp/qa-native-parity/f-extended-legacy-stress.log)

Windows x64 通过 570 项常规回归，包括原生应用 301 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。Perl 用例在超过 128 行的 heredoc 内修改结束标记，检查导航缓存恢复为代码模式，并在撤销后恢复原选择范围。原生测试使用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0`，写盘样本位于 Windows 临时目录。[原生回归](../.tmp/qa-native-parity/f-extended-legacy-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-extended-legacy-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-extended-legacy-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-extended-legacy-front.log)

10 万行双栏的无窗专项通过。960×600、关闭折行、开启精确对齐时，两轮滚动绘制 P95 为 2.40 ms 和 2.37 ms，编辑到绘制 P95 为 18.61 ms 和 17.77 ms。80 ms 防抖由测试时钟推进，真实窗口端到端对照待验收。[原始样本](../.tmp/qa-native-parity/f-extended-legacy-headless.json)

### COBOL、Elm 与语言模式对照

本轮补齐 Asterisk、COBOL、ECL、Eiffel、Elm、MUMPS、Pig、Q、Smalltalk、Velocity 和 Yacas 的语法着色、移动与扩选，共增加 12 个文件名关联。具备缩进规则的语言同时接入回车和重缩进。COBOL 固定列按当前制表宽度和 UTF-16 列判断，宽度变化时更新语法高亮和导航缓存。

Tauri 的 Yacas 分词器遇到未知字符时会抛出分词未前进的错误。加载层现在推进输入并保留错误标记，中文和 emoji 后的公式仍可解析。原生版在这类输入上也继续分词。已使用前端正式构建核对加载入口。[加载代码](../apps/desktop/src/editorLanguage.ts) · [前端构建](../.tmp/qa-native-parity/f-legacy-dialects-tauri-front-build.log)

使用同一组 1,553 份文本对照原生与 CodeMirror，25,452 段语法标记、551,640 组移动与扩选序列和 3,434 处缩进均一致。新增格式专项包含 465 份文本，并在三种制表宽度下校验 COBOL 固定列和 Unicode 边界。共享导航及回车缩进用例可用 `node scripts/qa/editor-legacy-fixtures.mjs` 重新生成。[共享样本](../tests/fixtures/editor-legacy-modes.json) · [全量对照](../.tmp/qa-native-parity/f-legacy-dialects-full-audit.log)

Windows x64 通过 569 项常规回归，包括原生应用 300 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。回归涵盖 Smalltalk 空行回车保留缩进、COBOL 切换制表宽度后扩选范围变化和 Yacas 错误字符后的语法导航。原生测试使用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0`，写盘样本位于 Windows 临时目录。[原生回归](../.tmp/qa-native-parity/f-legacy-dialects-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-legacy-dialects-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-legacy-dialects-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-legacy-dialects-front.log)

10 万行双栏的无窗专项通过。960×600、关闭折行、开启精确对齐时，两轮滚动绘制 P95 为 2.23 ms 和 2.36 ms，编辑到绘制 P95 为 17.47 ms 和 17.09 ms。80 ms 防抖由测试时钟推进，真实窗口端到端对照待验收。[原始样本](../.tmp/qa-native-parity/f-legacy-dialects-headless.json)

### Tcl、Haxe、Dart、Scala、Squirrel 和 Objective-C++

新增六种源码格式的语法着色、结构跳转和扩选，回车与重缩进接入对应的语言规则。原生编辑器复用同一套逐行分词状态。对照覆盖 Tcl 的跨行注释与变量、Haxe 的局部作用域和成员、Dart 的插值和原始字符串、Scala 的嵌套注释和多行字符串、Squirrel 的声明和预处理行，以及 Objective-C++ 的构造函数和原始字符串。

从仓库根目录运行 `node scripts/qa/editor-legacy-fixtures.mjs` 可重新生成样本。使用 `--audit` 时，全量对照 1,088 份文本、16,962 段语法标记、383,505 组移动与扩选序列及 2,477 个缩进位置。结果与仓库锁定的 CodeMirror 模式一致，包含 UTF-16 代理对投影到 UTF-8 字节边界的情况。[共享样本](../tests/fixtures/editor-legacy-modes.json) · [对照日志](../.tmp/qa-native-parity/f-additional-source-full-audit.log)

Windows x64 通过 568 项常规回归，包括原生应用 299 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。原生测试使用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0` 控制 LLVM 内存用量，写盘用例使用 Windows 临时目录。[原生回归](../.tmp/qa-native-parity/f-additional-source-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-additional-source-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-additional-source-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-additional-source-front.log)

10 万行双栏的无窗专项通过。960×600、关闭折行、开启精确对齐时，两轮滚动绘制 P95 为 3.12 ms 和 2.29 ms，编辑到绘制 P95 为 18.26 ms 和 17.77 ms。80 ms 防抖由测试时钟推进，计时来自 GPUI 测试平台。两版的真实 Windows 窗口端到端对照待验收。[原始样本](../.tmp/qa-native-parity/f-additional-source-headless.json)

### Scheme、Sieve、Factor、XQuery 和 TTCN-3

原生版增加 14 个文件名关联，支持 Scheme、Sieve、Factor、XQuery、TTCN-3 源码与配置的语法着色、移动和扩选。Scheme 和 Sieve 支持上下文缩进。共享用例覆盖 Scheme 的数字和表达式注释、Sieve 的多行文本、Factor 的词汇和栈签名、XQuery 的 XML 标签和嵌入表达式，以及 TTCN-3 的位串、命令和日志配置。XQuery 未闭合的变量名会在当前行结束，后续行仍可编辑和导航。[共享样本](../tests/fixtures/editor-legacy-modes.json)

用当前 Tauri 实际加载的 CodeMirror 模式对照 836 份文档。287,394 组光标序列投影到有效 Unicode 字符边界后全部一致，另核对了 12,773 个语法范围及类型、1,500 处行首缩进。本轮新增格式占 255 份文档。[全量对照](../.tmp/qa-native-parity/f-scripting-mode-full-audit.log) · [新增格式对照](../.tmp/qa-native-parity/f-scripting-mode-audit.log)

Windows x64 通过 568 项常规回归，包含原生应用 299 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项和 Tauri 前端 58 项。原生测试程序采用 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0` 降低 LLVM 内存用量，写盘用例使用 Windows 系统临时目录。10 万行双栏编辑、同步滚动和精确对齐的无窗专项另行通过。[原生应用](../.tmp/qa-native-parity/f-scripting-mode-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-scripting-mode-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-scripting-mode-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-scripting-mode-front.log) · [无窗原始数据](../.tmp/qa-native-parity/f-scripting-mode-headless.json)

### Swift、D、Modelica 和 Cython

原生版为这四种语言增加 6 个文件名关联，支持按语法移动、扩选、着色和上下文缩进。共享样本覆盖 Swift 嵌套注释与插值、D 跨行注释和括号、Modelica 声明与方程段，以及 Cython 装饰器、格式化字符串和块结构。Cython 在切换制表宽度后更新语法导航及高亮缓存，保留编辑内容。[共享样本](../tests/fixtures/editor-legacy-modes.json)

使用当前 Tauri 实际加载的 CodeMirror 模式对照 581 份文档，核对 191,754 组光标序列、9,198 个语法范围及类型和 1,112 处行首缩进。光标序列投影到有效 Unicode 字符边界，并按可显示的非负列数比较缩进。所有对照一致。本轮四种语言占 124 份文档，包含 2、4、8 列制表宽度的 Cython 样本。[全量对照](../.tmp/qa-native-parity/f-source-cython-full-audit.log) · [新增语言对照](../.tmp/qa-native-parity/f-source-cython-audit.log)

Windows x64 通过 567 项常规回归，包含原生应用 298 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项和 Tauri 前端 58 项。原生测试程序以 `-C opt-level=1 -C codegen-units=8 -C llvm-args=-import-instr-limit=0` 编译，降低本机 LLVM 的内存用量。便携 EXE 使用仓库的默认 Release 配置。[原生应用](../.tmp/qa-native-parity/f-source-cython-regression.log) · [独立对齐](../.tmp/qa-native-parity/f-source-cython-aligned.log) · [Rust 工作区](../.tmp/qa-native-parity/f-source-cython-host-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-source-cython-front.log)

10 万行双栏编辑和同步滚动的无窗专项也已通过，覆盖行映射与精确对齐两个视图。专项使用上述测试构建及虚拟防抖时钟，实窗耗时和同机 A/B 仍待验收。[无窗测试结果](../.tmp/qa-native-parity/f-source-cython-headless.log) · [原始样本](../.tmp/qa-native-parity/f-source-cython-headless.json)

### LaTeX、Haskell、DTD、Mbox、RPM Spec、Mathematica 和 Z80

原生编辑器为这七种格式增加 12 个文件名关联，支持语法移动、扩选和着色。DTD 支持回车及选区重缩进。`.m` 按当前 Tauri 文件关联使用 Mathematica。共享测试覆盖 LaTeX 命令参数、公式和空行，Haskell 嵌套注释和字符串续行，Mbox 折叠标题，Mathematica 数值与命名模式，以及 Z80 指令与寄存器。跨行状态随编辑后的缓存更新。[共享样本](../tests/fixtures/editor-legacy-modes.json)

Tauri 实际语言模式与原生索引对照 214 份文档，共 72,276 组光标序列、2,529 个语法范围及类型和 146 处 DTD 行首缩进。光标序列投影到 Unicode 字符边界、行首缩进按可显示的非负列数比较，结果均一致。[对照日志](../.tmp/qa-native-parity/f-document-mode-audit.log)

Windows x64 Release 通过 564 项常规回归，包含原生应用 295 项、独立对齐 5 项、共享 Rust 与 Tauri 后端 206 项、Tauri 前端 58 项。十万行双栏无窗专项另行通过。两轮编辑到测试绘制 P95 为 16.57–28.35 ms，同步滚动处理 P95 为 0.0023–0.0068 ms，含绘制的滚动 P95 为 2.27–4.14 ms。测试时钟推进 80 ms 防抖，Windows 实窗呈现待测。[原生与对齐](../.tmp/qa-native-parity/f-document-mode-final-native.log) · [Rust 工作区](../.tmp/qa-native-parity/f-document-mode-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-document-mode-front.log) · [无窗性能数据](../.tmp/qa-native-parity/f-document-mode-perf.json)

### APL、ASN.1、Brainfuck、Common Lisp、Forth、SPARQL、Turtle 和 Web IDL

原生编辑器增加 16 个文件名关联，支持按语法移动、扩选和着色。Common Lisp、SPARQL 和 Turtle 还按上下文缩进。跨行注释和文字保留各自的分词状态，Forth 在前面的定义改动后重新识别后面的名称。两端共用 19 个导航样本和 14 个回车及重缩进样本。[共享样本](../tests/fixtures/editor-legacy-modes.json)

使用 Tauri 实际加载的语言模式核对 243 份文档。77,055 组光标序列投影到有效字符边界后全部一致，含 341 次落在 UTF-16 代理对内部的参考偏移。另核对 4,025 个语法范围与类型，以及 399 处行首缩进，均一致。[逐位置对照](../.tmp/qa-native-parity/f-legacy-audit.log)

Windows x64 Release 通过 562 项常规回归，包含原生应用 293 项、独立对齐 5 项、Rust 工作区 206 项和 Tauri 前端 58 项。十万行双栏专项的编辑到无窗绘制 P95 为 18.91–21.72 ms，测试时钟推进 80 ms 防抖。同步滚动处理 P95 为 0.0040–0.0044 ms，滚动的无窗绘制 P95 为 2.74–3.55 ms。[原生与对齐](../.tmp/qa-native-parity/f-legacy-native-final.log) · [Rust 工作区](../.tmp/qa-native-parity/f-legacy-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-legacy-front.log) · [无窗性能数据](../.tmp/qa-native-parity/f-legacy-text-perf.json)

从仓库根目录复跑相关用例：

```powershell
& "$env:USERPROFILE/.cargo/bin/cargo.exe" test --locked --offline --release --target x86_64-pc-windows-msvc --target-dir .tmp/qa-native-parity/structure-release-target --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview legacy_
node --test --test-name-pattern 'Legacy language navigation' apps/desktop/tests/editor-structure.test.mjs
```

### Markdown 粘贴链接

在 Markdown 中选中纯文本后粘贴网址，原生版会把选中文字保留为链接标题。支持 `https://`、`http://`、`mailto:`、`xmpp:` 和 `www.` 开头的内容，`www.` 会补上 `https://`。代码、已有链接和跨语法边界的选区使用普通粘贴规则。语法检查使用 5 ms 预算，超时或进入大文件模式时使用普通粘贴。

两版使用 95 个样本核对替换后的文本和选区锚点，覆盖标题、列表、引用、转义、实体、代码块、中文、emoji 和正反向选区。Windows 无窗回归从快捷键、右键菜单及文本输入处理器触发粘贴。一次撤销恢复原文和选区，重做后重新选中链接标题。普通双栏和精确对齐双栏都逐字节核对了保存和撤销保存后的 BOM 与混合换行。[共享样本](../tests/fixtures/editor-markdown-paste.json) · [原生与对齐](../.tmp/qa-native-parity/f-markdown-link-native.log) · [Tauri 前端](../.tmp/qa-native-parity/f-markdown-link-front.log)

本轮 Windows x64 Release 通过 556 项常规回归，包含原生应用 289 项、独立对齐 5 项、Rust 工作区 206 项和 Tauri 前端 57 项。[Rust 工作区](../.tmp/qa-native-parity/f-markdown-link-workspace.log)

十万行双栏无窗专项通过。两轮编辑到无窗绘制的 P95 为 14.76–24.07 ms，使用测试时钟推进防抖。[原始样本](../.tmp/qa-native-parity/f-markdown-link-text-perf.json)

### 标签与模板分隔符补全

普通双栏和精确对齐双栏都支持标签补全。输入 `>` 可以补上结束标签，输入 `</` 可以补完当前标签名。覆盖 HTML、Vue、XML、SVG、JSX、TSX，及 Markdown、PHP、Handlebars、Jinja 和 Liquid 中的 HTML 内容。在 Jinja 或 Liquid 的 `{}` 中输入 `%` 会补成 `{%%}`，光标停在两个百分号之间。

两端用 311 个样本核对输入后的文本和光标，包含已有结束标签、内嵌 SVG 和 MathML、自闭合标签、JSX 片段、HTML 注释、CDATA、文本区域及模板代码。原生回归从平台输入入口验证两种视图的撤销、重做和保存，并逐字节核对 BOM 和混合换行。只读栏、粘贴和选区替换沿用原编辑操作。语法补全使用 5 ms 分析预算，超时或进入大文件模式时沿用普通输入。[共享样本](../tests/fixtures/editor-tag-input.json) · [原生与对齐](../.tmp/qa-native-parity/f-tag-native-final.log) · [Tauri 前端](../.tmp/qa-native-parity/f-tag-front.log)

本轮 Windows x64 Release 通过 551 项常规回归，包含原生应用 284 项、独立对齐 5 项、Rust 工作区 206 项和 Tauri 前端 56 项。[原生与对齐](../.tmp/qa-native-parity/f-tag-native-final.log) · [Rust 工作区](../.tmp/qa-native-parity/f-tag-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-tag-front.log)

十万行双栏无窗专项使用既有样本，两轮各执行每种视图 20 次编辑和 70 次滚动。各轮编辑到无窗绘制的 P95 为 22.21–29.66 ms，同步滚动处理 P95 为 0.003–0.005 ms。计时用测试时钟推进防抖，实窗呈现和两版同机对照尚未验收。[原始样本](../.tmp/qa-native-parity/f-tag-text-perf.json)

从仓库根目录复跑相关用例：

```powershell
& "$env:USERPROFILE/.cargo/bin/cargo.exe" test --locked --offline --release --target x86_64-pc-windows-msvc --target-dir .tmp/qa-native-parity/structure-release-target --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview tag_input
node --test apps/desktop/tests/editor-tag-input.test.mjs
```

### 普通括号与引号编辑

这一候选通过 546 项常规回归，包含原生应用 280 项、独立对齐 5 项、共享 Rust 工作区 206 项和 Tauri 前端 55 项，另通过 6 项原生专项。复用 F 盘已有文件且保留系统缓存。每侧 1 万文件首次全内容比较耗时 42.62 秒，随后五次为 0.36–0.40 秒。每侧 10 万文件前两次耗时 1,386.48 和 236.31 秒，随后四次为 2.45–2.55 秒。首次测量均超预算，十万文件首轮耗时中枚举占 126.80 秒，内容读取与比较占 1,259.53 秒。[原生与对齐](../.tmp/qa-native-parity/f-ml-editing-native.log) · [Rust 工作区](../.tmp/qa-native-parity/f-ml-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-ml-editing-front.log) · [目录逐次计时](../.tmp/qa-native-parity/f-ml-editing-special.log)

原生编辑器按 Tauri 当前配置逐字输入普通括号和引号。在已有 `call()` 的两个括号之间退格，只删除左括号，保留用户原有的右括号。原生回归还检查了撤销、重做，以及含中文、emoji、BOM 和混合换行的文件写盘结果。[原生工作区用例](../apps/native-prototype/src/workspace_tests.rs) · [Tauri 编辑用例](../apps/desktop/tests/editor-structure.test.mjs)

从仓库根目录复跑这一组跨编辑器回归：

```powershell
& "$env:USERPROFILE/.cargo/bin/cargo.exe" test --locked --offline --release --target x86_64-pc-windows-msvc --target-dir .tmp/qa-native-parity/structure-release-target --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview punctuation_edits_only_change_the_characters_requested
node --test --test-name-pattern="Typing opening punctuation" apps/desktop/tests/editor-structure.test.mjs
```

### ML 系列源码与回车缩进

OCaml（`.ml`、`.mli`、`.mll`、`.mly`）、F#（`.fs`）和 Standard ML（`.sml`、`.fun`、`.smackspec`）在两栏中支持按语法移动、扩选、着色及括号跳转。按各方言识别关键字、内置名称、嵌套注释、普通字符串与跨行原始字符串。`.sig` 仍按 Tauri 实际的文件关联打开为 ASCII Armor。

在 151 份输入的 9,111 个光标位置执行向左、向右和扩选。合并在同一坐标的连续停留后，27,333 组导航序列的终点与 CodeMirror 一致。另逐项核对 1,663 个记号的类型和范围，覆盖三套词表、中文、emoji、残缺的数字、括号和字符串。共享按键样本从实际原生编辑器入口回放。[按键用例](../tests/fixtures/editor-stream-navigation.json) · [固定导航](../.tmp/qa-native-parity/f-ml-fixed-oracle.log) · [混合输入](../.tmp/qa-native-parity/f-ml-mixed-oracle.log) · [固定输入分词](../.tmp/qa-native-parity/f-ml-fixed-styles.log) · [混合输入分词](../.tmp/qa-native-parity/f-ml-mixed-styles.log)

在带缩进的首行开头按 Enter，103 个文件名样本对应的 Tauri 语言直接继承原行的缩进。此前原生版会把部分文件的新行缩进清零。现在普通大小的这些文件保留原行的缩进列数，包含制表符时按显示列宽换算。测试包含首行文件起点、空括号、行中空白、跨行原始字符串、重新缩进及撤销。进入大文件显示模式后，继续使用 Tauri 的纯文本回车规则。[文件名样本](../tests/fixtures/editor-inherited-indent-files.json) · [缩进用例](../tests/fixtures/editor-stream-indent.json) · [Tauri 测试](../.tmp/qa-native-parity/f-ml-front.log)

### 目录文件名的可读性

深色主题中，原先选中一行再悬停，错误状态的文件名与背景的计算对比度约为 4.23∶1。现在选中行的底色叠加 4% 状态色，活动分栏仍使用青色边框。对实际绘制使用的颜色测试了七种状态、文件或目录、明暗主题、选中与悬停共 112 种组合，最低对比度为 4.65∶1。此数值衡量文件名和背景；真实窗口的字号、缩放及整体观感仍待验收。[原生测试与对比度](../.tmp/qa-native-parity/f-feature-contrast-native.log)

### Gherkin 场景与 Haxe 编译参数

原生版支持在 `.feature` 场景文件中按语法移动、扩选和着色。中文“功能”“场景大纲”“假如”、英文及其他语言的关键字取自 Tauri 安装的 Gherkin 词表。占位符、示例表的表头与正文、多行引文、标签和注释按上下文识别。`.hxml` 文件支持同样的编辑操作，识别编译选项、跨行单引号参数和注释。两种格式均在文件编辑后更新分词索引。

12 个共享样本覆盖 958 个光标起点。另对 356 个文档的 3,650 个起点核对本地化词表、Unicode 行分隔符及超长参数行。合计 13,824 组向左、向右和扩选序列，合并连续停在同一坐标的步骤后，终点均与 Tauri 一致。长行回归覆盖解析上限正好落入 emoji 的情形，确保后面的引号不会意外改变下一行的语法状态。[共享用例](../tests/fixtures/editor-stream-navigation.json) · [逐位置对照](../.tmp/qa-native-parity/f-feature-hxml-oracle.log) · [多语言与长行对照](../.tmp/qa-native-parity/f-feature-hxml-boundaries.log)

当时的 233 个样本中，原生树解析覆盖 70 个，按行分词覆盖 75 个，88 个尚待接入。可从仓库根目录运行以下命令复查当前清单。前端实际加载 CodeMirror 配置，同时检查扩展名和特殊文件名规则，原生测试检查编辑器的分派结果。[当前文件名样本](../tests/fixtures/editor-language-defaults.json)

```powershell
& "$env:USERPROFILE/.cargo/bin/cargo.exe" test --locked --offline --release --target x86_64-pc-windows-msvc --target-dir .tmp/qa-native-parity/structure-release-target --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview desktop_filename_navigation_coverage -- --nocapture
node --test apps/desktop/tests/editor-comments.test.mjs apps/desktop/tests/editor-structure.test.mjs
```

Windows x64 Release 的 541 项常规回归全部通过，包含原生应用 277 项、独立对齐 5 项、Rust 工作区 206 项和前端 53 项。另行执行的六项原生专项和两项服务专项全部通过。复用 F 盘既有 10 万文件样本时，本轮首次完整扫描为 2.94 秒。9 万行语法导航索引初建 P95 为 Gherkin 19.67 ms、HXML 18.09 ms，编辑末行后修复索引的 P95 分别为 0.0080 和 0.0063 ms。索引基准只计后台工作。[原生与对齐](../.tmp/qa-native-parity/f-feature-contrast-native.log) · [Rust 工作区](../.tmp/qa-native-parity/f-feature-hxml-workspace.log) · [Tauri 前端](../.tmp/qa-native-parity/f-feature-hxml-front.log) · [原生专项与原始计时](../.tmp/qa-native-parity/f-feature-contrast-special.log) · [服务专项](../.tmp/qa-native-parity/f-feature-hxml-service.log)

### 时序图与 Cypher 查询

时序图文件（`.msc`、`.mscin`、`.mscgen`、`.xu`、`.msgenny`）支持按语法移动、扩选和着色。各方言分别识别连线箭头、属性与注释。Cypher 查询（`.cyp`、`.cypher`）支持相同操作，另有回车缩进和选区重缩进，嵌套括号及跨行属性列表按上下文对齐。

在 741 个时序图光标位置和 448 个 Cypher 光标位置，用两版对照向左、向右和扩选，共 3,567 组操作。合并连续停在同一坐标的步骤后，所有可表示的光标终点一致。参考编辑器有 35 处 UTF-16 偏移落在代理对内部，原生编辑器使用 UTF-8 字符边界。Cypher 另以 150 份文档逐行核对缩进，1,800 处一致。[时序图导航](../.tmp/qa-native-parity/f-msc-oracle.log) · [Cypher 导航](../.tmp/qa-native-parity/f-cypher-oracle.log) · [Cypher 缩进](../.tmp/qa-native-parity/f-cypher-indent.log)

本候选通过 537 项常规测试，包含原生应用 273 项、独立对齐 5 项、Rust 工作区 206 项和 Tauri 前端 53 项。另行运行的 6 项原生专项和 2 项服务专项全部通过。本轮复用 F 盘既有 10 万文件样本，第一次完整扫描为 3.77 秒。此前相同规模有过远超 8 秒的记录，冷扫描稳定性仍待验收。[原生与对齐](../.tmp/qa-native-parity/f-chart-graph-native.log) · [工作区](../.tmp/qa-native-parity/f-chart-graph-workspace.log) · [前端](../.tmp/qa-native-parity/f-chart-graph-front.log) · [原生专项](../.tmp/qa-native-parity/f-chart-graph-special.log) · [服务专项](../.tmp/qa-native-parity/f-chart-graph-service-special.log)

### 混合语言文件中的按词编辑

在同一个 HTML 文件里，双击标签名 `custom-panel` 应选中整个名称，在内嵌脚本里双击 `$value` 也应包含前面的美元符。原生编辑器按光标所在的语言选择词边界，Ctrl 加方向键移动、按词删除和精确对齐视图中的双击复用该规则。Vue 指令和插值、PHP 与外围 HTML、Jinja 和 Liquid 模板也使用位置对应的语言。普通字母和空格无需解析混合语言，大文件显示模式沿用纯文本词边界。

两版使用相同的 22 份输入。用 Tauri 所用的 CodeMirror 加载实际语言配置，再与原生端核对 102 组文件名与内容组合中的 5,093 个光标位置。用例包括无引号的 Vue 指令、中文和 emoji、脚本与样式的边界，以及 Jinja 语法错误后紧接 HTML 的情形。另以原生测试验证同一段内容从脚本改为样式后，旧文档快照和新快照各自使用正确的词边界。[共享样本](../tests/fixtures/editor-mixed-word-context.json) · [Tauri 前端](../.tmp/qa-native-parity/f-mixed-word-front.log) · [原生测试](../.tmp/qa-native-parity/f-mixed-word-native-final.log)

上一轮 46.89 MiB 候选通过 533 项常规回归，包含原生应用 269 项、独立对齐 5 项、Rust 工作区 206 项和 Tauri 前端 53 项。该候选在关闭精确对齐时仍使用 GPUI 的默认双击选词，后续修复见下节。[工作区测试](../.tmp/qa-native-parity/f-mixed-word-workspace.log)

六项原生专项和两项服务专项也均通过。F 盘 10 万文件全内容扫描首次耗时 109.265 秒，随后五次耗时 2.563～3.252 秒；首次扫描仍超过 8 秒预算。[目录原始计时与原生专项](../.tmp/qa-native-parity/f-mixed-word-native-special.log) · [服务专项](../.tmp/qa-native-parity/f-mixed-word-service-special.log)

### 普通编辑视图中的双击与拖选

关闭精确对齐后，双击与按词拖选使用和对齐视图相同的词边界。鼠标按下时记录起始栏与文档快照，拖到单词中间会选到词边界，反向拖选保留方向。跨过中线松开时，选区仍属于起始栏。普通编辑器按实际绘制的光标矩形定位，滚动后的点击使用可见视口判定。之前的判定使用随文档滚动的矩形，鼠标落在可见文字上也可能退回 GPUI 默认选词。

Windows 无窗事件回归覆盖 HTML 标签、脚本中的美元符、中文、合成 emoji、左右栏不同的语言、反向拖选、跨栏松键，以及窄窗换行后滚动到第 66 行再双击。旧候选双击 `custom-panel` 中的 `panel` 只选中后半段。当前用例核对完整选区，并检查拖选前后的编辑区文本一致。[复现日志](../.tmp/qa-native-parity/f-mapped-click-before.log) · [CodeMirror 参考选区](../.tmp/qa-native-parity/f-mapped-click-codemirror.json) · [原生回归](../.tmp/qa-native-parity/f-mapped-click-scrolled.log)

当前 Windows x64 Release 通过 535 项常规回归（原生应用 271 项、独立对齐 5 项、Rust 工作区 206 项和前端 53 项）以及 8 项专项。复用 F 盘目录样本时，本轮 10 万文件首次完整扫描耗时 3.757 秒，随后五轮为 2.569～2.754 秒。系统文件缓存未清空，此次结果无法证明冷扫描已达标。上轮相同样本的首次完整扫描耗时 109.265 秒。真实窗口观感与系统输入仍待验收。[前端回归](../.tmp/qa-native-parity/f-mapped-click-frontend.log) · [Rust 工作区](../.tmp/qa-native-parity/f-mapped-click-workspace.log) · [原生专项与目录计时](../.tmp/qa-native-parity/f-mapped-click-special.log) · [服务专项](../.tmp/qa-native-parity/f-mapped-click-service-special.log)

### Windows 裸 EXE 体积

当前同源码对照仅调整最终应用 crate。默认 `opt-level=3` 的裸 EXE 为 48.02 MiB，`opt-level=2` 为 47.64 MiB，`opt-level=s` 为 45.15 MiB。两版实验的映射滚动绘制 P95 分别上升 26.7% 和 9.1%，`s` 的精确对齐滚动绘制 P95 上升 7.1%。当前默认 Release 采用 `opt-level=3`。对照使用 Windows 无窗平台的同一组 10 万行样本，两轮交换运行顺序。实窗呈现仍待验收。[节表、回归方法和原始计时](perf.md#size-optimization-of-the-native-application-crate-november-26)

在上一轮 46.61 MiB 原生候选与 15.87 MiB Tauri 对照中，机器码节分别为 25.26 MiB 和 11.20 MiB，只读数据节分别为 20.16 MiB 和 4.15 MiB。原生版的 Windows 资源节为 24,064 字节。按链接映射中相邻符号的位置估算，C++ 和 TypeScript / TSX 解析器合计使用约 5.8 MiB 只读数据。该估算包含符号间的填充。[PE 节表](../.tmp/qa-native-parity/f-native-size-sections.json) · [链接映射统计](../.tmp/qa-native-parity/f-native-map-crates.json)

在上一轮相同源码上对最终程序启用 fat LTO 后，裸 EXE 为 47,707,648 字节（45.50 MiB），减少 1,168,896 字节（2.39%）。在 Windows 宿主上对两份对应的测试程序按原版、实验版、实验版、原版交替计时。10 万行映射滚动的无窗绘制 P95 从 2.657 ms 升至 2.982 ms（+12.2%，每版 280 个样本）；映射模式下编辑到无窗绘制的 P95 从 20.564 ms 降至 18.826 ms（每版 80 个样本，80 ms 防抖由测试时钟推进）。精确对齐的两项 P95 分别变化 −0.8% 和 −4.3%。考虑到滚动尾延迟，当前候选继续使用 ThinLTO。这些时间未计系统实际呈现。[实验 EXE](../.tmp/qa-native-parity/f-native-size-ab/fat.exe) · [逐轮数据汇总](../.tmp/qa-native-parity/f-native-size-ab/host-summary.json)

### NSIS 安装脚本编辑

原生编辑器已为 `.nsi` 和 `.nsh` 接入按语法移动、扩选和缩进。对照 Tauri 使用的 CodeMirror，在 613 个光标位置比较了 1,839 组左右移动和向外扩选序列。12 个参考偏移落在 UTF-16 代理对内部，投影到 Rust 编辑器可表示的字符边界后，所有序列一致。另以 160 个文档逐行核对缩进，1,920 个位置全部一致。本页顶部的 EXE 已包含这些改动。[导航对照](../.tmp/qa-native-parity/f-nsis-probe.log) · [缩进对照](../.tmp/qa-native-parity/f-nsis-indent-probe.log) · [前端回归](../.tmp/qa-native-parity/f-visible-final-frontend.log)

### Clojure 系列与大文件括号跳转

`.clj`、`.cljc`、`.cljx`、`.cljs` 和 `.edn` 共享原生分词规则，支持语法移动与扩选、回车和整段缩进、着色及括号跳转。缩进会区分带函数体的表单和按首个参数对齐的调用。字符字面量与引号字符串各自匹配括号；例如在 `(str \( "text)" \))` 中，从第一个字符字面量跳转会越过字符串中的右括号。固定样本的 1,617 组导航序列和混合样本的 13,167 组序列均与实际加载的 CodeMirror 命令一致。另有 180 份文档共 2,160 个行首缩进位置一致。[固定样本](../.tmp/qa-native-parity/f-clojure-probe.log) · [混合样本](../.tmp/qa-native-parity/f-clojure-mixed-probe.log) · [缩进对照](../.tmp/qa-native-parity/f-clojure-indent-probe.log)

Windows 的 `Ctrl+Shift+\` 会随编辑器进入大文件模式。在原先的实现中，即使已经关闭语言解析，跳转命令仍尝试从开头解析源码，可能在文件后段找不到匹配。现在达到 4 MiB 或 10 万行时，命令直接检查各光标附近的文本，并保留每处 10,000 个 UTF-16 单元的搜索距离。前端对照覆盖 10 万行和 10 MiB 文件末尾的跳转；普通文件保留按语法区分字符串和注释的行为。[Tauri 对照](../.tmp/qa-native-parity/f-clojure-final-front.log)

在 90,000 行 Clojure 源码（2,250,000 字节）上执行 20 轮语法导航索引基准，初建中位数 / P95 为 70.65 / 78.68 ms，编辑末行后的增量修复为 0.021 / 0.036 ms。计时覆盖后台索引工作。[原始计时](../.tmp/qa-native-parity/f-clojure-final-special.log)

46.71 MiB 候选通过 523 项 Windows x64 常规回归，其中原生应用 264 项、独立对齐 5 项、Rust 工作区 204 项、Tauri 前端 50 项。另行运行的 6 项原生专项和 2 项服务专项全部通过。[原生应用](../.tmp/qa-native-parity/f-clojure-final-native.log) · [对齐](../.tmp/qa-native-parity/f-clojure-final-aligned.log) · [工作区](../.tmp/qa-native-parity/f-clojure-workspace.log) · [前端](../.tmp/qa-native-parity/f-clojure-final-front.log) · [原生专项](../.tmp/qa-native-parity/f-clojure-final-special.log) · [服务专项](../.tmp/qa-native-parity/f-clojure-service-special.log)

本轮 F 盘 10 万文件样本首次打开时，无窗首屏绘制耗时 1.41 秒，后台完成全内容扫描耗时 779.68 秒。随后五轮完整扫描依次为 31.23、4.61、5.38、5.13 和 5.81 秒，六轮中有两轮超过 8 秒预算。计时使用正常的系统文件缓存。[逐轮目录计时](../.tmp/qa-native-parity/f-clojure-final-special.log)

### R 脚本和按词编辑

Windows x64 Release 在 9 万行 R 样本（2,520,000 字节）上运行 20 轮，语法导航索引初建中位数 / P95 为 42.48 / 43.19 ms，编辑末行后的索引修复为 0.0104 / 0.0246 ms。计时范围是后台索引运算。[原始样本](../.tmp/qa-native-parity/f-r-words-special.log)

48,992,256 字节的候选已通过 530 项常规回归，包含原生应用 267 项、独立对齐 5 项、Rust 工作区 206 项和 Tauri 前端 52 项。按词操作回归同时覆盖移动、删除、双击选中和大文件模式；编辑器回归另行检查 R 转义遇到 emoji 的字符边界、文件修改后的缓存和括号位置。[原生与对齐](../.tmp/qa-native-parity/f-r-words-native.log) · [共享工作区](../.tmp/qa-native-parity/f-r-workspace.log) · [前端](../.tmp/qa-native-parity/f-r-words-front.log)

6 项原生专项和 2 项服务及 Meld GIO 专项均执行成功。本轮 F 盘 10 万文件首次完整扫描为 576.76 秒，随后五轮为 2.75～3.15 秒，首次扫描仍超过 8 秒预算。[原生专项及目录逐轮计时](../.tmp/qa-native-parity/f-r-words-special.log) · [服务专项](../.tmp/qa-native-parity/f-r-service-special.log)

`.R` 和 `.r` 已接入语法移动、扩选、着色、括号跳转、回车缩进及选区重缩进。分词区分反引号名称、百分号运算符、多行字符串和转义，缩进跟踪无花括号的控制流和函数参数的对齐位置。两版共用 12 个导航样本和 22 个缩进样本。另在 2,766 个光标位置核对 8,298 组导航序列，在 2,613 个行首核对缩进。96 组原始导航序列含有落入 UTF-16 代理对内部的偏移，投影到 UTF-8 字符边界后全部一致。[导航与缩进对照](../.tmp/qa-native-parity/f-r-probe-full.log) · [共享导航用例](../tests/fixtures/editor-stream-navigation.json) · [共享缩进用例](../tests/fixtures/editor-stream-indent.json)

R 中的 `data.frame`、Perl 与 JSON-LD 中的 `$name`、Vue 和 Handlebars 标签中的 `custom-panel` 各自作为一个词参与移动、删除和双击选中。GSS 中的连字符按单独的标点处理。大文件沿用纯文本的词边界。此处的 46.72 MiB 候选按文件名选择规则。对照发现，它在 HTML、Vue、Handlebars 和 PHP 的内嵌脚本中可能将 `$name` 拆为两个词。[嵌入位置逐项对照](../.tmp/qa-native-parity/f-r-embedded-word-audit.json) [Tauri 语言元数据](../.tmp/qa-native-parity/f-r-word-chars.json) · [Tauri 按键对照](../.tmp/qa-native-parity/f-r-words-front.log)

### 目录扫描中的差异标记

根目录直接包含大量文件时，扫描器会在构建全树前优先确认当前页最多 16 个文件，各侧合计读入上限为 1 MiB。打开页显示已确认的行数，尚待比较的文件继续显示“待比较”。F 盘每侧 1 万文件、50 处等长差异的同机对照中，从启动扫描到至少确认 16 行的 P95 从 147.69 ms 降到 90.58 ms。首行确认 P95 从 65.67 ms 升到 90.58 ms。两版各 24 轮均找到全部 50 处差异。[逐轮数据](../.tmp/qa-native-parity/f-wide-roots-ab-final.json) · [复跑命令及其他指标](perf.md#flat-directory-opening-on-windows-x64-november-23)

上一轮 48,979,456 字节候选通过 525 项常规回归，其中 Windows 宿主原生应用 264 项、独立对齐 5 项、Rust 工作区 206 项、Tauri 前端 50 项。新增用例核对三侧等长内容变化、首屏以外的差异、中文及大小写混排文件名、文件与目录同名、零行和有限分页。基准脚本在生成和复用平铺样本两种方式下都已跑通，复用时整套样本逐文件复核。[原生与对齐](../.tmp/qa-native-parity/f-wide-root-native-host.log) · [工作区](../.tmp/qa-native-parity/f-wide-root-workspace-host.log) · [前端](../.tmp/qa-native-parity/f-wide-root-front.log) · [样本复核](../.tmp/qa-native-parity/f-wide-root-reuse.json)

8 项专项均已分别通过。原生目录专项在 Windows 宿主上重跑，10 万文件首次无窗绘出根列表为 5.37 ms，后台完成全扫为 31.94 秒；随后五轮为 3.00、5.49、4.56、4.05、7.91 秒。计时保留系统文件缓存，首次全扫仍超过 8 秒预算。[目录专项](../.tmp/qa-native-parity/f-wide-root-folder-special-host.log) · [另外 5 项原生专项及受限环境路径错误](../.tmp/qa-native-parity/f-wide-root-special.log) · [2 项服务和 Meld GIO 专项](../.tmp/qa-native-parity/f-wide-root-service-special.log)

首屏中有根目录文件时，扫描器可以先确认最多 16 个待比较文件，各侧合计最多读取 1 MiB，再继续遍历子目录。文件状态来自实际内容比较，最终列表复用已确认的结果。新回归覆盖三栏、大小写拼写不一致、单侧缺失、超出预算的文件留待后续读取，以及已确认小目录和根文件同时出现在首屏。[Windows 目录回归](../.tmp/qa-native-parity/f-visible-final-fs.log)

F 盘固定样本每侧含 16 个根文件和 2,240 个嵌套文件，16 个根文件全部有等长差异。同机 Release 交错运行开关各 12 次。扫描器发布这 16 个文件的结果，中位数 / P95 从 70.50 / 82.00 ms 降至 2.90 / 3.90 ms。整树完成时间从 70.50 / 82.00 ms 变为 67.00 / 79.00 ms。计时截至扫描器回调，系统文件缓存沿用正常状态。10 万文件首次扫描及真实窗口绘制另行验收。[原始样本与 EXE 哈希](../.tmp/qa-native-parity/f-visible-files-controlled.json)

46.69 MiB 候选的 10 万文件专项中，首轮从打开到第一帧列出目录为 567 ms，首个已确认状态绘制为 697 ms，完整服务扫描为 364.53 秒，未达 8 秒。其中遍历用时 65.51 秒，内容比较用时 298.91 秒。随后五次完整扫描为 2.78 至 3.04 秒。帧时间取自 GPUI 无窗测试平台。[目录各阶段及大文件专项日志](../.tmp/qa-native-parity/f-visible-final-native-special.log)

46.69 MiB 候选在 Windows x64 Release 通过 519 项常规回归，涵盖 [原生应用 261 项](../.tmp/qa-native-parity/f-visible-final-native-tests.log)、[独立对齐 5 项](../.tmp/qa-native-parity/f-visible-final-aligned.log)、[Rust 工作区 204 项](../.tmp/qa-native-parity/f-root-files-workspace.log)及 [Tauri 前端 49 项](../.tmp/qa-native-parity/f-visible-final-frontend.log)。另行运行的 [6 项原生专项](../.tmp/qa-native-parity/f-visible-final-native-special.log)和 [2 项服务及 Meld GIO 专项](../.tmp/qa-native-parity/f-visible-final-service-special.log)均执行成功。性能是否达标按各指标实测值判定。

预览与最终目录列表共用状态符号和中英文名称。新增用绿色 `+`，差异用蓝色 `±`，此侧缺失用橙色 `−`，错误用红色 `!`，同名异类用紫色 `≠`。筛选后相同显示 `≈`。确认缺失时，空缺侧显示对侧名称及类型，并注明“此侧缺失”。尚未查明的空缺侧显示“待比较”。预览行继续保持只读。

按实际明暗主题的前景与行背景计算，五种差异状态在扫描预览中的名称、图标和状态文字对比度为 **5.29∶1 至 6.68∶1**。此项为配色数值核对，实窗观感与 DPI 验收仍待完成。[逐状态数值](../.tmp/qa-native-parity/f-opening-states-contrast.json)

### 回车、下方插入空行与撤销

在 4 MiB 或 10 万行的原生编辑器中，单光标回车沿用 Tauri 关闭语言着色后的规则。已有缩进按当前 Tab 宽度展开，紧邻的 `()`、`[]`、`{}` 拆为两行，光标留在中间。计算直接读取编辑器文本树中的行边界与空白。对于 10 MiB 的单行，行中间的普通正文无需复制。大文档重做后还原括号间的光标时，文档校验在后台进行。

修复了 Tauri 的一个跨行选区问题。从空白行选到下一行正文后，原先的 `Ctrl+Enter` 可能删除第一行至目标行末的内容。现在从选区末行计算插入点，一次撤销可以恢复原选区。前端回归覆盖反向选区、多光标、只读与重做；原生工作区另有反向选区和混合换行用例。

两版共用 27 个回车及插入空行的样本。在这些文本上枚举所有可表示的有方向选区，分别执行两个命令，48,168 次文本与光标结果一致。这组枚举使用 Tauri 编辑命令与提取的原生换行代码。真实窗口中的系统输入法、键盘和重绘仍待验收。[共享样本](../tests/fixtures/editor-large-newline.json) · [Tauri 命令输出](../.tmp/qa-native-parity/f-newline-final-oracle.json) · [原生逐项对照](../.tmp/qa-native-parity/f-newline-final-probe.log)

### 编辑器与工作区覆盖

以上测试使用共享服务或 GPUI 无窗平台。系统文件选择器、资源管理器拖放、中文输入法候选窗、100% / 150% 实际缩放、视觉观感和两版同机实窗性能仍待验收。原生编辑器用 Tree-sitter 解析结构化语法，用 Rust 分词器处理已接入的 StreamLanguage。两版在标点和不完整源码处的选区边界仍需逐种语言核对。原生版已接入 Jinja 和 Liquid 模板导航。两版共用 47 组快捷键样本，覆盖模板成员、过滤器、控制块、原样文本、注释、跨标签的 HTML 属性、中文和 emoji。另有 5 个整段重缩进样本，覆盖循环、条件分支、Liquid case 和嵌套 HTML，原生回归还检查单次撤销。[导航样本](../tests/fixtures/editor-template-navigation.json) · [缩进样本](../tests/fixtures/editor-template-indent.json)

双栏复制差异段或三方采用一侧时，焦点和光标移到目标栏插入内容的末尾。撤销恢复目标栏操作前的主选区及其方向，重做按文本长度变化映射该选区。批量合并沿用 Tauri 整篇同步时的选区规则，写入编辑器时只替换发生变化的字节范围。大文档的历史校验在后台计算。新增用例从左右两个方向复制中文差异段，检查段后反向选区，三方回归另外核对冲突段采用、自动合并和混合换行保存。[原生回归](../.tmp/qa-native-parity/f-block-history-test.log) · [CodeMirror 对照](../.tmp/qa-native-parity/f-block-history-front.log)

单栏「全部替换」会按各处实际匹配映射主光标或有方向的选区，保留匹配之间的位置。后台扫描只跟踪端点，整批编辑仍只占一次原生文本撤销。撤销恢复原选区，重做按 CodeMirror 的历史规则定位；光标原本位于被替换单词内部时，这两次落点可以不同。正在准备的替换遇到文本或选区变化、替换框内容变化、关闭查找或离开标签时会丢弃。返回原标签后可以重新执行。

两版共用 12 个替换、撤销和重做样本，覆盖中文、emoji、反向选区、连续匹配、零宽正则、捕获组、跨行删除和 Unicode 兼容字符的局部匹配。另把一个样本追加 300,000 字节，验证大文档重做后的选区；混合换行回归核对保存和撤销后的实际文件字节。逐一枚举这 12 个文档中 834 个有方向的选区，比较原生映射和 CodeMirror 原命令的替换及重做结果，1,668 个结果全部一致。这组枚举只测坐标映射；共享样本另走完整编辑器操作。[共享样本](../tests/fixtures/editor-replace-selection.json) · [原生编辑器回归](../.tmp/qa-native-parity/f-replace-selection-test.log) · [前端参考](../.tmp/qa-native-parity/f-replace-selection-front.log) · [映射对照](../.tmp/qa-native-parity/f-replace-selection-probe.log)

在 10 MiB、65,536 处匹配的 Windows Release 样本上，两种设置轮换运行各 20 次。关闭选区跟踪时，生成整批编辑的中位数 / P95 为 8.34 / 9.05 ms；开启后为 8.29 / 8.96 ms。计时仅覆盖共享服务准备编辑的阶段。可用 `cargo run --release --locked -p ccmp-service --example search_perf -- .tmp/qa-native-parity/native-cpu-perf-fixtures` 复跑。[原始数据](../.tmp/qa-native-parity/f-replace-selection-perf.json)

单栏「替换当前项」在原文上确定下一处匹配，并随本次编辑同时更新选区。当前替换产生的新匹配会留给后续操作。找不到下一处时，编辑器把原选区映射到替换后的文本。即使替换内容和原文相同，也可以向下一处推进。零宽匹配、首尾回绕、跨行断言和反向选区均有两版对照。

正则替换模板与 Tauri 使用相同的捕获组规则。合法分组未参与匹配时，`$1` 等引用会写入字面文本 `undefined`。分组实际匹配空串时写入空串，分组编号不存在时保留引用文字。模板与捕获文本拼接后统一处理换行，因此模板末尾的 CR 和捕获到的 LF 合成一个换行。两版共用 30 个编辑器样本，其中 12 个用于单次替换，18 个用于全部替换。另在 43 组文档及查询中枚举 2,329 个有方向的选区，逐项核对单次操作后的文本、选区和是否产生编辑。[共享样本](../tests/fixtures/editor-replace-selection.json) · [CodeMirror 参考输出](../.tmp/qa-native-parity/f-current-replacement-oracle.json) · [服务对照](../.tmp/qa-native-parity/f-current-replacement-probe.log)

在 10 MiB、65,536 行的固定文件中，Release 后端对同一已打开的搜索快照各执行 20 次正则单次替换准备。文档中段的中位数和 P95 为 0.90 和 1.80 微秒，从末行回绕到文首为 1.00 和 1.50 微秒。样本每行都匹配，查询无需跳过长段文本。计时包含捕获组展开、查找下一处和生成编辑，不包含重绘、首次打开和保存。[逐次数据](../.tmp/qa-native-parity/f-replacement-final-perf.json) · [复跑入口](../crates/ccmp-service/examples/search_perf.rs)

双栏复制和三方合并的行旁箭头采用与 Tauri 相同的实心图形；命中区为 24 × 24 个逻辑像素，双栏连接带宽 56 像素，三方连接带宽 34 像素。指向只读目标的箭头留在原位并变灰。悬停提示和无障碍名称包含段号、来源和目标。双栏回归从实际箭头位置点击，核对目标锁定、解锁后单段复制和撤销。另用仍匹配的旧版本号验证保存忙碌时不能复制，并实际从合并标签切到首页，验证旧回调不能改变结果栏。窗口呈现和实际辅助技术仍待验证。[原生回归](../.tmp/qa-native-parity/f-change-arrows-test.log)

两栏各自滚动时，连接带现在直接合并两个可见的差异索引范围。重叠部分只访问一次，两栏之间不可见的段直接跳过。Windows Release 在 100,000 / 100,096 行的相同输入上，对上一版和本版执行两组相反顺序的交叉对照。每版每种模式各含 560 次滚动和 160 次编辑。表中为中位数 / P95，单位为毫秒。编辑计时排除了测试时钟推进的 80 ms 防抖；两项均不含 Windows 实窗呈现。[汇总与二进制摘要](../.tmp/qa-native-parity/f-change-arrows-ab-all.json) · [首轮结果](../.tmp/qa-native-parity/f-change-arrows-ab.json)

| 模式与操作 | 上一版 | 本版 |
| --- | ---: | ---: |
| 映射滚动，滚动绘制 | 1.70 / 2.39 | 1.70 / 1.96 |
| 映射滚动，编辑到绘制 | 13.49 / 15.52 | 13.44 / 15.27 |
| 精确行对齐，滚动绘制 | 1.92 / 2.22 | 1.91 / 2.22 |
| 精确行对齐，编辑到绘制 | 14.31 / 16.73 | 14.26 / 16.66 |

接入 OCaml、F# 与 Standard ML 后，曾用仓库的 233 个文件名样本加载 Tauri 编辑器语言，逐项核对原生导航入口。下表保留当时结果，当前覆盖见页首。具体按键行为另用两版共用的样本验证。[逐文件名记录](../.tmp/qa-native-parity/f-ml-routes.json)

| Tauri 加载的解析方式 | 文件名样本 | 原生版已接入语法导航 | 原生版尚缺入口 |
| --- | ---: | ---: | --- |
| 结构化语法 | 63 | 63 | 0 个。已接入 `.j2`、`.jinja`、`.jinja2` 和 `.liquid` |
| 按行识别记号的 StreamLanguage | 170 | 82 | 88 个。最近接入 OCaml、F# 与 Standard ML。 |

Kotlin 源文件（`.kt`）和脚本（`.kts`，含 `build.gradle.kts`）支持语法移动和扩选、回车缩进与选区重缩进。编辑器使用同一套分词规则进行着色和括号导航，识别嵌套块注释、三引号字符串和字符串模板。12 份固定样本和 100 份混合输入共核对 18,183 组导航操作。另对 160 份输入的 1,920 个行首位置逐项核对缩进；两组对照均与实际加载的 Tauri 语言服务一致。共享快捷键回归另外覆盖 12 组回车和 6 组重缩进及撤销。[固定导航样本结果](../.tmp/qa-native-parity/f-kotlin-probe.log) · [混合输入结果](../.tmp/qa-native-parity/f-kotlin-mixed-probe.log) · [行首缩进](../.tmp/qa-native-parity/f-kotlin-indent-probe.log)

Windows Release 对 9 万行 Kotlin 样本（2,790,000 字节）采集 20 次后台索引计时。初建中位数 / P95 为 107.19 / 113.66 ms，修改末行后修复索引为 0.0244 / 0.0289 ms。每轮 1,000 次跨行缓存扩选的平均单次耗时中位数 / P95 为 0.00131 / 0.00178 ms。这些数据只计索引工作，文档前部编辑会触发更大范围的重新解析。Groovy 缩进缓存也已补上深嵌套保护：对 96 层字符串插值的回归验证了深层状态不被反复复制、退出嵌套后恢复缓存。[原生 crate 基准与原始数据](../.tmp/qa-native-parity/f-kotlin-benchmark-verified.log) · [原生测试](../.tmp/qa-native-parity/f-kotlin-final-host.log)

ASCII Armor（`.asc`、`.pgp`、`.sig`）和 RDF（`.nt`、`.nq`）文本比较现支持语法移动、扩选和着色。左右栏用相同规则识别签名边界、头字段、URI 片段、字符串和语言标记。用 CodeMirror 在 12 份签名、消息及 RDF 样本的 672 个光标位置执行移动和扩选，共 2,016 组操作，两版输出完全一致。另在 70 份混合输入上核对 17,997 组操作，也全部一致。样本包含中文、emoji、带片段的 URI、语言标记、残缺正文和不匹配的尾标记。[共享样本](../tests/fixtures/editor-stream-navigation.json) · [逐光标结果](../.tmp/qa-native-parity/f-interchange-probe.log) · [混合输入结果](../.tmp/qa-native-parity/f-interchange-mixed-probe.log)

Groovy、Gradle 和 Jenkinsfile 已支持语法移动、扩选、回车缩进和整段重缩进。17 组导航样本在 872 个光标位置执行 2,616 组序列，两版结果一致。另在混合输入上运行 14,331 组序列，2,745 组涉及 CodeMirror 可以返回的 UTF-16 代理对中间位置。投影到原生编辑器可停留的字符边界后，差异为零。两版另共用 13 组回车和 8 组整段缩进样本。[导航对照](../.tmp/qa-native-parity/f-groovy-probe.log) · [混合输入](../.tmp/qa-native-parity/f-groovy-mixed-probe.log) · [缩进样本](../tests/fixtures/editor-stream-indent.json)

GNU 汇编、Protobuf 和 Unix 手册中的语法移动与扩选共用 21 组快捷键样本，在 963 个光标位置执行 2,889 组序列，与 Tauri 结果全部一致。另用 54 份混合输入对照 6,891 组序列。其中 217 组的 CodeMirror 原始结果含有 UTF-16 代理对中间的位置。将这些位置映射到原生编辑器可表示的 UTF-8 字符边界后，6,891 组结果一致。原生回归覆盖手册文件中颜色转义未闭合且紧接 emoji 的情况。[共享样本](../tests/fixtures/editor-stream-navigation.json) · [快捷键对照](../.tmp/qa-native-parity/f-tooling-probe.log) · [混合输入](../.tmp/qa-native-parity/f-tooling-mixed-probe.log)

实际 Tauri 分栏编辑器使用 CodeMirror 的单主选区配置。原生版的多光标操作作为扩展单独验证。

Verilog、SystemVerilog 和 VHDL 支持按语法左右移动、扩选、回车缩进和整段重缩进。VHDL 着色与括号匹配共用导航分词器，字符串或注释里的括号各自配对。共享缩进样本新增 13 组回车和 7 组整段操作。独立导航对照在 13 份样本和 48 份混合输入中遍历 4,465 个光标起点，共 13,395 组序列与 Tauri 一致。[共享缩进样本](../tests/fixtures/editor-stream-indent.json) · [导航样本结果](../.tmp/qa-native-parity/f-hdl-probe.log) · [混合输入结果](../.tmp/qa-native-parity/f-hdl-mixed-probe.log)

从仓库根目录运行以下命令可复查两版共享的编辑器样本。此外，第一条命令会验证 VHDL 着色与括号定位，以及包含中文和 emoji 的文档编辑。

```powershell
cargo test --manifest-path apps/native-prototype/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --bin ccmp-native-preview --example aligned_host
node --test apps/desktop/tests/editor-structure.test.mjs
```

Fortran 和 Pascal 的语法移动与扩选已接入。新增 11 个两版共用的按键样本，覆盖大小写混排、Fortran 点运算符、Pascal 多行注释、跨行字符串和 Unicode。对 10 个文档中的 409 个可放置光标的起点和 24 个混合文本中的 1,238 个起点逐项核对。共 4,941 组左右移动及扩选序列，原生结果与 Tauri 一致。混合输入曾检出 U+0085 处的移动差异，修复后已加入共享回归。[按键样本](../tests/fixtures/editor-stream-navigation.json) · [文档对照](../.tmp/qa-native-parity/f-scientific-stream-probe.log) · [混合文本对照](../.tmp/qa-native-parity/f-scientific-stream-mixed-probe.log)

原生版在 CMake、Dockerfile 和 PowerShell 中支持语法扩选、按语法左右移动和按住 Shift 扩选。CMake 的变量和跨行引号、Dockerfile 的阶段别名、指令续行和 JSON 数组、PowerShell 的命令、变量、嵌套插值、块注释及 here-string 都参与导航。`.cmake.in` 沿用当前 Tauri 实际选择的 Properties 规则。编辑跨行起始符后会丢弃受影响的解析检查点。

两版编辑器共用 31 个新增按键样本。在其中 1,685 个可放置光标的起点逐步执行扩选和左右移动，共核对 5,055 组序列。另外检查了 480 个混合输入起点的 1,440 组序列。CodeMirror 分别有 38 组和 1 组序列包含 UTF-16 代理对内部的位置，GPUI 编辑器的 UTF-8 光标将其映射到该字符开头。合并重复停点后，两组检查在可表示位置上的差异均为 0。[共享按键样本](../tests/fixtures/editor-stream-navigation.json) · [逐位置参考](../.tmp/qa-native-parity/build-stream-oracle.json) · [逐位置结果](../.tmp/qa-native-parity/f-build-stream-probe.log) · [混合输入与参考选区](../.tmp/qa-native-parity/build-stream-mixed-oracle.json) · [混合输入结果](../.tmp/qa-native-parity/f-build-stream-mixed-probe.log)

对 Ruby、C#、Properties 和 diff/patch 执行 `Ctrl+I` 时，原生版采用 Tauri 分词器产生的单层选区规则。左右语法移动和带 Shift 的扩选同样按记号边界工作。词法分析使用 Rust，索引按文档版本复用。每隔 128 行保存一次多行字符串和注释状态，编辑后从改动前的检查点重新分析后续内容。两版编辑器共用 [20 组按键样本](../tests/fixtures/editor-stream-navigation.json)。另对其中 680 个字符边界分别运行向左、向右和扩选至停止，共 2,040 组，独立原生分词索引与当前安装的 CodeMirror 结果一致。[逐位置参考](../.tmp/qa-native-parity/stream-full-oracle.json) · [索引测试结果](../.tmp/qa-native-parity/f-stream-probe.log)

Ruby 和 C# 已接入单光标回车和选区重缩进（`Ctrl+Alt+\`）。两版共用 24 个回车和 13 个整段重缩进样本，涵盖 Ruby 的块和后置条件、C# 的参数对齐和 switch 分支。原生回归通过实际编辑器按键检查结果、回车后的光标位置及一次撤销。多光标回车仍使用通用编辑逻辑。长文件深处首次回车若在同步计算预算内无法取得上下文，会回退到编辑器默认缩进，其体验尚待验证。[共享样本](../tests/fixtures/editor-stream-indent.json) · [原生工作区回归](../.tmp/qa-native-parity/f-ruby-csharp-indent-test.log) · [Tauri 前端回归](../.tmp/qa-native-parity/f-ruby-csharp-indent-front.log)

Windows x64 Release 对三种新增语言各运行 20 轮，样本各 9 万行。下表给出语法导航索引耗时的中位数 / P95，单位为毫秒。末行修改五个字节，复用改动前的检查点。计时范围不含读取文件、构造 Rope、差异计算和窗口绘制。[原始样本](../.tmp/qa-native-parity/f-build-languages-ccmp_native_preview-special.log)

| 语言 | 首次建立索引 | 末行修改后更新索引 |
| --- | ---: | ---: |
| CMake | 32.36 / 35.17 | 0.0078 / 0.0118 |
| Dockerfile | 19.84 / 19.89 | 0.0056 / 0.0096 |
| PowerShell | 42.30 / 44.62 | 0.0112 / 0.0145 |

对原有 C# 的 9 万行样本另做旧、新、新、旧交叉测量，每版合计 40 次。首次索引中位数从 40.82 ms 变为 42.27 ms，P95 从 43.53 ms 变为 43.91 ms。[交叉样本与程序摘要](../.tmp/qa-native-parity/f-build-languages-csharp-ab.json)

上一轮的9 万行 C# 样本共 2,700,000 个字节，生成 540,000 个记号。Windows x64 Release 跑 20 轮，计时仅含 Rust 索引操作；文件读取、Rope 构造、编辑器事件和窗口绘制另计。

| 索引操作 | 中位数 | P95 |
| --- | ---: | ---: |
| 首次完整分词 | 36.097 ms | 37.929 ms |
| 修改末行 5 个字节后更新 | 0.0089 ms | 0.0127 ms |
| 缓存上按位置扩选，每轮 1,000 次的单次平均 | 0.00083 ms | 0.00090 ms |

文档前部的修改会使后续行重新分词，末行数据只代表该位置。用以下命令从仓库根目录复跑。[原始样本](../.tmp/qa-native-parity/f-stream-parity-ccmp_native_preview-special.log)

```powershell
cargo test --manifest-path apps/native-prototype/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --bin ccmp-native-preview benchmark_stream_navigation_at_90k_lines -- --ignored --nocapture --test-threads=1
```

另对最初的 24 个模板文档枚举了 903 个 Unicode 字符边界。每个起点分别在全新的 CodeMirror 状态中执行向左、向右及逐级扩选，直至停止。上一版发现的 17 组扩选差异来自带引号的 HTML 属性、Jinja 函数参数括号及两种模板的下标边界，现已一并加入共享快捷键样本。重新运行原生索引探针后，2,709 组序列全部一致。这组数据覆盖模板和 HTML，不包含嵌入脚本和样式。[逐起点参考](../.tmp/qa-native-parity/jinja-liquid-fresh-corpus.json) · [前后对照](../.tmp/qa-native-parity/f-stream-template-sequences.json)

本次 Windows x64 的 517 项常规回归全部通过，包括 [GPUI 应用 261 项](../.tmp/qa-native-parity/f-kotlin-final-host.log)、[独立对齐 5 项](../.tmp/qa-native-parity/f-kotlin-aligned.log)、[Rust 工作区 202 项](../.tmp/qa-native-parity/f-kotlin-workspace-host.log)和 [Tauri 前端 49 项](../.tmp/qa-native-parity/f-kotlin-final-front.log)。另有 [6 项原生专项](../.tmp/qa-native-parity/f-kotlin-native-special.log)和[文档服务、Meld GIO 各 1 项](../.tmp/qa-native-parity/f-kotlin-service-gio.log)全部通过。原生专项在常规测试结束后单独运行。[本轮无窗计时](../.tmp/qa-native-parity/f-kotlin-final-headless.json) 目录路径和 Mercurial 回归使用 F 盘临时样本。宿主提供的另一临时路径含有井号，且目录名大小写与 Windows 规范路径不同，曾导致测试环境中的路径断言和 Mercurial 初始化失败。

差异段撤销候选的目录专项中，10 万文件第一次完整扫描用时 22.85 秒，随后五次用时 2.63 至 3.19 秒。单次替换候选复用同一批文件，第一次用时 3.86 秒，随后五次为 2.47 至 2.61 秒。两轮都使用 GPUI 无窗平台，操作系统文件缓存未清空，完整冷扫描的稳定性仍未达验收要求。[差异段候选记录](../.tmp/qa-native-parity/f-block-history-ccmp_native_preview-special.log) · [替换候选记录](../.tmp/qa-native-parity/f-replacement-final-ccmp_native_preview-special.log)

共享目录扫描器对两份文件直接逐块比较，三份文件复用基准文件的每个数据块。11 月 21 日测得双目录 1 万和 10 万文件的热扫描 P95 分别为 285 ms 和 2,909 ms。三目录每侧 200 个小文件的热扫描 P95 从 9 ms 降至 5 ms。在 F 盘新生成样本后的首次全内容扫描，两组分别耗时 34,541 ms 和 350,561 ms，超过 4 秒和 8 秒预算。首次扫描每组只有一次采样，操作系统文件缓存未清空。[测量方法和前后数据](perf.md#shared-scanner-with-two-or-three-roots-2026-11-21)

默认并发回归与其他 Release 构建同时执行时，原生 HTML 语法移动有一次未移动光标。两线程全套回归、构建结束后的[默认并发全套回归](../.tmp/qa-native-parity/f-folder-merge-idle-default-native.log)及该用例连续 20 次单独执行均通过；高负载下的触发条件尚未确认。前端参考用例现会等 CodeMirror 完成样本文档的解析，再核对快捷键行为。[首次失败](../.tmp/qa-native-parity/f-folder-merge-native.log) · [20 次单独复跑](../.tmp/qa-native-parity/f-folder-merge-html-repeat.log)

### 目录列表的选择和首次显示

打开目录时，首屏中第一个待确认的目录若只包含文件，可以在扫描其他子目录之前完成比较。提前比较限于最多 256 个不同条目、各侧合计 8 MiB。嵌套目录及超过预算的目录继续执行全量扫描。遇到扫描上限时，最终树保留原遍历顺序。预览期间只读，最终结果和目录写入确认继续使用会话和扫描版本。

两轮交换起跑顺序，每个版本在每种规模各保留 24 次完整扫描。十万文件时，首个已确认目录的后台 P95 从 291.10 ms 降至 35.78 ms，全量扫描的 P95 从 2,808 ms 增至 3,348 ms。原版首次更新包含两个已确认目录，新版先给出一个。实窗呈现另行验收。[计时边界、两轮原始数据与复跑方法](perf.md#windows-x64-backend-comparison-november-22)

在 F 盘每侧 10 万文件的 GPUI 无窗工作区专项中，首轮在 5.93 ms 绘出根条目名称，在 54.58 ms 绘出首个确认状态，完整扫描用时 76.39 秒。内容比较占 75.26 秒。随后五次完整扫描为 2.61 至 3.15 秒。每侧 1 万文件的首轮完整扫描用时 50.51 秒，随后五次为 0.36 至 0.45 秒。两组的首次全量扫描均超过预算，操作系统文件缓存未清空。[同一次扫描的界面与后台分段记录](../.tmp/qa-native-parity/f-root-first-final-native-special.log)

在另一行勾选文件、取消勾选或展开目录时，已选文件及其左右侧保持原位，与 Tauri 一致。所选子文件被折叠或筛选隐藏时，删除入口失效。重新显示后恢复原选区，期间明确选择其他行会覆盖旧选区。原生测试发送指针和键盘事件，在临时目录中检查删除确认的实际路径。列表重建时在同一次遍历中寻找显示行与原选区。

上一版 F 盘两目录每侧 10 万个文件，首轮在无窗工作区画出首批 256 个根条目耗时 5.91 ms，完整扫描耗时 473.95 秒，随后五次完整扫描耗时 2.52 至 4.04 秒。每侧 1 万个文件首次完整扫描耗时 20.57 秒，随后五次为 0.32 至 0.39 秒。首屏可以先显示待比较项。首次全内容扫描仍超预算。测量期间未清空系统缓存，另有编译任务，不能据此归因磁盘或比较算法。[逐次测量](../.tmp/qa-native-parity/f-folder-marker-native-special.log)

原生版打开两个或三个目录时，先列出各侧的根条目，再读取子目录并逐块比较文件。首次显示最多 256 行，按最终目录树的顺序排列，保留各侧的实际大小写和文件类型。目录和归档共用这条路径，归档需要先解包。根目录枚举超限或出错时，预览会标明列表不完整。

根目录枚举完整后，首屏直接标出元数据已经确定的状态，包括新增、缺失、类型冲突和大小不同。等长非空文件在完整内容比较模式下显示「待比较」，读完对应字节后显示结果。大目录按批更新首屏，某个根目录的子树比较完毕后才显示其汇总状态。各侧使用与最终列表相同的状态颜色、文字和符号。更新保留滚动位置。根目录枚举不完整时，预览保留未知状态。

服务完成全树扫描后才发放会话及修订号，复制和删除仍受完整性和确认检查约束。从首页打开时，预览占用内容区；从已有标签发起时，预览在内容区上方显示。用户切换标签后，晚到的预览受原请求的导航校验约束。

同一台 Windows 机器上，两版以相反顺序各跑两次交叉对照，共记录 96 次无窗打开。每侧 1 万文件时，首批确认差异的绘制 P95 从 307.34 ms 降至 63.66 ms，完整结果从 307.34 ms 增至 355.41 ms。每侧 10 万文件时，这两项 P95 分别从 2,745.24 ms 降至 330.63 ms 和 2,644.59 ms。首批均为两个已完成的根目录；全树就绪前，两种规模分别提前显示了首屏 50 项中的 38 项和 256 项中的全部结果。1 万文件完整结果的中位数也从 140.25 ms 增至 310.84 ms。单独切换同一可执行文件的预览开关，扫描器未复现相同幅度的退化，端到端差异的原因仍待确定。[全部样本、中位数和 P95](perf.md#time-to-the-first-confirmed-folder-differences)

Windows x64 Release 使用已有 F 盘样本，每个规模打开六次。计时从首页就绪后发起打开开始，使用 960×600 的 GPUI 无窗视图。十二次均在完整内容扫描结束前绘出了根列表，最终文件数和修改数全部正确。下表单位为毫秒；后五次的 P95 取最大值。文件缓存沿用前次运行，冷扫描预算仍待验收。[逐次记录](../.tmp/qa-native-parity/f-first-page-final-ccmp_native_preview-special.log)

| 每侧文件数 | 列出的根条目 | 第一次预览 / 完整结果绘制 | 后五次预览中位数 / P95 | 后五次完整结果绘制中位数 / P95 |
| --- | ---: | ---: | ---: | ---: |
| 1 万 | 50 | 4.02 / 277.39 | 2.91 / 3.21 | 235.51 / 257.67 |
| 10 万 | 256 | 3.82 / 2,761.12 | 7.12 / 8.05 | 2,484.64 / 2,643.45 |

在目录树和平铺列表选中一行时，各栏保留本侧的状态底色，当前操作栏另有青色轮廓。左右方向键切换操作栏。宽窗用符号和文字同时显示状态，窄窗仍在名称下说明变化。缺失一侧的元数据显示为「—」，零字节文件显示为「0 B」。启用权限列后，从左到右的元数据顺序与 Tauri 相同，依次为大小、权限和修改时间。

共享扫描器直接合并各侧已经排序的路径，只为目录保留构建父子关系所需的键。每侧 10 万文件时，构建目录树的中位耗时从 323.1 ms 降到 115.5 ms。[同机前后对照及原始样本](perf.md#merging-sorted-folder-entries-2026-11-22)

Windows 回归核对一至三侧的大小写、单侧条目、路径顺序和父行 ID。下表是增加预览前的测量，当时必须完成全量扫描才能绘出第一页。样本位于 F 盘，使用 GPUI 无窗平台，没有清空系统缓存。首次各测一次，随后五次的 P95 为五个样本中的最大值。[完整记录](../.tmp/qa-native-parity/f-folder-merge-final-ccmp_native_preview-special.log)

| 每侧文件数 | 根目录首批条目 | 首次总耗时 | 后五次总耗时中位数 / P95 | 后五次视图初始化及绘制中位数 / P95 |
| --- | ---: | ---: | ---: | ---: |
| 1 万 | 50 | 10.46 秒 | 245 / 267 ms | 14.7 / 17.4 ms |
| 10 万 | 256 | 436.94 秒 | 5.97 / 7.02 秒 | 124 / 331 ms |

两组首次打开都超过预算。10 万文件首次打开时，服务返回首批行前耗时 436.92 秒，随后视图初始化和绘制耗时 18 ms。操作系统实窗呈现仍未测量。

```powershell
$env:CCMP_FOLDER_BENCH_FIXTURES = (Resolve-Path '.tmp/qa-native-parity/f-tree-filters-fixtures').Path
cargo test --manifest-path apps/native-prototype/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --bin ccmp-native-preview benchmark_folder_first_page -- --ignored --nocapture --test-threads=1
```

### Sass、SCSS 和 LESS 的编辑快捷键

在双栏或三栏中编辑 `.scss` 和 `.less` 时，可以用 Ctrl+I 从变量名扩选至声明、mixin 或嵌套规则，用 Alt+左右方向键按语法移动，加 Shift 可保留选区起点。两版使用同一组 14 个样本逐次核对位置和选区方向，覆盖插值选择器、mixin 定义与调用、单位、中文、emoji 及大写扩展名。[共享按键样本](../tests/fixtures/editor-stylesheet.json)

缩进语法的 `.sass` 由独立的静态语法表处理。编辑器依据缩进识别样式规则的层级，支持在变量、声明、嵌套选择器和 mixin 之间移动与扩选，也支持回车和选区重缩进。共享样本包含 20 组语法导航、8 组回车及 2 组选区重缩进。两版分别运行自己的编辑器命令，并核对同一组结果。[导航样本](../tests/fixtures/editor-sass.json) · [行编辑样本](../tests/fixtures/editor-sass-indent.json)

另取上述样本里的 13 份不同源码，从每一个合法 Unicode 光标位置分别执行连续扩选、向左移动和向右移动，直至停在边界。原生解析及导航代码与仓库 Tauri 安装的 CodeMirror 在 566 个起点、1,698 条命令序列上的结果一致。另有窗口事件回归覆盖缩进变化使声明转移到外层规则，以及撤销后恢复原层级。[逐位置对照统计](../.tmp/qa-native-parity/f-sass-motion-audit.json)

```powershell
node --test apps/desktop/tests/editor-structure.test.mjs
cargo test --manifest-path apps/native-prototype/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --bin ccmp-native-preview sass
```

### PHP 模板和 WebAssembly 文本

在 PHP 模板中，`Ctrl+I` 可从 `name` 依次选中 `$user->name` 和 `echo $user->name;`。HTML 标签跨过 PHP 代码时仍保留嵌套关系，属性值扩选包含引号。原生和 Tauri 对照了 14 个样本，覆盖全部六个文件名扩展、内嵌 JavaScript、条件块、中文和 emoji。原生缩进回归还核对了 heredoc 内容和模板正文。[PHP 快捷键样本](../tests/fixtures/editor-php.json)

`.wat` 和 `.wast` 支持表达式扩选、按语法移动或延伸选区，以及嵌套表达式缩进。9 个样本检查了函数括号、数字、字符串、注释，以及写到文件末尾、括号尚未闭合的两层表达式。两种语言使用现有的后台任务和文档版本校验，测试从编辑器实际按键入口逐次比对光标位置与选区方向。[WebAssembly 快捷键样本](../tests/fixtures/editor-wast.json)

在仓库根目录可以复跑这两版的编辑器快捷键对照。

```powershell
node --test apps/desktop/tests/editor-structure.test.mjs
cargo test --manifest-path apps/native-prototype/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --bin ccmp-native-preview shortcuts_match_the_desktop_language_loader
```

### SQL 文件的语法导航

在双栏或三栏文本窗格中打开 `.sql`、`.cql` 或 `.pls` 后，`Ctrl+I` 逐级扩展选区。例如在 `acct.profile.name` 中可依次选中 `profile`、完整列名、所在语句。`Alt+←/→` 按 SQL 记号移动，加入 Shift 时保留原选区锚点。解析复用文档版本缓存，只在执行语法操作时读取所需的语法树。大文件显示模式沿用现有的编辑与查找路径。

两版共用[快捷键样本](../tests/fixtures/editor-sql.json)，覆盖 UTF-16 与 UTF-8 坐标、中文、emoji、嵌套块注释、CQL 行注释、PL/SQL 引号、多条语句和通配列。Tauri 用当前安装的 CodeMirror 执行命令，原生版从临时文件打开比较并向编辑器发送按键。原生的解析表随 EXE 编译，正常构建无需安装语法生成器。

```powershell
node --test apps/desktop/tests/editor-structure.test.mjs
cargo test --manifest-path apps/native-prototype/Cargo.toml --locked --offline --release --target x86_64-pc-windows-msvc --bin ccmp-native-preview sql_shortcuts
```

### 导出比较文件与统一补丁

原生 Windows 保存对话框为比较文件提供 `.meldcmp` 类型，为补丁提供 `.patch` 和 `.diff`。默认文件名分别为 `comparison.meldcmp` 与 `changes.patch`。扩展名由系统对话框处理，应用拿到最终目标路径后，交由共享保存服务检查并写入。

补丁预览支持点击外侧空白或按 Esc 关闭。关闭时释放完整补丁文本和只读预览编辑器。生成期间关闭并反向重新打开时，只显示重新选择的方向。取消保存后可在同一预览继续导出；选址期间如果文档发生变化，已有的目标文件会保留原字节。

### 从首页选择图片、补齐三方输入和重开最近记录

Windows 原生版在从「比较图片」入口选图和在图片标签中更换一侧时，通过 rfd 0.17.2 向当前窗口所属的系统文件选择器传入图片扩展名筛选。筛选与共享解码服务共用扩展名清单。十六进制模式可以直接比较图片、归档和其他普通文件的字节。无窗测试验证了模式选择、单选与多选、取消后保留原输入，以及在十六进制模式下打开 TIFF 和 ZIP 路径。系统弹窗中的筛选显示待实窗验证。

先选择本地文件，再向首页整体拖入两份文件时，两版都按拖入顺序填写中间的结果栏和右边的远端栏。打开最近记录会取消首页尚未完成的输入检查。如果最近记录中的文件已移走，当前选择保留，排队的旧文件不会打开第二个比较。Tauri 首页读取损坏的 `.meldcmp` 时会就地显示错误，并保留已经选好的输入。

在仓库根目录可单独运行首页回归。

```powershell
cargo test --locked --offline --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc --bin ccmp-native-preview workbench::home::tests
node --test apps/desktop/tests/home-inputs.test.mjs
```

### 在目录比较中翻页和应用文件筛选

原生目录列表支持 Page Up 和 Page Down，每次移动当前可见高度所容纳的行数。选中右侧再加载更多条目，光标会留在右侧。若新页的右侧文件缺失，删除键不会作用到左侧文件。新页的条目全部被筛掉且没有下一页时，清除当前选择，避免误操作相邻的旧文件。

在原生扫描设置中输入 `*.log` 等排除规则后，可以按 Enter 应用并重扫。Tauri 的偏好设置和目录工具栏也统一把浅比较显示为「仅比较大小和修改时间」。该选项会遍历子目录，并按大小和修改时间判断普通文件是否一致。

### 解包目录中的文本、子目录与另存位置

在干净的双栏编辑器中重新选择一栏文件时，共享文档服务按磁盘实际路径识别应用解包的内容。受保护的一栏保持只读，工作目录中的另一栏仍可编辑。如果把解包目录重新作为文件夹比较的输入，新的标签会持有该目录，并禁用复制、删除、加入最近记录和导出比较。直接比较原始 ZIP 或 TAR 文件与工作目录时，仍可以保存使用原始路径的比较。

文档另存、UTF-8 草稿恢复和补丁或比较文件导出都会检查目标位置。写入已有解包文件或在解包目录中新建文件会被拦截。文本另存提示保留所选编码并允许重新选址。普通磁盘路径继续沿用原有的外部改动和并发写入检查。

### 更换归档图片与计算像素差异

原生图片标签逐栏更换文件。从 TAR 打开图片后，即使关闭来源目录，仍可在同一标签选择该解包目录里的另一张图片。换成两张普通磁盘图片后，可以把当前组合写入最近记录和 `.meldcmp`。取消选择或解码失败会保留之前显示的图片和路径。归档子标签只需保留临时目录，关闭来源标签即可释放目录扫描树。

Tauri 从同一份打开时的文件字节生成预览和像素差异。每个标签发起一次像素比较，切回标签会复用其结果。后台完成比较后释放用于解码的输入字节。回归使用两张 3×2 PNG，打开时恰有一个像素不同，随后把两份文件改为相同并重新打开，最后删除两份磁盘样本。两个标签分别得到 1 和 0 个差异像素。无窗原生回归在真实 TAR 和 PNG 上走完两栏替换、最近记录和导出，再读取保存的比较文件核对路径。

### 从目录或归档打开文件后切换格式

从普通目录比较中打开十六进制文件，再切到文本，两侧可以独立编辑并保存。归档比较中的受保护输入继续只读。把其中一份另存到工作目录后，该副本可以独立编辑、重选编码和保存。单栏手动开启的只读锁也能在切换后单独解除。Tauri 从文本进入十六进制再返回时会带回各栏显式选择的解码器。

原生版在有未保存内容时重选编码，会保留原标签的编辑器和草稿，新标签从磁盘按选定编码读取。每份输入持有自己的归档引用。关闭来源目录或切换格式后仍可读取解包文件，最后一个引用关闭时才清理。Tauri 后端用文档或十六进制会话 ID 核对当前输入路径，已关闭的会话和顺序不符的文件都会被拒绝。

### C 头文件与 Arduino 草图的着色和扩选

原生版的 `.h` 文件原先默认使用 Objective-C 的配色规则，`.ino` 没有默认语法。现在这两种文件与 `.c` 都按 Tauri 的 C++ 模式着色，包括大写扩展名。对 `.c` 和 `.h` 执行语法命令时，如果 C++ 解析有错误而 C 能完整解析，则采用 C 语法树，保留以 `class` 等作为标识符的合法 C 代码。重新解析继续使用同一个任务的超时与取消机制。

从 `board::device::Reading<unsigned>` 的 `device` 开始按 `Ctrl+I`，依次选中 `device`、`board::device`、`board::device::Reading` 和带模板参数的完整类型。Tauri 测试用当前安装的 CodeMirror 执行命令，GPUI 测试从真实临时文件打开比较并发送快捷键。两边逐步核对[同一组选区样本](../tests/fixtures/editor-c-family.json)，另有原生回归检验改动头文件后在两种语法树间切换。

### 目录树按状态筛选，平铺视图按可列出的条目计数

在 GPUI 和 Tauri 中只勾选“缺失”时，树中会显示缺失行和通往它们的父目录，完全相同的分支会隐藏。收起的分支和未加载的子页参与判断。扫描时从叶到根汇总六种状态，分页时每个目录仅附带一个状态掩码。取消全部状态后显示空结果，可以直接恢复显示全部。

平铺视图的筛选计数只包括可在该视图列出的条目。文件与目录同名的类型冲突仍占一行。同一文件可在一侧为新增、另一侧为缺失，两种状态各计一次。树形视图继续计入目录自身的状态。

Windows x64 Release 通过 [221 项原生应用和 5 项独立对齐测试](../.tmp/qa-native-parity/f-tree-filters-native.log)、[187 项 Rust 工作区测试](../.tmp/qa-native-parity/f-tree-filters-workspace.log)和 [29 项前端测试](../.tmp/qa-native-parity/f-tree-filters-front.log)。原生用例在超过一页的树中用键盘展开父目录，选中缺失侧并按删除键，核对没有启动删除操作。三侧目录回归核对尚未展开的目录、空目录、类型冲突和两种视图的计数。另有 [4 项原生专项](../.tmp/qa-native-parity/f-tree-filters-native-manual.log)、[1 项服务专项](../.tmp/qa-native-parity/f-tree-filters-ccmp_service-manual.log)和 [1 项 Meld GIO 互读](../.tmp/qa-native-parity/f-tree-filters-meld_gio-manual.log)通过。

本轮 [原生便携 EXE](../.tmp/qa-native-parity/native-tree-filters-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,359,552 字节（44.21 MiB），[Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,439,296 字节（15.68 MiB）。[PE 架构及 SHA-256](../.tmp/qa-native-parity/native-tree-filters-windows-x64/verified.json)

在 F 盘重建固定样本后，共享后端首次扫描 1 万和 10 万文件分别用时 34.541 秒和 350.561 秒，两项都超出预算。随后各扫 11 次，P95 分别为 0.299 秒和 2.850 秒，达到热扫描预算。测量未包括窗口呈现，也未清理系统文件缓存。[原始数据与复跑命令](perf.md#directory-state-filters-and-full-content-scanning-2026-11-21)

### 从命令行打开特殊文件名并保存自动合并结果

两个桌面程序共用启动参数解析器。`--` 后的参数均作为文件名传入，支持 `always`、`--diff` 和 `@blank`。带值的长选项也接受等号形式，例如 `--label=本地` 和 `--output=合并.txt`。放在第一组 `--diff` 前的自动合并和输出选项会作用于第一组文件。

原生工作区回归从临时目录按相对路径打开上述三个实际文件，检查输出中的中文、emoji 和冲突标记，再执行撤销、处理外部修改并另存恢复结果。Tauri 启动时也会核对三份输入的版本，只保存此次合并的结果版本，并按结果文档更新保存状态和日志。在服务回归中，写入指定版本前修改结果会保留新草稿和目标原有字节。

独立 CLI 的文本补丁按索引读取差异行并缓冲写入标准输出。Windows x64 Release 比较 3 万行、6,000 处独立修改，各版本预热一次并交叉采集十次，从启动到读完输出并退出。中位数从 394.89 ms 降至 16.08 ms，P95 从 418.60 ms 降至 19.35 ms。所有输出的 477,112 字节均相同。[原始样本](../.tmp/qa-native-parity/f-launch-paths-patch-ab.json) · [复跑脚本](../.tmp/qa-native-parity/f-launch-paths-patch-ab.py)

Windows x64 Release 的 [原生便携 EXE](../.tmp/qa-native-parity/native-launch-paths-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,353,408 字节（44.21 MiB），[Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,431,616 字节（15.67 MiB）。[PE 和 SHA-256](../.tmp/qa-native-parity/native-launch-paths-windows-x64/verified.json)

常规回归共 440 项通过，包括 [221 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-launch-paths-native.log)、[186 项 Rust 工作区测试](../.tmp/qa-native-parity/f-launch-paths-final-workspace.log)及 [28 项前端测试](../.tmp/qa-native-parity/f-launch-paths-front.log)。额外通过 [4 项原生专项](../.tmp/qa-native-parity/f-launch-paths-native-manual.log)、[1 项服务专项](../.tmp/qa-native-parity/f-launch-paths-ccmp_service-manual.log)及 [1 项 Meld GIO 互读](../.tmp/qa-native-parity/f-launch-paths-meld_gio-manual.log)。原生文件选择、输入法、高 DPI、实窗操作和两版整机性能对照仍待验证。

### 大文件在中间插入多行后的编辑重算

10 万行精确对齐样本中，单侧编辑后的后台比较 P95 从 118 ms 降至 11 ms，输入到无窗工作区绘制的 P95 从 126.70 ms 降至 22.39 ms。优化前后各采集 80 次编辑。测试时钟跳过了 80 ms 防抖等待，Windows 桌面呈现未计入。映射滚动模式的滚动绘制 P95 从 2.55 ms 变为 3.02 ms。[完整数据、计时边界和复跑命令](perf.md#gpui-edit-latency-with-an-inserted-block-2026-11-21)

共享 Rust 引擎现在能直接确定部分不等长大文件的差异段。只有两边共有的行均为唯一且顺序一致时才启用。分配行标识时核对实际文本和换行标签。共有行出现重复或移动时继续使用通用 Histogram 算法。回归将短序列的行哈希强制设为相同值，逐段与原算法对照，并对大文件验证双向比较、缩进后处理、末尾换行和严格换行标签。新旧 CLI 在五组 2 万行用例中产生了逐字节相同的 JSON。[CLI 对照记录](../.tmp/qa-native-parity/f-ordered-lines-cli.json)

Windows x64 Release 的 [GPUI 便携 EXE](../.tmp/qa-native-parity/native-ordered-lines-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,349,312 字节（44.20 MiB），同一工作树的 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,425,472 字节（15.66 MiB）。[PE 架构与 SHA-256 记录](../.tmp/qa-native-parity/native-ordered-lines-windows-x64/verified.json)

常规回归共 437 项通过，包括 [221 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-ordered-lines-native.log)、[183 项 Rust 工作区测试](../.tmp/qa-native-parity/f-ordered-lines-workspace.log)和 [28 项前端测试](../.tmp/qa-native-parity/f-ordered-lines-front.log)。

### 多个标签另存到同一目标时的覆盖保护

Windows x64 Release 的 [GPUI 便携 EXE](../.tmp/qa-native-parity/native-safe-copy-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,348,288 字节（44.20 MiB），同一工作树的 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,424,448 字节（15.66 MiB）。[PE 架构与 SHA-256 记录](../.tmp/qa-native-parity/native-safe-copy-windows-x64/verified.json)

已复现两个标签同时另存到同一文件、两次都返回成功、磁盘只剩最后一份草稿的问题。回归先锁住目标路径，等两个独立文档的保存请求都排队，再放行。修复前实测两次成功。[修复前日志](../.tmp/qa-native-parity/f-pending-save-before.log)

共享保存服务在等待目标路径的写入锁之前记录副本目标的原始字节摘要或不存在状态。取得锁后沿用临时文件替换前的复核。两个任务观察到同一初始状态后，如果先写入的一方改变了目标字节，后写入的一方保留原路径和未保存编辑。两版界面均显示变化的副本目标；重新选择目标时沿用原编码或之前选定的 UTF-8。普通保存继续使用打开源文件时的摘要。

恢复编辑器副本、导出补丁和比较文件也会检查等待期间的变化。Tauri 使用与原生版一致的恢复副本接口，仅在副本成功写盘后确认编辑器快照，写入期间的新编辑排在恢复操作之后。Tauri 的另存结果按文档 ID 更新路径，同路径的其他栏继续关联自己的文档。

Windows 常规回归共 435 项通过，包括 [221 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-pending-save-native.log)、[181 项 Rust 工作区测试](../.tmp/qa-native-parity/f-copy-recovery-workspace.log)及 [28 项前端测试](../.tmp/qa-native-parity/f-copy-recovery-frontend.log)。并发测试覆盖新目标、已有副本及目标文件在等待期间被等长改写的情形。原生无窗工作区还核对了关闭标签时的冲突、取消另存、重选路径并成功保存，以及原件、另一栏和新副本各自的磁盘字节。

[4 项原生专项](../.tmp/qa-native-parity/f-pending-save-native-manual.log)、[服务基准](../.tmp/qa-native-parity/f-pending-save-ccmp_service-manual.log)和 [Meld GIO 互读](../.tmp/qa-native-parity/f-pending-save-meld_gio-manual.log)均运行通过。10 万行精确对齐下两轮无窗编辑到绘制的 P95 分别为 216.25 和 225.84 ms，80 ms 防抖由测试时钟推进。实窗编辑到可见差异的 250 ms 门槛仍待验证。[原始采样及计时边界](../.tmp/qa-native-parity/f-pending-save-headless-perf.json)

### 从最近记录恢复文本格式和分栏编码

原生工作区从首页或菜单重开比较时，会恢复逐栏手选的解码器。双栏的顺序为左、右，三方为本地、结果、远端。自动识别的栏重新读取磁盘内容。切换到十六进制再回到原文本标签后，最近记录也保留原先的文本解码器。Tauri 的最近记录同样保存逐栏编码和显式选择的文本视图。旧记录沿用各自原有的视图规则。

Windows x64 Release 的 [GPUI 便携 EXE](../.tmp/qa-native-parity/native-recent-decoders-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,341,120 字节（44.19 MiB），同一工作树的 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,369,152 字节（15.61 MiB）。[PE 架构与 SHA-256 记录](../.tmp/qa-native-parity/native-recent-decoders-windows-x64/verified.json)

常规回归共 429 项通过，包括 [221 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-recent-decoders-native.log)、[178 项 Rust 工作区测试](../.tmp/qa-native-parity/f-recent-decoders-workspace.log)、[1 项旧配置专项](../.tmp/qa-native-parity/f-recent-decoders-legacy.log)和 [24 项前端测试](../.tmp/qa-native-parity/f-recent-decoders-frontend.log)。新增原生用例把配置写到临时目录，修改自动识别栏的磁盘编码，创建新的工作区并从最近记录重新打开双栏和三方，检查实际文本及解码器。系统输入法、高 DPI 实窗显示和两版的同机端到端 A/B 仍待验收。

### 分栏编码、保存会话与损坏文本恢复

Windows x64 Release 的 [GPUI 便携 EXE](../.tmp/qa-native-parity/native-decoder-restore-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,332,416 字节（44.19 MiB），同一工作树的 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,369,664 字节（15.61 MiB）。[PE 架构与 SHA-256 校验](../.tmp/qa-native-parity/native-decoder-restore-windows-x64/verified.json)

GPUI 和 Tauri 的双栏、三方文本比较会把手选编码保存到 `.meldcmp`。再次打开会话时，手选 GB2312 的栏按 GBK 兼容规则读取，自动识别的栏根据磁盘当前字节重新检测。三方会话按本地、结果、远端保存顺序。两版共用读取器和写入器，附加信息放在 INI 注释里。只有自动识别的会话沿用原有格式。

显式选择 UTF-16LE 时，BOM 后的首个 NUL 字符会正确保留。UTF-16 和 UTF-32 输入末尾被截断时，显示替代字符 `�` 标明损坏位置。可以另存 UTF-8 副本，原文件覆盖保护继续生效。最初在强制文本视图打开的文件可以按相同模式重新载入。带 BOM 的 UTF-8 解码一次即可同时得到正文和有损标志。

[修复前的两个失败用例](../.tmp/qa-native-parity/f-decoder-before.log)分别重现了多出 BOM 字符和缺失末尾替代字符。回归在临时文件中核对 UTF-16/32 大小端、CRLF、中文和 emoji，检查另存后原件字节，并通过 GPUI 工作区导出和重开双栏、三方会话。

Windows 常规回归 **425 项通过**，包括 [220 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-decoder-restore-native.log)、[178 项 Rust 工作区测试](../.tmp/qa-native-parity/f-decoder-restore-workspace.log)和 [22 项前端测试](../.tmp/qa-native-parity/f-encoding-session-frontend.log)。另行通过 [4 项原生专项](../.tmp/qa-native-parity/f-decoder-restore-native-manual.log)、[1 项服务基准](../.tmp/qa-native-parity/f-decoder-restore-workspace-manual.log)和 [1 项已安装 Meld GIO 互读测试](../.tmp/qa-native-parity/f-decoder-restore-meld.log)。实窗系统输入法、高 DPI 显示及 GPUI 与 Tauri 的同机端到端 A/B 仍待验收。

### 从目录导出的 Windows 文件路径

本轮 [GPUI 原生 EXE](../.tmp/qa-native-parity/native-ntfs-session-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,320,128 字节（44.17 MiB），[Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,358,400 字节（15.60 MiB）。[Windows x64 与 SHA-256 校验](../.tmp/qa-native-parity/native-ntfs-session-windows-x64/verified.json)

Windows 目录扫描会返回带 `\\?\` 前缀的实际路径。旧版恢复某些 `.meldcmp` 时把前缀读成使用正斜杠的普通路径。同一个 NTFS 目录里若同时有 `same` 和 `same.`，选取后者导出的会话可能读到前者。[修复前的字节回归](../.tmp/qa-native-parity/f-drive-uri-before.log)

GPUI 和 Tauri 共用的读取器现在按 Windows 原生分隔符恢复会话里的扩展盘符路径和扩展 UNC 路径。导出普通盘符文件时使用 `file:///F:/…` 形式。末尾有句点、空格或包含 DOS 保留名的扩展路径保留前缀，使两次打开指向同一文件。原有文件视图提示和分号转义规则继续生效。

已使用本机 Meld 3.24.1 安装随附的 GIO 动态库通过双向互读专项。测试写出两份内容不同、文件名只差末尾句点的临时文件，让 GIO 按导出的 URI 读取字节，再用 GIO 生成的 URI 写回会话交给共享读取器。包含中文、空格、分号、井号和百分号的文件名在两个方向都选中了正确文件。[互读用例](../crates/ccmp-config/tests/meld_gio.rs) · [Windows 运行日志](../.tmp/qa-native-parity/f-ntfs-session-meld.log)

Windows 上可用下列命令复跑，Python 3.10 及以上版本须与 Meld 的 DLL 架构一致。

```powershell
$env:CCMP_MELD_GIO_DIR = 'D:/Program Files/Meld/_internal'
cargo test --release --locked --offline --target x86_64-pc-windows-msvc -p ccmp-config --test meld_gio -- --ignored
```

Windows x64 Release 常规回归共 419 项通过，含 [219 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-ntfs-shortcuts-native.log)、[173 项 Rust 工作区测试](../.tmp/qa-native-parity/f-ntfs-session-workspace.log)和 [22 项前端测试](../.tmp/qa-native-parity/f-ntfs-session-front.log)。原生工作区测试使用与正式版相同的编辑快捷键，从目录打开测试文件、导出会话、重开、修改左栏并按 Ctrl+S，随后核对两侧目录内四份文件的内容。UNC 用例验证序列化与解析，本轮没有连接网络共享。

除常规回归和 Meld GIO 互读外，[4 项原生专项](../.tmp/qa-native-parity/f-ntfs-shortcuts-native-manual.log)及 [1 项服务基准](../.tmp/qa-native-parity/f-ntfs-session-workspace-manual.log)通过。

### 从目录批量打开文件及平铺类型冲突行

本轮 [GPUI Windows x64 便携 EXE](../.tmp/qa-native-parity/native-folder-batch-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,315,520 字节（44.17 MiB）。同一工作树的 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,353,280 字节（15.60 MiB）。[程序头与 SHA-256 校验记录](../.tmp/qa-native-parity/native-folder-batch-windows-x64/verified.json)

两版的「比较差异」按钮显示可以打开的普通文件组数。文件系统状态统计仍包含目标不同的符号链接。只有一侧存在的文件也可以做标记，批量比较时保留这个标记，只打开有至少两份普通文件的行。能配对的行在第一份普通文件旁显示标记按钮。一次最多打开 40 组，超过上限时整批保留。标记顺序决定标签顺序。

批量操作使用同一个 Rust 服务，按扫描版本解析各侧实际路径。Tauri 每批发送一次解析请求，每个文件仍分别校验路径和类型。最后一项在扫描后消失时，服务返回错误，前面的文件也不会从这次请求中打开。

平铺列表保留一侧是目录、另一侧是文件的类型冲突行。三方比较中有两份普通文件时，可以从文件侧打开双栏比较。平铺状态下目录侧提示切换到树形视图。树形视图展开过的子项在平铺列表中只出现一次，冲突状态筛选也作用于这一行。

Windows x64 Release 常规回归 415 项通过，含 [218 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-batch-bookmarks-native.log)、[170 项 Rust 工作区测试](../.tmp/qa-native-parity/f-flat-batch-workspace.log)和 [22 项前端测试](../.tmp/qa-native-parity/f-flat-batch-front.log)。真实 NTFS 样本包含 40 组内容不同的文件和 1 对指向不同目录的联接，核对了 41 项差异、40 组可打开文件及所选路径上的实际字节。新增第 41 组普通文件后整批返回空列表。另有标记顺序、单侧标记保留、重扫后旧 ID 失效，以及扫描后删除最后一个目标的回归用例。

另行执行的 [4 项原生专项](../.tmp/qa-native-parity/f-batch-bookmarks-native-manual.log)和 [1 项服务基准](../.tmp/qa-native-parity/f-flat-batch-workspace-manual.log)通过。界面用例在 GPUI 无窗平台运行，未验收实窗呈现或系统缩放。

### 在版本库中选择并打开文件

本轮 [GPUI Windows x64 便携 EXE](../.tmp/qa-native-parity/native-repository-list-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,309,376 字节（44.16 MiB）。现有 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,295,936 字节（15.54 MiB）。[程序头与 SHA-256 校验记录](../.tmp/qa-native-parity/native-repository-list-windows-x64/verified.json)

打开或切回版本库标签后可以直接用 ↑ / ↓ 选行，Home / End 跳到首末，Page Up / Page Down 按当前列表的可见高度翻页。导航按筛选后的文件顺序移动。Enter 打开所选文件的版本对照，Git 冲突打开三栏合并。焦点在提交说明里时，Enter 仍用于换行。F1 列出了这些操作。

文件列表继续只绘制可见行。滚动条可以拖动，按键选中屏外文件会自动滚入视野。指针悬停在截断的文件名上可以查看完整相对路径，重命名行同时显示新旧路径。

Windows x64 Release 通过 [218 项原生应用和 5 项对齐回归](../.tmp/qa-native-parity/f-repo-list-native.log)、[169 项 Rust 工作区测试](../.tmp/qa-native-parity/f-repo-list-workspace.log)和 [19 项前端回归](../.tmp/qa-native-parity/f-repo-list-front.log)。另行运行的 [4 项原生专项](../.tmp/qa-native-parity/f-repo-list-native-manual.log)和 [1 项服务基准](../.tmp/qa-native-parity/f-repo-list-workspace-manual.log)通过。版本库专项在真实临时 Git 仓库创建 96 个未跟踪文件和 1 个已修改文件，检查筛选后的选择、滚动偏移、忙碌时的输入和提交说明中的换行。另一个工作区测试通过 Home、Enter 打开真实合并冲突，核对两侧 Git 索引阶段的内容，保存并暂存合并结果。上述界面输入测试使用 GPUI 无窗平台。

### 从首页、最近记录和命令行恢复比较

F 盘同一工作树的 Windows x64 Release 原始 EXE 分别为 [GPUI 46,300,160 字节（44.16 MiB）](../.tmp/qa-native-parity/native-home-session-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 和 [Tauri 16,295,936 字节（15.54 MiB）](../target/x86_64-pc-windows-msvc/release/codecomparison.exe)。[程序头、版本和 SHA-256 校验](../.tmp/qa-native-parity/native-home-session-windows-x64/verified.json)

该候选在左栏和中栏已有两项时即可启动双栏比较，并按屏幕顺序传入路径。回归用例分别使用真实文本、目录和 TAR 归档验证打开结果。当前首页默认显示三个槽位，见上方的首页章节。

从首页或菜单打开最近记录时，请求绑定到发起操作时的标签和导航版本。打开完成前切换标签，迟到的结果或错误不会抢走焦点。回归用例切离再切回含未保存草稿的标签，核对活动标签、草稿内容和磁盘原文。

两版共用的 `.meldcmp` 导出会把相对输入解析为绝对文件 URI。以前导出 `left.txt` 可能写成 `file:///left.txt`，重新打开时指向盘根。新用例用含中文、空格、分号、井号和百分号的临时文件名导出会话，重新读入后核对两侧路径及实际文件字节。Tauri 的首次启动也按启动工作目录解析输入。对于 `@blank`、`--comparison-file` 和多个 `--diff` 分组，两版按相同次序处理空白比较、保存的会话和其余输入。

Windows x64 Release 常规回归 410 项通过，含 [217 项原生应用和 5 项对齐测试](../.tmp/qa-native-parity/f-home-session-native-final.log)、[169 项 Rust 工作区测试](../.tmp/qa-native-parity/f-home-session-workspace.log)和 [19 项前端测试](../.tmp/qa-native-parity/f-home-session-front.log)。另行执行的 [4 项原生专项测试](../.tmp/qa-native-parity/f-home-session-native-manual.log)和 [1 项服务基准](../.tmp/qa-native-parity/f-home-session-workspace-manual.log)通过。原生专项首次在受限文件访问下有两项失败，使用相同测试程序和可访问的 F 盘临时样本复跑，四项均通过。桌面呈现、系统输入法、缩放与同机端到端性能 A/B 仍未验收。

### 光标所在行的复制、剪切和粘贴

当前 [GPUI 原生 EXE](../.tmp/qa-native-parity/native-line-clipboard-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,296,064 字节（44.15 MiB），比上一次模板编辑构建增加 13 KiB。对应的 [Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,290,816 字节（15.54 MiB）。[Windows x64 和 SHA-256 校验](../.tmp/qa-native-parity/native-line-clipboard-windows-x64/verified.json)

在双栏或合并编辑器中，将单个光标留在一行内，按 `Ctrl+C` 可复制整行正文，按 `Ctrl+X` 可剪切该行。粘贴到另一个空选区时，文本插在目标行上方，光标留在目标行原来的列。复制时显式选中文字，或粘贴时选中文字，仍按字符处理。剪切末行时保留前一行的分隔符。剪切空行后可以在另一栏粘贴出一行空白。

右键菜单与快捷键使用同一套操作。原生版通过字节数和 SHA-256 识别最近一次整行复制，整行剪切会先读回剪贴板确认内容完整，再修改文档。按键测试跨两栏检查中文、emoji、混合 CRLF/CR/LF、普通选区粘贴、只读、撤销和重做。Tauri 的对照结果来自当前工作树锁定的 CodeMirror 复制、剪切和粘贴处理函数。[Tauri 对照结果](../.tmp/qa-native-parity/f-line-clipboard-reference.log)

当前构建通过 215 项原生应用回归、5 项独立对齐回归、168 项 Rust 工作区回归和 18 项前端回归。[原生与对齐](../.tmp/qa-native-parity/f-line-clipboard-final-native.log) · [Rust 工作区](../.tmp/qa-native-parity/f-line-clipboard-workspace.log) · [前端](../.tmp/qa-native-parity/f-line-clipboard-front.log)

固定 Windows 样本每种打开场景执行 20 次，单侧编辑执行 40 次。1 万 / 10 万行的后台初次比较 P95 为 2.43 / 7.90 ms。10 万行单侧编辑到后台比较返回的中位数 / P95 为 10.08 / 11.86 ms，10 MiB 文件读取、注册并首次比较的中位数 / P95 为 30.49 / 31.53 ms。测量范围仅为两版共用的 Rust 服务，桌面端到端延迟另需实窗测量。[各轮原始样本](../.tmp/qa-native-parity/f-line-clipboard-service-perf.json)

### 模板编辑中的行注释和块注释

本轮 [GPUI 原生 EXE](../.tmp/qa-native-parity/native-template-editing-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,282,752 字节（44.14 MiB），[Tauri EXE](../target/x86_64-pc-windows-msvc/release/codecomparison.exe) 为 16,290,816 字节（15.54 MiB）。两者均在 F 盘从当前工作树构建，并校验了 Windows x64 GUI 程序头和 SHA-256。[产物校验记录](../.tmp/qa-native-parity/native-template-editing-windows-x64/verified.json)

在 Vue、Liquid 和 Jinja（`.j2`、`.jinja`、`.jinja2`）里，`Ctrl+/` 和 `Alt+Shift+A` 会依据选区所在的语言选择注释符。HTML 标记使用 `<!-- -->`，脚本使用 `//` 或 `/* */`，样式使用 `/* */`。Vue 指令值和插值可使用脚本注释，Liquid 标签使用 `#`。Jinja 表达式没有对应命令时保留原文和撤销历史。同时修复了 Tauri 版对 JSON-LD 执行这两个命令会抛出异常的问题。

两版分别对 233 个文件名运行两种命令，检查同一选区的编辑结果。[文件名样本](../tests/fixtures/editor-language-defaults.json)覆盖当前 CodeMirror 注册的扩展名。另有 [46 组按键与撤销样本](../tests/fixtures/editor-comments.json)和 [17 份模板的 711 个 Unicode 字符边界](../tests/fixtures/editor-template-contexts.json)，覆盖中英文、emoji、嵌入语法、未闭合表达式和文件末尾。模板上下文在原生后台按需计算，扫描前缀上限 8 MiB，向后取最多 16 KiB，达到 500 ms 超时则保留原文。超长上下文与这些样本之外的语法恢复行为仍有差异的可能。

Windows x64 Release 本轮通过 212 项原生应用回归、5 项独立对齐回归、168 项 Rust 工作区回归和 18 项前端回归。[原生应用与对齐日志](../.tmp/qa-native-parity/f-template-final-native.log) · [工作区日志](../.tmp/qa-native-parity/f-template-workspace.log) · [前端日志](../.tmp/qa-native-parity/f-template-final-front.log)

### 从目录类型冲突行打开文件

本轮 [GPUI 原生 Windows x64 EXE](../.tmp/qa-native-parity/native-folder-conflict-windows-x64/CodeComparison-Native-0.1.0-x64.exe) 为 46,244,352 字节（44.10 MiB），同一工作树构建的 Tauri EXE 为 16,290,816 字节（15.54 MiB）。[两份程序的 SHA-256 与架构校验](../.tmp/qa-native-parity/native-folder-conflict-windows-x64/verified.json)

三方目录比较的树形列表中，同一行可以同时包含目录和普通文件。双击目录侧可展开或收起子项，双击文件侧可比较该行的两份普通文件。原生列表的 Enter 和底部操作按钮也采用所选侧的实际类型。只有一份可用文件时会说明原因。类型冲突行保留各侧的路径拼写，复用扫描版本校验来解析打开请求。

有两份可比文件的冲突行也能标记。目录侧保留展开箭头，标记按钮放在第一份普通文件旁。原生版刷新扫描后用新行 ID 恢复标记。Tauri 在左侧缺失时也会将标记放到实际存在的条目旁。原生版报告不完整扫描时显示问题条数，将指针停在提示上可查看扫描器返回的全部具体原因。

Windows x64 Release 通过 210 项原生应用、5 项对齐、168 项 Rust 工作区和 16 项前端回归，另有 5 项专项基准执行成功。原生目录用例从三个真实临时目录建立扫描，验证单击只选中、双击打开一次、连续第三击保持选中，以及 Enter、标记和刷新后的打开路径。10 万项平铺列表分 256 项一页，七轮增量追加的累计耗时中位数为 1.093 ms，计时范围为已加载条目的列表更新，不含磁盘扫描或窗口绘制。[原生测试](../.tmp/qa-native-parity/f-folder-filetypes-native.log) · [前端测试](../.tmp/qa-native-parity/f-folder-filetypes-front.log) · [专项原始数据](../.tmp/qa-native-parity/f-folder-filetypes-native-manual.log)

### 文件名对应的注释命令

原生版的 Go 源码支持 `Alt+Shift+A` 添加或去除 `/* */`。项目锁定的 CodeMirror 对 `.m` 优先选择 Mathematica，对 `.sig` 优先选择 PGP。两版现在都为前者使用 `(* *)`，为后者保留原内容与选区。[20 组按键样本](../tests/fixtures/editor-comments.json)中，两组签名文件用例分别执行行注释和块注释，检查命令没有产生编辑。

早期在同机用 `abc\ndef` 样本的起始位置检查了 123 种 CodeMirror 语言的 233 个文件名，发现三个 Jinja 扩展名、Liquid 和 Vue 的差异。这五个文件名现已纳入上方的双命令回归。[早期文件名对照](../.tmp/qa-native-parity/f-language-comment-differences-after.json)

### PHP 模板和 Unicode 注释快捷键

在 PHP 模板中，`Ctrl+/` 根据所在位置选择注释符。HTML 标记使用 `<!-- -->`，PHP 和内嵌 JavaScript 使用 `//`，CSS 使用 `/* */`。`.php`、`.php3`、`.php4`、`.php5`、`.php7` 和 `.phtml` 共用这一行为。原生版在后台查询语法，一次扫描取得行首与正文的上下文。

选中多行后添加注释时，半角空格、全角空格和制表符按 CodeMirror 的 UTF-16 位置对齐。`Alt+Shift+A` 取消块注释时按选区边界识别标记，可移除紧邻标记的一个空白字符。原生回归还覆盖带 BOM 且混用 CR、LF、CRLF 的文件，分别检查取消注释、撤销、重做后保存的原始字节。

最初的 16 组按键样本包含中文、emoji、内外标记的 50 单位搜索边界、PHP 开闭标签，以及文件结尾空行。前端测试执行项目锁定的 CodeMirror 命令，原生测试从 GPUI 编辑器发出快捷键并核对文本和撤销后的选区。嵌入语言判定沿用已有的 8 MiB 前缀和 500 ms 解析限制，超限时保留原文。

本轮 Windows x64 Release 通过 209 项原生应用回归、5 项行对齐回归、168 项 Rust 工作区回归及 15 项前端回归。另行执行的 5 项专项基准均运行成功。前端生产构建通过。原生便携程序为 46,238,720 字节，版本、架构和 SHA-256 见[产物校验记录](../.tmp/qa-native-parity/native-editor-comments-windows-x64/verified.json)。无窗结果见[原生测试日志](../.tmp/qa-native-parity/f-comment-native.log)和[前端对照日志](../.tmp/qa-native-parity/f-comment-frontend.log)。Windows 输入法、实窗高 DPI 和两版端到端性能仍待验收。

同一工作树重建的 Tauri Windows x64 Release EXE 为 16,290,816 字节（15.54 MiB）。GPUI EXE 大 28.56 MiB，其中机器码段多 13.43 MiB，只读数据段多 14.47 MiB。此处测量磁盘上的 EXE，两份文件的 SHA-256 和所有 PE 段的原始字节数见[同机体积记录](../.tmp/qa-native-parity/f-comment-exe-sizes.json)。

### 整份复制和旧比较会话

双栏文本的「整份复制」把焦点与光标移到目标栏开头。目标原有选区可随一次撤销恢复。直接重做时，选区方向与本仓库使用的 CodeMirror 一致。例如，目标原先选中了文件中间的一段文字，整份替换后立即撤销、重做，会反向选中新文本。两栏文字相同，复制只定位到目标栏开头，两端都不产生文本修改。目标文件继续通过保存操作写盘。

原生版在编辑器的撤销记录以外，最多保留最近 32 次大文件整份复制的内容摘要与选区。后台复核重做前后的文本，应用选区前再次核对文档版本、当前光标与焦点。覆盖 4 MiB 以上的样本测试了实际复制、撤销、重做、选区方向和原文件字节。Tauri 用锁定的 CodeMirror 包验证了正反向选区、空选区和相同内容。

原生版导入旧 `.meldcmp` 时采用与 Tauri 相同的路径规则。目录取前两至三项，版本库取第一项；未知类型按路径数打开，一项进入版本库，两项打开文件，三项及以上取前三项打开合并。明确写为 `File` 的双文件会话保留文本、十六进制或图片视图提示。回归验证了旧类型会话实际打开双栏及三栏，其中未使用的第四个路径指向不存在的文件。

Windows x64 Release 通过 207 项原生应用、5 项对齐、168 项 Rust 工作区和 14 项前端回归，前端生产构建通过。单独运行的 5 项专项基准全部通过。可执行文件位于 `.tmp/qa-native-parity/native-legacy-copy-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,233,088 字节（44.09 MiB）。该目录的 `verified.json` 记录版本、PE 架构和 SHA-256；对应日志为 `.tmp/qa-native-parity/f-whole-copy-*.log`。

在两份相同的 10 MiB 文本上，Tauri 前端生成事务并提取编辑增量的中位数 / P95 由 1.36 / 3.44 ms 变为 6.19 / 6.69 ms，增量由整份文本降为零。内容比较增加了前端时间，避免了随后整份文本的 IPC 与差异重算。20 份原始样本见 `.tmp/qa-native-parity/f-whole-copy-transaction.json`。这些时间只覆盖 CodeMirror 事务和提取增量，端到端耗时仍待实窗测量。

### 打开图片与后台像素比较

两张图片解码后即可并排查看、缩放和平移。工具栏在计算期间显示「正在比较像素」，计算完成后可打开像素差异图。两图尺寸不同时直接显示尺寸提示。将指针停在图片文件名上可查看完整路径，便于区分来自不同目录的同名文件。

每个图片标签同时只计算一组像素差异。刷新或换图后按新的输入版本发布结果。若旧任务仍在运行，完成时丢弃其结果，再计算最新的两张图。替换单侧时复用另一侧已经解码的像素。刷新读取失败会保留之前的图像和可用的差异图。

本轮 Windows x64 Release 通过 204 项原生应用测试、5 项对齐测试、168 项 Rust 工作区测试和 13 项前端测试。另行串行跑完全部 5 项需显式启用的基准。10 万行双栏开启精确对齐时，两轮无窗滚动绘制分别为 1.94 / 2.28 ms 和 2.10 / 3.56 ms（中位数 / P95）。单侧输入至新差异绘制分别为 119.72 / 132.22 ms 和 124.21 / 139.90 ms，测试时钟虚拟推进了 80 ms 防抖。原始样本见 `.tmp/qa-native-parity/f-image-preview-headless-perf.json`。真实窗口输入、系统合成和同机 Tauri A/B 仍待验收。

本轮裸 EXE 位于 `.tmp/qa-native-parity/native-image-preview-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,188,544 字节（44.05 MiB）。已核对 Windows x64 GUI 标识、版本、许可证输出和复制后 SHA-256。构建与测试记录见 `.tmp/qa-native-parity/f-image-preview-*.log`，对应的工作区和前端记录见 `.tmp/qa-native-parity/f-folder-spelling-*.log`。

### 目录列表中的实际名称和打开顺序

打开「忽略大小写」后，两版目录列表仍将同一路径的大小写变体放在一行，每栏显示该侧磁盘上的拼写。例如，同一行在三栏中可分别显示 `Src/文件.TXT`、`src/文件.txt` 和 `SRC/文件.Txt`。树形视图使用实际文件名，平铺视图、提示和所选条目使用实际相对路径。服务按请求的页面或待恢复的行生成显示路径，只有拼写有差异的行会携带额外的 JSON 字段。

原生版的修改时间采用 Windows 用户的短日期和长时间格式。选择 ISO 日期时固定显示本地时间至秒。在窄窗中，悬停于条目仍可读到完整时间。

原生版的「比较已标记」按标记顺序打开标签。取消标记后再勾选，该文件排到最后。重新扫描后用相对路径找回文件，按原顺序绑定到新的行编号。

Windows x64 Release 验证通过 202 项原生应用测试、5 项对齐测试、168 项 Rust 工作区测试和 13 项前端测试。前端生产构建通过。目录回归覆盖三侧名称、父目录拼写、重新扫描后过期的行编号，以及先取消再勾选的打开顺序。原生 EXE 为 46,159,872 字节（44.02 MiB），位于 `.tmp/qa-native-parity/native-folder-spelling-windows-x64/`，对应日志为 `.tmp/qa-native-parity/f-folder-spelling-*.log`。

### Vue 单文件组件的结构选择

在常规大小的 `.vue` 文件中，用 `Ctrl+I` 可以从指令属性值或模板插值内的标识符逐层扩选。例如，在 `@click="save(item)"` 的 `item` 中按键，会依次选中 `item`、`(item)`、`save(item)`、带引号的属性值和整个属性。在 `{{ format(user.name) }}` 中可以进一步选中含双花括号的插值，再扩大到外层模板。源码只读取已打开文档的 Rope，外层复用 HTML 语法树，并为当前表达式复用 JavaScript 语法树。

验证采用与 Tauri 默认设置一致的单选区，在带中文的同一模板中检查 `:title`、`@click`、`v-if` 以及同一文本节点中的两处插值。五个起点各执行五次实际快捷键，25 个 UTF-8 选区与仓库锁定的 Vue 语言包一致。修改指令里的标识符后，再次扩选也覆盖新文本。可运行 `node scripts/qa/editor-multi-syntax-fixtures.mjs` 复现对照数据。模板插值扫描以 HTML 语法树识别的文本节点为界；跨节点的表达式、未完成的模板和其他 Vue 方言仍需对照。

Windows x64 Release 本轮通过 202 项原生应用测试、5 项对齐测试、167 项 Rust 工作区测试和 12 项前端测试，4 项手动用例跳过。日志在 `.tmp/qa-native-parity/f-vue-template-tests.log`、`f-vue-template-root.log` 和 `f-vue-template-web.log`。本轮裸 EXE 在 `.tmp/qa-native-parity/native-vue-template-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,164,480 字节（44.03 MiB）。Vue 支持比上一份行编辑构建增加 4.5 KiB。交付目录中的 `verified.json` 记录版本、架构、大小和 SHA-256。

### 对多组选中的行执行编辑

通过匹配命令或对齐视图建立多个选区后，`Alt+↑/↓` 移动选中的行，`Alt+Shift+↑/↓` 复制，`Ctrl+Shift+K` 删除。相邻的选中行按一组处理，重叠行只改一次，隔开的行分别处理。移动时跳过已到边界的组。原来的主光标随其移动的行保留，如果它所在的组不能移动，首个移动的组成为主选区。

整次操作提交一次编辑，可一次撤销或重做。准备阶段在后台计算替换内容、光标和混合换行符的变化。提交前复核文档、选区、焦点及只读状态。当前 GPUI 接口使用一次连续替换，远距离选区之间的原文也会计入此次替换的大小。删除后的落点按逻辑行和 UTF-16 列计算，自动折行下的像素位置仍需与 Tauri 对照。

本轮 Windows x64 Release 通过 201 项原生应用、5 项对齐、167 项 Rust 工作区、12 项前端测试，4 项手动测试跳过。写盘用例逐字节核对五种操作在保存、撤销和重做后的混合换行。只读按钮可在后台准备期间锁定当前栏，旧编辑不会提交。原生多光标是扩展功能，生成它的对照样本时显式打开了 CodeMirror 的多选区选项。当前 Tauri 编辑器采用默认单选区。

本轮裸 EXE 为 `.tmp/qa-native-parity/native-multi-line-blocks-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,159,872 字节（44.02 MiB）。测试日志为 `.tmp/qa-native-parity/f-multi-block-serial-tests.log`、`f-multi-block-root.log` 和 `f-multi-block-web.log`。

### 多选区的整行选择和括号跳转

在只读或可编辑的文本栏中，用 `Alt+L` 选择行时，相邻的行合并为一个选区，隔开的行分别保留。最靠前的行块成为主选区。`Ctrl+Shift+\` 对每个已知光标寻找配对括号。找到配对的光标移动，其余选区保持原来的位置。两种操作都支持对齐视图与普通编辑器，识别字符串或注释中的括号时可以关闭语法着色。

一次跳转共享同一份文档快照和一次词法扫描。每个光标沿用原来的 10,000 个 UTF-16 单元搜索范围。后台结果返回时，会核对当前文档版本、焦点和各个选区；有一项不符就丢弃结果。可运行 `node scripts/qa/editor-multi-syntax-fixtures.mjs` 查看 Tauri 对相同 JSON 样本的选区、方向和主光标位置。

Windows x64 Release 通过 199 项原生应用、5 项独立对齐、166 项 Rust 工作区和 12 项 Tauri 前端测试。4 项手动用例跳过。含中文和 emoji 的 JSON 样本以第三个选区为主选区，跳转后验证两个括号位置和一个未移动的选区，再验证整行合并后主选区转到首个行块。原始日志位于 `.tmp/qa-native-parity/f-bracket-lines-tests.log`、`f-bracket-lines-root.log` 和 `f-bracket-lines-web.log`。

本轮裸 EXE 为 `.tmp/qa-native-parity/native-bracket-lines-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,107,136 字节（43.97 MiB），比上一版增加 17.5 KiB。已验证 x64 GUI 文件头、版本、语法许可证输出以及交付副本的 SHA-256，结果在同目录 `verified.json`。

### 多处匹配的语法导航与缩进

选中相同的词后，可以用 `Ctrl+I` 分别扩大到它们所在的语法结构，也可以用 `Alt+←/→` 移动各光标，加 `Shift` 从各自的锚点扩选。两处扩到同一结构时合并为一个选区。语法缩进按各选区覆盖的行计算，两个光标之间未选中的行保留原缩进。导航、扩选和缩进共享一次后台解析，结果回到编辑器时同时核对文档版本、主选区和其余选区。

该行为适用于匹配命令或应用的行对齐视图记录了全部位置的选区。GPUI Kit 0.9.1 的公开接口只能读取主选区。通过编辑器自身的矩形选择或撤销产生多个光标后，如果应用无法确定其余位置，结构命令会保留现有选区。连续的结构扩选保留每个锚点的方向，交给 GPUI 原生移动命令后的次选区方向仍有接口限制。

当前 Tauri 编辑器使用 CodeMirror 默认的单选区设置。这里的多光标对照样本显式开启 CodeMirror 多选区，用于核对原生版已有的多光标交互。[Tauri 编辑器配置](../apps/desktop/src/EditorPane.tsx) · [对照样本生成器](../scripts/qa/editor-multi-syntax-fixtures.mjs)

在仓库根目录运行 `node scripts/qa/editor-multi-syntax-fixtures.mjs` 可用当前 Tauri 依赖重新生成语法导航、缩进、括号跳转和整行选择的对照结果。输出包含每一步的文档、主选区序号，以及各锚点和光标头的 UTF-8 字节位置。

在 Windows x64 上复跑原生语法编辑用例可用以下命令。用例通过 GPUI 的无窗测试平台向编辑器发送实际快捷键。

```powershell
cargo test --release --locked --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview -- structure::tests::
```

Windows x64 Release 无窗回归通过 197 项应用测试和 5 项独立对齐测试，4 项手动用例跳过。Rust 工作区 166 项和 Tauri 前端 12 项通过。新增用例覆盖两种编辑布局中的多选区导航、只改变次选区时丢弃异步结果、同时替换两处并撤销，以及只缩进选中行并保存 CRLF、CR、LF 混合换行。回归中修正了 JSON 成员之间的跳转，使光标停在下一个键名末尾。原始日志位于 `.tmp/qa-native-parity/f-multi-syntax-fixed-tests.log`、`f-multi-syntax-final-root.log` 和 `f-multi-syntax-web.log`。

本轮单文件程序为 `.tmp/qa-native-parity/native-multi-syntax-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,089,216 字节（43.95 MiB），比上一份原生程序增加 21.5 KiB。本机 Tauri 程序为 16,400,896 字节（15.64 MiB）。已核对 x64 GUI 的 PE 文件头、构建输出与交付副本的 SHA-256、版本和许可证输出。哈希见交付目录中的 `verified.json`。

### 从目录或版本库打开文件

目录里的「比较已标记」逐项打开文件。每成功打开一组才清除对应标记。切换标签会使未完成的打开请求失效，即使马上切回原目录，也会保留尚未打开的标记。批次自己选中下一个文件标签时会继续处理其余文件。每个子标签仍可通过 Alt+Home 返回源目录。版本库中连续点两个文件的「比较」，工作区接受最后一次选择；切换到别的标签后到达的文件内容和错误会被丢弃。

原生结构导航按 Python 处理 `BUCK` 和 `*.BUILD`，按 Shell 处理 `PKGBUILD`，按 HTML 处理 `*.hbs` 和 `*.handlebars`。这些对应关系已用 Tauri 安装的 CodeMirror 语言包核对。文件名也参与语法着色的后备选择和注释标记判断。

Windows x64 Release 在 F 盘主工作树上通过 194 项原生应用、5 项独立对齐、166 项 Rust 工作区以及 12 项 Tauri 前端测试。4 项手动测试未运行。目录用例在路径解析和文档加载两个阶段切换标签，并验证正常批量打开两组文件后的顺序和标记。真实 Git 重命名用例覆盖快速连点两个版本库条目。日志位于 `.tmp/qa-native-parity/f-folder-navigation-final-tests.log`、`f-main-root-tests.log` 和 `f-main-web-tests.log`。本轮验证采用无窗控件，实窗输入法、高 DPI 和同机桌面性能仍待验收。

本轮单文件程序为 `.tmp/qa-native-parity/native-folder-navigation-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,067,200 字节（43.93 MiB），较上一版增加 8 KiB。本机现有 Tauri 程序为 16,400,896 字节（15.64 MiB）。已核对 x64 PE 头、复制前后的 SHA-256、版本和内置语法许可证输出。

### 从当前工作区开始下一组比较

这轮历史构建通过工作区工具栏打开目录和版本库。当前的目录选择统一到[首页三个输入槽位](#首页三个输入槽位)。取消选择时原目录标签继续保留列表、选中行和标记。

Windows x64 Release 无窗回归通过 191 项原生应用、5 项独立对齐、166 项根工作区和 12 项 Tauri 前端测试。目录用例通过实际控件的布局坐标点击按钮，覆盖英文 960×600 和中文 540×600 两种布局、选目录顺序、中途取消和切换标签后旧请求返回。4 项手动测试未运行，实窗观感、高 DPI 和同机交互性能仍待验证。日志位于 `.tmp/qa-native-parity/native-workspace-picker-{final-tests,root,web}.log`。

本轮交付文件为 `.tmp/qa-native-parity/native-workspace-picker-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，46,059,008 字节（43.93 MiB），比上一版增加 25.5 KiB。本机已有的 Tauri Release EXE 为 16,400,896 字节（15.64 MiB）。交付目录内的 `verified.json` 记录原生 EXE 的哈希和区段大小。

### 目录写入确认

两版共享的目录服务在预览和执行前分两次读取受操作影响的路径，按相对名称、类型和文件原始字节计算 SHA-256。覆盖复制核对源树以及目标中对应的路径，目标独有的文件继续保留。源和目标子项类型冲突时，预览直接给出错误。整目录移入回收站会检查被显示筛选隐藏的子项。大文件按 64 KiB 分块读取，这些读取在后台的写操作路径上执行。后续加入逐文件的替换前复核，见[本次复核与验证](#目录覆盖复制在替换前复核目标)。

Tauri 点选缺失侧后禁用删除，文件与目录类型冲突时禁用相应复制方向。原生确认按钮绑定这一次预览的编号，取消后即使再次预览同一行的同一动作，旧按钮也不能提交新预览。

Windows x64 Release 回归通过 **166 项根工作区、189 项原生应用、5 项独立对齐和 12 项 Tauri 前端测试**。Tauri 生产前端构建通过。写盘用例覆盖同尺寸且还原修改时间的大文件、源或目标嵌套内容改变、目标独有新增文件、复制遇到深层类型冲突和删除预览后隐藏文件改变。实窗系统回收站操作和同机整机性能仍待验收。日志位于 `.tmp/qa-native-parity/native-folder-confirm-scoped-{root,tests}.log` 以及 `native-folder-confirm-web-{tests,build}.log`。

复跑目录写入预览基准可在仓库根目录执行 `cargo run --release --locked -p ccmp-service --features folders --example folder_preview_perf`。示例在临时目录中创建样本，预热一次，再测量 20 次服务端覆盖预览，只读取样本。计时从请求预览到返回确认编号，排除样本生成、目录初扫、界面、用户确认和实际复制。

| 两侧各自的样本 | 预览中位数 | 预览 P95 |
| --- | ---: | ---: |
| 一个 10 MiB 文件 | 15.46 ms | 16.72 ms |
| 一个目录，含 1,000 个 1 KiB 文件 | 376.17 ms | 510.46 ms |

本机小文件目录的覆盖预览需要约半秒（P95）。原始样本在 `.tmp/qa-native-parity/native-folder-confirm-scoped-perf.json`。本轮 Windows x64 裸 EXE 为 **46,032,896 字节（43.90 MiB）**，比上一份交付增加 32 KiB，路径为 `.tmp/qa-native-parity/native-folder-confirm-scoped-windows-x64/CodeComparison-Native-0.1.0-x64.exe`。同目录的 `verified.json` 记录了版本、文件长度和 SHA-256。

### 目录列表与版本库入口

目录列表的名称、图标、行底色和符号共同表达差异状态。新增为绿、差异为蓝、缺失为橙、类型冲突为紫、读取错误为红。树形视图在当前可见行的缩进处绘制层级引导线。同名目录和文件在各自一侧标出实际类型，缺失侧只说明缺失。在状态列只能容纳符号时，名称下方同时显示状态文字。平铺视图保留相对路径，两种布局都沿用 36 像素行高。

首页「版本库」与顶栏「比较 → 版本库」直接打开目录选择器，选择成功后进入状态列表。取消时保留原标签和输入。首页遇到无效仓库时，在表单内显示错误并保留选项，允许重新选目录。

Windows x64 Release 回归通过 189 项原生应用、5 项独立对齐、162 项根工作区及 11 项 Tauri 前端测试。4 项手动测试未运行。用例覆盖中英文目录状态和类型、窄窗栏位选择，以及真实临时 Git 仓库的打开、失败重选和取消。GPUI 使用无窗测试平台。原始日志在 `.tmp/qa-native-parity/native-folder-intake-{tests,root,frontend}.log`。实际窗口观感、系统对话框、高 DPI 和同机实窗性能仍待验收。

Windows x64 原生裸 EXE 为 **46,000,128 字节（43.87 MiB）**，较上版增加 30,720 字节。本机已有 Tauri 裸 EXE 为 **16,400,896 字节（15.64 MiB）**。原生文件、区段大小和哈希记录位于 `.tmp/qa-native-parity/native-folder-intake-windows-x64/`。已核对构建与交付文件哈希，以及无窗版本和语法许可证输出。

### 此前验证记录

原生文本编辑器的 Home／Shift+Home 与现有 Tauri 一致：在逻辑行首与缩进末尾之间切换，自动折行时先处理当前显示行。存在选区时，普通 ↑／↓ 仅收起到相应一端；再按才移动到相邻行。已在首末显示行停住时，↑／↓ 还可到达文档首尾。普通列位置、折行内部及多光标移动继续由 GPUI 处理。这些动作不编辑文字。

Windows x64 Release **187 项原生应用和 5 项独立对齐回归通过**，4 项手动测试未运行。`node scripts/qa/editor-line-fixtures.mjs` 用当前安装的 CodeMirror 命令重新生成 21 组未折行对照结果，原生测试通过实际控件按键核对光标和选区。另一项无窗用例检查 640×600 的双栏对齐视图，区分同一偏移在前一显示行行尾与后一显示行行首时的动作，并确认两份文件原字节不变。日志：`.tmp/qa-native-parity/native-line-navigation-tests.log`。实窗键盘与系统输入法未验收。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-line-navigation-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,969,408 字节（43.84 MiB）**，比上一版增加 16,896 字节。PE 架构、无窗版本、语法许可证和复制哈希检查通过，原始数据见同目录 `verified.json`。

Git 重命名行的「取消暂存」在两版中都先复核暂存区里的旧、新路径配对，再用一次 Git 操作取消这两个路径的暂存。其他暂存项和工作区文件保持原样；配对已经失效时拒绝执行，并提示刷新。复核只读取暂存差异，使用 Git 的字节路径输出；普通文件操作沿用原有路径。[Git 暂存差异](https://git-scm.com/docs/git-diff) · [Git 路径重置](https://git-scm.com/docs/git-reset)

版本库比较左栏显示重命名前的提交版本，右栏显示新路径的工作区内容，各栏标题使用相应文件名。已识别的复制项也使用它的源路径比较；取消暂存复制项仍只作用于复制目标。临时仓库复现记录：仅取消暂存新路径会留下旧路径的暂存删除。

Windows x64 Release **162 项根工作区、185 项原生应用、5 项独立对齐和 11 项前端测试通过**，Tauri 生产前端构建通过。真实临时 Git 仓库覆盖带中文、空格、方括号和前导 `--` 的文件名、重命名后的工作区编辑、无关暂存项，以及外部 Git 操作改变配对时拒绝执行。新增原生用例打开版本库行、检查左右内容和标题，再调用同一行的取消暂存。日志：`.tmp/qa-native-parity/native-vc-rename-root.log`、`native-vc-rename-tests.log`、`native-vc-rename-frontend-tests.log`。未操作实窗。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-vc-rename-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,952,512 字节（43.82 MiB）**，比上一版增加 3,584 字节。版本、语法许可证、PE 架构和复制哈希均已检查，记录见同目录 `verified.json`。

这轮历史构建验证了从文本工作区打开新的比较时保留草稿和撤销历史。当前使用[三槽位首页](#首页三个输入槽位)按输入数量选择双栏或三栏。

Windows x64 Release **184 项原生应用和 5 项独立对齐回归通过**。新增无窗用例使用 960×600 英文和 540×600 中文界面，点击两个模式入口，检查控制范围、输入校验、新标签和原编辑器的身份；最后切回撤销，核对临时文件原始内容。日志见 `.tmp/qa-native-parity/native-text-mode-entry-tests.log`。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-text-mode-entry-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,948,928 字节（43.82 MiB）**，比上一版少 1,536 字节。版本、语法许可证、PE 架构和复制哈希检查通过。记录见同目录 `verified.json`。

新配置打开双栏文本或三方合并时，默认对齐差异行。已保存的 `alignChanges: false` 继续生效。「显示 → 对齐差异行」可切换。无折行时，行数及差异范围一致的比较直接交给普通编辑器，无需构造显示补行映射或测量对齐滚动条。开启折行后，根据真实续行数决定是否需要补行；复用已算出的差异。编辑和保存仍使用原文坐标。

Windows x64 Release **161 项根工作区、183 项原生应用、5 项独立对齐回归通过**。从新配置打开双栏，检查无补行时使用普通编辑器、折行后出现必要的填充、插入行后自动更新对齐；三栏从默认状态直接滚动、点击行旁箭头并撤销。临时样本磁盘字节保持一致，旧配置可重新启用并保存选项。日志：`.tmp/qa-native-parity/native-align-default-root.log`、`native-align-default-tests.log`。

十万行无窗交叉基准结果见[滚动方式诊断](qa-native-prototype.md#原生两种滚动方式的无窗诊断)。对齐的两轮滚动绘制 P95 为 **2.32 / 2.35 ms**，编辑到新版差异绘制 P95 为 **127.51 / 121.93 ms**，不含实时时钟的防抖等待。真实窗口输入、显示与同机 Tauri 对照仍未验收。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-align-default-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,950,464 字节（43.82 MiB）**，较上一版增加 1,024 字节。Windows x64 PE、无窗版本和许可证、复制哈希检查通过。原始数据见同目录 `verified.json`。

目录比较的刷新、复制和删除共用一次后台重扫。原生列表按相对路径恢复目录展开、选中栏、批量标记和滚动锚点。条目消失后清掉其选中和标记，视口移到附近仍存在的条目。大列表从锚点所在页恢复，可继续加载上方或下方条目；离视口很远的选中项会在原行载入后恢复。每次写入仍要求当前扫描版本、当前行 ID 和新的路径确认。

Windows x64 Release **161 项根工作区、182 项原生应用、5 项独立对齐回归通过**。无窗用例对临时文件执行真实覆盖复制，检查新扫描中的父目录、标记、选中侧和可见位置，随后模拟磁盘条目移除并复核失效行。不加载中间页时，旧选中项不能成为写入目标。日志：`.tmp/qa-native-parity/native-folder-continuity-root.log`、`native-folder-continuity-tests.log`。实际系统回收站与实窗观感未测。

另跑了十万行扁平列表的内存分页基准：256 行一页，七轮交替测量。逐页增量展开的累计用时中位数 **1.88 ms**、P95 **2.15 ms**，最后一页 **0.004 / 0.010 ms**。计时只覆盖已在内存中的行组装，不含磁盘扫描、分页读取或界面渲染。原始数据见 `.tmp/qa-native-parity/native-folder-continuity-paging.log`；可在原生 Release 测试命令后加 `--bin ccmp-native-preview benchmark_flat_paging_100k -- --ignored --nocapture` 复跑。

本轮仅交付 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-folder-continuity-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,949,440 字节（43.82 MiB）**，较上一版增加 37,888 字节；本机已有的 Tauri Release 裸 EXE 为 **16,400,896 字节（15.64 MiB）**。版本、语法许可证、PE 架构和复制哈希检查通过，数据见同目录 `verified.json`。

鼠标点进任一栏时立即更新活动栏。栏头在宽度足够时直接提供「另存为」，窄窗将它保留在该栏菜单；菜单可以复制路径、打开原文件或所在位置、发起回收站确认，无需先切焦点。差异段菜单在光标离开已选段后拒绝旧删除动作。原生与 Tauri 都把确认时的文档版本和路径传到后台；共享服务取得对应写入锁后复核它们及磁盘摘要。另存为即使没有改变编辑版本，也不能把旧确认迁移到新路径。

Windows x64 Release **161 项根工作区、180 项原生应用、5 项独立对齐及 11 项 Tauri 前端回归通过**，Tauri 生产前端构建通过。用例覆盖左栏仍活动时对右栏复制路径和另存、触发确认前的栏位校验、移开光标后旧段菜单失效，以及旧回收站确认不能误改临时原文件、新副本或编辑缓冲区。记录：`.tmp/qa-native-parity/native-focused-files-root.log`、`native-focused-files-tests.log` 和 `native-focused-files-frontend-tests.log`。实窗文件选择、系统回收站的实际移动和高 DPI 未验收。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-focused-files-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,911,552 字节（43.78 MiB）**，比上一版增加 14,848 字节。版本、语法许可证、PE 架构和复制哈希检查通过，细节见同目录 `verified.json`。

文本查找、替换和「转到行」在编辑区右上角以浮层显示，打开和输入时不改变双栏视口、滚动位置或选区。全栏查找和「转到行」可点击外部收起，单栏查找在继续编辑时保留。键盘命令读取真实焦点所在栏。未折行的长行会在定位后横向滚入目标列；精确对齐预览按实际显示行跳转。文档已变化、选区已移走或用户已横向滚动时，延后的定位不会应用。

Windows x64 Release **179 项原生应用、5 项独立对齐测试通过**，另有 4 项手动测试未运行。无窗用例核对 540×600 的浮层边界及双栏视口、点击另一栏后立即查找、长行中的 emoji、Escape 还焦点，以及跨 220 行插入后两栏对齐定位。日志：`.tmp/qa-native-parity/native-find-float-tests.log`。实窗观感、系统输入法和高 DPI 尚未验收。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-find-float-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,896,704 字节（43.77 MiB）**，比上一版增加 7,168 字节。版本、语法许可证、PE 架构和复制哈希检查通过。同目录 `verified.json` 记录校验结果。

原生文本工具栏的「更多操作」和「差异段操作」采用浮层菜单。打开时不会改变编辑区位置。「更多操作」提供当前栏查找、转到行、重载、复制路径，以及双栏的整份复制、交换和同标签切换十六进制。差异段菜单直接列出上一段、当前段和下一段的复制方向或删除操作；双栏发生编辑、切换差异段或目标变为只读时，旧菜单不能应用对应操作。

Windows x64 Release 无窗回归 **177 项原生应用、5 项独立对齐测试通过**，4 项手动测试未运行。新增回归在 540×600 通过真实控件事件验证编辑区边界、菜单焦点、失效段拦截及一次撤销；GB2312 回归通过「更多操作」切换十六进制并检查同标签的草稿。测试日志：`.tmp/qa-native-parity/native-action-menus-tests.log`。实窗观感和高 DPI 尚未验收。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-action-menus-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,889,536 字节（43.76 MiB）**，比上一版小 12,288 字节。版本、语法许可证、PE 架构和复制哈希验证通过。同目录 `verified.json` 保存字节数与 SHA-256。

原生全栏查找继续保留最多 5,000 条预览。`F3` / `Shift+F3` 可以定位预览之后的匹配，越过栏尾时依次查询其他栏；滚动时补齐各栏当前可见范围的标记。计数显示为 `5000+`，导航使用与差异工具栏相同的图标，悬停可查看快捷键。搜索复用同一版本的快照和有上限的扫描定位点；改动查询、文档或切走标签时，旧导航任务不能移动当前光标。

Windows x64 Release **160 项根工作区回归、176 项原生应用回归及 5 项独立对齐回归通过**，应用另有 4 项手动测试未运行。增补用例覆盖 Unicode 正则、不重叠匹配顺序、空栏跳过、预览外双栏高亮、双向导航和切走后重新进入的取消检查。真实窗口观感、系统输入法及缩放仍未验收。日志见 `.tmp/qa-native-parity/native-all-find-root.log` 和 `native-all-find-tests.log`。

使用两份约 10 MiB 的固定文本，每行匹配一次，测量已经打开的快照。左栏末尾跳到右栏第一处，首次 **0.006 ms**，随后 20 次 P95 **0.001 ms**；反向跨栏首次 **11.03 ms**，随后 P95 **0.031 ms**；补算左栏末尾 32 行高亮首次 **8.64 ms**，随后 P95 **0.019 ms**。不含打开、防抖、后台派发和渲染。原始样本：`.tmp/qa-native-parity/native-all-find-perf.json`。用 `cargo run --locked --offline --release -p ccmp-service --example search_perf -- .tmp/qa-native-parity/regex-fixtures` 复跑。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-all-find-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,901,824 字节（43.78 MiB）**，比上一版多 32,256 字节。本机现有 Tauri Release 裸 EXE 为 **16,400,896 字节（15.64 MiB）**。版本、语法许可证、PE 架构和复制哈希检查通过；同目录 `verified.json` 记录双方节大小与 SHA-256。

十六进制工作区按字体和窗口宽度决定每条显示行放 16、8 或 4 个字节，左右两侧及 ASCII 始终配对。表头与字节列等宽，支持垂直滚动条。分行只改变显示，每组原始数据仍是 16 字节，分页和差异索引仍使用原来的行号。地址跳转保留完整偏移，并在两个栏的十六进制和 ASCII 中标出对应字节。缩放和调整宽度会维持当前可见地址。

Windows x64 Release **175 项原生工作区回归和 5 项独立对齐回归通过**，0 项失败、4 项手动测试未运行。无窗用例通过 Enter 跳到 `0x10DF`，在宽窗、960×600 和模拟 150% 缩放的 640×600 检查实际绘制的四处高亮、表头位置和横向边界。缩窄后可从同一地址继续按 Page Down 翻页，两份临时文件的原始字节未变。原生实窗缩放未验收。日志：`.tmp/qa-native-parity/native-hex-layout-tests.log`。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-hex-layout-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,869,568 字节（43.74 MiB）**，比上一版多 9,216 字节。版本、语法许可证、PE 架构和复制哈希检查通过，记录见同目录 `verified.json`。

两栏开启「忽略空行」时，精确对齐预览在这些空行的原位置补齐显示，普通同步滚动和添加同步点也沿用这些位置。被忽略的空行不计入差异段，不产生底色或复制箭头。共享比较只在已有差异的范围内判定空行，Tauri 的差异结果 JSON 沿用原字段。

Windows x64 Release **158 项根工作区测试（含 Tauri 后端）、174 项原生工作区回归、5 项独立对齐回归通过**，无失败。新增用例覆盖双向映射、字节与空白保留、同步点、JSON 格式，以及实测工作区行旁箭头只复制真正的改动并可撤销。修复前的断言失败见 `.tmp/qa-native-parity/native-ignored-blank-baseline.log`；通过记录见同目录的 `native-ignored-blank-root.log` 和 `native-ignored-blank-tests.log`。原生界面测试使用 GPUI 无窗平台。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-ignored-blank-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,860,352 字节（43.74 MiB）**，与上一版字节数相同。无窗版本、语法许可证、PE 架构及复制哈希校验通过；同目录 `verified.json` 保存检查结果。

早期版本通过「显示 → 精确行对齐（预览）」将显示专用的补行开放给双栏和三栏工作区，当时默认关闭。已有差异会继续显示；打开预览只根据当前比较结果在后台生成行映射。预览已开启时，编辑后的行映射通常与比较共用一次后台任务。两条路径都校验当前结果及版本；普通编辑文本和保存内容不会增加空白行。

折行坐标未就绪、差异版本过期或副选区无法从公开接口定位时，临时回到普通编辑器，条件满足后恢复对齐。在普通视图等待后台时若滚动了编辑区，预览从新的可见位置继续。真实窗口观感、系统输入法与同机 Tauri 对照仍待验收。

Windows x64 Release **173 项应用回归、5 项独立对齐回归、12 项 `ccmp-config` 测试通过**。应用回归覆盖菜单和配置持久化、当前差异复用、关闭时拒绝迟到的结果、版本切换后的滚动定位、三栏段复制与撤销。应用套件有 4 项手动测试，另运行了十万行双栏性能用例。原始日志：`.tmp/qa-native-parity/native-alignment-preview-tests.log` 和 `.tmp/qa-native-parity/native-alignment-setting-config.log`；性能数据见[无窗诊断](qa-native-prototype.md#原生两种滚动方式的无窗诊断)。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-alignment-preview-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,860,352 字节（43.74 MiB）**，比上一份交付多 27,648 字节。版本、语法许可证、PE 架构和复制哈希检查通过；同目录 `verified.json` 记录字节数与 SHA-256。

文本栏头参照 Tauri 恢复常用的单栏操作：双栏中间可直接交换，宽窗的栏头可直接保存、重载和锁定该栏。窄窗优先保留文件名、编码和换行，收起的操作仍在该栏菜单。悬停文件名可读完整路径；同名文件在第二行显示各自的目录。宽窗的上一处／下一处旁显示当前段序号和差异总数。

Windows x64 Release **171 项应用无窗回归、5 项独立对齐测试通过**，0 项失败；4 项手动场景中另跑了十万行对齐基准。回归点击单栏控件，核对保存只写选中的文件、重载读到磁盘新内容，以及 540×600 时交换左右会保留草稿和撤销。长插入段定位也通过回归。对齐预览仍只在测试中启用，性能数据见[无窗诊断](qa-native-prototype.md#原生两种滚动方式的无窗诊断)。日志：`.tmp/qa-native-parity/native-header-actions-tests.log`。实窗观感与系统缩放未验收。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-header-actions-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,832,704 字节（43.71 MiB）**。同机已有的 Tauri Release 裸 EXE 为 **16,400,896 字节（15.64 MiB）**。原生的代码段和只读数据段为 **24.06 / 18.50 MiB**，Tauri 为 **11.02 / 4.11 MiB**。本轮较上一原生构建增加 74,240 字节；同目录 `verified.json` 保存三份文件的节大小和 SHA-256。原生程序的 Windows x64 PE 头、无窗版本、语法许可证及复制校验通过。

精确对齐的验证入口可绘制 Alt 点击和匹配多选（`Ctrl+D`、`Ctrl+Shift+L`、查找栏「选中全部」）产生的副光标与副选区。显示层使用应用提交给原生编辑器的 UTF-8 范围，核对当前文本和主选区，仅查找并绘制视口内的范围。普通移动键、编辑或撤销等操作可改变未公开的副选区；此时丢弃旧坐标，由两栏或三栏的原生视图显示完整选区。按 Esc 收起多选后恢复精确对齐，文本、撤销栈和焦点留在原编辑器中。

Windows x64 Release **170 项应用无窗回归、5 项独立对齐测试通过**，0 项失败、3 项手动基准未运行。新增用例检查实际绘制图元，覆盖 Alt 点击及重复点击、含中文和 emoji 的匹配多选、主光标不动时副光标移动、一次撤销后原生剪贴板返回全部三个选区，以及 Esc 恢复对齐；磁盘样本保持原字节。日志：`.tmp/qa-native-parity/native-projected-multi-verified.log`。该入口仍只在测试中启用；由框架内部生成或恢复的副选区仍不支持精确对齐显示，实窗和同机性能未验收。本轮未生成新 EXE。

正式文本工作区可用 `Shift+F10` 在光标旁打开编辑菜单。精确对齐的验证入口还支持在可见文字上右键打开相同菜单：选区内右键保留选区和方向，其他真实文字位置按对齐后的坐标放置光标，显示空白和失效坐标不触发操作。剪切、复制、粘贴和全选都走原生编辑器。执行前核对对应栏的文档版本、选区、焦点和写权限；关闭菜单时恢复原栏焦点，主动切到另一栏则收起旧菜单。折行测量暂时不可用时，鼠标交回普通编辑器。

Windows x64 Release **168 项应用无窗回归、5 项独立对齐测试通过**，0 项失败、3 项手动基准未运行。新增用例覆盖中文与 emoji、失效坐标、旧选区与临时只读拦截、菜单打开后立即切换焦点、CRLF 与 CR 粘贴和一次撤销；样本文件原字节未变。精确对齐入口仍只在回归中启用，多光标显示、实窗及同机性能尚未验收。日志：`.tmp/qa-native-parity/native-editor-menu-verified.log`。

本轮 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-editor-menu-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,758,464 字节（43.64 MiB）**，较上一版多 72,704 字节。无窗版本、语法许可证、PE 架构与复制哈希校验通过。

原生目录工作区采用与 Tauri 一致的按侧并排列表。根目录名与路径显示在各自的列标题下；36 像素虚拟行内，每侧显示名称、类型图标及状态。缺失侧保留名称，文件与目录同名冲突仍按各自类型绘制。目录使用金色图标和粗体名称。新增、差异、缺失、类型冲突和错误分别使用绿色 `+`、蓝色 `±`、橙色 `−`、紫色 `≠`、玫红 `!`，状态标识在选中时仍保留。窗口变窄后优先保留名称和状态符号，尺寸、时间和权限也可从悬浮提示查看。

复制、删除、重扫与批量比较集中在顶部；选中的路径和操作放在固定高度的底栏，单击选中不会使列表移位。列表使用 GPUI 的可拖动滚动条，仍按页加载、仅渲染可见行。Windows x64 Release **166 项应用无窗回归、5 项独立对齐测试通过**，0 项失败、3 项手动基准未运行。新增用例在 960×600 英文和 540×600 中文的三栏布局中点击不同侧、校验选中前后的列表边界，并验证缺失侧没有删除目标、有文件的一侧预览指向实际磁盘路径，取消后文件仍在。日志：`.tmp/qa-native-parity/native-folder-columns-verified.log`。实窗观感、高 DPI 和整机性能未测。

本轮产物仅有 Windows x64 裸 EXE：`.tmp/qa-native-parity/native-folder-columns-windows-x64/CodeComparison-Native-0.1.0-x64.exe`，**45,685,760 字节（43.57 MiB）**。相比上一版原生增加 150,016 字节；本机已有的 Tauri Release 裸 EXE 为 **16,400,896 字节（15.64 MiB）**。无窗版本、语法许可证、PE 架构和复制哈希校验通过；同目录 `verified.json` 记录三个 EXE 的实际文件长度、PE 区段和 SHA-256。

对齐视图的 Tab 宽度与普通编辑器保持一致，点击、选区和高亮使用同一套原始 UTF-8 坐标。空白标记只画可见范围，不改变文字布局；当前行高亮跟随真实逻辑行，不染色对齐补位。无窗回归覆盖中文与 emoji、四格与八格制表位、折行缩进和开关标记后坐标保持。该精确对齐入口仍仅用于测试。

对齐视图的鼠标选区按实际显示坐标命中。双击选词、三击选整行，Shift 可以从原锚点反向扩选。单击补齐空白不移动光标；从真实文字拖进空白时，端点落到对应文本边界。越过编辑区的上下边缘后，拖选随每帧一次的同步滚动延伸。松手立即提交选区，整次手势只记一条选区历史。编辑器失焦、窗口失去激活或文本版本变化会结束旧手势。复制、编辑和撤销仍走原生编辑器。

本轮 Windows x64 Release **163 项应用无窗回归、5 项独立对齐测试通过**，0 项失败、3 项手动基准未运行。新增回归覆盖中文和 emoji、折行、反向选区、同步拖过长空白、松手即复制、一次撤回整个选区，以及编辑后废弃旧拖选锚点。验证期间磁盘样本保持原样。对齐入口仍在无窗回归中验证，未生成新 EXE。日志：`.tmp/qa-native-parity/native-projected-pointer-verified.log`。

对齐视图的查找复用现有后台搜索。普通命中与当前命中按可见文本片段分别绘制；一个匹配横跨折行时会分成多个高亮区，缺失侧的整屏空白不生成高亮或后台分页请求。单栏命中超过 5,000 条预览上限后，后台按对齐视口真正可见的字节范围补取结果。F3 根据显示行定位，也会在开启同步时把对应位置带到另一栏。查询切换和文档版本改变会淘汰旧标记。

本轮 Windows x64 Release **161 项应用无窗回归、5 项独立对齐测试通过**，0 项失败、3 项手动基准未运行。新增回归覆盖 620 像素宽窗内跨折行的中文和 emoji、普通与当前命中的区分、切换查询、关闭查找后恢复焦点、88 行对齐空白，以及 F3 定位第 5,501 行后补取附近可见结果。对齐入口仍在无窗回归中验证，未生成新 EXE。日志：`.tmp/qa-native-parity/native-projected-search-tests.log`。

对齐视图从原生编辑器已有的后台语法索引读取当前可见字节范围，折行后每个片段使用当下主题。整行差异与常规编辑区共用颜色：变更行和差异中的缺失侧用同类颜色区分深浅，等同行因折行产生的补位保持空白。词级差异按对齐后的实际可见行计算，绘制位置随折行和横向滚动裁剪。输入法预编辑使任一栏偏离提交快照时，两栏都停止绘制上一版差异。达到大文件阈值时仍显示整行差异，关闭语法着色和词级标记。

该阶段 Windows x64 Release 无窗回归 **159 项通过、0 项失败、3 项手动基准未运行**，独立对齐套件 **5 项通过**。覆盖窄窗折行中的中文和 emoji、浅色与深色切换、词级位置、关闭装饰、输入法预编辑期间拦住旧差异，以及十万行仍只构造可见文本片段。日志：`.tmp/qa-native-parity/native-projected-decorations-verified.log`。该阶段未验收系统输入法、实窗和整机性能，未交付新程序。

原生首页和顶栏以现有 Tauri 界面为参照。顶栏集中比较、最近、导出、主题、偏好和帮助；主题可在系统、浅色、深色之间轮换。标签按比较类型显示图标，标题截断时仍显示未保存圆点，长标签列表滚动时保留「＋」入口。键盘切换和窗口宽度改变会把活动标签移进可见范围。「＋」、菜单和快捷键都进入空白比较，原来的比较标签与草稿继续保留。首页默认显示左右两张输入卡，第三项按需出现；三方文本比较明确标出中间的结果栏。最近比较按窗口宽度排成一至三列。系统拖入和输入错误仍沿用原来的处理。

体积统一按裸 EXE 字节数衡量。改版前本机的 Tauri 为 16,400,896 字节（15.64 MiB），GPUI 为 45,246,464 字节（43.15 MiB）。Tauri 使用系统 [WebView2](https://v2.tauri.app/concept/process-model/)；同一份原生构建的 PDB 节贡献记录显示，GPUI 的 `gpui`、`gpui_base`、`gpui_component` 和 `gpui_windows` 模块合计约 12.72 MiB，Tree-sitter 各语言解析器的本机对象合计约 11.36 MiB，其中只读数据约 10.55 MiB。这里统计的是链接器直接归给各模块的贡献，不含其他依赖、段间对齐或系统运行时，也不表示内存占用。

本轮 Windows x64 Release **157 项应用回归和 5 项独立对齐测试通过**，3 项手动基准未运行。新增回归在 960×600 英文和 540×600 中文窗口中切换主题、操作七个长标题标签，验证活动标签的可见范围、手动滚轮浏览、新建比较和切回草稿。实窗观感和高 DPI 未验收。日志：`.tmp/qa-native-parity/native-workbench-chrome-layout-tests.log`。

新版裸 EXE 为 **45,535,744 字节（43.43 MiB）**，比改版前增加 289,280 字节。文件位于 `.tmp/qa-native-parity/native-home-chrome-windows-x64/CodeComparison-Native-0.1.0-x64.exe`；无窗版本、语法许可证、Windows x64 PE 头和复制校验通过。同目录 `verified.json` 保存两版实际字节数、PE 区段和 SHA-256。

对齐视图复用 GPUI 滚动条。纵向范围包含显示空白及折行，横向范围取自原生编辑器公开的文字宽度测量；开启折行时只显示纵向滚动条。拖动滑块和点击轨道提交目标位置，同一帧内保留最新位置并沿用滚轮的同步和边界处理。排队中的滚动会拦截旧箭头；滑块请求校验行映射、窗口尺寸和缩放，失效的请求不会应用到当前画面。

本轮 Windows x64 Release：应用无窗回归 **156 项通过、0 项失败、3 项手动基准未运行**，独立对齐套件 **5 项通过**。新增用例通过实际控件事件横拖长行、纵拖进入短侧的整屏空白、拦截排队滚动期间的旧箭头，以及关同步后点击轨道只把当前栏移到末尾。两个文档的编辑内容保持原样。日志：`.tmp/qa-native-parity/native-projected-scrollbar-second.log`。

对齐路径现在支持自动折行。复用 GPUI 已测量的续行和字节边界，在未变更的对应行末尾补齐高度；变化段仍按原差异索引复制。只为可见的续行生成显示元素。生成映射时跳过连续短行，较稠密的折行分帧处理；重建期间显示原编辑器。窗口宽度、缩放、显示设置和文本快照改变都会使旧折行坐标失效。10 万行且仅一处折行的算法用例确认前缀查询少于 160 次；这不是整窗耗时测量。

本轮 Windows x64 Release：应用无窗回归 **155 项通过、0 项失败、3 项手动基准未运行**；独立对齐套件 **5 项通过**，其中两项是共用映射测试。工作区回归把窗口从 960 缩至 620 个逻辑像素，验证一侧的长插入行增加折行后两栏后续文本仍等高、跨续行的选区、emoji 后的点击与输入、拒绝旧坐标，以及行旁复制与撤销。磁盘文件保持原字节。日志：`.tmp/qa-native-parity/native-projected-wrap-second.log`。

对齐视图的滚轮以带小数的显示行计量，每帧处理本帧积累的输入。缺失侧能随另一侧走过完整的显示空白；关闭同步则可各自滚动。差异带和行旁箭头按实际窗格高度计算，先定位视口内的差异段，再绘制可见部分。箭头沿用原有段复制、只读检查和撤销事务；当前比较版本、窗格几何和滚动状态都符合按钮显示时的条件才接受点击。

本轮 Windows x64 Release：应用无窗回归 **152 项通过、0 项失败、3 项手动基准未运行**，对齐探针 **3 项通过**。双栏测试滚过 56 行显示空白，验证两次滚轮输入合并、各栏独立滚动、旧箭头和只读目标拒绝写入，以及当前箭头只复制指定段并可撤销。三方测试从结果栏滚动三栏，切回标签保留位置；点击远端箭头只更新结果，可撤销，三个磁盘文件均未改动。日志：`.tmp/qa-native-parity/native-projected-scroll-verified.log`。

精确对齐现在接到了真实文本工作区的验证入口。双栏和三栏复用同一套稀疏行映射；后台比较按版本发布映射，显示端只为当前视口准备文本和空白。编辑器继续掌管输入法、文本、选区和撤销。应用收到新编辑后会丢弃已提交版本的映射和坐标，重新计算期间不会把上一版的坐标用于编辑。

Windows x64 Release：应用回归 **150 项通过、3 项手动基准未运行**，独立对齐探针 **3 项通过**。新增工作区用例确认：一侧插入两行后两边的对应行坐标一致；点击缺失侧空白不会移动光标；emoji 后的中文预编辑使旧坐标失效，重新绘制后候选窗坐标落在对应行；提交后草稿未写盘，可原生撤销，并在防抖后恢复当前版本的映射。日志：`.tmp/qa-native-parity/native-alignment-workspace-verified.log`。

该入口仅在无窗回归中开启。正式界面仍使用常规编辑器和映射滚动；对齐路径还要补齐原有编辑着色和装饰。系统输入法、实窗和同机 A/B 仍未测。本轮无新便携产物。可从仓库根目录用 `cargo test --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview --example aligned_host` 复跑应用和探针。

原生文本工具栏按保存、查找、导航和段操作分组；不同宽度下保留常用入口，紧凑控件提供提示和辅助名称。差异列表与 Tauri 一样在左侧，宽窗停靠，窄窗覆盖编辑器且不改变两栏宽度。每行分开显示差异符号、名称和行号。窄窗点击差异后抽屉自动收起，编辑器继续接收按键；键盘仍可浏览整份列表。较短的单光标回车语法分析按工作量停止，较长的上下文继续使用原时间预算。

本轮 Windows x64 Release：原生应用无窗回归 **149 项通过、3 项手动基准未运行**，对齐探针 **3 项通过**。无窗用例点击 960×600 的中英文界面，核对全部常驻控件在同一行、抽屉列表整行可点、定位后焦点回到原编辑器；宽窗核对左侧停靠。短回车测试覆盖 C++ 参数缩进和超过时间预算的长上下文。日志：`.tmp/qa-native-parity/native-toolbar-drawer-verified-tests.log`。实窗观感及高 DPI 尚未验收。

按裸 exe 的实际大小：原生 **45,246,464 字节（43.15 MiB）**；同机已有 Tauri Release **16,400,896 字节（15.64 MiB）**。原生的代码段和只读数据段分别为 **23.60 / 18.41 MiB**，Tauri 为 **11.02 / 4.11 MiB**。原生程序位于 `.tmp/qa-native-parity/native-toolbar-layout-windows-x64/CodeComparison-Native-0.1.0-x64.exe`。无窗版本、语法许可证与复制校验通过；同目录 `verified.json` 记录双方 PE 区段、字节数和 SHA-256。

精确对齐有了可验证的另一条实现路径。固定版 `EditorState` 仍不能在自己的显示映射里插入空白行；同一版本的公开 [`editor_host`](https://github.com/longbridge/gpui-kit/releases/tag/v0.8.0) 可以从应用提供的文本块收集像素位置和 UTF-8 光标几何。探针把差异范围转为稀疏显示段，按视口生成文本块和空白块，空白块不对应任何可编辑字节。此路径没有改动 GPUI 依赖或把占位文本写进文档。

Windows x64 Release 对齐探针 **3 项通过**。十万行级双栏样本每栏只生成视口附近最多十行，跨过插入段后两侧对应文本 Y 坐标相同。空白不返回编辑位置，中文和 emoji 相邻位置定位到正确 UTF-8 边界；共享文档拒绝重复提交旧版本。实际保存保留 UTF-8 BOM 和混合换行，并核对另一栏原字节。三栏样本区分真实末尾空行和显示空白。例程：`apps/native-prototype/examples/aligned_host.rs`；日志：`.tmp/qa-native-parity/native-aligned-input-final.log`。

探针把对齐后的坐标接到 GPUI 公开输入接口，编辑、预编辑和撤销仍由原生 `EditorState` 处理。无窗用例覆盖点空白、emoji 后输入、跳过显示空白的选区、中文预编辑重绘后的候选框位置、提交、只读及撤销重做。正式编辑区仍使用原 `EditorState` 与映射滚动；还需接入真实工作区的渲染、滚动和行旁操作，并验证实窗、系统输入法和性能。复跑探针：`cargo test --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --example aligned_host`。

原生文本双栏和三方合并在各栏标题下直接显示当前编码和换行格式，可就地打开菜单。编码选项包括自动、UTF-8、UTF-16/32、GB2312 / GBK 等，选择后从磁盘重新解码，有草稿时保留原标签。换行选项为 LF、CRLF、CR，转换只作用于目标栏，保存前不会改动磁盘。只读栏不能转换换行；旧菜单中的命令在文件替换后失效。工具栏主保存按钮与 Tauri 一样保存当前比较中所有改动，各栏「文件」菜单仍有单独保存。

参照 [CodeMirror 的分页移动和扩选](https://github.com/codemirror/commands/blob/main/src/commands.ts)，编辑器支持 Page Up / Page Down 按屏移动，加 Shift 保持原锚点扩选。普通按键先收起已有选区；移动沿用实际折行，并保留双栏的滚动同步。文本、版本和物理换行不随选择变化。

Windows x64 原生 Release 无窗回归 **147 项通过、0 项失败、3 项手动基准未运行**；Tauri 前端 **11 项通过**。回归通过点击实际原生菜单、键盘选择验证三方结果栏重新解码 GB2312、旧标签保留草稿、右栏转换为 CRLF 后写盘字节正确，以及过期菜单不能修改新文件。分页测试覆盖中文和 emoji、反向选区、折行、只读与同步滚动。日志：`.tmp/qa-native-parity/native-pane-formats-tests.log`。未操作实窗或启动 Windows Sandbox。

原生 Windows x64 裸 exe 为 **45,259,776 字节（43.16 MiB）**，位于 `.tmp/qa-native-parity/native-pane-formats-windows-x64/CodeComparison-Native-0.1.0-x64.exe`。无窗 `--version` 和 `--syntax-licenses` 均通过；同目录 `verified.json` 记录大小与 SHA-256。

该早期候选将就地错误与最近六次比较集中在首页。顶部菜单提供完整最近记录。工作区使用纸白和石墨配色，把保存、查找和差异导航放在工具栏前部，比较状态移到底部。

该轮 Windows x64 Release 无窗回归 **145 项通过、0 项失败、3 项手动基准未运行**。首页拖放回归检查 960×600 时左右输入命中不同卡片、缩窄至 540×450 后三方卡片按正确次序堆叠；已有测试继续检查差异按钮、编码、焦点和多标签行为。日志：`.tmp/qa-native-parity/native-balanced-workspace-tests.log`。未做实窗观感和系统缩放验收。

该轮原生 Windows x64 可执行文件为 **45,255,680 字节（43.16 MiB）**，位于 `.tmp/qa-native-parity/native-balanced-workspace-windows-x64/CodeComparison-Native-0.1.0-x64.exe`。无窗的版本和语法许可证检查通过，同目录 `verified.json` 记录大小及 SHA-256。

裸 exe 的体积对照使用同机已有 Tauri Release（**15.64 MiB**）和原生构建。上一轮原生 **43.11 MiB** 的代码段为 **23.57 MiB**（Tauri **11.02 MiB**），只读数据段为 **18.40 MiB**（Tauri **4.11 MiB**）。Tauri 复用系统 WebView2，原生版链接 GPUI、编辑器和多语言语法功能。检查 MSVC 编译输入，Tree-sitter 语言解析器的只读数据合计 **10.61 MiB**，其中 C++ **3.14 MiB**、TypeScript 与 TSX 合计 **2.67 MiB**；该统计在链接前，合并或移除的节不计入最终贡献。同一份原生源码分别以 Thin LTO 和 Fat LTO 链接，裸 exe **43.12 → 42.11 MiB**，编译及链接约 **1m56s → 5m24s**；仍使用 Thin LTO，未改变语言支持。原始测量和构建产物位于 `.tmp/qa-native-parity/native-exe-baseline-22146493/`。

原生编辑栏的 `Ctrl+[` / `Ctrl+]` 按 CodeMirror 的规则减少／增加一级缩进（macOS 为 Command）。一级是两个空格；减少时按当前 Tab 宽度计算已有制表符的列。主选区恰好止于下一行开头时不调整该行，反向选区继续保持方向。超过 64 KiB 的选区在后台准备，提交前校验版本、选区和焦点；底层为一次可撤销的编辑，保留原 BOM 和各行物理换行。多光标沿用 GPUI 默认行为。

Windows x64 原生 Release **145 项通过、0 项失败、3 项手动基准未运行**。新增回归对照 CodeMirror 文本与选区的位置，验证反向选区、只读、中英文与 emoji、撤销／重做后写入的 BOM 和混合换行，以及 10 万行缩进与过期选区拦截。见 `.tmp/qa-native-parity/native-manual-indent-tests.log`。测试未操作屏幕，也未启动 Windows Sandbox；下文列出的便携包是上一轮发布快照。

原生编辑器的普通删除和多行替换也保留撤销所需的物理换行。编辑器仍提交规范化的 LF 增量；共享文档服务按栏记录受影响的 CR、LF、CRLF，在实际撤销／重做时按顺序核对并恢复，不会把后来手动重输的换行误当成撤销。跨版本或批次中有无效范围时，文本、换行和历史一起拒绝提交。普通编辑未改变分隔符数量时，两版复用原换行表。普通编辑只记录被替换的分隔符；需要重排行的命令仍使用已核对的完整换行计划。Tauri 的 UTF-16 命令及 JSON 兼容格式没有变化。

Windows x64 原生 Release **142 项通过、0 项失败、3 项手动基准未运行**；根工作区（含 Tauri 后端）**157 项通过、0 项失败、1 项手动基准未运行**；Tauri 前端 **11 项通过**。新用例使用包含 UTF-8 BOM、中文、emoji 和三种换行的文件：旧版普通退格后撤销，再保存会把一个 CR 改成 CRLF；修复后普通 Backspace、Delete 及跨行粘贴的保存、撤销保存和重做保存均与预期字节一致。初次失败证据：`.tmp/qa-native-parity/native-eol-history-baseline.log`；通过记录：`native-eol-history-final.log`、`eol-history-root-release.log` 和 `eol-history-frontend.log`。未操作屏幕或运行 Windows Sandbox。

本轮 Windows x64 便携 ZIP **13.84 MiB**，解压后的 exe **43.11 MiB**。产物与 hash 记录在 `.tmp/qa-native-parity/native-eol-history-windows-x64/`。包内程序与 Release 产物逐字节相同，命令行版本与语法许可证检查通过。

原生编辑栏的 Ctrl+←/→（macOS 为 Option+←/→）对照仓库 CodeMirror 的[移动分组](https://github.com/codemirror/view/blob/main/src/cursor.ts)：跳过起始空白，再跨一个字词或标点组；加 Shift 扩选并保留锚点，已有选区时不加 Shift 则先收起。分组从当前光标读取 Rope 分块；常见距离即时处理，长距离交给后台。执行前校验当前文本版本、焦点和选区；后台等待期间可继续编辑或取消。普通文本、大文件和只读栏也可按组移动。多光标沿用 GPUI，双向文字的视觉顺序未在本轮验证。

搜索、行号跳转、文本过滤和补丁预览获得焦点时，整栏复制和移至回收站快捷键不作用于比较文件。移开焦点后，工作区仍保留原有快捷键和按钮。编辑器自身的语法方向键仍与整栏复制隔离；macOS 上编辑器内的 Option+Delete 保留为文本删除。

长行回归发现，具有 65,536 字节行首空白的样本会在 GPUI 缩进参考线的路径构建阶段触发 `Too many vertices`。对比栏和补丁预览通过公开的 `set_indent_guides` 关闭这层绘制。制表符宽度、编辑缩进和「显示空白字符」选项照常使用。未修改 GPUI 源码。

Windows x64 原生 Release **140 项通过、0 项失败、3 项手动基准未运行**。原始长行通过打开、连续按组移动和旧结果丢弃回归；另外验证了跨行扩选、只读栏导航、搜索／跳转／过滤／补丁预览的焦点保护，以及离开输入框后仍可整栏复制。日志：`.tmp/qa-native-parity/native-group-motion-final-tests.log`。用例在命令行通过 GPUI 测试平台运行。

Windows x64 便携 ZIP **13.84 MiB**，解压后的 exe **43.10 MiB**。产物及 `verified.json` 位于 `.tmp/qa-native-parity/native-group-motion-windows-x64/`。包内程序的 SHA-256 与 Release 一致，无窗版本和语法许可证检查通过。

原生栏内的 Ctrl+Backspace / Ctrl+Delete（macOS 为 Option+Backspace / Option+Delete）按 [CodeMirror 的删除分组](https://github.com/codemirror/commands/blob/main/src/commands.ts)操作。`value::` 后向左删除会移除 `::`，行首向左或行尾向右只合并行。单个 ASCII 空格可随相邻的一组删除，连续空白单独处理。反向选区的一次撤销恢复原选区，包含不同 CR/LF 的合行撤销会恢复原分隔符。短的行首缩进按两个空格一单位退格，已有 Tab 按显示列计数；普通字符删除和多光标继续走 GPUI。单栏的按组删除逐块读取 Rope，长行和需要处理大型混合换行表的操作在后台准备，应用前复核文档版本、光标和焦点。

Windows x64 原生 Release **137 项通过、0 项失败、3 项手动基准未运行**。用仓库安装的 CodeMirror 核对标识符、标点和空白的删除结果，回归另涵盖跨 Rope 分块的 emoji、中文反向选区、只读、退格回退和实际写盘后撤销、重做。日志：`.tmp/qa-native-parity/native-group-delete-tests.log`。没有操作屏幕或运行 Windows Sandbox。

本轮 Windows x64 便携 ZIP **13.82 MiB**，解压后的 exe **43.05 MiB**，位于 `.tmp/qa-native-parity/native-group-delete-windows-x64/`。ZIP 内的程序与 Release 的 SHA-256 一致；已通过无窗 `--version` 与 `--syntax-licenses` 检查。该目录的 `verified.json` 记录可执行文件和 ZIP 的字节数及摘要。

对照仓库锁定的 [CodeMirror 回车命令](https://codemirror.net/docs/ref/#commands.insertNewlineAndIndent)，原生版可展开中间已有空格或 Tab 的常见括号对；在常见函数参数中拆行时按参数位置对齐；代码开块符号后有行尾注释时也会缩进。普通文本在拆行处移除下行开头的多余空白，已有 Tab 按显示宽度计算缩进列。Ctrl+Enter 以行尾为起点，支持同样的语法缩进。自定义处理仅改变当前行的选区及紧邻空白，提交一次 GPUI 编辑。多光标、跨行选区、大文件、分析超出 3 ms 预算时沿用编辑器的原有处理。各语言的缩进细节仍有差异。

Windows x64 原生 Release **133 项通过、0 项失败、3 项手动基准未运行**。回归覆盖 C++ 参数续行、Python 行尾注释、普通文本中的 Tab 与 Unicode 反向选区、括号展开后的撤销与重做、BOM 和混合换行写盘，以及输入法预编辑和多行字符串内空白的保留。日志：`.tmp/qa-native-parity/native-return-indent-final-tests.log`。该轮未操作实窗或另行打包。

双栏和三栏工具栏增加「重新比较」（F5）。用当前编辑内容和比较规则提交计算，跳过自动编辑时的 80 ms 等待；同一版本正在算时继续使用该任务。重算保留未保存文本、光标和撤销历史。目录、图片、版本库的「返回文件」（Alt+Shift+Home）按使用顺序回到已有的文本、合并、图片或十六进制标签；找不到可返回的标签时打开首页。原有「返回目录」仍回到子比较的来源列表。

保存版本库比较时使用 Meld 和 Tauri 的 `type = Version control`，避免 Meld 的[大小写严格读取](https://github.com/GNOME/meld/blob/main/meld/recent.py)拒绝新导出。CodeComparison 仍兼容旧的 `Version Control` 和带 UTF-8 BOM 的比较文件。回归用名字包含中文、空格和分号的真实临时 Git 仓库验证导出和重新打开。

Windows x64 原生 Release **131 项通过、0 项失败、3 项手动基准未运行**。根工作区（含 Tauri 后端）**154 项通过、0 项失败、1 项手动基准未运行**，Tauri 前端 **11 项通过**。原生新增测试验证手动重算使用未保存内容而不重读磁盘、按使用顺序返回和关闭后的回退，以及兼容的版本库导出与重开。日志：`.tmp/qa-native-parity/native-session-commands-tests.log`、`native-session-commands-root-tests.log`、`native-session-commands-frontend.log`。未操作屏幕或运行 Windows Sandbox。

本轮便携 exe **43.01 MiB**、便携 ZIP **13.81 MiB**、NSIS **9.22 MiB**，位于 `.tmp/qa-native-parity/native-session-commands-windows-x64/`。两种分发包解出的可执行文件与 Release 的 SHA-256 一致，临时目录安装、升级、回滚、无窗启动及卸载等七项检查通过。见产物目录的 `verified.json` 和 `.tmp/qa-native-parity/native-install-533cdc0398374849a71dc22cf646a0b1/result.json`。

原生 Markdown 增加列表和引用的编辑快捷键。普通 Enter 延续项目符号、编号、任务框和引用。新任务默认未勾选，连续编号顺延到第一个跳号为止。空项可退出相应层级，Backspace 可去掉多余空格或向外退一层。代码围栏、HTML 块、普通文本和 Shift+Enter 沿用原有按键。此时结构编辑适用于 128 KiB 以内、当前行 2 KiB 以内的 Markdown，分析使用 5 ms 预算。更长文档的支持见[大 Markdown 的列表和引用编辑](#大-markdown-的列表和引用编辑)。

用仓库实际安装的 [CodeMirror Markdown](https://github.com/codemirror/lang-markdown/blob/main/src/commands.ts) 对照列表、编号、引用、任务框、嵌套和边界样本。Windows x64 原生 Release **128 项通过、0 项失败、3 项手动基准未运行**。新增无窗回归验证单次撤销、重做定位、只读、多光标、中文和 emoji，以及保存文件仍保持原 UTF-8 BOM 和混合 LF、CRLF、CR 分隔符。测试日志：`.tmp/qa-native-parity/native-markdown-edits-release-tests.log`。测试进程把临时样本放在工作区内，覆盖实际本地 Git 和 Mercurial，未操作屏幕或运行 Windows Sandbox。

本轮产物在 `.tmp/qa-native-parity/native-markdown-editing-windows-x64/`：便携 exe **42.99 MiB**，便携 ZIP **13.80 MiB**，NSIS **9.22 MiB**。ZIP 和安装包解出的 exe 与 Release 的 SHA-256 相同；解压后的版本与语法许可证命令均通过。临时目录安装、升级、回滚、无窗启动及卸载共七项通过，用户文件保留。见产物目录的 `verified.json` 及 `.tmp/qa-native-parity/native-install-0e628e8730cb4b96865bd39c8ce7f30e/result.json`。

Markdown 的结构快捷键增加强调、链接、图片链接和行内代码选择。外层语法树按版本增量更新；只为当前段落或标题中的范围建立行内树，继续编辑会使对应缓存失效。原生版和当前 Tauri 的 Markdown 配置都把围栏里的代码当作原文，支持从正文选到围栏；测试包括引用内的围栏、缺少末尾换行、Unicode、方向键扩选，以及命令进行中编辑后的版本拦截。个别标点和语法错误处的跳转仍可能因解析器不同而有差异。

Windows x64 原生 Release **125 项通过，0 项失败，3 项手动基准未运行**。日志：`.tmp/qa-native-parity/native-markdown-tests.log`。本轮原生 exe **42.92 MiB**、便携 ZIP **13.78 MiB**、NSIS **9.20 MiB**。三个文件位于 `.tmp/qa-native-parity/native-markdown-navigation-windows-x64/`，`verified.json` 记录大小、SHA-256 以及 ZIP 和 NSIS 的载荷校验。临时目录的七项安装检查通过，用户文件保留。未操作屏幕或运行 Windows Sandbox。

本机已有 Tauri Release 的 `codecomparison.exe` 是 **15.64 MiB**，对应 NSIS **4.32 MiB**；其渲染使用系统的 [WebView2 Runtime](https://v2.tauri.app/reference/webview-versions/#webview2-windows)。原生版 **43.01 MiB** 的便携 exe 自带 GPUI 界面、编辑器和渲染代码，也链接了语法结构导航的解析器。读取两份 PE 的各节实际文件字节，代码段 `.text` 为 **11.02 → 23.49 MiB**，只读数据段 `.rdata` 为 **4.11 → 18.38 MiB**。历史上原生包在接入语法结构解析器前后，从 **31.18 MiB** 增至 **42.47 MiB**，只读数据段从 **7.73 MiB** 增至 **18.15 MiB**。这些分发体积不包含系统运行时，也不能推导启动时间或进程内存。便携 ZIP 是 **13.81 MiB**，其中的 exe 与单独分发的 exe 逐字节相同。

两版的三方批量合并共用版本化行索引，直接读取差异段的文本，避免逐段从文件开头重新扫描。结果文件中的对应行保留原换行；新增行和冲突标记使用结果文件的首选换行。原生版的一次撤销或重做同时恢复文本和换行。无变更的批量合并不会增加结果版本或标记未保存。

同机 Windows x64 Release 用相同固定样本正、反序跑两轮，每轮每版七次。中位数／P95：1 万行密集差异 **147.77／155.92 → 32.88／37.19 ms**；10 万行、2.5 万处独立差异 **13,938.34／14,459.42 → 31.22／41.18 ms**；10 万行、100 处差异 **101.94／139.91 → 24.45／27.98 ms**。计时含内存中的索引准备和自动合并，不含文件读取、界面或写盘。原始数据在 `.tmp/qa-native-parity/native-indexed-merge-perf.json`，可用 `cargo run --locked --offline --release -p ccmp-core --example merge_perf -- 7` 复跑。

Windows x64 原生 Release **122 项通过，3 项手动基准未运行**；根工作区（含 Tauri 后端）**153 项通过，1 项手动基准未运行**；Tauri 前端 **11 项通过**。新增回归覆盖空文件、末尾换行、冲突空行、过期版本、两版按相同字节保存，以及原生撤销／重做后的 BOM 和混合换行。日志：`.tmp/qa-native-parity/native-indexed-merge-tests.log`、`native-indexed-merge-root-tests.log`。便携版 **42.57 MiB**，NSIS **9.16 MiB**，位于 `.tmp/qa-native-parity/native-indexed-merge-windows-x64/`。无窗版本、许可证和载荷校验通过，临时目录的七项安装检查通过并保留用户文件。报告：`.tmp/qa-native-parity/native-install-df9a9e415ae148829ef70b115a7bc3a1/result.json`。未操作屏幕或运行 Windows Sandbox。

文本比较的「转到行」补齐 CodeMirror 的常用定位格式：绝对行及列、相对行、当前位置加减百分比。列按 UTF-16 计数，遇到 emoji 的代理项中间时停到字符开头。定位远处的长行会显示目标列，折行时按实际显示行滚动。比较工作区拖入文件时显示提示，离开或松手即收起；松手打开新标签并保留旧稿。偏好、文件选择以及关闭确认期间不会受理新拖放。

本轮核对了 Tauri 的编辑器配置：当前未启用 `EditorState.allowMultipleSelections`，用相同配置提交多个光标后实际只保留主选区。此前条目中提到的「多选区结构命令」是原生版多光标的扩展项，当前 Tauri 功能对齐仍需覆盖其单选区行为、已启用语言以及精确行对齐。

Windows x64 Release **121 项通过，0 项失败，3 项手动基准未运行**。三项新增回归覆盖中文和 emoji 列号、跨行选区和无效格式、远处长行在折行与不折行时的可见光标，以及拖拽提示的进入、离开和提交。见 `.tmp/qa-native-parity/native-position-final-tests.log`。便携版 **42.58 MiB**，NSIS **9.16 MiB**，位于 `.tmp/qa-native-parity/native-position-windows-x64/`。无窗版本、许可证、安装包载荷校验通过；七项临时目录安装检查通过，用户文件保留。详见 `.tmp/qa-native-parity/native-install-b32d5133f6c447bfa110e8cad228d88c/result.json`。没有操作屏幕或运行 Windows Sandbox。

双栏文本和三方合并的工具栏增加「显示」「规则」。折行、行号、当前行高亮、空白字符和字号直接在「显示」中调整，不重算差异。「规则」可切换严格比较换行符；双栏还能忽略空行、设置过滤和同步点，以及导出补丁。显示与默认比较规则写入同一份偏好并应用到已打开的标签；同步点留在当前比较中。

Windows x64 Release **118 项通过，0 项失败，3 项手动基准未运行**。新增回归在 GPUI 无窗环境中按 960×600 布局点击两个入口，用方向键、Enter、Esc 操作，覆盖双栏忽略空行、三栏严格换行、偏好持久化和切换标签后保留草稿、光标及撤销／重做。日志：`.tmp/qa-native-parity/native-toolbar-options-tests.log`。便携版 **42.53 MiB**，NSIS **9.15 MiB**，位于 `.tmp/qa-native-parity/native-toolbar-options-windows-x64/`。无窗版本、许可证和安装包载荷校验通过；临时目录安装、升级、回滚及卸载等七项通过并保留用户文件。见 `.tmp/qa-native-parity/native-install-c4901d119f8745ccb20a941348754960/result.json`。未操作屏幕、运行 Windows Sandbox 或重测整机性能。

原生版修复了标签密集的 HTML 首次按 `Ctrl+I` 可能因 250 ms 期限而没有结果的问题。外层语法树通过 Tree-sitter 的[暂停恢复接口](https://docs.rs/tree-sitter/0.26.13/tree_sitter/struct.Parser.html#method.reset)，在后台按约 20 ms 让出调度，使用独立的 3 秒总期限。语法树完成后，选区计算和缩进仍有 250 ms 预算。较慢时状态栏显示「正在分析语法」，继续编辑、移动光标和切换栏仍可取消。后续编辑只积累已提交的 UTF-8 位置，调用命令时再做增量解析；单个缓存最多保留 64 处编辑或 256 KiB 改动，超出后重新建树。重新载入、切换隐藏标签和输入法补提交会丢弃不再可信的树。

用约 2.1 MB、30,000 个重复脚本标签的同一固定样本跑 20 次，Windows x64 Release 从内存 Rope 到得到正确的末尾语法选区，中位数／P95 为 **378.32／393.97 ms**；单点修改后复用语法树为 **35.06／41.23 ms**。首次仍需要等待；两项都不含文件 I/O、按键分发或渲染。原始数据：`.tmp/qa-native-parity/native-dense-html-perf.log`。复跑：`cargo test --locked --offline --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc benchmark_dense_html_navigation -- --ignored --nocapture`。

Windows x64 Release **117 项通过，0 项失败**；默认跳过 3 项手动基准，其中上述 HTML 基准另行通过。新增回归覆盖首次从文档末尾进脚本、暂停恢复、取消／超时、两处 Unicode 编辑及整缓冲区替换。日志：`.tmp/qa-native-parity/native-resumable-syntax-tests.log`。便携版 **42.52 MiB**，NSIS **9.14 MiB**，位于 `.tmp/qa-native-parity/native-resumable-syntax-windows-x64/`。无窗版本和许可证检查、载荷 SHA-256 校验，以及临时目录安装、升级、失败回滚和卸载等七项检查均通过；记录：`.tmp/qa-native-parity/native-install-e59807d90e92432aae6709e2545d7e25/result.json`。未操作屏幕或启动 Windows Sandbox。

HTML 文件的 `Ctrl+I`、`Alt+←/→` 和带 `Shift` 的扩选可以进入 JavaScript/JSX、TypeScript/TSX、JSON、CSS 正文，以及 `style` 和常见事件属性。`Ctrl+I` 可从表达式逐步扩到正文、标签及外层 HTML。不认识的 MIME 或普通属性继续按 HTML 文本处理。解析使用 Tree-sitter 的[范围接口](https://docs.rs/tree-sitter/0.26.13/tree_sitter/struct.Parser.html#method.set_included_ranges)，直接读取原文档的 Rope 分块；只复用同一文档版本的外层树和最近一个内嵌区域。内联 CSS 的辅助符号只进入解析器。该功能独立于语法着色，仍受大文件门槛和现有 250 ms 导航预算限制。

用仓库 Tauri 前端实际安装的 [CodeMirror HTML 支持](https://github.com/codemirror/lang-html/blob/main/src/html.ts) 核对八组正文、属性及未知 MIME 的逐级选区，以及脚本边界的跳转。额外覆盖未闭合脚本、跨行属性、中文和 emoji、反向扩选及编辑后拒绝旧结果。Windows x64 Release **115 项通过，0 项失败，2 项手动基准未运行**。日志：`.tmp/qa-native-parity/native-html-release-tests.log`。不同语法树对部分标点和错误恢复的边界仍可能不同，多选区结构命令也尚未对齐。

修改解析期限前的 Windows 后台抽样从内存 Rope 开始。10,000 个脚本标签、约 700 KB 样本中，外层 HTML 首次解析中位数／P95 为 **132.42／142.02 ms**（20 次），首次切入目标脚本为 **0.047／0.095 ms**（20 次），同区域复用为 **0.5／0.6 µs**（2,000 次）。30,000 个脚本标签样本的外层解析 P95 为 **418.11 ms**，因此可能触及旧版 250 ms 的总期限。日志：`.tmp/qa-native-parity/native-embedded-tree-perf-10k.log` 和 `native-embedded-tree-perf.log`。

Windows x64 便携版 **42.50 MiB**，NSIS **9.13 MiB**，在 `.tmp/qa-native-parity/native-html-navigation-windows-x64/`。无窗版本与许可证检查通过，NSIS 提取的程序与便携版 SHA-256 一致（`58B1A96F660D5EA6C79503837E7DF04B0B0E73A714CDDB1EAD725D46EE1528A2`）。临时目录安装等七项检查的记录在 `.tmp/qa-native-parity/native-install-fb66673a97f44d57b2a0cfbeef847f4b/result.json`。未操作屏幕、未启动 Windows Sandbox、未进行真实窗口验收。

原生文件编辑器补齐常见的回车缩进。支持语法的栏内，Enter / Shift+Enter 在相邻括号内换行时展开括号，在代码块开头和 Python 代码末尾的冒号后增加两个空格。多光标各自换行，整次操作可一次撤销；Ctrl+Enter（macOS 为 ⌘+Enter）使用主选区所在行的行末规则，在其下插入空行。独立的 Tab 宽度设置和语法着色开关仍生效。只读栏与有输入法预编辑文本的栏不会因此改动。语法分析最多读取约 6.5 KiB 的上下文，多光标共用 3 ms 的解析预算；达到大文件门槛或预算用完时保留原行缩进。解析预算不等于整个按键到画面的耗时。

当时 [GPUI Kit 0.9.1](https://docs.rs/crate/gpui-kit/0.9.1) 的回车处理只展开紧邻的括号；语法续行列对齐和行末注释后的缩进见上方更新。多个光标同时展开括号和真实 Windows 输入法交互仍未对齐或验收。

本轮 Windows x64 Release **112 项通过，0 项失败，2 项手动基准未运行**。新增回归覆盖 Python 多光标、Unicode 反向选区、输入法预编辑、只读、10 万行降级、撤销／重做及 BOM 和混合换行写盘。日志：`.tmp/qa-native-parity/native-enter-release-tests.log`。便携版 **42.49 MiB**，NSIS **9.13 MiB**，在 `.tmp/qa-native-parity/native-syntax-enter-windows-x64/`；无窗版本与许可证检查通过，提取的载荷与便携版 SHA-256 相同（`84BA4D02EA09576E397BFE62DCC6D2C349B46F41714D3AB01FADFD2229622072`）。临时目录安装、升级、失败回滚及卸载等七项检查通过，用户文件保留；记录在 `.tmp/qa-native-parity/native-install-69967808063f4d03ab07653dd9f31d3f/result.json`。未操作屏幕、运行 Windows Sandbox 或进行整机性能 A/B。

原生版增加 `Ctrl+Alt+\` 语法缩进（macOS 为 `⌘+Alt+\`）。只处理当前行或主选区触及的行；选区止于下一行首列时，不改该行。缩进单位与 Tauri 一样为两个空格，已有 Tab 依照设置计算列。计划由后台按树计算，只提交一次编辑；写入前检查文档版本、焦点、只读、输入法和 Tab 宽度。实测保存、撤销和重做后的 BOM 与混合换行。普通键入不触发此计算，大文件模式不执行这项命令。

测试样本包含 JSON、Rust、C、Java、JavaScript、Python、Go、CSS、XML、HTML、Lua、TypeScript。HTML 缩进会在识别到嵌入的 JavaScript、TypeScript、TSX、JSON 或 CSS 时局部解析，并保留多行字符串和无法识别的原始正文。YAML 只调整括号包围的流式结构；Markdown、TOML 和 Shell 不运行语法缩进。其他语言规则及多个选区的缩进仍需对照。

本轮 Windows x64 Release **107 项通过，0 项失败，2 项手动基准未随默认套件运行**；其中语法缩进基准另行运行。3 万行 Rust 样本共 20 次，解析中位数／P95 为 **61.44／66.42 ms**，准备缩进为 **60.11／64.35 ms**，两者合计 **122.60／127.02 ms**。计时从已有 Rope 开始，不含界面提交、绘制、后续差异计算或写盘。日志：`.tmp/qa-native-parity/native-syntax-indent-final-tests.log` 和 `native-syntax-indent-perf.log`。在 Windows 上运行 `cargo test --locked --offline --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc benchmark_30k_line_syntax_indent -- --ignored --nocapture` 可复测。

Windows x64 便携版 **42.47 MiB**，NSIS **9.12 MiB**。程序无窗版本和许可证检查通过，7-Zip 提取的载荷与便携程序 SHA-256 一致（`46F2AE42CE9E529F81E4CB2B278D97A047CDED407C4A03A43AF48C51013994FD`）。便携文件和安装包在 `.tmp/qa-native-parity/native-syntax-indent-windows-x64/`。临时目录安装、升级、失败回滚、启动和卸载等 7 项检查通过，用户文件保留。记录：`.tmp/qa-native-parity/native-install-0b4ef6e602134713816d697b97996563/result.json`。未操作屏幕或运行 Windows Sandbox，也未做同机两版性能 A/B。

此前原生版接入 Tree-sitter 的语法结构导航。`Ctrl+I` 扩大主选区，`Alt+←/→` 跳转，加 `Shift` 扩选；编辑器外保留原有的整份复制快捷键。支持 Bash、C、C++、CSS、Go、HTML、Java、JavaScript/JSX、JSON、Lua、Markdown、Python、Rust、TOML、TypeScript/TSX、XML 和 YAML（18 种语法）。逐键编辑不触发解析；命令在后台直接读取 UTF-8 Rope 分块，复用同版本结果，编辑、移开光标和切换焦点会阻止旧结果回写。大文件与有损解码不启用此解析。语法着色继续独立使用 Syntect。CodeMirror 的其余语言仍需补齐，两种解析器的部分选区边界也可能不同。多选区支持范围见页首「多处匹配的语法导航与缩进」。

Windows x64 Release 原生 **101 项通过，1 项手动基准未运行**。回归用 JSON、Rust、C++、Python 的实际 Tauri 结果核对扩选，并覆盖多 Rope 分块、中文和 emoji、括号成对跳转、反向选区、只读栏、连续按键和丢弃过期请求。整份复制在编辑器外的键盘焦点测试通过。日志：`.tmp/qa-native-parity/native-structure-reviewed-tests.log`。未操作屏幕或运行 Windows Sandbox。

Windows x64 便携版为 **42.41 MiB**，上一构建为 31.22 MiB；NSIS 预览包由 8.28 MiB 增至 **9.11 MiB**，仍低于 20 MiB 预算。程序无窗 `--version` 与 `--syntax-licenses` 均通过，7-Zip 提取的载荷与便携程序 SHA-256 一致（`8695E343CECAF4051AA431F9434FC6CAC6C9228CDACA0F25E65E62F1E28D7C34`）。文件在 `.tmp/qa-native-parity/native-structure-windows-x64/`。七项临时目录安装、升级、回滚、启动和卸载检查通过；结果在 `.tmp/qa-native-parity/native-install-283c3c617d07472785cf46f8349b9813/result.json`。此处的大小是磁盘文件，启动、编辑延迟和进程占用没有进行同机 A/B 比较。

原生编辑器补上 `Ctrl+U` / `Alt+U` 的选区撤销与重做。先回退当前文字状态的主选区与光标；没有剩余选区时，沿用 GPUI 的原生文字撤销栈。只读栏可回退选区，不能撤销文字。各栏历史独立，使用有上限的共享 Rope 快照核对撤销恢复后的文本；逐键输入不遍历全文。单个快照超过 8 MiB 时仍保留当前文字状态的选区历史，不保留它跨文字撤销后的选区。`Ctrl+M` 切换本标签的 Tab 焦点模式，`Tab` / `Shift+Tab` 可离开编辑器，不写入缩进；状态栏显示该模式，`F1` 提供中英文键位说明。

Windows x64 Release 原生 **97 项通过**、根工作区（含 Tauri 后端）**149 项通过**，各有 1 项手动基准未运行；Tauri 前端 **11 项通过**。新增无窗回归覆盖中文和 emoji 的反向选区、栏间隔离、连续键入一次撤销、只读栏和双向 Tab 遍历。日志在 `.tmp/qa-native-parity/` 下的 `native-selection-keys-tests.log`、`native-selection-keys-root-tests.log` 和 `native-selection-keys-frontend-tests.log`。未操作桌面或运行 Windows Sandbox。

便携版和 NSIS 预览包位于 `.tmp/qa-native-parity/native-selection-keys-windows-x64/`。便携版无窗 `--version` 通过；NSIS 大小为 8.28 MiB，7-Zip 提取的载荷与便携版 SHA-256 一致（`F46CA65BE33B9E336E113C9243F29B27F8E9467A94A3156E139BE955CAE9244C`）。七项临时目录安装、升级、回滚、无窗启动和卸载检查通过，保留用户文件及设置。报告：`.tmp/qa-native-parity/native-install-f269612d232f4425b00cec0f2986cbdf/result.json`。正常安装的注册表和快捷方式未测。

精确对齐复核结果仍为**缺少公开接口**：固定版 GPUI 提供可见行、位置、滚动与着色接口；折叠占位只替代折叠区域，补全显示行只绑定当前光标。没有为任意多个行边界插入显示空白并同步更新编辑器坐标的接口。现有映射滚动、连接带及行旁无框箭头仍可用。

原生版补上移动行、切换行注释或块注释、跳到匹配括号。`Alt+↑/↓` 在可编辑栏移动主选区覆盖的行；在编辑器外、只读栏或无法继续移动时用于差异导航。切换注释按文件类型选用注释符号，HTML 的脚本和样式区域识别各自语法。括号跳转在后台处理，只采用仍匹配光标、焦点和文档版本的结果，并区分代码、字符串和注释。注释和括号操作无需开启着色；括号扫描限于光标两侧各 10,000 个 UTF-16 单元，超过语法分析预算时不猜测跳转。完整语法树选择和其余编辑器键位仍待对照。

移动行保留块内原有的混合换行，撤销和重做保留实际保存的字节。如果编辑令裸 `CR` 后面紧接一个空行的 `LF`，共享保存逻辑将后者写为独立的 `CRLF`，避免重开时把两行合为一行。

Windows x64 Release 原生 **94 项通过**、根工作区（含 Tauri 后端）**149 项通过**，均无失败；各有 1 项手动基准未在默认套件运行。新增回归覆盖按键焦点、文件边界回退、Unicode、反向选区、嵌入语言、注释和字符串中的括号、混合换行，以及保存后重新解码的内容与行数。日志：`.tmp/qa-native-parity/native-code-editing-final-tests.log`、`native-code-editing-final-root-tests.log`。使用 GPUI 无窗测试平台，未操作真实桌面。

本轮 Windows x64 便携程序和 NSIS 预览包位于 `.tmp/qa-native-parity/native-code-editing-windows-x64/`。便携程序无窗口 `--version` 通过。NSIS 包为 8.27 MiB，提取载荷与便携程序 SHA-256 一致（`D92612AA2066817C29B06DC4C6796FD4CBBC1D1B3353F7E9B1E4C623B6550512`）。七项临时目录安装、升级、回滚、无窗启动和卸载检查通过，用户文件保留；报告见 `.tmp/qa-native-parity/native-install-820d95e2db9d459ba17c3db98f5f9ccc/result.json`。

原生编辑器此前接入整行快捷键：选中整行、向上或向下复制、删除所选行、在下方插入保留缩进的空行。快捷键只作用于获得焦点的编辑器，写操作检查只读、输入法和文档版本；大范围编辑在后台准备。复制保留块内原有的混合换行，新增分隔符采用文件的首选样式；撤销恢复原有分隔符。整行命令以主选区为准。

Windows x64 原生 Release **90 项通过**，根工作区（含 Tauri 后端）**147 项通过**，各有 1 项手动基准未在默认套件运行。新增用例用模拟按键覆盖 Unicode、反向选区、下一行首列边界、只读、查找框焦点及无末尾换行，并核对复制、删除、撤销和重做后写出的实际字节。日志见 `.tmp/qa-native-parity/native-line-commands-tests.log` 和 `native-line-commands-root-tests.log`。未操作真实窗口。

整行编辑版本的 Windows x64 便携程序和 NSIS 预览包位于 `.tmp/qa-native-parity/native-line-commands-windows-x64/`。便携程序无窗口 `--version` 通过。NSIS 包为 8.24 MiB，提取的程序与便携文件 SHA-256 一致（`10CDAE91F971214D2CCE6136E4FD251DC1F7E484F09F28AF74842D50DA40335A`）。临时目录模式的七项安装、升级、回滚、启动和卸载检查通过；报告见 `.tmp/qa-native-parity/native-install-807e3a4e74674ff5ac3f6c1ee868d14e/result.json`。

双栏和三栏现在为差异段绘制整行底色。底色按实际折行位置绘制并随视口裁切；没有对应文本的一侧保留边界标记。每栏底部显示当前行列、编码和换行格式，行列计算与 Tauri 一致，包括中文、emoji 和反向选择。行旁快捷操作改用无框 SVG 箭头，保留悬停和焦点反馈；点击时同时核对两侧编辑器布局、窗口尺寸与缩放、文档版本和目标栏锁定状态。

从目录或归档打开子比较后，顶部的「返回目录」或 `Alt+Home` 直接选中原目录标签，保留树形展开状态、选中行与侧列、标记和滚动位置。子比较保持打开，编辑和撤销历史可继续使用。关闭源标签后隐藏返回入口；子比较继续持有使用中的归档临时文件。

本轮 Windows x64 原生 Release **88 项通过，1 项手动性能基准未在默认套件运行**。新增回归覆盖折行与空缺侧、滚动后的裁切、Unicode 行列、窗口尺寸与缩放变化后拒绝旧箭头、指针点击箭头与一次撤销，以及从多个目录中返回正确来源。使用 GPUI 无窗测试平台，没有操作真实桌面。日志见 `.tmp/qa-native-parity/native-return-folder-final-tests.log`。

「返回目录」版本的便携程序和 NSIS 预览包位于 `.tmp/qa-native-parity/native-return-folder-windows-x64/`。便携程序无窗口 `--version` 通过；NSIS 包为 8.23 MiB，7-Zip 提取的程序与便携文件 SHA-256 一致（`1855238EE0ACA04A773F32001AB27C6E7495EE678205E953E54A187920B0A5AD`）。用相同载荷在仓库临时目录跑完七项安装、升级、失败回滚、启动和卸载检查，保留用户样本。报告见 `.tmp/qa-native-parity/native-install-21c51d32ee4c4354b8bfc4ea92f61652/result.json`；未写注册表或快捷方式。

文本工作区在自动模式下换入二进制时会另开十六进制标签；两侧都是图片路径时另开图片标签。新标签读磁盘内容，保留原标签和未保存编辑。显式文本模式仍按文本打开。最近记录保存文本比较的自动识别选择，重启后仍生效；旧记录沿用此前的强制文本行为。目录列表中的归档文件，以及旧 `.meldcmp` 中列为 `File` 的归档文件，按文件比较，不进入解包流程。归档中的子标签继续保有临时目录，直到最后一个引用关闭。

差异列表获得焦点后，可用 `↑` / `↓`、`Home` / `End` 选择差异，`Enter` 回到编辑器。窄窗关闭抽屉，宽窗保留侧栏。Windows x64 Release 原生 **83 项通过，1 项手动性能基准未在默认套件运行**；根工作区 **147 项通过**（含 Tauri 后端），Tauri 前端 **11 项通过**，TypeScript/Vite 构建通过。键盘、换栏与重启用例在 GPUI 测试平台运行，未操作屏幕或启动 Windows Sandbox。日志：`.tmp/qa-native-parity/native-detect-format-tests.log`、`native-detect-workspace-tests.log`、`native-recent-frontend-tests.log`。

格式识别版本的便携程序位于 `.tmp/qa-native-parity/native-detect-format-windows-x64/`，无窗口 `--version` 通过；同目录 `package/` 下的 NSIS 预览包为 8.22 MiB，7-Zip 提取的程序与便携文件 SHA-256 一致（`E61B97152313CE552C77C52C87521DEB156A9193D98C1E039483D6BB031E2A3A`）。同源码的临时目录模式通过七项安装、升级、失败回滚、启动和卸载检查，用户样本与设置保留；记录见 `.tmp/qa-native-parity/native-install-fa19942418fa4f1f8c1c41052168e6c8/result.json`。正常安装模式的系统登记和实窗启动未测。

同机使用固定样本复跑共享服务 Release 基准：初算 1 万行和 10 万行的后台合计中位数 / P95 为 4.10 / 4.54 ms、21.77 / 26.01 ms，10 MiB 与空文件为 32.15 / 34.52 ms；10 万行单侧编辑和重算为 11.49 / 14.33 ms。打开场景各 20 次，编辑场景各 40 次。原始样本在 `.tmp/qa-native-parity/native-file-context-backend-perf.json`，计时不含界面、防抖或 IPC，未进行两版桌面 A/B。

原生自动打开双文件时直接复用第一次读取的字节。检测为二进制后跳过文本解码和保存用摘要；有 BOM 的 UTF-16/32 仍自动作为文本，逐侧显式解码仍按所选编码判断。对两份各约 10 MiB 的固定文件，热缓存下交替运行旧、新路径，各取 20 次。后台中位数 / P95：含 NUL 和非 UTF-8 首字节的样本由 **822.05 / 844.67 ms** 降至 **12.40 / 15.95 ms**；文本读取和注册由 **58.30 / 70.25 ms** 变为 **59.68 / 69.61 ms**。原始样本在 `.tmp/qa-native-parity/native-detect-format-perf.json`；此项只测格式识别及准备阶段，不含文本差异计算或界面。复跑：生成固定样本后执行 `cargo run --locked --offline --release -p ccmp-service --example pair_perf -- --detect-format .tmp/native-fixtures .tmp/detect-format-perf.json`。

两版保存双文件 `.meldcmp` 时保留标准 `type = File` 和 URI 字段，并用注释记录当前是文本、十六进制还是图片视图。两版重开时读取这个提示；旧文件没有提示时仍使用原来的自动识别。该提示只保存视图类型，不保存编辑缓冲区或解码设置。

两版导出 `.meldcmp` 使用共享的目标路径写入锁和写入前核对。当前比较输入（包括未注册为文本的二进制或图片）与其他已打开的文本文件均拒绝作为导出目标；路径先解析再比较。Tauri 在后台线程执行写入。

十六进制跳转按真实字节范围校验，末行填充不算文件内容。原生版未选中差异时，「下一处」从当前可见区域向下查找，越过末尾后回绕。两版的共享索引按组跳过无差异区域；64 MiB 固定内存样本仅首尾有差异，交替七轮各做 4,096 次查找，累计耗时中位数 / P95 从 42.1736 / 43.5468 ms 降到 0.8036 / 0.8158 ms。此计时不包括打开文件、界面绘制或 IPC。原始数据见 `.tmp/qa-native-parity/hex-nav-perf.log`；复跑：`cargo test --locked --offline --release -p ccmp-service --all-features benchmark_binary_sparse_navigation -- --ignored --nocapture`。

原生十六进制列表支持 ↑/↓、Home/End、Page Up/Page Down 和 Alt+↑/↓。选中最后一页后，滚动位置受内容高度限制也不会让翻页按钮回到上一页的状态；滚离选中行后，从当前可见页继续翻页。地址输入框中的光标按键不受列表绑定影响。Windows x64 Release 通过 **76 项自动回归**，新增用例以末页只有一个字节的样本验证翻页和差异回绕。Tauri Rust Release 检查通过。真实窗口的键盘和滚动仍未验收。原生测试日志在 `.tmp/qa-native-parity/native-hex-keys-tests.log`，便携版在 `.tmp/qa-native-parity/native-hex-keys-windows-x64/`，无窗口版本检查通过，SHA-256 为 `800E4B4747F2F8302CD7CA4F1B981009B052FB188980E17E794192A504D9CC46`。

| 工作区 | 已接入原生版 | 仍需对照或补齐 |
| --- | --- | --- |
| 文本与格式 | 双栏编辑、多编码、严格或忽略换行符、换行格式转换、安全保存、折行、映射滚动和差异行对齐。全窗查找、单栏全文导航与替换、转到行、差异列表、段与整份复制、段删除、左右交换、过滤、同步点和补丁。查找支持 ECMAScript 正则的环视、命名捕获和模式内反向引用。整行差异底色、行列状态和可点选的差异概览；普通文件支持语法着色和可见范围内的词级差异。支持空白字符、行号、字号、制表宽度和当前行。可打开原文件、显示所在位置、复制路径，并确认移入回收站。 | 差异行对齐仍需实窗与性能验收。着色使用 Syntect 的语法规则，语言覆盖和具体颜色可能与 CodeMirror 不同。原生资源管理器和实际回收站流程未作实窗验收。 |
| 三方合并 | 本地、结果、远端；冲突导航和单段采用；自动合并、合入非冲突差异、按侧解决。合并日志带时间，可复制和清空。合并写入编辑器撤销历史。可用全栏搜索、替换、转到行、差异列表、三栏概览和差异行对齐。 | 实窗对齐与行旁箭头。 |
| 目录与归档 | 二至三侧、树形和平铺分页、每侧类型和差异状态、大小、时间与权限。可选择侧列、按键移动和翻页、行内标记、清除标记和比较差异或标记项。可保存扫描和显示默认值。筛选时保留父目录；复制和删除先确认实际路径，校验扫描版本。子比较可返回源目录及列表位置，归档子标签保留解包目录。 | 实窗高 DPI、文件选择、资源管理器交互和 Windows 回收站执行验收。 |
| 十六进制 | 识别二进制或显式打开，按地址和差异跳转，分页、字节与 ASCII。磁盘文件可在原标签切换文本与十六进制，保留文本的未保存内容、选定编码、光标和撤销历史。 | Windows 实窗键盘和滚动验收。 |
| 图片 | PNG、JPEG、GIF、WebP、BMP、TIFF、ICO，适应窗口、缩放、平移、同尺寸像素差异。可在当前标签更换任一侧或刷新两侧，错误保留原对比。动画使用首帧计算差异；动画超过缓存上限仍可预览首帧。 | 原生文件选择器、真实 GPU 渲染、触控板与高 DPI 交互。 |
| 版本库 | Git、Mercurial、Subversion、Bazaar、Darcs、CVS 共用适配器。状态、过滤、版本对照、暂存、取消暂存、放弃、移除、提交、更新、推送和命令输出按适配器能力提供。Git 冲突进入三栏。 | CVS 1.11.23 已验证状态、写操作、更新、冲突和仓库离线错误。Darcs 2.16.3 已验证本地状态、写操作和克隆间同步。SSH/HTTPS 认证待验收。[CVS](../.tmp/qa-native-parity/f-cvs-conflicts/integration.log) · [Darcs](../.tmp/qa-native-parity/f-darcs/actions.log) |
| 会话与启动 | 多标签保留编辑器状态，未保存关闭提示、拖放入口、跟随系统或固定明暗主题、简体中文 / English / 跟随系统、独立偏好文件、窗口位置和最近记录、`F1` 快捷键帮助、`.meldcmp` 和启动分组、栏名、`--auto-merge --output`。Windows 同登录会话二次启动转交请求，接收端检查最小化状态并请求恢复与前台聚焦。Linux/macOS 接入同一用户的本地套接字转交。原有 `ccmp` CLI 继续可单独构建。 | Windows 最小化后由第二进程打开文件已通过实窗验证，原窗口恢复且进程和窗口句柄一致。用户输入桌面的前台聚焦、剩余快捷键和 Linux/macOS 完整原生运行仍待验收。[Windows 记录](../.tmp/minimized-forward-1206/result.json)两版当前的 Windows 安装配置均未登记 `.meldcmp` 扩展名。 |
| Windows 打包 | 原生 x64 便携程序带图标和版本资源。当前用户 NSIS 安装、升级、回滚和卸载在临时目录通过，已核对独立注册表键、快捷方式目标与卸载后清理。 | Windows 验收构建从升级后的安装目录启动实窗，通过第二进程打开三方比较并验证保存结果字节；退出、卸载后保留样本和设置。系统应用列表和开始菜单的实际展示仍待验收。[安装记录](../.tmp/qa-native-parity/native-install-7794a129cf614e8e9d82e50c8f204c97/result.json) · [实窗记录](../.tmp/qa-native-parity/native-install-7794a129cf614e8e9d82e50c8f204c97/installed-merge/result.json) |

首页按[固定的三个输入槽位](#首页三个输入槽位)收集文件、目录、归档和图片。选择器和定向拖放共用后台校验，错误会保留已选项，晚到的检查结果不会还原已清空的输入。已有工作区接收单个普通文件时打开同文件双栏，接收单个目录时尝试进入版本库，单个归档会提示选择另一个输入。`.meldcmp` 可从首页直接打开。导出复用共享服务的目标锁与写入前复核，拒绝覆盖当前比较输入或已打开的文档。

目录列表在每侧显示实际类型图标和状态徽标。同名文件与目录冲突时，各侧仍保留自己的图标；新增、差异、缺失、读取错误、类型冲突分别用绿、琥珀、紫、红、玫红的色带与符号区分。首页和目录列表使用的额外 SVG 单独嵌入，继续使用默认组件图标，不打包整个图标库。类型识别随可见行渲染，不改变目录扫描或分页。

平铺列表加载下一页时只筛选并追加新页，旧的可见行和已经交给绘制的快照可继续共享。筛选或切换树形视图时重新计算可见行。翻页不会触发目录重扫。

Windows x64 Release **75 项回归通过**。单独运行 10 万条内存样本基准，按 256 条一页交替测量七轮：累计更新耗时中位数／P95 从 **519.11／606.93 ms** 降到 **1.57／2.09 ms**，最后一页从 **2.65／3.99 ms** 降到 **0.005／0.006 ms**。计时仅包含可见行模型的更新，不包含扫描、取页、窗口绘制或操作系统事件。原始数据在 `.tmp/qa-native-parity/native-folder-paging-perf.log`，可用 `cargo test --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml benchmark_flat_paging_100k -- --ignored --nocapture` 复跑。便携版在 `.tmp/qa-native-parity/native-folder-paging-windows-x64/`，无窗口版本检查通过，SHA-256 为 `C986864E794C23351579495631A4D9D732CD1645B493E64A9F6B142FBC98A1A6`。

原生版和 Tauri 版的目录复制／删除都使用一次性确认编号。确认绑定发出预览时的会话、扫描版本、行和侧列。执行前复核实际路径和流式计算的原始字节摘要。删除目录时核对整个子树，包含被显示筛选隐藏的条目。复制目录时核对来源及目标中将受影响的条目。其他进程仍可在复核后改变磁盘内容。[共享目录服务](../crates/ccmp-service/src/folder.rs)

Windows x64 Release：共享服务 **45 项**、原生 **74 项**、Tauri 前端 **11 项**测试通过；Tauri 前端构建和 Rust Release 检查通过。新增回归覆盖无确认、旧确认、重复确认、预览后源文件或目标被改写，以及重新预览后成功复制。日志在 `.tmp/qa-native-parity/` 下的 `folder-confirmation-service-tests.log`、`native-folder-confirmation-tests.log` 和 `folder-confirmation-tauri-check.log`。本轮原生便携程序位于 `.tmp/qa-native-parity/native-folder-confirmation-windows-x64/`，无窗口版本检查通过，SHA-256 为 `079F17D7B2F8F1C4B7A1AF5F91674123DCDAD0DD9C5F6D211BDE18232A466D99`。

Windows x64 Release **74 项通过**，新增验证正式资源源可读取首页和目录使用的全部 SVG。日志在 `.tmp/qa-native-parity/native-folder-visuals-tests.log`。便携程序在 `.tmp/qa-native-parity/native-folder-visuals-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `4CEB52367AB7C9CDDEA5C91927A9CE83AFC2B9464B90B70551A424B2F929CE17`。实窗主题和缩放仍未验证。

所有工作区的顶栏均提供「比较」与「最近」菜单。前者打开所选比较类型的原生选择器，输入仍由首页校验；后者列出最近八项并在新标签重开。旧标签继续保留未保存编辑。F1 切换「帮助与关于」，显示版本、许可证和快捷键；Esc 同样可以关闭。

Windows x64 Release **69 项通过**，新增验证从已有标签重开最近比较、保留草稿，以及 F1 / Esc 的帮助开关。测试使用 GPUI 自动测试上下文，没有操作真实文件选择器。日志在 `.tmp/qa-native-parity/native-global-menus-tests.log`；便携程序在 `.tmp/qa-native-parity/native-global-menus-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `F3B6A0AF6416FDBF1EDC9C690CC4C5E066B17FB78B642F4F88FB8776B04DF7C7`。

版本库标签记住打开时的根路径和适配器。比较、修改和刷新都从原根路径开始，原工作树消失后不会回退到父仓库。提交仅使用点击时的说明；失败保留草稿，成功也保留后来输入的内容。更新和推送后重新读取状态，命令失败可查看并复制诊断。长输出只绘制首尾约 128 KiB，复制全部保留完整捕获内容。

版本库文件行提供「操作」菜单，不必先选中再到底部操作。可用项由当前状态及适配器能力决定；列表刷新后的旧菜单不能作用到新行。放弃修改和移除仍须核对确认中的目标路径。

Windows x64 Release **73 项通过**。真实临时 Git 仓库回归验证刷新后拒绝旧行操作、确认前不改文件，确认后仅还原指定文件。日志在 `.tmp/qa-native-parity/native-repo-row-actions-tests.log`。便携程序在 `.tmp/qa-native-parity/native-repo-row-actions-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `D2A53B07B952E7C7F431CB65C88734E66E5119DABCB3E1E6D7666F216B47EB0E`。

Git 状态和分支在一次 `git status --porcelain=v2 -z --branch` 中读取，后台刷新不写可选的索引缓存。[Git 状态格式](https://git-scm.com/docs/git-status) 同机对比使用一个只有一份跟踪文件的临时链接工作树，交替测量 25 组命令。旧版两次子进程的中位数 / P95 为 **101.6 / 118.1 ms**，新版一次子进程为 **54.8 / 58.9 ms**。样本只计命令和输出读取，不含界面绘制；原始数据在 `.tmp/qa-native-parity/native-vcs-status-perf.json`。

双栏和三栏的「同步滚动」同时跟随横向位置和纵向差异映射。纵向以视口中心的逻辑行及其折行位置为锚点，只使用当前版本的差异；单独横向滚动时保留其他栏的纵向位置。每帧合并一次，记录目标栏布局后实际采用的偏移，避免较短或较窄的目标把源栏拉回，也允许用户立即在目标栏接管。关闭同步时各栏独立滚动，切换标签保留位置。

三方合并日志区分合并操作与写盘结果。结果栏保存、另存、恢复副本及命令行 `--output` 在实际写盘成功后记录目标路径；如果保存的是较早快照，日志会标明后续编辑仍未保存。失败记录不替代可操作的保存提示，仍可处理外部改写、编码限制或只读保护。

Windows x64 Release **75 项回归通过**。扩展的命令行合并用例覆盖实际输出路径、日志复制、撤销后外部改写冲突和另存新文件。日志在 `.tmp/qa-native-parity/native-merge-save-log-tests.log`。便携版在 `.tmp/qa-native-parity/native-merge-save-log-windows-x64/`，无窗口版本检查通过，SHA-256 为 `B22C0E5A3B62252B43324D2BEEC8501CF6BCE60362165C58EDF2982E47A34108`。

精确对齐仍标为**缺少公开接口**：固定版本支持可见行坐标和滚动控制，未提供添加显示空行的公开接口。双栏和三栏均使用映射滚动与真实坐标绘制连接带，没有把空白写进文档。细节见[双栏验证记录](qa-native-prototype.md)。

双栏和三栏编辑器会在行号旁标出可见的新增、删除、修改与冲突；没有实际文本的一侧用边界标记。大文件模式仍保留行级色条，语法和词级装饰继续受性能设置限制。色条按当前差异版本、可见行和主题复用，文本变化后立即清除旧标记。GPUI 此处使用公开的边栏装饰接口。

双栏同步点会在两侧行号旁显示青色标记。交换左右时标记跟随文档；清除同步点时撤掉标记及其边栏。标记只用 GPUI 的公开装饰接口，不改变文本或保存状态。Windows x64 Release 通过 **78 项自动回归**，新增用例验证中文和 emoji 行的字节范围、左右交换以及清除行为。日志见 `.tmp/qa-native-parity/native-sync-mark-tests.log`。本轮未做真实窗口观感验收。

双栏主工具栏在复制差异段旁提供「删除当前段」，以差异列表选中项或当前光标所在差异段为目标。只有活动栏在该段有实际文本且可编辑时才启用；点击时再次复核活动栏、差异版本和输入法提交状态。删除可撤销，文件只在保存时写入；`Alt+Delete` 仍用于发起移入回收站的确认。

本轮 Windows x64 Release 回归 **65 项通过**，包括光标进入和离开差异段、空段、只读、过期版本、目标栏切换及撤销。日志在 `.tmp/qa-native-parity/native-toolbar-delete-tests.log`。便携程序在 `.tmp/qa-native-parity/native-toolbar-delete-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `97664C85C5BA44ED799F865188993E4112FC54EEBECE769857776F05FE6604A6`。

双栏和三栏切换编码时，若当前比较中有未保存编辑或输入法正在组字，原标签保留，另开新标签从磁盘读取；其他栏沿用原解码设置和栏名。新标签继承归档临时目录的引用和写入保护。文件读取失败时不创建新标签，原稿仍可编辑和保存。没有未保存修改时，只在原标签重新读取所选栏。

编辑增量因版本不匹配而被拒绝时，原生编辑器仍保留完整文本，并提供「恢复为 UTF-8 副本」。恢复走同一目标写入锁和原子替换，拒绝原文件和其他已打开文档。成功后将当前栏绑定到副本并恢复编辑和差异计算；失败时保留原编辑器文本，仍可重试。恢复保留可对应的混合换行，其余行沿用文档的默认换行。

「全部保存」逐栏保存。磁盘冲突、编码限制、只读或输入法尚未提交只影响对应栏；可独立保存的栏仍会写入。部分成功时列出写入数量和各栏的失败原因，并保留相应的恢复入口。保存后关闭继续以实际未保存状态为准，任何未写入的草稿都会留在标签中。

双栏与三栏的每个标题都有「文件」菜单，可保存、另存、重新载入或转换该栏的换行格式。操作绑定到菜单打开时的文档，换栏后拒绝旧菜单操作。受保护的输入不提供普通重新载入或解锁；只读文件可以另存为副本。

Windows x64 Release **72 项通过**。新增测试覆盖从另一栏活动时转换、保存、重新载入，以及替换文件后的过期操作拦截。日志在 `.tmp/qa-native-parity/native-pane-commands-tests.log`。便携程序在 `.tmp/qa-native-parity/native-pane-commands-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `91DC711D8D4C14C71A3D5D5F748CA07B82537D10BB1612A3B7EF07BE41682024`。

Windows x64 Release **71 项通过**。新增三栏用例确认磁盘冲突与只读同时存在时仍能保存结果栏，两个失败栏保持原始磁盘字节和未保存编辑，标签保持打开。测试日志在 `.tmp/qa-native-parity/native-save-all-tests.log`。便携程序在 `.tmp/qa-native-parity/native-save-all-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `467202FC78970999BF6A3EBE930B000EE3C1C57DA0551B9A9C79911A5571B195`。

Windows x64 Release 原生 **70 项**、共享服务全功能 **44 项**通过，包含编辑增量版本冲突、恢复目标拦截、混合换行、Unicode 和恢复后继续编辑。日志在 `.tmp/qa-native-parity/native-recovery-copy-tests.log` 与 `.tmp/qa-native-parity/native-recovery-service-tests.log`。便携程序在 `.tmp/qa-native-parity/native-recovery-copy-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `B240032BB8C3060B55A3D8FC3233D63D9D66F717B026BA25ECB87B8469F61C1D`。

Windows x64 Release **67 项通过**，新增覆盖 GB2312 三栏解码顺序、原标签撤销及双栏失败后重试；样本文件原始字节未改变。测试日志在 `.tmp/qa-native-parity/native-decoder-tabs-tests.log`，便携程序在 `.tmp/qa-native-parity/native-decoder-tabs-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`。无窗口 `--version` 通过，SHA-256 为 `AD3B7BE1A95F74291189FA3D5B9FDF4FA0701567E5575E4667A0A4302960D966`。

磁盘文件比较在有未保存编辑时更换输入，会另开标签并保留原稿。如果保留栏包含版本库的虚拟文档，无法从磁盘重建，则仍在原标签换栏，需要丢弃该栏编辑时会明确确认。没有修改时，只替换选定栏，更新标签标题、可导出的输入与最近记录。选择同一路径或点击「更多 → 重新比较」会用当前编辑内容重算，不重新读取磁盘。

Windows x64 Release **68 项通过**，新增覆盖同路径重算、更换输入保留草稿，以及干净标签换栏后保持另一栏文档和同步更新比较记录。日志在 `.tmp/qa-native-parity/native-text-inputs-tests.log`；便携程序在 `.tmp/qa-native-parity/native-text-inputs-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，无窗口 `--version` 通过，SHA-256 为 `4B38F3A285CEEEE1AC5665A75BF1D8E974913C83E53BEF5DA4A3D3C4DFF66F19`。

双栏与三方合并的快捷箭头按差异段在视口中的可见部分定位，长段的起点滚出屏幕后仍可操作。相邻箭头在可用空间内依次排开；视口之外的零长度锚点不会被绘制成贴边差异。点击时复核两侧滚动位置，再走原有的版本和只读检查。Windows Release **64 项回归通过**，包括长差异段滚动、旧滚动坐标失效和密集箭头排列。日志在 `.tmp/qa-native-parity/native-gutter-tests.log`，本次便携产物在 `.tmp/qa-native-parity/native-gutter-windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe`，SHA-256 为 `5A0B7CE77B2322BD0AFFE5443AB67E39B5999731BA5C01E99B6EA638F7FEF599`。以下安装包记录对应上一轮的启动通道构建。

全窗查找使用整份文档，沿用 Tauri Worker 的字面规则并跳过空匹配。单栏字面查找按 CodeMirror 的方式拆解全角字符、连字及重音字母（NFKD），再按设置处理大小写。匹配过程中保留原文的 UTF-8 字节范围，不创建整份规范化副本。ASCII 文档走字面量快速路径；混合文档跳过不可能成为起点的 ASCII 字节。单栏字面和正则都按原文的字素边界判断全词匹配。

正则搜索用 Corvus 直接读取 UTF-8；单栏遵循 CodeMirror 的行锚点和跨行规则。搜索后台检查取消、限时和文档版本；正则单次匹配尝试限时 250 ms，同时限制回溯内存。全窗结果和单栏预览各保留前 5000 条。单栏 `F3` / `Shift+F3` 从实际选区查找，首尾可回绕，命中超过预览上限也能替换当前项。普通高亮仅绘制可见范围内最多 1024 个，另保留当前命中。跨行正则最多记住 512 个从同版本顺序扫描得到的匹配位置，供反向和视口扫描复用。

单栏「选中全部」复用同版本的搜索结果，支持字面量和正则。编辑器的 `Ctrl+D` 从光标所在单词或当前选区开始，按次加入下一处；`Ctrl+Shift+L` 查找与选区字节相同的文本，保留主选区。快捷键查询在后台运行，编辑、切换焦点或改变选区时丢弃旧结果。一次输入由 GPUI 生成一组增量，可一次撤销或重做，并沿用共享服务的安全保存规则。多选上限为 1000 个匹配，超限的「选中全部」不改选区。GPUI 会合并相接的选区；「全部替换」仍逐个匹配。当前 Tauri 的 CodeMirror 配置只保留主选区，尽管查找栏已经提供「选中全部」。

「替换当前」先定位尚未选中的匹配；已经选中时才编辑。单次和全部替换只允许覆盖完整原字符的命中。例如，搜索 `fi` 可以定位 `ﬃ`，替换会跳过它。全部替换独立计算整栏，失败或超时不应用部分结果。批量替换为一次原生撤销，混合换行文档会保留匹配之间的分隔符。补丁正反向生成共享同一 Rust 实现；长补丁只截断预览，复制和保存使用完整内容。补丁写入与文档写入使用同一目标锁，不能覆盖已打开的文档。

偏好与最近记录使用独立的原生配置。后台保存按序发布，最近记录保存比较类型、自动识别选择、输入路径和栏名。切换目录标签时沿用当前扫描，规则更新的行为见[当前目录应用新规则](#当前目录应用新规则)。词级差异只处理双栏可见替换行，限制行数、字节数和匹配工作量。任一侧达到 4 MiB 或 10 万行后自动停用词级标记，比较、编辑、搜索和概览继续工作。概览每栏最多绘制 160 个区间，旧版本差异不能用于跳转。

语法着色逐栏按文件名识别；无后缀的脚本可按首行识别。各栏后台最多执行一次解析，并保留一个最新请求。解析逐行读取编辑器的 Rope 快照，复用未改动的行块；跨行语法状态恢复一致后，复用其余未改动的尾部。界面只查询可见字节区间并应用当前明暗主题。超长行限制解析和绘制；栏达到 4 MiB 或 10 万行、解码有损、或在偏好中关闭时停用该栏着色。Syntect 使用带 PowerShell 规则的 Oniguruma 语法包，通过 GPUI 的公开编辑器接口接入，不改变光标、撤销和文档内容。

目录键盘操作限定在列表获得焦点时。`↑` / `↓` 与 `Home` / `End` 移动行，`←` / `→` 选择侧列；`Enter` 展开、比较或继续分页，`Space` 标记。`Delete` 只预览所选侧，缺失侧不会回退到其他文件。双侧目录用 `Alt+←` / `Alt+→` 预览复制，按 `Esc` 取消。虚拟列表只绘制视口，键盘移动复用已加载的分页；共享服务在返回目录页时不复制子节点 ID。

十六进制只读显示磁盘字节。已打开的文本编辑器在格式切换时留在标签内，切回不重新读盘；关闭标签仍会检查其未保存编辑。首次把二进制强制按文本打开时自动解码，之后可以逐侧选择编码；有损解码时继续拦截原文件覆盖。读取失败保留原视图。来自归档或不完整目录扫描的文件沿用只读保护，归档临时文件随最后一个引用它的标签释放。

图片更换在后台只解码新图。差异计算直接读取保留侧的 BGRA 像素，沿用共享算法的 RGB 容差和差异颜色。成功后同时发布新画面、差异结果、标题和保存路径；最近记录仅在普通磁盘图片的路径改变后更新。尺寸不同时仍可并排查看，停用差异图。刷新会重读两份原路径，失败保留当前画面与差异图。来自归档的图片标签继续持有解包目录，不将临时路径记入最近比较或导出。

语言偏好即时刷新界面并写入原生配置；文件名、用户提供的栏名和外部命令输出原样显示。Windows 第二次启动在初始化 GPUI 之前完成请求转交，相对输入和输出路径按启动者的工作目录解析。命名管道限制本地连接和登录身份，校验双方完整性级别及应用容器身份，限制报文大小并在入队后确认。窗口激活遵循 [Windows 前台窗口规则](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-allowsetforegroundwindow)。

Linux/macOS 以当前用户的私有目录、文件锁和 Unix 域套接字接入同一工作区。主进程持锁时才可替换异常退出遗留的套接字；两端核对用户身份，拒绝非套接字文件和不安全的运行目录。与 Windows 共用 256 KiB 报文限制、绝对路径校验、16 条启动队列和入队确认。客户端收到明确拒绝或超时即退出，避免同一请求重复打开。Linux x64 和 macOS ARM64 上的启动通道及其测试代码通过交叉编译检查，日志在 `.tmp/qa-native-parity/rust-std-check/`；完整应用的离线检查止于缺少 `accesskit_atspi_common` 和 `accesskit_macos` 两项平台依赖。目前没有运行两平台的套接字回归或桌面程序。Windows 的真实第二进程、并发启动和保留未保存标签均通过。

已通过 Windows 上的 **143 项 Rust 工作区回归**（含 Tauri 后端）、**62 项原生 Release 回归**、**11 项前端测试**及 TypeScript/Vite 构建。启动回归补测了独占文件锁释放、请求队列已满时拒绝，以及无效路径不会占用队列。图片回归验证了换图时未更换的一侧即使移走磁盘文件也可继续比较、刷新失败保留上次差异图、尺寸变化、标签切换、最近记录、`.meldcmp` 路径和归档临时目录的回收。共享服务测试确认 BGRA 缓存与 RGBA 解码结果产生相同的差异图。

既有搜索回归包括 Rust 与 CodeMirror 的 18 组字面查找样本，核对原文的字节区间和能否替换，并检查字素边界的整词正则。原生回归验证了光标定位、跳过局部匹配、单次和全部替换、保存和撤销；对照了混合 LF/CRLF/CR、UTF-8 BOM 和无末尾换行的磁盘原始字节。

版本库用例覆盖本地更新和推送、Git 推送拒绝后恢复、提交草稿保留、复制长输出、读取带中文和空格的重命名，以及链接工作树消失后拒绝操作父仓库并在恢复后刷新。Git 对端使用临时裸仓库，通过本地 `git-remote-ext` 启动原生 Git 服务；没有连接网络远端。[Git 传输机制](https://git-scm.com/docs/git-remote-ext) 其他回归包括首页与 `.meldcmp`、同步滚动、编辑及安全保存、目录和归档、Windows 子进程转交和 Git 冲突合并。测试只写入临时样本，未操作 Windows 桌面或启动 Windows Sandbox。原生系统对话框、实窗、跨平台运行、整机性能 A/B 和正常安装模式的系统集成仍为**未测**。

用固定的 10 MiB 单栏文本做后台 Release 测量，每项 20 个重复样本，首次单列。跨行正则在末尾反向定位首次 **9.91 ms**，复用后中位数 / P95 为 **0.0186 / 0.0188 ms**；补算末尾 32 行的高亮首次 **10.49 ms**，复用后为 **0.0187 / 0.0204 ms**。密集字面量反向定位中位数 / P95 为 **0.406 / 0.411 ms**。首次扫描建立可复用的位置；样本只计已加载快照的后台操作，不含打开、输入防抖、滚动帧处理或绘制。

单栏字面搜索另做了同机 Release 后台对照，按旧、新、新、旧顺序跑四组，每版每场景共 40 个重复样本。下表为中位数 / P95，单位 ms；只计已加载快照上的后台工作。

| 场景 | 改动前 | 改动后 |
| --- | ---: | ---: |
| 10 MiB ASCII，查找文件末尾 | 0.240 / 0.371 | 0.380 / 0.537 |
| 10 MiB ASCII，密集命中反向定位 | 0.322 / 0.340 | 0.346 / 0.391 |
| 9.69 MiB 混合文本，文件末尾唯一全角及重音命中 | 旧版无法匹配 | 30.719 / 31.722 |

ASCII 全栏扫描增加一次 ASCII 检查，样本 P95 增加约 0.17 ms。混合文本包括中文、组合重音和 emoji。两版程序的哈希、原始采样和汇总在 `.tmp/qa-native-parity/editor-search-ab.json`；这里的对照是搜索实现改动前后，未测桌面 A/B。

Windows 独立打包用本机 NSIS 3.13 编译，不进入 Tauri 或原生默认发布流程。正常模式为当前用户安装，使用独立目录和卸载登记。原生 Release 包含应用图标、PE 版本资源和无窗口 `--version`。通过 7-Zip 提取正常模式安装包，内嵌 x64 程序与便携版 SHA-256 一致。

早期的临时目录模式连续两轮通过七项文件检查，覆盖无归属文件保护、旧版安装、升级回滚、暂存目录保护、拒绝降级、无窗启动与卸载。旧版本安装包使用上一份真实的原生可执行文件，包版本标记为 `0.0.0`。路径包含中文和空格，卸载后检查了用户样本和设置样本的原始字节。当前登记与快捷方式的测试见上文，复跑命令见原生 README。[安装登记与快捷方式](#安装登记与快捷方式) · [原生 Windows 安装测试](../apps/native-prototype/README.md#windows-便携运行与安装测试)

复跑（从仓库根目录；工具链说明见[原生 README](../apps/native-prototype/README.md)）：

```powershell
cargo test --locked --offline --workspace
cargo test --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml
cargo build --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml
npm --prefix apps/desktop test
npm --prefix apps/desktop run build
node scripts/qa/text-fixtures.mjs .tmp/qa-native-parity/regex-fixtures
cargo run --locked --offline --release -p ccmp-service --example search_perf -- .tmp/qa-native-parity/regex-fixtures
```

以下是早期启动通道的打包记录，产物在 `.tmp/qa-native-parity/native-launch-ipc-windows-x64/`。原生运行依赖树没有 Tauri、WebView2 或 GPUI Fast。

| 文件 | 大小 | SHA-256 |
| --- | ---: | --- |
| `CodeComparison-Native-0.1.0-x64-portable.exe` | 31,876,096 字节（30.40 MiB） | `75629AC7C12DF35171A6BDF3A37497B4C858B87EE16DA62B3773902EBD3FA768` |
| `CodeComparison-Native-0.1.0-x64-setup.exe` | 8,482,327 字节（8.09 MiB） | `B0BEF9B795D1D60F3E4BC7DFF8780295985B1C82FFA4B0F4D03095E163A91BEB` |

同目录 `verified.json` 记录载荷、版本和哈希。原生构建及回归日志在 `.tmp/qa-native-parity/native-launch-ipc-release.log` 和 `.tmp/qa-native-parity/native-launch-ipc-tests.log`。此载荷又通过一轮临时安装的七项检查，见 `.tmp/qa-native-parity/native-install-5b6ce76b42ec40c5b7cdc09db4793d84/result.json`。此前后台搜索和导航的原始样本仍在 `native-navigation-perf.json`。已有 Tauri Release 的 SHA-256 与之前一致。
