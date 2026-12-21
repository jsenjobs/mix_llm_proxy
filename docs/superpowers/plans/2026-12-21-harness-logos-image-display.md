# Harness Logo 图像直显 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 kitty 图形协议终端上把 TUI 中 19 个 Harness 的单字符图标替换为 CC Switch 的 logo 图片，其它终端保留原字符图标。

**Architecture:** `mix-tui` 升级到 nsh 0.9.0，用 nsh 内置 `image()` 元素走 `Graphics::KittyPlaceholders`（kitty graphics 协议 Unicode placeholder）。19 个 logo 从本机 CC Switch v4.0.31 内嵌资源解出并归一化为 128×128 透明 PNG，随 crate 编进二进制，以 base64 data URI 交给 nsh。终端能力由 `terminal.rs` 探测，`Ui` 用 `logos` 布尔决定渲染图片还是原文字图标。

**Tech Stack:** Rust 2024 / nsh 0.9.0 (`nsh-core` / `nsh-base` / `nsh-platform-tui` / `nsh-engine`) / ratatui-core 0.1 / base64 0.22 / rsvg-convert + ImageMagick（仅制作资产时用）。

**Spec:** `docs/superpowers/specs/2026-12-21-harness-logos-image-display-design.md`

## Global Constraints

- nsh 依赖固定为 0.9.0：`nsh-core = "0.9.0"`、`nsh-base = { version = "0.9.0", default-features = false }`、`nsh-platform-tui = { version = "0.9.0", default-features = false, features = ["run-app"] }`、`nsh-engine = "0.9.0"`；**不要**开启 `nsh-platform-tui` 的 `svg` feature。
- 新增 `base64 = "0.22"`（仅 `mix-tui`）。只有 `mix-tui` 依赖 nsh；不动 `mix-core` 路由/接管/数据库逻辑与 `mix-server`。
- 资产是 **128×128、透明背景 PNG**，放 `crates/mix-tui/assets/harness/`；运行时通过 `include_bytes!` + base64 data URI 加载，无外部文件或网络。
- `logos` 仅在 `graphics == Graphics::KittyPlaceholders && colors == ColorDepth::TrueColor` 时为 true；tmux/screen 内 `kitty_graphics` 返回 false；`MIX_TUI_GRAPHICS=kitty|blocks` 可覆盖检测。
- 非 kitty / 非 TrueColor 环境必须显示原 `AgentKind::icon()` 文字图标，不能出现空白。
- 本机 crates.io 下载很慢时可给 cargo 加临时镜像参数（不改仓库配置）：
  `cargo --config 'source.crates-io.replace-with="rsproxy-sparse"' --config 'source.rsproxy-sparse.registry="sparse+https://rsproxy.cn/index/"' ...`
- 测试节奏（项目 CLAUDE.md）：每个 Task 先把测试一次写完并跑一次 RED，实现一次改完后跑一次 GREEN；修复轮只重跑受影响测试；全量 workspace 测试只在最后执行一次。

## Review Focus

1. `claude-desktop` 这类 14 字符长 key 配上 2 格宽 logo 后，在概览 120pt 宽列内不能被截断或换行。
2. kitty 终端但 `COLORTERM` 缺失 / `NO_COLOR`（`Ansi256` 或 `Monochrome`）时，不能换成一个被 nsh 丢弃的图标尺寸 image 而变空白——必须走文字图标。
3. `TMUX` 环境变量存在或 `TERM` 是 `tmux*` / `screen*` 时，即使 `TERM_PROGRAM=rex/ghostty` 也不能启用 kitty 图形。
4. `AgentKind::all()` 每一个 key 都必须有映射和合法的 128×128 PNG 资产；未知 key 返回 `None` 并回退文字图标，不 panic。
5. `MIX_TUI_GRAPHICS=blocks` 在 kitty 终端上强制回退文字图标（应急开关）。

---

## File Structure

