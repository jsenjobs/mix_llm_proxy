# Harness Logo 图像直显设计（nsh 0.9 升级）

日期：2026-12-21
状态：待批准

## 意图

当前 TUI 里 19 个内置 Harness 的图标是 `HarnessSpec.icon` 里的单个 Unicode 占位字符
（`⬡ ✳ ▣ ✦ …`，部分还是 emoji）。用户希望直接展示 CC Switch 中对应的 Harness
logo。终端 TUI 的字体由终端模拟器决定、无法由 app 加载，因此不做图标字体，改为
升级 `mix-tui` 依赖的 nsh 到 0.9，用其内置的图片渲染（kitty graphics 协议的
Unicode placeholder）在支持该协议的终端上直接显示 logo 图像；不支持的终端保留
原字符图标。

## 目标

1. `mix-tui` 从 nsh 0.5.0 升级到 0.9.0，现有功能与测试行为不变。
2. 在支持 kitty graphics 占位符的终端（Rex、Ghostty、kitty）上，以下位置用 CC
   Switch 的 Harness logo 图像替换现有单字符图标：
   - 概览页「Harness 接管」列表；
   - Harness 页（Agents）配置列表行；
   - Harness 详情面板标题；
   - 编辑 Harness 弹窗标题。
3. 其它终端（`Graphics::Blocks`）继续显示原单字符图标，不出现空白或糊块。
4. 19 个 Harness key 的 logo 从本机 CC Switch v4.0.31 应用内嵌资源解出、规范化后
   随仓库打包并编进二进制，运行时无外部文件或网络依赖。

## 非目标 / 反目标

- 不做图标字体、不安装字体、不改终端字体/fallback 配置。
- 不在 `Graphics::Blocks` 模式下尝试用半块/盲文画小图标：实测 1 行高 3 格宽
  （6×4 点）或 2 行高 3 格宽（6×8 点）时多数 logo 不可辨识；nsh 0.9 也会自动省略
  图标尺寸的图片。非 kitty 终端保持原字符图标。
- 不改 `mix-core` 的路由、接管、配置、数据库逻辑；不改 CC Switch 本体。
- 不支持动图；所有 logo 都是静态图。
- 失败标准：现有 TUI 测试退化；非 kitty 终端图标变空白或糊块；升级后行为回退。

## 约束

- 终端 TUI 由 nsh → ratatui 绘制单元格。nsh-platform-tui 0.9 的图片渲染有两条路径：
  - `Graphics::KittyPlaceholders`：图片按终端像素尺寸生成 PNG，用 kitty graphics
    协议以虚拟放置（`a=T,U=1`）一次性传给终端；每个格子的符号是 `U+10EEEE` + 行列
    组合音标，前景色编码 image id。随滚动、裁剪、ratatui diff 正常工作。
  - `Graphics::Blocks`：每格 `▀` 半块，只能表达 1×2 像素；图标尺寸的图片会被省略。
- workspace edition 2024，rust 1.97；只有 `mix-tui` 依赖 nsh（`mix-core`、
  `mix-server`、`mix-llm-proxy` 不依赖）。
- 测试用 ratatui `TestBackend`；kitty 占位符测试需用
  `AppView::measure_backend(...)`（见 nsh 0.9 `tests/tui/image.rs`）。
- 本机 CC Switch v4.0.31 前端资源以 brotli 压缩嵌在
  `/Applications/CC Switch.app/Contents/MacOS/cc-switch`。图标来源：
  `disableContextMenu-D2UJs1MJ.js` 中：
  - `V7`：harness key → icon 名映射；
  - `O0`：内联 SVG 图标表（`name: '<svg …>'`）；
  - `ir`：静态资源表（`hermes-DBAHVPqQ.png`、`zcode-BnwZhfO-.png`、
    `antigravity-DgAQAdn3.svg`）。
- `mix-tui` 的 `nsh-platform-tui` 现在 `default-features = false, features =
  ["run-app"]`；本方案用预渲染 PNG，不需要 `svg` feature，避免引入 resvg。

## 方案选择

- **A（选用）：升级 nsh 0.9 + 内置 `image()`。** 复用上游完整的占位符传输、删除、
  滚动/裁剪与测试；代价是 nsh 0.5 → 0.9 的 API 迁移。
