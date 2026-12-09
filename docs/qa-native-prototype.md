# GPUI 原生双栏验证记录

这是早期双栏候选的历史记录。后续原生工作区的功能和测试见[当前功能对照](native-parity.md)。

后续通过固定版本的公开接口实现了独立显示层的双栏／三栏空白对齐。新配置默认开启，可从「显示 → 对齐差异行」关闭。无窗回归验证了编辑器输入、撤销和对齐坐标。Windows 实窗输入、对齐和性能的后续结果见[当前对照记录](native-parity.md)。

2026-11-11，Windows x64，工作树基于 `master@cd3d538`，包含原有候选版的未提交修改。原生 Release 构建及离线回归使用 Rust 1.99.1 MSVC 和 Windows SDK 10.0.26100.0。写盘用例只使用临时样本，未启动 Windows Sandbox。

**2026-11-11 首轮判定：已生成 Windows x64 原生 Release，未达到进入迁移阶段的门槛。** 当时共享文档服务已接入 Tauri，精确对齐尚未实现。本页下表保留该轮结果。后续版本已通过独立显示层实现对齐，最新验证范围见上方的当前功能对照。后续同机实窗 A/B、缩放和差异块操作结果见[当前验收记录](native-parity.md)。

| 项目 | 状态 | 证据 |
| --- | --- | --- |
| 根 Rust 工作区（含 Tauri 后端） | 通过 | 115 项。包含共享服务 17 项，以及 CLI、目录、归档和版本库等原有测试。 |
| 共享文档服务 | 通过 | 覆盖 UTF-8/UTF-16 偏移、中文和 emoji、批量编辑失败回滚、失效版本、未编辑侧的快照复用、双向段复制、只读、编码/BOM/混合换行、外部写入冲突和保存中的新编辑。该 crate 的 Clippy 检查通过。 |
| 最新请求与滚动行映射 | 通过 | Rust 测试验证 80 ms 防抖、一个计算在途、只发布最新会话与版本，以及零宽增删段和折行分数的行号映射。 |
| Tauri 前端及调试构建 | 通过 | 8 项前端测试；TypeScript/Vite 构建通过；`tauri build --debug --no-bundle` 成功。 |
| Tauri WebDriver | 失败 | 当前执行环境连接本机驱动超时，止于启动会话。实窗工具仅确认调试版窗口出现，按要求停止屏幕操作；未执行交互回归。 |
| GPUI 依赖与 Windows x64 构建 | 通过 | [官方源码包](../apps/native-prototype/vendor/README.md)和独立 `Cargo.lock` 已加入原型。仓库内的 Windows 后端可由 SDK `fxc.exe` 编译 HLSL。通过 `--locked --offline --release --target x86_64-pc-windows-msvc` 构建；该目标的构建和运行依赖树无 Tauri、WebView2 或 GPUI Fast。 |
| 原生无窗回归 | 通过 | 5 项 Release 测试，包括 2 项增量转换单测和 3 项实际 GPUI 编辑器测试。覆盖 UTF-8 事件顺序、输入法保留文字后的保存和撤销、原生段复制与撤销/重做、只读和过期结果拦截、80 ms 调度、CRLF 粘贴、BOM 保留及外部保存冲突。输入协议由测试平台调用，没有操作 Windows 桌面。 |
| 共享服务后台预算 | 通过 | Windows Release 读取加初算 P95：1 万行 16.76 ms、10 万行 99.88 ms。10 万行单侧编辑和重算 P95 为 24.78 ms。 |
| 精确行对齐 | 缺少公开接口 | [编辑器状态](https://github.com/longbridge/gpui-kit/blob/v0.9.1/crates/base/src/input/base/state.rs)可读取可见行、字节区间坐标和滚动位置；[公开 DisplayMap](https://github.com/longbridge/gpui-kit/blob/v0.9.1/crates/base/src/input/editor/display_map/display_map.rs)经状态只读暴露。核查的[装饰接口](https://github.com/longbridge/gpui-kit/blob/v0.9.1/crates/base/src/input/editor/decorations.rs)绘制现有范围，不为差异新增显示行。原型没有修改真实文本来制造空白。 |
| 原生实窗编辑与行旁操作 | 未测 | Release 已编译。尚未在实窗验证选文件、输入法、键盘焦点、保存恢复、行旁箭头、折行、明暗主题、960×600 与 100% / 150% 缩放。 |
| Windows x64 性能与资源 A/B | 未测 | 未运行桌面对照。历史 Tauri 数据仅作参照。 |

原生文件：`.tmp/qa-native-20261111/ccmp-native-preview-r2-windows-x64.exe`，
23,472,128 字节（22.38 MiB）。PE 头确认为 Windows x64 GUI。
SHA-256：`0B0AA88EE1B94334C3223A48487A3802B0CBAD32F4259A1561869EEDAFDBFA0F`。
PE 依赖检查显示程序使用系统图形库及 `VCRUNTIME140.dll`。

已有 Tauri Release 候选程序保留，`target/release/codecomparison.exe` 与保留副本 `.tmp/qa-native-20261111/tauri-original.exe` 的 SHA-256 均为 `6A8B8E8262E0204818E3D87C4FC85A9D8A320F42E0AB829E6777B0A54D5AEAC7`。

## 重跑

原生构建命令见[原型 README](../apps/native-prototype/README.md)。根工作区和前端回归：

```powershell
cargo test --locked --offline --workspace
cargo fmt --all -- --check
cargo fmt --manifest-path apps/native-prototype/Cargo.toml -- --check
npm --prefix apps/desktop test
npm --prefix apps/desktop run build
```

Tauri WebDriver 脚本为 `scripts/qa/desktop-windows.mjs`，参数依次为调试版程序、tauri-driver、与 WebView2 匹配的 msedgedriver 和输出目录。
原始记录在 `.tmp/qa-native-20261111/`：`native-release-r2.log`、
`native-headless.log`、`native-headless-red.log`、`native-tree-r2.log`、
`native-artifact-r2.json`、`native-pe-dependencies-r2.log`、`rust-after-headless.log`、
`tauri-debug-build.log`、`tauri-regression/webdriver.json`。

## Release 后台测量

Windows x64 build 26300，Ryzen 9 5900X，Rust 1.99.1 MSVC。使用与 Tauri
脚本相同的固定文本样本。每个打开场景 20 次，每个编辑场景 40 次，结果
为中位数 / P95，单位 ms：

| 场景 | 读取解码或应用编辑 | 差异计算 | 后台合计 |
| --- | ---: | ---: | ---: |
| 打开 1 万行双栏 | 3.71 / 11.98 | 3.04 / 4.78 | 7.03 / 16.76 |
| 打开 10 万行双栏 | 30.56 / 43.71 | 30.66 / 54.21 | 67.65 / 99.88 |
| 打开 10 MiB 与空文件 | 50.00 / 65.53 | 5.22 / 6.81 | 54.61 / 72.34 |
| 1 万行单侧编辑后重算 | 0.03 / 0.06 | 2.27 / 2.83 | 2.31 / 2.86 |
| 10 万行单侧编辑后重算 | 0.47 / 0.72 | 20.00 / 24.27 | 20.58 / 24.78 |

打开场景每次新建文档缓存，未清空操作系统缓存。编辑在已有一轮结果的
同一对文档上交替插入和删除一个字节。后台初算满足 1 万行 / 10 万行
的预算；打开、编辑的桌面端到端时间还包括 UI、传输和防抖，不能从表中推算。

```powershell
node scripts/qa/text-fixtures.mjs .tmp/native-fixtures
cargo run --locked --offline --release -p ccmp-service --example pair_perf -- .tmp/native-fixtures .tmp/native-backend-perf.json
```

本次原始样本见 `.tmp/qa-native-20261111/backend-perf.json`。

## 同机对照口径

`node scripts/qa/text-fixtures.mjs .tmp/native-fixtures` 只生成数据，和既有 Tauri 测量脚本共用同一份样本生成器。生成 1 万行、10 万行、10 MiB 文件及空文件；Tauri 脚本可传入 `--reuse .tmp/native-fixtures/fixtures.json` 使用相同字节。单侧 10 MiB 打开用左侧的 10 MiB 文件与空文件。

后续从同一工作树分别构建两种 Release，固定窗口、字体、缩放、比较选项、80 ms 防抖和显示功能。按 Tauri→原生、原生→Tauri 交叉两轮；每轮冷/热启动和打开各 10 次，单侧编辑 20 次，滚动 70 次。记录每次原始数值、中位数、nearest-rank P95、10 万行双栏主进程 RSS、进程树 Private Bytes 总和和便携程序大小。启动计时到可交互；打开计时到指定文本显示；编辑计时到对应版本的差异显示；后台计时独立于 UI 和防抖。既有 Tauri WebView2 脚本的历史数据或 CDP 特有时延不能直接和原生计时比较。

验收门槛保持原计划：冷/热启动 P95 ≤ 3 s / 1.5 s；打开 10 MiB ≤ 400 ms；1 万/10 万行后台初算 ≤ 50 ms / 350 ms；编辑到差异可见 ≤ 250 ms；同步滚动处理 ≤ 4 ms；原生主进程 RSS ≤ 180 MiB。在功能、精确对齐和行旁操作都通过的前提下，原生的启动、打开、编辑延迟和应用总占用不得劣化超过 5%，热启动、10 万行编辑延迟或进程树 Private Bytes 至少一项改善 20%。既有历史测量见[性能预算](perf.md)。

## 原生两种滚动方式的无窗诊断

在同一份 Windows x64 Release 测试程序中交叉运行普通映射和精确对齐：映射→对齐、对齐→映射。左侧使用固定十万行样本；右侧保留原有替换，并从零计数第 7 行保留可见差异、第 40,000 行插入 96 行。两种方式使用完全相同的派生输入。960×600，折行关闭。每轮预热后从插入段附近向下滚动 70 次，再在左栏开头交替插入／删除一个字节 20 次。原始数据、每轮中位数和 nearest-rank P95 写入 JSON。

滚动分开计时事件派发、实际同步处理、整次帧回调和 GPUI 无窗绘制构建。编辑计时到匹配新文档版本的绘制帧；单独记原生输入、后台服务、等待测试队列和帧构建。测试时钟推进 80 ms 防抖，结果不计实时时钟等待。对齐用例还检查滚动确实穿过左栏整屏显示空白，两个模式的样本文件在运行后保持原字节。

```powershell
node scripts/qa/text-fixtures.mjs .tmp/native-headless-fixtures
$env:CCMP_NATIVE_BENCH_FIXTURES = (Resolve-Path .tmp/native-headless-fixtures).Path
$env:CCMP_NATIVE_BENCH_OUTPUT = Join-Path (Get-Location).Path '.tmp/native-headless-perf.json'
cargo test --locked --offline --release --target x86_64-pc-windows-msvc --manifest-path apps/native-prototype/Cargo.toml --bin ccmp-native-preview native_text_headless_perf -- --ignored --nocapture --test-threads=1
```

跳到长插入段时，两栏视口先停在插入段开头，缺失侧的光标仍位于真实文本边界。达到大文件阈值时，对齐预览直接绘制 GPUI 为可见行排版的字形和行号，避开逐行构造的富文本控件树。回归通过制表符、中文和 emoji 后的像素坐标点击，核对原生光标命中实际 UTF-8 边界。

Windows x64 Release，两轮结果为中位数 / P95，单位 ms：

| 构建 | 轮次 | 滚动绘制：映射 | 滚动绘制：对齐 | 编辑至差异绘制：映射 | 编辑至差异绘制：对齐 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 改动前 | 1 | 1.42 / 2.48 | 2.21 / 2.75 | 116.96 / 120.55 | 118.38 / 124.87 |
| 改动前 | 2 | 1.47 / 1.82 | 2.33 / 3.20 | 120.30 / 126.46 | 123.41 / 129.69 |
| 改动后 | 1 | 1.67 / 2.44 | 1.84 / 2.11 | 117.31 / 124.02 | 116.77 / 121.54 |
| 改动后 | 2 | 1.61 / 1.87 | 1.76 / 2.08 | 115.29 / 118.86 | 115.30 / 119.51 |

对齐滚动绘制 P95 分别降低约 23% 和 35%，每轮都有 22 帧进入左栏整屏对齐空白。原始样本见 `.tmp/qa-native-parity/native-headless-perf-first.json` 和 `.tmp/qa-native-parity/native-headless-perf-fast.json`。

开放预览入口后，用相同派生样本和顺序复测。下表为中位数 / P95，单位 ms。只在手动开启且已有差异时单独生成映射；预览保持开启时，映射和新版本差异由同一次后台任务产出。

| 轮次 | 滚动绘制：映射 | 滚动绘制：对齐 | 编辑至差异绘制：映射 | 编辑至差异绘制：对齐 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1.64 / 2.42 | 1.76 / 1.94 | 118.26 / 121.55 | 117.67 / 122.58 |
| 2 | 1.55 / 1.70 | 1.77 / 2.57 | 119.39 / 124.71 | 117.09 / 121.51 |

初版把每次编辑后的映射放在独立任务里，对齐编辑 P95 为 129.19 / 126.99 ms；合并后为 122.58 / 121.51 ms。每轮仍有 22 帧进入整屏空白。原始样本分别保存在 `.tmp/qa-native-parity/native-headless-perf-setting.json` 和 `.tmp/qa-native-parity/native-headless-perf-preview.json`。

修复忽略空行的物理位置后，用原样本和默认比较规则复跑：两轮对齐滚动绘制 P95 为 2.56 / 1.95 ms，编辑到绘制 P95 为 121.68 / 127.73 ms。这个样本使用默认的空行规则，检查普通路径；被忽略空行的位置与箭头有独立的功能回归。原始数据：`.tmp/qa-native-parity/native-headless-perf-ignored-blank.json`。

新配置默认对齐后，用原样本再次交叉运行 Windows x64 Release。以下为中位数 / P95，单位 ms：

| 轮次 | 滚动绘制：映射 | 滚动绘制：对齐 | 编辑至差异绘制：映射 | 编辑至差异绘制：对齐 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1.71 / 2.77 | 1.91 / 2.32 | 119.17 / 124.96 | 121.04 / 127.51 |
| 2 | 1.67 / 2.36 | 1.91 / 2.35 | 118.63 / 122.11 | 117.69 / 121.93 |

两轮对齐均有 22 帧穿过左栏整屏空白，编辑测量不计实时时钟的 80 ms 防抖。原始数据：`.tmp/qa-native-parity/native-align-default-perf.json`。

这些数值用于排查代码路径成本。它们不包括 DirectWrite 实窗绘制、系统输入、显卡呈现、真实帧节奏或进程树占用，不能用于替代 Tauri／GPUI 的 Windows 桌面对照与验收。