- `crates/mix-tui/Cargo.toml` — nsh 版本升级、新增 base64
- `crates/mix-tui/src/terminal.rs` — `alt_graph` 适配；kitty 图形能力检测、`logos_enabled`、`CSI 16 t` 像素尺寸解析
- `crates/mix-tui/src/app.rs` — `Ui.logos` 与 `install(..., logos)`
- `crates/mix-tui/src/lib.rs` — 模块声明；`run_surface` 能力与 `logos` 接线
- `crates/mix-tui/assets/harness/*.png` + `README.md` — 20 张归一化 logo（kimi 两张、claude-desktop 一张）
- `crates/mix-tui/src/harness_icons.rs` — 图标资产映射、data URI 缓存、mono/变体分类
- `crates/mix-tui/src/logos.rs` — `harness_logo()` 组件 helper（图片 / 文字回退）
- `crates/mix-tui/src/components.rs` — `panel_with_icon`
- `crates/mix-tui/src/kit.rs` — `KitState.icon`、`kit::modal` 图标位
- `crates/mix-tui/src/pages/overview.rs` / `agents.rs` / `modals.rs` — 四处图标替换
- `crates/mix-tui/tests/render.rs` — test helper 兼容 + kitty / 回退测试

---

### Task 1: 升级 nsh 0.5 → 0.9，保持现有行为

**Files:**
- Modify: `crates/mix-tui/Cargo.toml`
- Modify: `crates/mix-tui/src/terminal.rs:299-310` (`modifiers_of` 的 `Modifiers` 字面量)
- Modify: `crates/mix-tui/tests/render.rs`（每帧 `terminal.clear()`；brand accent 允许值）
- Update: `Cargo.lock`

**Interfaces:**
- Consumes: 无
- Produces: `mix-tui` 可在 nsh 0.9.0 下编译、全部现有测试通过；`Modifiers` 初始化补齐 `alt_graph: false`

- [ ] **Step 1: 建工作分支**

Run: `git switch -c feat/harness-logos-images`
Expected: 切到新分支，工作区干净。

- [ ] **Step 2: 更新依赖版本并补 `alt_graph` 字段**

`crates/mix-tui/Cargo.toml` 把 four 个 nsh 版本改为 `0.9.0`（保持 `nsh-base`、`nsh-platform-tui` 的 `default-features = false` 与 `features = ["run-app"]`）；`terminal.rs` 的 `modifiers_of` 字面量加 `alt_graph: false`（crossterm 0.29 没有 AltGraph modifier）。

- [ ] **Step 3: 编译检查（lib + tests）**

Run: `cargo check -p mix-tui --tests`
Expected: 成功，无错误（临时副本验证：唯一 API 变化是 `Modifiers.alt_graph`）。

- [ ] **Step 4: 适配 nsh 0.9 的两个测试行为差异，再跑受影响测试**

临时副本实测 nsh 0.9 下现有 46 个 render 测试有 2 类失败，均为测试台账原因，按下面两处改动（已实测全绿）：

1. nsh 0.9 的宽字符（CJK）diff 会跳过宽字符后的续格，TestBackend 会残留旧格内容导致文本断言中出现夹字符。在 `crates/mix-tui/tests/render.rs` 每个 `terminal.draw(...)` 前加 `terminal.clear().unwrap();`（共 15 处，含 `draw_until`/`wait_until`/`wait_gone`/`settle` 及其它直接 draw 的 helper）。
2. nsh 0.9 在 TrueColor 终端把焦点 accent 从 ANSI blue 改为品牌 indigo 的固定 RGB（`palette::BRAND_ACCENT`）。`is_adaptive_foreground` 额外允许 `Color::Rgb(0x8f, 0x9b, 0xff)`（深色）与 `Color::Rgb(0x4f, 0x46, 0xe5)`（浅色）。