- **B1：留在 nsh 0.5，用 `NativeComponent` + 自实现 kitty 图形协议占位符。** 效果
  与 A 相同，但要自己维护约 200–400 行协议代码（分块传输、退出清理、resize
  重传）；不选。
- **B2：留在 nsh 0.5，用半块/盲文纯字符画。** 无依赖、任何终端可用，但分辨率不足以
  辨识 logo；不选。

## 设计

### 1. 依赖升级

`crates/mix-tui/Cargo.toml`：

- `nsh-core = "0.9.0"`
- `nsh-base = { version = "0.9.0", default-features = false }`
- `nsh-platform-tui = { version = "0.9.0", default-features = false, features = ["run-app"] }`
- `nsh-engine = "0.9.0"`
- 新增 `base64 = "0.2x"`（把内嵌 PNG 编成 data URI 字符串；固定到当前 lockfile 可解析的 0.22 线）。

按 `cargo check -p mix-tui` 的报错逐项修复 nsh 0.5 → 0.9 的 API 变化，只做最小
迁移、不改现有行为。`terminal.rs` 的 `surface_capabilities` 继续只清掉终端上报的
前景/背景色，保留新增的 `graphics` / `cell_pixels` 字段。

### 2. 图标资产与映射

来源映射（全部已从本机 CC Switch 解出验证）：

| harness key | CC Switch 来源 | 资产文件 | 颜色类别 |
|---|---|---|---|
| `claude` | `O0.claude` + lucide `terminal` 徽标 | `claude.png` | 彩色（品牌 `#D97757`） |
| `claude-desktop` | `O0.claude` + lucide `monitor` 徽标 | `claude-desktop.png` | 彩色 |
| `codex` | `O0.openai` | `codex.png` | mono（`currentColor`） |
| `gemini` | `O0.gemini` | `gemini.png` | 彩色渐变 |
| `grokbuild` | `O0.grok` | `grok.png` | mono |
| `opencode` | `O0.opencode` | `opencode.png` | 彩色 |
| `openclaw` | `O0.openclaw` | `openclaw.png` | 彩色 |
| `hermes` | `ir.hermes`（256×256 PNG） | `hermes.png` | 彩色 |
| `pi` | `O0.pi` | `pi.png` | 彩色 |
| `mcode` | `O0.minimax` | `mcode.png` | 彩色 |
| `kimi` | `O0.kimi` | `kimi-light.png` / `kimi-dark.png` | 混合（蓝点 + `currentColor` K） |
| `dsh` | `O0.deepseek` | `dsh.png` | 彩色 |
| `qoder` | `O0.qoder` | `qoder.png` | mono |
| `agy` | `ir.antigravity`（SVG） | `agy.png` | 彩色 |
| `omp` | `O0.omp` | `omp.png` | 彩色 |
| `copilot` | `O0.githubcopilot` | `copilot.png` | mono |
| `workbuddy` | `O0.workbuddy` | `workbuddy.png` | 彩色 |
| `codebuddy` | `O0.codebuddy` | `codebuddy.png` | mono |
| `zcode` | `ir.zcode`（1024×1024 PNG） | `zcode.png` | 彩色（黑底白 Z，保留对比） |

规范化规则：

- 所有资产输出为 **128×128、透明背景 PNG**。SVG 用 `rsvg-convert` 按比例渲染并
  居中到 128×128；PNG 源用 ImageMagick 缩到 128×128。
- SVG 里的 `currentColor` 在渲染前替换为黑色（灯光主题）或白色（暗色主题变体）。
- **mono 图标**（所有可见 `fill`/`stroke` 仅为 `currentColor`/黑/白）：存黑色形状透明
  PNG，显示时用 nsh 的 `.tint_color(...)` 跟随主题前景色或列表行状态色。
- **彩色图标**：保留原色，不 tint。
- **混合 `currentColor` 的 `kimi`**：生成 `kimi-light.png`（K 黑）与
  `kimi-dark.png`（K 白）两张，按 `nsh_core::element::dark()`（随外观响应）选择
  `image` 的 src。
- `claude` / `claude-desktop`：用 CC Switch bundle 里的 lucide `terminal`
  （`B6` 的两条 path）与 `monitor`（`F6`）叠加到 claude 图形右下角作为小徽标，
  匹配 CC Switch 的 app glyph。若 16pt 大小下徽标糊成一团，实现时可改为两者共用
  claude 图形并在 README 说明（实现者自行判断，不阻塞）。
