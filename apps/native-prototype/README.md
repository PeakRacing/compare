# CodeComparison 原生工作区

这是独立的 Windows x64 原生原型，包含文本、三方合并、十六进制、目录与归档、图片和版本库工作区。它使用 GPUI Kit 0.9.1 和默认后端 gpui-pre 0.3.12。文件读写和比较服务与 Tauri 共用；原型不加入默认打包或发布流程。当前覆盖范围见[原生功能对照](../../docs/native-parity.md)，早期双栏测量保留在 [Windows 双栏验证记录](../../docs/qa-native-prototype.md)。

## 构建与回归

在仓库根目录运行。已用 Rust 1.99.1 MSVC 验证。Release 需要 MSVC C++ 构建工具及带 `fxc.exe` 和 `rc.exe` 的 Windows SDK。GPUI Kit 和 Windows 后端的两个[发布源码包](vendor/README.md)已放入原型，其余依赖由 `Cargo.lock` 固定，第一次获取时仍需访问 Cargo 依赖源。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml
cargo tree --locked --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc -e normal
cargo test --locked --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc
cargo test --locked --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc --example aligned_host
cargo build --locked --release --manifest-path apps/native-prototype/Cargo.toml --target x86_64-pc-windows-msvc
```

若 PowerShell 没有找到 Cargo，默认安装下可用 `& (Join-Path $env:USERPROFILE '.cargo\bin\rustup.exe') run stable cargo` 替代。在依赖缓存齐全后，可加 `--offline`。依赖树应包含 `gpui-kit 0.9.1` 和 `gpui-pre 0.3.12`，没有 Tauri、WebView2 和 GPUI Fast。

界面测试通过固定版 GPUI 的无窗平台运行。覆盖编辑、搜索多选、撤销、保存、标签、目录复制、二进制识别、图片、三方合并、Git 冲突、偏好恢复、语言切换和差异概览跳转。另以真实 Windows 子进程验证二次启动参数。写入只发生在临时样本中。系统文件选择器、输入法窗口、缩放、前台聚焦和实窗显示需要单独验收。

提交到 `master`、`main` 或发起拉取请求时，CI 配置了独立的 Windows x64 原生回归作业。它从此工作区运行主程序测试、`aligned_host` 对齐测试，并调用本机 Mercurial 验证移动文件后的双栏内容。[CI 配置](../../.github/workflows/ci.yml)

在 Windows 上补跑四项需要系统工具的功能测试时，将 `hg.exe`、`svn.exe` 和 `svnadmin.exe` 所在目录加入当前终端的 PATH。下面的命令使用临时仓库和文件，覆盖 Mercurial 移动、Subversion 冲突与替换，以及文本和目录工作区的回收站操作。

```powershell
cargo test --locked --release --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview -- --ignored --test-threads=1 confirmed_text_trash folder_keyboard_copy_and_recycle mercurial_moved subversion_conflict
```

```powershell
cargo test --locked --offline --workspace
node scripts/qa/text-fixtures.mjs .tmp/native-fixtures
cargo run --locked --offline --release -p ccmp-service --example pair_perf -- .tmp/native-fixtures .tmp/native-backend-perf.json
```

### Windows 后台工作区回归

从 x64 Visual Studio Developer PowerShell 构建带 `windows-qa` 功能的独立测试程序。测试脚本在 Windows 的非输入桌面运行完整工作区，报告当前差异版本对应的布局、主进程工作集和进程树 Private Bytes。脚本为各用例创建临时设置和独立的单实例通道，并通过 Job Object 回收测试进程。

```powershell
cargo rustc --locked --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview --features windows-qa --target-dir .tmp/native-background-build -- -C codegen-units=16 -C llvm-args=-import-instr-limit=0
node scripts/qa/text-fixtures.mjs .tmp/native-background-fixtures
python scripts/qa/native-background.py --executable .tmp/native-background-build/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe --fixtures .tmp/native-background-fixtures --output .tmp/native-background-run
```

输出目录需为新目录，报告写入 `native-background.json`。测试会检查 10 万行双栏、第二进程转交和启动后打开 10 MiB 文件。分组用例需要 PATH 上的 Git，在同一窗口打开 `.meldcmp` 三侧目录、二进制、ZIP、图片、Git、三方合并及双栏文本，并检查最近记录、UTF-8 BOM 和 CRLF 合并输出、输入字节及窗口正常退出。系统文件选择器、输入法和真实桌面视觉仍按实窗项目验收。

键盘焦点、安全保存和窗口 DPI 回归复用上述测试程序。用安装了 `comtypes` 的 Windows Python 运行。焦点回归检查弹窗导航和恢复。保存回归核对 BOM、混合换行、冲突时的草稿、跨标签防覆盖和 GB2312 另存 UTF-8。DPI 回归在 100% 缩放的 Windows 主机上向测试窗口发送 144 DPI 消息，检查差异抽屉、箭头命中和草稿保留。

```powershell
python scripts/qa/native-focus.py --executable .tmp/native-background-build/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe --output .tmp/native-focus-run
python scripts/qa/native-home.py --executable .tmp/native-background-build/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe --output .tmp/native-home-run
python scripts/qa/native-save.py --executable .tmp/native-background-build/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe --output .tmp/native-save-run
python scripts/qa/native-dpi.py --executable .tmp/native-background-build/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe --output .tmp/native-dpi-run
```

在实际 150% 显示器上验收时，为上面的 DPI 命令添加 `--system-dpi 144` 并指定新的输出目录。实际 100% 使用 `--system-dpi 96`。该模式读取测试窗口和所在显示器的缩放值，在系统配置匹配时验证编辑区、差异箭头和保存结果。默认模式继续在 100% 环境下验证窗口收到 DPI 变更消息后的行为。

程序路径为 `apps/native-prototype/target/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe`。无参数打开首页；两个路径自动识别，三个文件按本地、结果、远端顺序合并；单个版本库路径进入版本库视图。支持 `--diff` 分组、`-L` 栏名和 `.meldcmp`。例如：

```powershell
& 'apps/native-prototype/target/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe' 'left.txt' 'right.txt'
& 'apps/native-prototype/target/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe' --auto-merge 'local.txt' 'result.txt' 'remote.txt' --output 'merged.txt'
```

同一 Windows 登录会话和权限级别内，再次启动会在已有窗口打开请求。相对路径仍按第二次启动时的工作目录解析。

Linux 和 macOS 的再次启动也通过本地套接字转交给同一用户的主进程。两端校验对方的用户身份；主进程用[文件锁](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock)避免同时启动两个窗口，异常退出后可接管遗留的套接字。Linux x64 和 macOS ARM64 的启动通道及测试代码已交叉检查；两平台的原生运行和窗口激活尚未验收。

可在相应系统上执行 `cargo test --locked --release --manifest-path apps/native-prototype/Cargo.toml instance::tests`，在不启动桌面的情况下验证并发启动、遗留套接字恢复和真实子进程转交。

## Windows 便携运行与安装测试

无窗口比较与三方合并沿用独立的 `ccmp.exe`。在仓库根目录运行 `cargo build --locked --release -p ccmp-headless`，生成 `target/release/ccmp.exe`。例如，`ccmp merge base.txt local.txt remote.txt -o merged.txt --json` 将合并文本写入指定文件，并在标准输出返回 JSON。存在未解决冲突时，文件含冲突标记，退出码为 1。

直接复制 Release 的 `ccmp-native-preview.exe` 即可便携运行，包含 Windows 图标和版本资源。体积以该 exe 的实际字节数为准。`--version` 在初始化单实例或界面前打印版本，供命令行检查。

从仓库根目录运行以下命令可生成带版本号的单文件便携 EXE。脚本核对副本的 SHA-256，同一构建可以重复执行。如果输出位置已有不同内容的同名程序，脚本会保留该文件并报告冲突。

```powershell
$portable = & ./apps/native-prototype/packaging/windows/portable.ps1 -Executable ./apps/native-prototype/target/x86_64-pc-windows-msvc/release/ccmp-native-preview.exe
$portable | Select-Object FullName, Length
```

需要验证安装流程时，可使用 PowerShell 7 和 NSIS 3 从仓库根目录打包。脚本可使用 PATH 上的 `makensis.exe` 或 Tauri 的本地缓存，也可用 `-MakeNsis` 显式指定编译器。安装包目录需为空，可用 `-OutputDirectory` 指定。

```powershell
cargo build --locked --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml
& apps/native-prototype/packaging/windows/pack.ps1
```

预览安装包使用独立的当前用户安装项，默认目录为 `%LOCALAPPDATA%\Programs\CodeComparison Native Preview`。程序文件先写入同一目标下的暂存目录；如果已有文件在用，安装程序会短时重试，仍无法更改时保留旧文件。卸载只移除本包的程序文件、登记和快捷方式，设置仍位于 `%APPDATA%\CodeComparison\Native`。原生打包不加入默认发布流程。

可用前后两份原生 x64 便携构建复跑安装验收。`-WithRegistration` 使用独立的当前用户注册表键，并将程序和开始菜单快捷方式写到工作区临时目录。省略该参数可单独测试文件操作。两种模式都通过无窗 `--version` 确认安装后的程序可运行。以下命令使用本轮验证过的 EXE，也可将路径换成其他两份构建。[NSIS 命令行参数](https://nsis.sourceforge.io/Docs/Chapter3.html)

```powershell
$previous = '.tmp/qa-native-parity/f-auto-image-composer/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe'
$candidate = '.tmp/qa-native-parity/f-ime-cancel-selection/windows-x64/CodeComparison-Native-0.1.0-x64-portable.exe'
& scripts/qa/native-install.ps1 -PreviousExecutable $previous -Executable $candidate -WithRegistration
```

## 工作区

- 顶栏的「比较 → 版本库」选定目录后直接打开状态列表。版本库工作区的「打开版本库…」可以另开仓库。取消选择时保留当前标签和已选输入。
- 在目录工作区点「选择目录…」可进入同一套三槽位首页，从任意位置选择或拖入目录和归档。原标签保留选中项、标记和滚动位置。
- 在「偏好」修改目录比较规则时，当前目录标签会自动重扫。首次打开或重扫期间再次修改会取消当前扫描，并在读盘任务返回后按最后一组规则继续。其他标签在下次刷新时使用新规则，切回时可以继续查看已有结果。ISO 时间和权限列只改变显示。
- 打开大目录时可先查看最多 256 个根条目及各侧类型。扫描完成后，列表显示差异状态，并对可写会话开放复制和删除。目录树用缩进引导线显示层级。名称和状态符号共同区分新增、差异、缺失、类型冲突和错误。同名文件与目录分列显示实际类型，三栏窄窗把状态文字放在名称下方。
- 复制或删除时先核对确认框中的路径。确认前若有涉及的文件内容变化，操作会停止，刷新后可以重新预览。复制目录会合入源文件，目标独有的文件保留；删除目录会检查包括筛选隐藏项在内的整个目录。
- 首页固定显示左、中、右三个选择框，可从任意一格开始选择或拖入。首项决定接收文件或目录与归档。类型不符、文件不存在或重复时在原处提示，已选项可以继续用。两项按位置从左到右自动比较。三份文本按本地、结果、远端打开，三份目录或归档按位置比较。图片与十六进制支持两栏。
- 顶栏提供比较、最近、导出、主题、偏好和帮助。主题按钮在跟随系统、浅色和深色之间切换。标签栏「＋」打开空白比较；标签多时可用滚轮横向浏览，快捷键切换会自动显示活动标签。青色圆点表示有未保存的修改。
- 首页打开的两项文本或目录比较可以用顶栏的「添加输入」回到这组选择，在空位补齐第三项。原双栏标签、草稿和撤销历史可继续使用。目录扫描时继续显示选择框和根目录预览，可直接补第三项。
- 单独打开 `.meldcmp` 会恢复保存的比较。在比较工作区拖入一个普通文件会新建同文件双栏，拖入单个目录会尝试打开其版本库。
- 顶部「保存比较」写出 Meld 兼容的 `.meldcmp`。导出会拒绝覆盖本次比较输入或已打开的文档。
- 在目录、图片或版本库中用「返回文件」或 `Alt+Shift+Home` 回到最近使用的文件比较，原标签与草稿都会保留；没有其他文件比较时回到首页。
- 每栏标题下可直接点击当前编码或换行格式。编码菜单从磁盘按所选编码重新载入，默认自动检测，支持 UTF-8、UTF-16/32、GB2312、GBK、GB18030、Big5、Shift_JIS 和 Windows-1252。有未保存修改时，新解码结果在另一个标签打开并保留原草稿。选 GB2312 时，超出字符集的编辑可另存为 UTF-8。换行菜单将该栏转换为 LF、CRLF 或 CR，保存后才写盘。「规则」默认忽略这三种换行风格的差异，可切换严格比较。
- 自动模式换入二进制会另开十六进制标签，两侧都是图片路径时另开图片标签。原标签与编辑内容保留。显式选「文本」会继续按文本读取；从最近记录重开也会恢复这个选择。
- 双栏文本和十六进制视图可从顶栏「比较」用同一对磁盘文件另开另一种格式。原标签保留草稿、光标、撤销和十六进制快照。另开文本时沿用该十六进制标签携带的分栏编码。标签栏的格式按钮用于原位切换。
- 工具栏「全部保存」与 `Ctrl+S` 保存当前比较的所有改动；各栏的「文件」菜单可单独保存。`Ctrl+F` 查找活动栏，`Ctrl+H` 打开替换，`Ctrl+Shift+F` 搜索所有栏。`F3` / `Shift+F3` 或 `Ctrl+G` / `Ctrl+Shift+G` 前后查找。`Ctrl+Alt+G` 转到行。`Ctrl+N` 打开首页，`Ctrl+W` 关闭标签，`Ctrl+Tab` 切换标签。
- 宽度足够时，每栏标题可直接「另存为」；窄窗可在该栏的文件菜单中使用。文件菜单也能复制该栏路径、打开原文件或所在目录，以及发起回收站确认。发生编辑、另存为或磁盘内容变化后，旧确认不会继续删除。
- 文本工具栏依次提供保存、查找、差异导航和差异段操作；紧凑按钮都带有工具提示。「差异列表」从左侧打开，窄窗下点击一项即收起抽屉并将焦点放回编辑器。
- 「更多操作」打开文件操作菜单，包含转到行、复制路径、重载和切换十六进制。双栏的「差异段操作」可对上一段、当前段或下一段执行定向复制或删除。打开这些菜单时，编辑区位置保持不变。
- 查找、替换及「转到行」在编辑区右上角浮动显示。单栏查找可在继续编辑时保留；全栏查找和「转到行」在点击外部时收起。可用 `Esc` 关闭工具并回到当前栏。长行中的匹配会随定位横向滚入可见范围。
- 双栏和三栏的「重新比较」或 `F5` 用当前编辑内容重算差异。需要读取磁盘上的新内容时，用各栏菜单的「从磁盘重新载入」。
- 「转到行」接受 `42:5`（第 42 行的第 5 个 UTF-16 单元之后，`:5` 定位当前行）、`+5` / `-5`（相对当前行）、`50%`（文件中部）。超出的行和列停在文件或行的边界；无效格式会提示修改。
- 在支持语法的编辑器内，`Ctrl+I` 逐层扩大到外部结构，`Alt+←/→` 跳过语法结构，加 `Shift` 从各自的锚点扩选。例如，先用 `Ctrl+Shift+L` 选中相同的词，再用 `Ctrl+I` 可同时选择各词所在的结构。离开编辑器后 `Alt+←/→` 仍用于整份复制。纯文本及大文件模式仍可用 `Ctrl+I` 转到行。语法覆盖及验收边界见[原生功能对照](../../docs/native-parity.md)；[语法组件许可证](vendor/NOTICE-syntax.txt)也可在 `F1` 帮助中复制。
- 在 HTML 中，同一组按键支持脚本、样式、JSON、内联 `style` 和常见事件属性；例如在 `onclick="save(item)"` 的 `item` 上按 `Ctrl+I`，可以逐步扩到函数调用、属性值和 HTML 标签。关闭语法着色仍可使用。
- 在 Markdown 中，`Ctrl+I` 可逐级选择强调、链接、行内代码和所在段落，方向键可按结构移动或扩选。围栏里的代码按原文选择，可继续扩大至完整围栏。
- 在 Vue 单文件组件中，`Ctrl+I` 可逐级选择 `@click`、`:title`、`v-if` 等指令值中的表达式，也可从 `{{ … }}` 中的标识符扩大至调用、整处插值和外层模板。
- 在常规大小的 Markdown 文件中，`Enter` 续写列表、任务框和引用，`Backspace` 可退回一层标记。编号列表只顺延后续连续的编号；一次撤销或重做会同时处理新增行和编号。用 `Shift+Enter` 可直接换行。超长行、分析超时和多光标沿用普通编辑。
- `Ctrl+Alt+\` 按语法调整选中的行。通过匹配命令选中多处时，只调整各选区覆盖的行，共同行只处理一次。`Ctrl+[` / `Ctrl+]` 手动减少／增加一级，也适用于普通文本和大文件。一级是两个空格；Tab 宽度用于计算已有制表符的位置。选区若止于下一行行首，该行不参与缩进。整次调整可一次撤销。macOS 键位见 `F1`。
- `Enter` 和 `Shift+Enter` 在常见代码的括号对内换行时可展开括号，即使两者之间有空格；在函数参数中拆行时可按参数缩进。块开头以两个空格为一级，Tab 宽度用于计算已有制表符所在的列。`Ctrl+Enter` 在当前行下插入空行，使用行尾缩进规则。大文件或分析超时沿用原有缩进，多光标可各自换行并一次撤销。
- `Ctrl+Backspace` / `Ctrl+Delete`（macOS 为 `Option+Backspace` / `Option+Delete`）在当前栏删除一组字词、标点或空白。在行边界仅合并两行；撤销恢复换行和原选区。行首的普通退格按两个空格退一级。
- `Ctrl+←/→`（macOS 为 `Option+←/→`）按字词或标点组移动；加 `Shift` 可扩选。整栏复制快捷键在搜索、跳转、过滤和预览输入区域内不会作用于比较文件。
- `Home` 在缩进末尾和行首之间切换，自动折行时先到当前显示行的开头；`Shift+Home` 保留选区起点。已有选区时，普通 `↑`／`↓` 第一次只将光标移到选区的对应一端。
- 在编辑器里，`Page Up` / `Page Down` 按屏移动，已有选区时先收起到对应一端；加 `Shift` 则保留主选区锚点并扩选，按实际折行滚动。搜索输入框和列表有自己的键位。
- 文本栏聚焦时，`Shift+F10` 在光标附近打开编辑菜单，可剪切、复制、粘贴或全选。`Esc` 返回原栏；只读栏仍可复制和全选。
- 打开查找栏的「.*」后可使用 ECMAScript 正则。例如 `(?<=id=)\d+` 查找 `id=` 后的数字，`(\w+)-\1` 查找 `abc-abc` 这样的重复词。替换可用 `$1` 引用捕获、`$&` 引用整个匹配、`$$` 写入字面量美元符号。
- 单栏和全栏查找都能跳到第 5000 个以后。全栏查找按栏顺序前后跳转，越过最后一栏后回到第一栏；查找栏显示 `5000+` 时，滚动到后面的匹配仍会高亮。替换在单栏查找中进行。
- 单栏的字面查找可以匹配全角字母、连字以及不同写法的重音字母。例如，查找 `ffi` 也能定位 `ﬃ`。「替换当前」先定位待确认的命中；「替换当前」和「全部替换」都会跳过只覆盖原字符一部分的命中。
- 单栏查找的「选中全部」会把命中变成编辑器选区。直接在编辑器中按 `Ctrl+D` 加入下一处，按 `Ctrl+Shift+L` 选中当前选中文本的所有相同内容，按 `Esc` 回到主选区。编辑多个选区可一次撤销。多选最多 1000 个匹配；相接的匹配共用一个选区，如需逐项替换请用「全部替换」。
- 光标在编辑器时，`Alt+L` 选中各个已知选区覆盖的整行，并合并相邻行。`Alt+Shift+↑/↓` 向上或向下复制所有已知选区覆盖的行，`Ctrl+Shift+K` 删除这些行。相邻行一起处理，隔开的行各处理一次。一次操作可以一次撤销；只读栏仍可选中整行。macOS 对应按键见 `F1` 帮助。
- `Alt+↑/↓` 在可编辑栏内移动各组选中的行；在编辑器外、只读栏或到达文件边界时跳转差异。工具栏的「上一处／下一处」仍可用于跳转。`Ctrl+/` 按文件语言切换注释，`Alt+A` 或 `Alt+Shift+A` 切换块注释，`Ctrl+Shift+\` 对每个已知光标跳到匹配括号；找不到配对的选区保持原位。注释和括号操作不要求开启语法着色。
- macOS 上 `Ctrl+A` / `Ctrl+E` 移到逻辑行首／行末。`Ctrl+Shift+A` 切换块注释，在只读或无块注释规则的栏中扩选到逻辑行首。`Ctrl+B/F/P/N` 移动光标，加 Shift 扩选。`Ctrl+D/H` 向前／向后删除，`Ctrl+Alt+H` 向后删词，`Ctrl+V` 向下翻页。`⌘+Home/End` 转到文档首尾，加 Shift 扩选。
- macOS 上 `Ctrl+K` 删除到行末，`Ctrl+O` 在光标处分行并将光标留在上方，`Ctrl+T` 交换光标两侧的字符。Linux 上可用 `Ctrl+Shift+Z` 重做，`Ctrl+Alt+↑/↓` 向上／向下添加光标。
- `Ctrl+U` / `Alt+U` 先撤销或重做当前栏的主选区和光标变化。用完这一版文本的选区历史后，继续撤销或重做文字。`Ctrl+M` 切换当前栏的 Tab 焦点导航，再按一次恢复缩进。按 `Esc` 后，可在两秒内用 `Tab` 或 `Shift+Tab` 临时离开编辑器。期间按其他编辑键会恢复缩进。macOS 键位见 `F1`。
- 整行底色跟随差异段与折行，连接带显示两侧位置，空缺的一侧保留边界标记。无框箭头位于差异段的可见范围内，空间足够时会排开相邻按钮；也可先跳到差异段，再使用工具栏。滚动、缩放或调整窗口后，旧位置的箭头失效；目标只读、文本未提交或差异版本失效时也会阻止复制。每栏底部显示当前行列、编码和换行格式。
- 文件被外部修改时，选择重载、另存为或取消；原编码无法保存新内容时，选择另存为 UTF-8。重载及关闭前处理未保存编辑。

- 三方合并支持单段采用本地或远端、自动合并、合入非冲突差异和按侧批量解决。批量合并沿用结果文件的编码、BOM 和换行设置。混合换行文件中仍对应的行保留原分隔符，撤销和重做会恢复相应的文本及换行。批量合并或保存结果后，编辑区下方自动展开当前标签的日志。最近 200 条带时间的记录可以复制、清空或收起。
- 「差异列表」按段跳转。列表内 `↑` / `↓` 移动，`Home` / `End` 到首尾，`Enter` 回到编辑器并在窄窗收起抽屉。「更多」可交换左右、改变换行符和操作附近差异段。
- 比较工具栏的「显示」可切换折行、行号、当前行高亮、空白字符和精确行对齐预览，并调整字号。「规则」可切换是否忽略换行符类型；双栏还可忽略空行、设置文本过滤和同步点、查看及导出正向或反向补丁。显示和默认比较规则与「偏好」同步，同步点只作用于当前比较。
- 比较工作区收到从系统拖入的文件或目录时显示松手提示。松开后在新标签打开比较，可以返回原标签继续编辑。
- 「偏好」可切换简体中文、English 或跟随系统，也可调整主题、语法着色、行号、折行、空白字符、当前行、字号、制表宽度、行内差异和概览。偏好、最近记录、比较与目录默认值及窗口位置保存在 Windows 的 `%APPDATA%\CodeComparison\Native\settings.json`。点击「帮助」或按 `F1` 查看快捷键。
- 普通源文件自动识别语法，保存到新文件名后重新识别。点击编辑器旁的差异概览可跳到对应行。双栏只计算可见行的词级标记。单栏达到 4 MiB 或 10 万行时，自动关闭该栏语法着色并停用双栏词级标记，编辑和行差异仍可用。
- 目录可切换树形与平铺，每侧都显示实际类型、差异状态和元数据。点击侧列可选操作对象；列表内 `↑` / `↓` 移动行，`←` / `→` 选择侧列，`Enter` 展开、比较或加载下一页，`Space` 标记。`Delete` 和双侧目录的 `Alt+←` / `Alt+→` 先显示实际路径供确认。子比较用「返回目录」或 `Alt+Home` 回到来源列表，草稿仍在子标签。归档只读，子标签会保留临时目录。
- 批量打开目录比较时，某项打不开或点「取消打开」，会停止当前批次。已打开的标签可以继续使用，尚未打开的标记可回到目录后重试。
- 目录的排除规则用逗号分隔，例如 `build/, .git/, *.{log,tmp}`。目录名末尾加 `/` 可跳过同名目录和其中的文件。`src/**/cache/` 可跳过 `src` 下任意层级的 `cache`。`\,` 匹配文件名中的逗号。
- 双文件比较用顶部「查看十六进制」或「切换到文本」在当前标签切换。十六进制按磁盘原始字节显示，支持分页、差异跳转和定位到具体字节。窗口窄时分行显示同组字节，两侧十六进制和 ASCII 都保留。返回文本后，未保存编辑、光标、编码和撤销历史仍在。
- 图片支持适应窗口、同步或独立缩放、拖动和像素差异图。用「打开左图…」或「打开右图…」在当前标签更换一侧，另一侧保留已打开的画面；「刷新图片」从磁盘重新读取两侧。读取失败会保留当前对比。版本库沿用系统中的 VCS 工具。
- 版本库的更新和推送显示可选中的命令输出；长输出保留首尾预览，并可「复制全部」。提交期间仍可写下一条说明，当前提交完成只清理本次使用的草稿。原仓库不可用时，标签保留原路径，恢复后可刷新。

「同步滚动」同时适用于双栏和三栏。关闭折行时，横向滚动跟随到相同像素位置，各栏在自身边界停下；默认纵向按视口中心的实际行和折行位置映射。单独横向滚动时，其他栏保持当前行。

双栏和三栏默认对齐差异行。同一处变化的行数不等时，较短侧补上只用于显示的空白。可在「显示 → 对齐差异行」关闭；已保存的关闭设置继续生效。编辑、复制和撤销仍使用原编辑器。对齐使用当前版本的差异；重算、折行坐标尚不可用或编辑器中的副选区无法定位时，临时显示普通编辑视图，条件满足后会恢复对齐。