Run: `cargo test -p mix-tui`
Expected: 现有测试全部 PASS（临时副本结果：lib 9 passed；render 46 passed；doc 0）。

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock crates/mix-tui/Cargo.toml crates/mix-tui/src/terminal.rs crates/mix-tui/tests/render.rs
git commit -m "chore: upgrade mix-tui to nsh 0.9"
```

---

### Task 2: 归一化 logo 资产 + `harness_icons` 模块

**Files:**
- Create: `crates/mix-tui/assets/harness/{claude,claude-desktop,codex,gemini,grokbuild,opencode,openclaw,hermes,pi,mcode,kimi-light,kimi-dark,dsh,qoder,agy,omp,copilot,workbuddy,codebuddy,zcode}.png`
- Create: `crates/mix-tui/assets/harness/README.md`
- Modify: `crates/mix-tui/Cargo.toml`（加 `base64 = "0.22"`）
- Modify: `crates/mix-tui/src/lib.rs`（`pub mod harness_icons;`）
- Create: `crates/mix-tui/src/harness_icons.rs`

**Interfaces:**
- Produces:
  - `pub fn logo_uri(kind: mix_core::takeover::AgentKind, dark: bool) -> Option<&'static str>` — 返回 `data:image/png;base64,...`；未知 key 返回 `None`。仅 `kimi` 的 `dark=true/false` 返回不同 URI，其余忽略 `dark`。
  - `pub fn mono(kind: mix_core::takeover::AgentKind) -> bool` — true 仅 `codex`、`grokbuild`、`qoder`、`copilot`、`codebuddy`。

- [ ] **Step 1: 写失败测试**

在 `crates/mix-tui/src/harness_icons.rs` 写 `#[cfg(test)] mod tests`：

```rust
use base64::Engine as _;
use mix_core::takeover::AgentKind;

fn png_size(uri: &str) -> (u32, u32) {
    let b64 = uri.strip_prefix("data:image/png;base64,").expect("data uri");
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (w, h)
}

#[test]
fn every_harness_has_a_128px_logo() {
    let mut count = 0;
    for kind in AgentKind::all() {
        for dark in [false, true] {
            let uri = logo_uri(kind, dark).unwrap_or_else(|| panic!("missing {}", kind.key()));
            assert_eq!(png_size(uri), (128, 128), "{}", kind.key());
        }
        count += 1;
    }
    assert_eq!(count, 19);
}

#[test]
fn mono_and_variant_classification() {
    let mono_keys: Vec<_> = AgentKind::all()
        .filter(|k| mono(*k))
        .map(|k| k.key())
        .collect();
    assert_eq!(mono_keys, ["codex", "grokbuild", "qoder", "copilot", "codebuddy"]);
    let kimi = AgentKind::from_key("kimi").unwrap();
    assert_ne!(logo_uri(kimi, false), logo_uri(kimi, true));
    let claude = AgentKind::from_key("claude").unwrap();
    assert_eq!(logo_uri(claude, false), logo_uri(claude, true));
}
```

（`AgentKind::all()` / `from_key` / `key` 均为现有 API；若 `all()` 返回切片直接 `.iter().copied()` 适配。）

- [ ] **Step 2: 跑一次确认 RED**

Run: `cargo test -p mix-tui --lib harness_icons`
Expected: 编译失败（`logo_uri`/`mono` 未定义）。

- [ ] **Step 3: 制作资产**

来源已在 `/tmp/ccs-icons/*.svg`（`O0` 内联 SVG）与 `/tmp/ccs-extract/{antigravity-DgAQAdn3.svg,hermes-DBAHVPqQ.png,zcode-BnwZhfO-.png}`；若缺失，按 spec 从 `/Applications/CC Switch.app/Contents/MacOS/cc-switch` 解出（brotli 数据在 `/assets/<name>` 之后；内联 SVG 表 `O0` 在 `disableContextMenu-D2UJs1MJ.js`）。

映射（spec 第 2 节表）：`claude`←`claude`+terminal 徽标、`claude-desktop`←`claude`+monitor 徽标、`codex`←`openai`、`gemini`←`gemini`、`grokbuild`←`grok`、`opencode`←`opencode`、`openclaw`←`openclaw`、`hermes`←hermes PNG、`pi`←`pi`、`mcode`←`minimax`、`kimi`←`kimi`、`dsh`←`deepseek`、`qoder`←`qoder`、`agy`←antigravity SVG、`omp`←`omp`、`copilot`←`githubcopilot`、`workbuddy`←`workbuddy`、`codebuddy`←`codebuddy`、`zcode`←zcode PNG。

做法：SVG 用 `rsvg-convert`（透明底）按比例缩到 128×128 并 `magick -background none -gravity center -extent 128x128` 居中；PNG 源用 `magick -resize 128x128`；`currentColor` 在 mono 图标渲染为黑色，kimi 渲染两张（`currentColor` 黑 / 白 → `kimi-light.png` / `kimi-dark.png`）；claude 两张用 lucide terminal（path `M12 19h8`、`m4 17 6-6-6-6`）与 monitor（rect x2 y3 20×14 rx2 + 两条线）在右下角叠一个可辨识的小徽标（若 16pt 下不可辨识，就两张都用纯 claude 图并在 README 说明）。`assets/harness/README.md` 记录来源与映射。