- `zcode.png` 缩到 128×128 既保留黑底白 Z 的对比，也把 215KB 的原图压小。
- 资产放在 `crates/mix-tui/assets/harness/`；同目录 `README.md` 记录来源
  （CC Switch v4.0.31 本地应用内嵌资源）与上述映射/生成方式。可不提交 CC Switch
  原文件与解包脚本；若写生成脚本也不参与构建。

### 3. 资源加载

新增 `crates/mix-tui/src/harness_icons.rs`：

- 用 `include_bytes!("../assets/harness/<file>.png")` 内嵌每张 PNG。
- 用 `std::sync::LazyLock<String>`（每 icon 一个）以 `base64` 生成
  `data:image/png;base64,…`，保证 `image()` 拿到的 `&'static str` 地址稳定
  （nsh 的图片缓存按 URI 作 key，不能每帧新建字符串）。
- 提供映射函数，按 `AgentKind::key()` 返回：
  - 资产 URI（静态 `&'static str`）；
  - 是否 mono（需要 tint）；
  - 是否需要按 `dark()` 切换变体（仅 `kimi`）。
- 单一映射源，无 `match` 漏项；加单元测试断言 `AgentKind::all()` 19 个 key 都有
  非空 URI 且分类符合上表。

### 4. 终端能力检测与降级

`crates/mix-tui/src/terminal.rs`：

- 新增纯函数 `kitty_graphics(term: &str, term_program: &str, tmux: bool) -> bool`
  （便于单测）：
  - `tmux` 为 true（`TMUX` 环境变量存在）或 `TERM` 以 `tmux` / `screen` 开头时为
    false —— 这些复用器默认不转发 kitty 图形，占位符会变缺字/乱码；
  - 否则 `TERM_PROGRAM`（不区分大小写）为 `ghostty`、`rex`、`kitty`，或 `TERM`
    含 `kitty` / `ghostty` 时为 true；其余 false。
- 环境变量 `MIX_TUI_GRAPHICS=kitty|blocks` 可覆盖检测结果（调试/应急关闭或强制）。
- `capabilities()` 据此设置 `capabilities.graphics = Graphics::KittyPlaceholders`。
- **`logos` 判定（实现者裁决）**：nsh 0.9 的 `Loader::configure` 在
  `colors != ColorDepth::TrueColor` 时会把 `KittyPlaceholders` 降级成 `Blocks`，
  而 Blocks 会省略图标尺寸图片。为避免低色深环境（无 `COLORTERM` 的 Rex 包装、
  `NO_COLOR` 等）出现空白图标，`logos` 只在
  `kitty_graphics(...) && capabilities.colors == ColorDepth::TrueColor` 时为 true；
  否则保留原文字图标。不改 `color_depth()` 的既有颜色判定逻辑。
- 启动探测追加 `CSI 16 t`（cell size query）：解析 `CSI 6 ; h ; w t` 写入
  `capabilities.cell_pixels`；没回答则保持 `None`（nsh 按格子比例估算）。

`crates/mix-tui/src/app.rs`：

- `Ui` 增加 `pub logos: bool`（是否用图片 logo；进程内固定，无需 Signal）。
- `app::install` 增加参数（如 `install(gateway, quit, logos: bool)`）；`lib.rs`
  先算终端 capabilities，再传 `logos = graphics == Graphics::KittyPlaceholders` 并
  把 capabilities 交给 `AppOptions`。
- 测试 helper 相应调整：`configure(&mut options)` 之后再 `install(...)`，传入由
  `options.capabilities.graphics` 推导的 bool；默认 `Blocks` 下 `logos=false`，现有
  测试仍走文字图标路径。

### 5. UI 接入

新增共享 helper（`crates/mix-tui/src/logos.rs`）：

```
pub fn harness_logo(
    kind: AgentKind,
    size_px: f32,
    color: impl Fn() -> AdaptiveColor + ... ,
) -> AnyElement
```

- `ui.logos == true`：返回
  `image(uri) .w(px(size_px)) .h(px(size_px)) .object_fit(ResizeMode::Contain)`；
  mono 图标加 `.tint_color(color)`；`kimi` 用 `move || if dark() { dark_uri } else
  { light_uri }` 作为响应式 src。