- [ ] **Step 4: 实现 `harness_icons.rs` 并注册模块**

用 `include_bytes!("../assets/harness/<file>.png")` + 每图标 `static LazyLock<String>` 生成 data URI（`format!("data:image/png;base64,{}", BASE64.encode(bytes))`），`logo_uri` 按 `kind.key()` 分派；`mono` 按上表。`lib.rs` 加 `pub mod harness_icons;`；`Cargo.toml` 加 `base64 = "0.22"`。

- [ ] **Step 5: 跑一次确认 GREEN**

Run: `cargo test -p mix-tui --lib harness_icons`
Expected: 两个测试 PASS。

- [ ] **Step 6: Commit**

```bash
git add crates/mix-tui/assets/harness crates/mix-tui/Cargo.toml crates/mix-tui/src/lib.rs crates/mix-tui/src/harness_icons.rs Cargo.lock
git commit -m "feat(tui): add embedded harness logo assets"
```

---

### Task 3: 终端图形能力检测与 `Ui.logos`

**Files:**
- Modify: `crates/mix-tui/src/terminal.rs`
- Modify: `crates/mix-tui/src/app.rs`
- Modify: `crates/mix-tui/src/lib.rs`
- Modify: `crates/mix-tui/tests/render.rs`（`surface_custom` 的 install 调用）
- Test: `crates/mix-tui/src/terminal.rs` 的 `mod tests`

**Interfaces:**
- Produces:
  - `pub fn kitty_graphics(term: &str, term_program: &str, multiplexer: bool) -> bool`
  - `pub fn logos_enabled(capabilities: &TerminalCapabilities) -> bool`
  - `fn graphics_override(value: Option<&str>) -> Option<nsh_platform_tui::Graphics>`
  - `pub fn app::install(gateway: Arc<Gateway>, quit: QuitFlag, logos: bool)`
  - `Ui { pub logos: bool, ... }`

- [ ] **Step 1: 写失败测试（terminal.rs `mod tests`）**

```rust
#[test]
fn kitty_graphics_detects_supported_terminals() {
    assert!(kitty_graphics("xterm-256color", "rex", false));
    assert!(kitty_graphics("xterm-ghostty", "", false));
    assert!(kitty_graphics("xterm-kitty", "", false));
    assert!(kitty_graphics("xterm-256color", "Ghostty", false));
    assert!(!kitty_graphics("xterm-256color", "", false));
    assert!(!kitty_graphics("xterm-256color", "rio", false));
    assert!(!kitty_graphics("tmux-256color", "ghostty", true));
    assert!(!kitty_graphics("screen.xterm-256color", "ghostty", false));
    assert!(!kitty_graphics("xterm-256color", "rex", true));
}

#[test]
fn logos_require_kitty_placeholders_and_truecolor() {
    let mut caps = TerminalCapabilities::default();
    caps.graphics = nsh_platform_tui::Graphics::KittyPlaceholders;
    caps.colors = ColorDepth::TrueColor;
    assert!(logos_enabled(&caps));
    caps.colors = ColorDepth::Ansi256;
    assert!(!logos_enabled(&caps));
    caps.colors = ColorDepth::Monochrome;
    assert!(!logos_enabled(&caps));
    caps.colors = ColorDepth::TrueColor;
    caps.graphics = nsh_platform_tui::Graphics::Blocks;
    assert!(!logos_enabled(&caps));
}

#[test]
fn cell_pixel_reply_is_parsed() {
    let size = parse_cell_pixels(b"\x1b[6;20;10t").unwrap();
    assert_eq!((size.width.0, size.height.0), (10, 20));
    assert!(parse_cell_pixels(b"\x1b[?1;2c").is_none());
}

#[test]
fn graphics_override_reads_both_modes() {
    assert_eq!(graphics_override(Some("blocks")), Some(nsh_platform_tui::Graphics::Blocks));
    assert_eq!(graphics_override(Some("kitty")), Some(nsh_platform_tui::Graphics::KittyPlaceholders));
    assert_eq!(graphics_override(Some("bogus")), None);
    assert_eq!(graphics_override(None), None);
}
```

- [ ] **Step 2: 跑一次确认 RED**

Run: `cargo test -p mix-tui --lib terminal`
Expected: 编译失败（新函数未定义）。

- [ ] **Step 3: 实现检测、探测与接线**

- `terminal.rs`：
  - `kitty_graphics`：`multiplexer || TERM 小写以 "tmux"/"screen" 开头` → false；否则 `TERM_PROGRAM` 小写为 `ghostty`/`rex`/`kitty` 或 `TERM` 小写含 `kitty`/`ghostty` → true。
  - `capabilities()` 尾部设置 `capabilities.graphics`：读 `MIX_TUI_GRAPHICS`，`"blocks"` → `Graphics::Blocks`，`"kitty"` → `Graphics::KittyPlaceholders`，否则按 `kitty_graphics(&term, &term_program, std::env::var_os("TMUX").is_some_and(|v| !v.is_empty()))`；查询串在 DA1 前加 `\x1b[16t`，用 `parse_cell_pixels(&replies)` 填 `capabilities.cell_pixels`（格式 `CSI 6 ; height ; width t`）。
  - `logos_enabled` 按测试条件实现。
- `app.rs`：加 `static LOGOS: AtomicBool`；`install(..., logos: bool)` 写入；Ui 初始化 `logos: LOGOS.load(Ordering::Relaxed)`。
- `lib.rs`：先 `let capabilities = terminal::surface_capabilities(terminal::capabilities()); let logos = terminal::logos_enabled(&capabilities); app::install(gateway.clone(), quit.clone(), logos);` 再把 `capabilities` 交给 `options.capabilities`。
- `tests/render.rs` `surface_custom`：把 `mix_tui::app::install(...)` 移到 `configure(&mut options)` 之后并传 `mix_tui::terminal::logos_enabled(&options.capabilities)`。

- [ ] **Step 4: 跑一次确认 GREEN**

Run: `cargo test -p mix-tui --lib terminal && cargo test -p mix-tui --test render renders_header_tabs_and_status_bar`
Expected: PASS（现有测试默认 `Graphics::Blocks` → `logos=false`，行为不变）。

- [ ] **Step 5: Commit**

```bash
git add crates/mix-tui/src/terminal.rs crates/mix-tui/src/app.rs crates/mix-tui/src/lib.rs crates/mix-tui/tests/render.rs
git commit -m "feat(tui): detect kitty graphics and gate harness logos"
```

---

### Task 4: `harness_logo` helper、四处 UI 替换与 kitty 渲染测试

**Files:**
- Create: `crates/mix-tui/src/logos.rs`（并在 `lib.rs` 加 `pub mod logos;`）
- Modify: `crates/mix-tui/src/components.rs`（`panel_with_icon`）
- Modify: `crates/mix-tui/src/kit.rs`（`KitState.icon`、`kit::modal` 图标位）
- Modify: `crates/mix-tui/src/pages/overview.rs`、`pages/agents.rs`、`pages/modals.rs`
- Test: `crates/mix-tui/tests/render.rs`

**Interfaces:**
- Consumes: Task 2 `harness_icons::{logo_uri, mono}`；Task 3 `Ui.logos`、`app::install(_, _, logos)`。
- Produces:
  - `pub fn harness_logo(kind: mix_core::takeover::AgentKind, size_px: f32, color: nsh_core::element::AdaptiveColor) -> nsh_core::element::AnyElement`
  - `pub fn components::panel_with_icon(icon: impl IntoElement, title: impl Into<String>, focused: bool, right: impl IntoElement, body: impl IntoElement) -> View`
  - `KitState { ..., pub icon: Option<mix_core::takeover::AgentKind> }`
  - `pub fn kit::modal(icon: Option<mix_core::takeover::AgentKind>, title: String, subtitle: String, width: f32, body: impl IntoElement) -> impl IntoElement`

- [ ] **Step 1: 写失败测试（`tests/render.rs`）**