- `ui.logos == false`：返回原 `text(kind.icon()).text_size(px(12.0)).text_color(color)`。

替换位置：

1. `pages/overview.rs` Harness 接管行：`text(icon(kind))` → 16pt（2 格宽 × 1 行高）
   logo，颜色为 `theme().foreground`；保留 `.w(px(120.0))` 容器与 gap，若 `claude-desktop` 等长 key 因宽度被截断，把容器宽度调到 128px。
2. `pages/agents.rs` 配置列表行：`text(icon(kind)).w(px(14.0))…` → 16pt logo；颜色
   保持原逻辑（`profile.status.is_http()` 用 `primary`，否则 `muted_foreground`）。
3. `pages/agents.rs` 详情面板标题：现在 `components::panel(format!("{} Harness · …",
   icon))` 把图标塞进 title 字符串。改为让 `components::panel` 支持一个前置图标
   element（新增类似 `panel_with_icon(icon, title, focused, right, body)`，`panel`
   委托它）；标题文本改为 `Harness · {key}`。
4. `pages/modals.rs` 编辑 Harness 弹窗：`KitState.title` 去掉图标字符；
   `KitState` 增加 `icon: Option<AgentKind>`（其它构造处填 `None`），`edit_agent`
   填 `Some(selected.kind)`；`kit::modal` 标题行在图标位置渲染
   `harness_logo(kind, 16.0, foreground)`。这样非 kitty 终端也由 helper 回退到文字
   图标。

### 6. 测试与验证

- `terminal::kitty_graphics` 单测：`ghostty` / `rex` / `kitty` → true，
  `xterm-256color` + 空 TERM_PROGRAM / `rio` → false；`tmux`/`screen`（含 `TMUX`
  环境变量）→ false；`MIX_TUI_GRAPHICS` 覆盖 kitty/blocks 两个方向。
- `logos` 门控：kitty 终端但 `colors` 为 `Ansi256` 或 `Monochrome` 时为 false
  （走文字图标）。
- `harness_icons` 单测：19 个 `AgentKind` 全有 URI，mono 集合与表一致，PNG 非空。
- `crates/mix-tui/tests/render.rs`：
  - 既有测试（默认 Blocks、`logos=false`）继续断言原字符图标与单行布局；
  - 新增 kitty 测试：`AppOptions.capabilities.graphics = Graphics::KittyPlaceholders`、
    `cell_pixels = Some(8×16)`、`logos=true`，用
    `AppView::measure_backend(TestBackend::new(120, 40))` 驱动，断言概览/Harness 页
    的图标区域出现 `\u{10EEEE}` 占位符单元格、首格包含
    `\x1b_Ga=T,U=1,f=100` 传输序列、Harness key/名称仍同行不换行；
  - 断言详情标题与编辑弹窗标题中也有占位符（或对应 image id 前景色）。
- 最后在仓库跑全量 `cargo test`（控制方执行一次）。
- 可选人工验证：在 Rex / Ghostty 中启动 TUI 看实际 logo；不可用时用
  `MIX_TUI_GRAPHICS=blocks` 回退。

## 风险

- nsh 0.5 → 0.9 API 迁移量在实现前未完全确认（在临时副本 `cargo check` 评估
  中）；按最小改动修复，若出现无法在可接受范围内迁移的阻塞，再回到方案 B1 与
  用户确认。
- Rex 是否完整支持 kitty Unicode placeholders 需要实际运行确认；二进制里有
  `KittyGraphics` / `KittyGraphicsAdapter`，Ghostty 明确支持。保留
  `MIX_TUI_GRAPHICS=blocks` 作为应急开关。
- SVG 的渐变/滤镜在 `rsvg-convert` 下与浏览器渲染可能略有差异，属于可接受的资产
  制作误差。

## 交给实现者

- 按映射表从已解出的 CC Switch 资源制作 19 个规范化 PNG（含 claude 徽标变体、
  kimi 明暗变体），并写 `assets/harness/README.md`。
- 完成 nsh 0.9 依赖升级与编译修复。
- 实现能力检测、`harness_icons` 模块、`harness_logo` helper 与四处 UI 替换。
- 补齐上述测试，跑 `cargo test`。