把 `surface_custom` 的启动部分抽成 `boot(dir, initial, configure, tokens) -> (AppView, rx)`（configure 之后计算 `logos_enabled` 并 `app::install(..., logos)`、`view.load(...)`）；`surface_custom` 用它 + `Terminal::new(TestBackend::new(120, 40))`。新增 kitty 专用 helper：

```rust
fn kitty_options(options: &mut AppOptions) {
    options.capabilities.graphics = nsh_platform_tui::Graphics::KittyPlaceholders;
    options.capabilities.colors = nsh_platform_tui::ColorDepth::TrueColor;
    options.capabilities.cell_pixels = Some(nsh_core::Size::new(
        nsh_core::geometry::DevicePixels(8),
        nsh_core::geometry::DevicePixels(16),
    ));
}

fn kitty_surface(dir: &std::path::Path)
    -> (AppView, crossbeam_channel::Receiver<()>, Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>)
{
    let (mut view, rx) = boot(dir, config(), |o| kitty_options(o), None);
    let terminal = Terminal::new(view.measure_backend(TestBackend::new(120, 40))).unwrap();
    (view, rx, terminal)
}

fn measured_rows(terminal: &Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>) -> Vec<String> {
    let buffer = terminal.backend().inner().buffer();
    (0..usize::from(buffer.area.height))
        .map(|y| (0..usize::from(buffer.area.width))
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect::<String>())
        .collect()
}

fn draw_measured_until(
    view: &mut AppView,
    terminal: &mut Terminal<nsh_platform_tui::MeasuredBackend<TestBackend>>,
    rx: &crossbeam_channel::Receiver<()>,
    done: impl Fn(&[String]) -> bool,
) -> Vec<String> {
    // 注意：这里不要像 TestBackend helper 那样每帧 terminal.clear()，
    // MeasuredBackend 把 kitty 传输序列挂在首格 symbol 上，clear 会丢掉它。
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        terminal.draw(|frame| view.render(frame, frame.area())).unwrap();
        let rows = measured_rows(terminal);
        if done(&rows) { return rows; }
        assert!(rx.recv_deadline(deadline).is_ok(), "timed out: {rows:#?}");
    }
}
```

```rust
#[test]
fn kitty_overview_renders_logo_placeholders_without_wrapping() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, rx, mut terminal) = kitty_surface(dir.path());
    let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        rows.iter().any(|r| r.contains("claude-desktop"))
            && rows.iter().any(|r| r.contains('\u{10EEEE}'))
    });
    assert!(rows.concat().contains("\x1b_Ga=T,U=1,f=100"), "no kitty transmission");
    for key in ["codex", "claude-desktop"] {
        let row = rows.iter().find(|r| r.contains(key))
            .unwrap_or_else(|| panic!("missing {key}: {rows:#?}"));
        assert!(row.contains('\u{10EEEE}'), "{key} row has no placeholder: {row:?}");
        assert!(!row.contains('⬡') && !row.contains('▣'), "{key} still text icon: {row:?}");
    }
}

#[test]
fn kitty_harness_detail_and_editor_render_logo_placeholders() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, rx, mut terminal) = kitty_surface(dir.path());
    draw_measured_until(&mut view, &mut terminal, &rx, |rows| rows.concat().contains("Harness"));
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "down");
    press(&mut view, "right");
    let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        let joined = rows.concat();
        joined.contains("codex/default") && joined.contains("Harness · codex")
    });
    let title = rows.iter().find(|r| squeeze(r.as_str()).contains("Harness·codex"))
        .unwrap_or_else(|| panic!("missing detail title: {rows:#?}"));
    assert!(title.contains('\u{10EEEE}'), "detail title has no logo: {title:?}");
    press(&mut view, "right");
    press(&mut view, "enter");
    let rows = draw_measured_until(&mut view, &mut terminal, &rx, |rows| {
        squeeze(&rows.concat()).contains("编辑Harness")
    });
    let heading = rows.iter().find(|r| squeeze(r.as_str()).contains("编辑Harness")).unwrap();
    assert!(heading.contains('\u{10EEEE}'), "editor title has no logo: {heading:?}");
}

#[test]
fn kitty_capability_without_truecolor_falls_back_to_text_icons() {
    let _serial = lock();
    let dir = tempfile::tempdir().unwrap();
    let (mut view, _rx, mut terminal) = surface_custom(dir.path(), config(), |o| {
        kitty_options(o);
        o.capabilities.colors = nsh_platform_tui::ColorDepth::Ansi256;
    }, None);
    draw_until(&mut view, &mut terminal, "codex");
    let all: String = cells(&terminal).iter().flatten().cloned().collect();
    assert!(all.contains('⬡'), "fallback glyph missing");
    assert!(!all.contains('\u{10EEEE}'), "placeholder drawn without TrueColor");
}
```

- [ ] **Step 2: 跑一次确认 RED**

Run: `cargo test -p mix-tui --test render kitty_`
Expected: FAIL（helper/功能尚未实现或找不到占位符）。

- [ ] **Step 3: 实现 helper 与四处替换**

- `logos.rs`：`harness_logo(kind, size_px, color)`：
  - `crate::app::state().logos` 且 `logo_uri(kind, false).is_some()` 时返回 `image(...)`：`.w(px(size_px)).h(px(size_px)).object_fit(ResizeMode::Contain)`；kimi 的 src 用闭包 `move || if nsh_core::element::dark() { dark } else { light }`；mono 图标加 `.tint_color(color)`，彩色不加。
  - 否则返回 `text(kind.icon()).w(px(size_px)).text_size(px(12.0)).text_color(color)`。
  - 都 `.into_element()`。
- `components.rs`：抽出 header 组装，加 `panel_with_icon(...)` 在 marker bar 与 title 之间插入 icon；`panel` 委托给它（无 icon）。
- `kit.rs`：`KitState` 加 `icon: Option<AgentKind>`；`modal` 增加首参 `icon`，标题行在 title 文本前渲染 `harness_logo(kind, 16.0, theme().foreground)`。
- `modals.rs`：两处 `kit::modal` 调用（第 35 行传 `state.icon`，第 315 行传 `None`）；所有 `KitState` 字面量加 `icon: None`，`edit_agent` 的设置加 `icon: Some(selected.kind)`；编辑弹窗标题去掉图标字符，改成 `format!("编辑 Harness · {}", selected.name)`。
- `agents.rs` 列表行：`.child(text(icon(selected_ref.kind)).w(px(14.0))...)` → `.child(crate::logos::harness_logo(selected_ref.kind, 16.0, 状态色))`（状态色同原逻辑：http→primary，否则 muted_foreground）。
- `agents.rs` 详情面板：`components::panel(format!("{} Harness · {}", ...))` → `components::panel_with_icon(crate::logos::harness_logo(selected.kind, 16.0, theme().foreground), format!("Harness · {}", selected.kind.key()), ...)`。
- `overview.rs` 行内：`text(crate::pages::agents::icon(kind))...` → `crate::logos::harness_logo(kind, 16.0, nsh_base::theme().foreground)`；若 `claude-desktop` 在 `.w(px(120.0))` 内截断，把该列宽度调为 128。

- [ ] **Step 4: 跑一次确认 GREEN**

Run: `cargo test -p mix-tui --test render kitty_ && cargo test -p mix-tui`
Expected: 新增 3 个 kitty 测试与全部现有测试 PASS。

- [ ] **Step 5: Commit**

```bash
git add crates/mix-tui/src/logos.rs crates/mix-tui/src/lib.rs crates/mix-tui/src/components.rs crates/mix-tui/src/kit.rs crates/mix-tui/src/pages crates/mix-tui/tests/render.rs
git commit -m "feat(tui): show harness logos as images in kitty terminals"
```

---

### Task 5: 全量验证

**Files:** 无代码改动

- [ ] **Step 1: 全量测试（仓库 HEAD 一次）**

Run: `cargo test --workspace`
Expected: 全部 PASS。

- [ ] **Step 2: 检查工作区与改动范围**

Run: `git status --short && git diff --stat main...HEAD`
Expected: 只有 spec/plan 与 `mix-tui` 相关文件；无资产提取临时文件进入仓库。

- [ ] **Step 3: 可选人工验证**

在 Rex / Ghostty 启动 TUI 看概览与 Harness 页 logo；`MIX_TUI_GRAPHICS=blocks mix-llm-proxy` 应回到原字符图标。若 Rex 不支持占位符，回退文字图标可用，但需向用户报告。
