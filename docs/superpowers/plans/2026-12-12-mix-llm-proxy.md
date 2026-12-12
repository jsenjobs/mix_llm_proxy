# mix_llm_proxy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 一个常驻本机的 Rust 单进程服务 + nsh TUI：对外提供 Messages / Responses / Chat 三种协议的标准端点，按「对外模型 × 协议」的有序目标链路由到多个第三方供应商，带故障转移、脚本判定、熔断与 SQLite 请求日志，并能接管 codex 与 dsh 的配置。

**Architecture:** cargo workspace 四个 crate：`mix-core`（纯逻辑：配置、探测、路由、脚本、熔断、SSE 分类、日志库）、`mix-server`（axum 协议面 + reqwest 转发 + 流式提交点）、`mix-tui`（nsh 六页界面 + 可配置键位）、`mix-llm-proxy`（二进制：默认 TUI，`serve` 子命令无头）。服务跑在后台线程的 tokio runtime 上，TUI 用 channel + `set_interval` 排空事件（water_shape 已验证的模式）。每请求持有一份 `Arc<Config>` 快照。

**Tech Stack:** Rust 2024 (MSRV 1.97), tokio, axum 0.8, reqwest (stream, rustls), serde/serde_json, toml/toml_edit, serde_yaml, rusqlite (bundled), rhai, tracing, nsh 0.5 (`nsh-core`, `nsh-base`, `nsh-platform-tui` feature `run-app`), ratatui-core/ratatui-crossterm.

**Spec:** `/Users/jsen/Documents/git/mix_llm_proxy/docs/superpowers/specs/2026-12-12-mix-llm-proxy-design.md`

## Global Constraints

- **不做协议翻译**：Messages 请求只走 Messages 链，Responses 只走 Responses 链，Chat 只走 Chat 链。
- **永不写 claude 配置**：不读写 `~/.claude/`；claude agent 的 apply 永久禁用，界面只展示。
- **不修改 cc-switch**：`~/.cc-switch/` 只读，仅手动冒烟时取 key。
- **测试不用 claude、不碰真实 `~/.codex`、`~/.dsh`**：E2E 只用 `CODEX_HOME=<临时目录>` 的 codex 与本地假上游；dsh 用 `DSH_HOME=<临时目录>`。
- 只监听 `127.0.0.1`；默认端口 `15722`。
- 配置 TOML 唯一真源 `~/.mix_llm_proxy/config.toml`（`MIX_LLM_PROXY_HOME` 可覆盖）；日志 `logs.db`；模型 id 含点必须加引号。
- 供应商不持久化模型清单；模型只用于编辑映射时按需加载。
- 流式一旦出现第一个内容事件即提交，之后不得切换供应商。
- 全链熔断时直接返回归一化 503，不做上游尝试。
- 写 agent 配置只由 TUI 显式「开启代理 / 应用」触发；退出不还原；写前备份。
- 语言：代码注释与 commit message 用英文，UI 文案中文（可切换）。

## Review Focus

1. 客户端发来的模型名带方括号后缀（如 `deepseek-v4.1-flash[1m]`）——必须仍命中同一 `mapped_model`（Task 4 测试）。
2. 客户端在流式响应中途断开——上游请求被取消，日志记录 partial 状态且不 panic（Task 10 测试）。
3. 上游返回 200 但 тело是 HTML 错误页——原样透传，usage 提取跳过，无 panic（Task 9 测试）。
4. 请求进行中配置热重载——每个请求只用一个配置快照，路由不撕裂（Task 2 测试）。
5. 头透传边界：入站 `host` / `content-length` 不得转发，`anthropic-beta` / `x-opencode-session` 必须转发（Task 6 测试）。

---

## 文件结构

```
mix_llm_proxy/
  Cargo.toml                       # workspace members
  rust-toolchain.toml              # channel = "1.97" (or stable)
  .gitignore                       # target/, ~/.mix_llm_proxy 不在此处
  crates/
    mix-core/
      src/lib.rs                   # pub mod 声明 + Protocol 重导出
      src/protocol.rs              # Protocol enum
      src/config.rs                # Config 类型、load/save、validate
      src/probe.rs                 # 供应商协议/模型探测
      src/route.rs                 # 暴露集合与目标解析
      src/script.rs                # rhai 脚本编译与执行
      src/circuit.rs               # 熔断状态机
      src/sse.rs                   # SSE 事件分类与 usage 提取
      src/logstore.rs              # SQLite 日志（后台写入）
    mix-server/
      src/lib.rs                   # AppState、router、服务启动
      src/auth.rs                  # 入站鉴权
      src/headers.rs               # 头透传/改写
      src/forward.rs               # 故障转移执行器（缓冲 + 流式提交点）
      src/handlers.rs              # /v1/models /v1/messages /v1/responses /v1/chat/completions
      src/errors.rs                # 协议对应的标准错误体
      tests/common/mod.rs          # 假上游 axum
      tests/forward.rs             # 故障转移/流式/日志集成测试
    mix-tui/
      src/lib.rs                   # 终端宿主 + run()
      src/app.rs                   # 根组件：页头、标签栏、内容、状态栏
      src/keys.rs                  # 键位预设与动作绑定
      src/state.rs                 # UiState、ServerEvent 排空、服务器线程启动
      src/pages/overview.rs
      src/pages/providers.rs
      src/pages/mapped_models.rs
      src/pages/agents.rs
      src/pages/logs.rs
      src/pages/settings.rs
    mix-llm-proxy/
      src/main.rs                  # clap：默认 TUI、serve、config-path
  scripts/e2e-codex.sh             # 临时 CODEX_HOME 的 codex 冒烟
```

---

### Task 1: Workspace 骨架与 Protocol 类型

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `crates/mix-core/Cargo.toml`, `crates/mix-core/src/lib.rs`, `crates/mix-core/src/protocol.rs`

**Interfaces:**
- Produces: `mix_core::Protocol`（`Messages | Responses | Chat`，`#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]`）；`Protocol::key() -> &'static str`（`"messages"|"responses"|"chat"`）；`Protocol::suffix() -> &'static str`（`"/messages"|"/responses"|"/chat/completions"`）；`Protocol::from_key(&str) -> Option<Self>`；`Protocol::from_request_path(&str) -> Option<Self>`（匹配 `/v1/messages` 等完整路径）；`Protocol::auth_style() -> AuthStyle`（Messages → `XApiKey`，其余 → `Bearer`）。

- [ ] **Step 1: 建 workspace 与 crate 骨架**

workspace `Cargo.toml`：

```toml
[workspace]
resolver = "3"
members = ["crates/mix-core", "crates/mix-server", "crates/mix-tui", "crates/mix-llm-proxy"]

[workspace.package]
edition = "2024"
rust-version = "1.97"
license = "MIT"

[workspace.dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
toml = "0.9"
```

`rust-toolchain.toml` 用已安装的 stable（`channel = "stable"` 仅当本机 stable ≥ 1.97，否则写 `1.97`）。`.gitignore`：`/target`。

- [ ] **Step 2: 写失败测试 `protocol_roundtrip`**

`crates/mix-core/src/protocol.rs` 末尾：

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_roundtrip() {
        for p in [Protocol::Messages, Protocol::Responses, Protocol::Chat] {
            assert_eq!(Protocol::from_key(p.key()), Some(p));
            assert_eq!(Protocol::from_request_path(&format!("/v1{}", p.suffix())), Some(p));
        }
        assert_eq!(Protocol::from_key("bogus"), None);
        assert_eq!(Protocol::from_request_path("/v1/bogus"), None);
        assert_eq!(Protocol::Messages.auth_style(), AuthStyle::XApiKey);
        assert_eq!(Protocol::Chat.auth_style(), AuthStyle::Bearer);
    }
}
```

- [ ] **Step 3: 运行确认失败**

Run: `cargo test -p mix-core protocol_roundtrip`
Expected: FAIL（`Protocol` 未定义）

- [ ] **Step 4: 实现 `Protocol` 与 `AuthStyle`**

`AuthStyle { Bearer, XApiKey }` 同文件。`from_request_path` 接受 `/v1/messages`、`/v1/responses`、`/v1/chat/completions`，忽略尾斜杠。

- [ ] **Step 5: 通过并提交**

Run: `cargo test -p mix-core protocol_roundtrip` → PASS
```bash
git init && git add -A && git commit -m "chore: workspace skeleton and Protocol type"
```

---

### Task 2: 配置模型、校验、原子保存、快照热重载

**Files:**
- Create: `crates/mix-core/src/config.rs`
- Modify: `crates/mix-core/src/lib.rs`（`pub mod config; pub mod protocol;`）
- Test: 同文件 `#[cfg(test)] mod tests`

**Interfaces:**
- Consumes: `Protocol`
- Produces:
  - `Config { pub server: ServerConfig, pub providers: BTreeMap<String, Provider>, pub failover: FailoverConfig, pub mapped_models: BTreeMap<String, MappedModel>, pub agents: AgentsConfig, pub keys: KeysConfig, pub ui: UiConfig }`，全部 `#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]`，`#[serde(default)]` 于容器字段。
  - `ServerConfig { listen: String（默认 "127.0.0.1:15722"）, inbound_token: String, connect_timeout_ms: u64 = 10_000, stream_first_byte_timeout_ms: u64 = 60_000, stream_idle_timeout_ms: u64 = 120_000, non_stream_timeout_ms: u64 = 600_000, inject_stream_usage: bool = true, log_retention_days: u64 = 30 }`
  - `Provider { base_url: String, api_key: String, base_url_overrides: BTreeMap<String,String>（键为协议 key）, auth_header: Option<String>, inject_stream_usage: Option<bool> }`
  - `MappedModel { display_name: Option<String>, context_window: Option<u64>, messages: Vec<Target>, responses: Vec<Target>, chat: Vec<Target>, failover_script: Option<String> }`；`Target { provider: String, model: String }`
  - `FailoverConfig { status: Vec<u16>（默认 [408,429,500,502,503,504]）, transfer_on_401_403: bool = true, circuit_failure_threshold: u32 = 4, circuit_error_rate: f64 = 0.6, circuit_min_requests: u32 = 10, circuit_window_secs: u64 = 90, circuit_cooldown_secs: u64 = 60, max_attempts: usize = 0, default_script: Option<String> }`
  - `AgentsConfig { codex: AgentConfig, dsh: AgentConfig, claude: AgentConfig }`；`AgentConfig { enabled: bool, mapped_models: Vec<String>, roles: BTreeMap<String,String>, profiles: Vec<String> }`（`profiles` 仅 dsh 使用，默认 `["tui"]`）
  - `KeysConfig { preset: KeyPreset（Traditional|Vim）, bindings: BTreeMap<String, Vec<String>> }`；`UiConfig { language: String = "zh" }`
  - `Config::load(path: &Path) -> Result<Config, ConfigError>`；`Config::save(&self, path: &Path) -> Result<(), ConfigError>`（写临时文件 + rename）；`Config::validate(&self, scripts: &Scripts) -> Vec<ValidationError>`；`MappedModel::chain(&self, p: Protocol) -> &[Target]`；`Config::home() -> PathBuf`（`MIX_LLM_PROXY_HOME` 或 `~/.mix_llm_proxy`）；`Config::default_path() -> PathBuf`
  - `ConfigError`（thiserror：Io/Parse/Validation(Vec<ValidationError>)）；`ValidationError { field: String, message: String }`
  - `SharedConfig = Arc<arc_swap::ArcSwap<Config>>`；`fn reload_shared(shared: &SharedConfig, path: &Path) -> Result<(), ConfigError>`（解析+校验失败时保留旧值并返回错误）

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn parses_full_config_and_defaults() {
    let toml_str = r#"
[server]
inbound_token = "t"
[providers.opendesign]
base_url = "https://amr-link.open-design.ai/v1"
api_key = "sk-x"
[mapped_models."deepseek-v4.1-flash"]
display_name = "DS"
[[mapped_models."deepseek-v4.1-flash".responses]]
provider = "opendesign"
model = "deepseek-v4.1-flash"
[agents.codex]
enabled = true
mapped_models = ["deepseek-v4.1-flash"]
[agents.codex.roles]
default = "deepseek-v4.1-flash"
"#;
    let cfg: Config = toml::from_str(toml_str).unwrap();
    assert_eq!(cfg.server.listen, "127.0.0.1:15722");
    assert_eq!(cfg.failover.status, vec![408, 429, 500, 502, 503, 504]);
    assert_eq!(cfg.mapped_models["deepseek-v4.1-flash"].chain(Protocol::Responses).len(), 1);
    assert_eq!(cfg.agents.dsh.profiles, vec!["tui"]);
}

#[test]
fn validation_catches_dangling_references() {
    // target 指向不存在的 provider；enabled agent 引用不存在的 mapped_model；
    // 空链；roles 指向未勾选的模型 —— 四条各产生一个 ValidationError。
}

#[test]
fn save_then_load_roundtrips() {
    // write to tempdir, load, assert equality with original
}

#[test]
fn reload_keeps_old_config_on_parse_error() {
    // 写入合法配置到临时文件并 reload；再写入非法 TOML，reload 返回 Err，share.load() 仍是旧配置
}
```

- [ ] **Step 2: 运行确认失败**

Run: `cargo test -p mix-core config::`
Expected: FAIL

- [ ] **Step 3: 实现类型与读写**

`Config::save` 用 `toml::to_string_pretty`，写入 `path.with_extension("toml.tmp")` 后 `fs::rename`。`reload_shared` 用 `ArcSwap::store` 仅在校验通过时执行。`validate` 检查：target.provider 存在；enabled agent 的每个 `mapped_models` 存在；每个 mapped_model 至少一条非空链；enabled agent 的 roles 值存在于该 agent 的 `mapped_models` 中；`keys.preset` 之外的动作名合法（交给 Task 15 的常量表，此处跳过）。校验不做脚本编译（Task 12 接入 Scripts）。

- [ ] **Step 4: 通过并提交**

Run: `cargo test -p mix-core config::` → PASS
```bash
git add -A && git commit -m "feat(core): config model with validation, atomic save and shared reload"
```

---

### Task 3: 供应商探测（协议 + 模型清单）

**Files:**
- Create: `crates/mix-core/src/probe.rs`
- Modify: `crates/mix-core/src/lib.rs`
- Test: 同文件 + `crates/mix-core/tests/probe_http.rs`（用 `wiremock` 或自建 axum 假上游；本计划用 axum，dev-dependency）

**Interfaces:**
- Consumes: `Provider`, `Protocol`
- Produces:
  - `ModelInfo { pub id: String, pub display_name: Option<String>, pub context_window: Option<u64>, pub protocols: Option<BTreeSet<Protocol>> }`（`protocols` 来自 `/models` 的 `supported_endpoints` 映射：`/messages`→Messages，`/responses`→Responses，`/chat/completions`→Chat）
  - `ProbeReport { pub protocols: BTreeSet<Protocol>, pub models: Vec<ModelInfo>, pub models_error: Option<String> }`
  - `pub async fn probe_provider(p: &Provider, client: &reqwest::Client) -> ProbeReport`
  - `pub fn provider_base(p: &Provider, protocol: Protocol) -> &str`（`base_url_overrides` 优先，去尾 `/`）
  - `pub fn auth_headers(p: &Provider, protocol: Protocol) -> Vec<(&'static str, String)>`（`auth_header` 指定时用它；默认 Messages → `x-api-key` + `anthropic-version: 2023-06-01`，其余 → `authorization: Bearer`）
  - `ProbeCache`：`BTreeMap<String, ProbeReport>`，`pub fn load(path)/save(path)`（`capabilities.json`，删除可重建，不参与校验）

- [ ] **Step 1: 写失败测试（假上游）**

`tests/probe_http.rs`：起两个 axum 服务——
- `full`：`/messages`、`/responses`、`/chat/completions` 对 `POST {}` 返回 400 `{"error":{"message":"invalid model"}}`；`/models` 返回两条模型，其中一条带 `supported_endpoints:["/messages"]`。
- `partial`：只有 `/chat/completions`（返回 400），其它路径 404；`/models` 返回 401。

断言：
```rust
assert_eq!(report.protocols, [Messages, Responses, Chat].into());
assert_eq!(report.models.len(), 2);
assert!(report.models[0].protocols == Some([Messages].into()));
// partial:
assert_eq!(report.protocols, [Chat].into());
assert!(report.models_error.is_some());
```

- [ ] **Step 2: 运行确认失败**（`cargo test -p mix-core --test probe_http`）

- [ ] **Step 3: 实现探测**

对三个协议各发 `POST {base}{suffix}`，body `{}`，头按 `auth_headers`，超时 10s：404 → 不支持；其它任意状态（含 400/401/403/422）→ 支持；传输错误/5xx → 不计入支持（留给下次）。`GET {base}/models` 解析 `{"data":[{"id","display_name"?,"context_window"?,"supported_endpoints"?}]}`；失败时 `models_error = Some(...)`，模型为空。

- [ ] **Step 4: 通过并提交**

Run: `cargo test -p mix-core --test probe_http` → PASS
```bash
git commit -am "feat(core): provider protocol and model probing"
```

---

### Task 4: 路由与暴露集合

**Files:**
- Create: `crates/mix-core/src/route.rs`
- Modify: `crates/mix-core/src/lib.rs`
- Test: 同文件

**Interfaces:**
- Consumes: `Config`, `Protocol`, `MappedModel::chain`
- Produces:
  - `pub fn exposed_models(cfg: &Config) -> BTreeSet<String>`（所有 enabled agent 的 `mapped_models` 并集，过滤掉配置里不存在的）
  - `pub fn normalize_model_id(raw: &str) -> &str`（去掉尾部 `[...]` 后缀，如 `deepseek-v4.1-flash[1m]` → `deepseek-v4.1-flash`；无后缀原样返回）
  - `pub fn resolve(cfg: &Config, protocol: Protocol, raw_model: &str) -> Option<Vec<ResolvedTarget>>`
  - `ResolvedTarget { pub provider: String, pub model: String }`（保持链顺序）
  - `pub fn exposed_models_for(cfg: &Config, protocol: Protocol) -> Vec<(String, Option<u64>)>`（(模型 id, context_window)，该协议链非空才包含）
  - `pub fn model_not_exposed_error(available: &[String]) -> String`

- [ ] **Step 1: 写失败测试（含 Review Focus #1）**

```rust
#[test]
fn resolves_suffix_and_keeps_chain_order() {
    // 配置：mapped_model "m1" responses 链 [p1/m1, p2/m1]
    // agent codex enabled 勾选 ["m1"]
    let targets = resolve(&cfg, Protocol::Responses, "m1[1m]").unwrap();
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].provider, "p1");
    assert_eq!(targets[1].provider, "p2");
    assert_eq!(resolve(&cfg, Protocol::Responses, "m1[1m]").unwrap()[0].model, "m1");
}

#[test]
fn disabled_agent_models_are_hidden() {
    // 只有 dsh enabled 且勾 m1 → resolve(m1) 有值；把 dsh disabled 后 resolve(m1) 为 None
}

#[test]
fn protocol_without_chain_is_not_exposed() {
    // m1 只有 responses 链 → exposed_models_for(Messages) 不含 m1
}
```

- [ ] **Step 2: 运行确认失败，Step 3: 实现，Step 4: 通过**

Run: `cargo test -p mix-core route::`

- [ ] **Step 5: 提交** `feat(core): routing and exposed model set`

---

### Task 5: SQLite 日志库

**Files:**
- Create: `crates/mix-core/src/logstore.rs`
- Modify: `crates/mix-core/src/lib.rs`
- Test: 同文件（`tempfile` dev-dependency）

**Interfaces:**
- Produces:
  - `RequestRecord { request_id, started_at_ms: i64, protocol: Protocol, external_model: String, stream: bool, status_code: i32, final_provider: Option<String>, final_model: Option<String>, attempts: u32, failover: bool, input_tokens: Option<i64>, output_tokens: Option<i64>, cache_read_tokens: Option<i64>, cache_creation_tokens: Option<i64>, latency_ms: Option<i64>, first_token_ms: Option<i64>, duration_ms: i64, error_message: Option<String>, client: Option<String>, session_id: Option<String> }`
  - `AttemptRecord { request_id: String, attempt: u32, provider: String, model: String, status_code: Option<i32>, outcome: String, error_message: Option<String>, first_token_ms: Option<i64>, duration_ms: i64 }`
  - `LogStore { pub fn open(path: &Path) -> Result<Self> }`（创建表、`PRAGMA journal_mode=WAL`）；`pub fn writer(&self) -> LogWriter`（`Clone`，内部 `std::sync::mpsc::Sender<LogItem>`）；`LogWriter::request(&self, r: &RequestRecord)`、`LogWriter::attempt(&self, a: &AttemptRecord)`（非阻塞，满则丢弃并计数）
  - 查询：`pub fn recent(&self, limit: usize, filter: &LogFilter) -> Result<Vec<RequestRow>>`；`LogFilter { protocol: Option<Protocol>, model: Option<String>, provider: Option<String>, status: Option<i32>, failover_only: bool, since_ms: Option<i64>, text: Option<String> }`；`pub fn attempts(&self, request_id: &str) -> Result<Vec<AttemptRow>>`；`pub fn stats_since(&self, since_ms: i64) -> Result<Stats>`（`Stats { total, ok, failover, avg_first_token_ms: Option<f64> }`）；`pub fn prune(&self, before_ms: i64) -> Result<usize>`
  - 表结构照 spec §10.1（`requests`、`attempts`，索引名同 spec）。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn writes_and_queries_requests_with_attempts() {
    // open temp db; writer.request(...); writer.attempt(...)x2; drop writer; flush
    // recent(10, default filter) == 1; failover == true; attempts(id).len() == 2
    // stats_since(0).total == 1; avg_first_token_ms == Some(120.0)
}

#[test]
fn filter_by_model_and_status() { /* ... */ }

#[test]
fn prune_removes_old_rows() { /* insert 2, prune(before = now), remaining 0 */ }
```

- [ ] **Step 2: 确认失败，Step 3: 实现**

后台线程持有 `rusqlite::Connection`，循环 `recv`；`LogStore` 的查询方法用独立只读连接（`open_with_flags(SQLITE_OPEN_READ_ONLY)`）。`flush()` 提供测试同步（发送 `LogItem::Flush(Sender<()>)`）。

- [ ] **Step 4: 通过并提交** `feat(core): sqlite request log store`

---

### Task 6: axum 骨架 + 非流式 Messages 单供应商透传 + 头改写

**Files:**
- Create: `crates/mix-server/Cargo.toml`, `src/lib.rs`, `src/auth.rs`, `src/headers.rs`, `src/errors.rs`, `src/handlers.rs`, `src/forward.rs`（先只实现非流式单目标直通）
- Test: `tests/forward.rs` + `tests/common/mod.rs`

**Interfaces:**
- Consumes: `Config`, `SharedConfig`, `resolve`, `LogStore`, `probe::provider_base/auth_headers`
- Produces:
  - `AppState { pub config: SharedConfig, pub http: reqwest::Client, pub logs: LogStore }`（`Clone`）
  - `pub fn router(state: AppState) -> axum::Router`
  - `pub async fn start(state: AppState, listen: &str) -> std::io::Result<ServerHandle>`；`ServerHandle { pub addr: SocketAddr, pub shutdown: tokio::sync::oneshot::Sender<()>, pub join: tokio::task::JoinHandle<()> }`
  - `forward::buffer_target(state, protocol, target: &ResolvedTarget, body: &serde_json::Value, inbound_headers: &HeaderMap) -> Result<BufferedUpstream, ForwardError>`；`BufferedUpstream { status: StatusCode, headers: HeaderMap, body: Bytes, first_token_ms: Option<u64>, duration_ms: u64 }`
  - `headers::outbound_headers(provider: &Provider, protocol, inbound: &HeaderMap) -> HeaderMap`：剔除 `host`、`content-length`、`authorization`、`x-api-key`；保留 `anthropic-*`、`openai-*`、`x-*`、`user-agent`（追加 ` mix-llm-proxy/<ver>`）；按 `probe::auth_headers` 重设鉴权。
  - 路由：`POST /v1/messages`、`GET /v1/models`（其余两协议端点先 501）。`/v1/models` 返回 `{"object":"list","data":[{"id","object":"model","display_name"?, "context_window"?}]}`，取 `exposed_models` 并集。
  - `handlers::proxy` 用 `state.config.load()` 取快照；模型未暴露 → 400，body `{"type":"error","error":{"type":"invalid_request_error","message":<含可用模型>,"code":"invalid_model"}}`。

- [ ] **Step 1: 写失败测试（假上游 + Review Focus #5）**

`tests/common/mod.rs`：`async fn fake_upstream(script: Script) -> (SocketAddr, Arc<Mutex<Vec<RecordedRequest>>>)`，`Script` 为 `Vec<ScriptedResponse>`（状态码 + body + 是否 SSE）；记录收到的 path、头、body。

`tests/forward.rs`：
```rust
#[tokio::test]
async fn messages_non_stream_rewrites_model_and_forwards_beta_header() {
    // 假上游记下请求；客户端发 POST /v1/messages {"model":"m1","messages":[]}
    // 头含 anthropic-beta: x, x-opencode-session: s, host: bad, content-length: 999
    // 断言：上游收到 model == 远端名 "m1-remote"；anthropic-beta 在；x-opencode-session 在；
    //       host 不在；content-length == 实际长度；authorization 被换成上游 key
    // 响应原样返回；logs.recent() 有一条 status 200
}
```

- [ ] **Step 2: 确认失败，Step 3: 实现**

`buffer_target` 发 `POST {base}{suffix}`，body 为已改 `model` 的 Value；超时 `non_stream_timeout_ms`；`first_token_ms` 对非流式记为 `None`（首字节无意义，duration 有用）。日志写入在 handler 完成时进行。

- [ ] **Step 4: 通过并提交** `feat(server): axum skeleton with messages passthrough and headers`

---

### Task 7: Responses / Chat 非流式端点

**Files:**
- Modify: `src/handlers.rs`, `src/lib.rs`, `src/errors.rs`
- Test: `tests/forward.rs`（追加）

**Interfaces:**
- Produces: `errors::protocol_error(protocol, status: StatusCode, code: &str, message: &str) -> (StatusCode, Json<Value>)`——Messages 形如 `{"type":"error","error":{...}}`，Responses/Chat 形如 `{"error":{...}}`。

- [ ] **Step 1: 写失败测试**

```rust
#[tokio::test]
async fn responses_and_chat_endpoints_forward() { /* 两协议各一次 200，断言路径 /responses、/chat/completions */ }

#[tokio::test]
async fn unknown_model_returns_protocol_shaped_400() {
    // Messages: body["type"]=="error"；Chat: body["error"]["code"]=="invalid_model"
}
```

- [ ] **Step 2: 确认失败，Step 3: 实现（三个 handler 共用 `handlers::proxy(state, protocol, headers, body)`）**

- [ ] **Step 4: 通过并提交** `feat(server): responses and chat endpoints`

---

### Task 8: SSE 分类与 usage 提取

**Files:**
- Create: `crates/mix-core/src/sse.rs`
- Modify: `crates/mix-core/src/lib.rs`
- Test: 同文件

**Interfaces:**
- Produces:
  - `pub enum SseClass { Content, Meta, Error(String), Ignore }`
  - `pub fn classify(protocol: Protocol, event: Option<&str>, data: &str) -> SseClass`
  - `pub struct Usage { pub input_tokens: Option<i64>, pub output_tokens: Option<i64>, pub cache_read_tokens: Option<i64>, pub cache_creation_tokens: Option<i64> }`
  - `pub fn extract_usage(protocol: Protocol, json: &serde_json::Value) -> Option<Usage>`（Messages: `message.usage` 或顶层 `usage`；Responses: `response.usage`（`input_tokens`/`output_tokens`/`input_tokens_details.cached_tokens`）；Chat: 顶层 `usage`（`prompt_tokens`/`completion_tokens`/`prompt_tokens_details.cached_tokens`））
  - `pub fn extract_error_message(protocol: Protocol, json: &Value) -> Option<String>`（`error.message` / `error` 为字符串 / `message`）
  - `pub struct SseSplitter`：`pub fn push(&mut self, bytes: &[u8]) -> Vec<SseEvent>`；`SseEvent { event: Option<String>, data: String }`（按 `\n\n` 分帧，容忍 `\r\n`）

映射规则：
- Messages：`event == "error"` → Error；`content_block_delta`（`text_delta|thinking_delta|input_json_delta`）→ Content；`message_start`/`message_delta`/`message_stop` → Meta；其余 Ignore。
- Responses：`response.output_text.delta`、`response.function_call_arguments.delta`、`response.reasoning_summary_text.delta`、`response.reasoning_text.delta` → Content；`response.failed` / `error` → Error；`response.completed`/`response.created`/`response.in_progress` → Meta；其余 Ignore。
- Chat：data 为 `[DONE]` → Meta；JSON 含 `choices[0].delta` 且其含 `content|reasoning_content|tool_calls` 非空 → Content；含顶层 `error` → Error；仅含 `usage` → Meta；其余 Ignore。

- [ ] **Step 1: 写失败测试**（三种协议各 3 条：内容事件、错误事件、usage；`SseSplitter` 分帧含分片写入）
- [ ] **Step 2-4: 失败 → 实现 → 通过** `cargo test -p mix-core sse::`
- [ ] **Step 5: 提交** `feat(core): sse classification and usage extraction`

---

### Task 9: 流式透传与提交点

**Files:**
- Modify: `src/forward.rs`, `src/handlers.rs`
- Test: `tests/forward.rs`（追加，含 Review Focus #3）

**Interfaces:**
- Produces:
  - `pub enum UpstreamBody { Buffered(BufferedUpstream), Stream(StreamingUpstream) }`
  - `StreamingUpstream { pub status: StatusCode, pub headers: HeaderMap, pub events: tokio::sync::mpsc::Receiver<Result<SseEvent, ForwardError>>, pub first_token_ms: Option<u64> }`（由后台 task 驱动）
  - `forward::stream_target(state, protocol, target, body, inbound_headers, commit_tx: oneshot::Sender<()>) -> Result<StreamingUpstream, ForwardError>`：读到第一个 `SseClass::Content` 事件时发送 commit，之后不再缓冲。
  - Handler：`stream == true` 时以 `Transfer-Encoding: chunked` 透传；`Content-Type: text/event-stream` 保留上游值。
  - Chat 流式 usage 注入：若 `server.inject_stream_usage` 且 provider 未关闭且请求体无 `stream_options`，写入 `stream_options: {"include_usage": true}`。

- [ ] **Step 1: 写失败测试**

```rust
#[tokio::test]
async fn stream_passes_events_and_extracts_usage() { /* 假上游发 message_start + text_delta + message_delta；客户端收到全部字节；日志 usage.output_tokens == 5 */ }

#[tokio::test]
async fn non_json_200_body_is_passed_through() {
    // 假上游 200 text/html "<html>oops</html>"；客户端 body 原样；日志 status 200，usage 全 None，无 panic（Review Focus #3）
}

#[tokio::test]
async fn chat_stream_injects_include_usage() { /* 上游收到 body.stream_options.include_usage == true */ }

#[tokio::test]
async fn client_disconnect_cancels_upstream() {
    // 客户端 body 流 drop；上游 task 在 1s 内收到取消（假上游用 Drop guard 记录）(Review Focus #2)
}
```

- [ ] **Step 2-4: 失败 → 实现 → 通过**

提交点实现要点：handler 不直接写客户端，而是把 `StreamingUpstream.events` 包成 `axum::body::Body::from_stream`，在首个 Content 事件前若有 Error 则丢弃并触发故障转移（Task 11 接入；本任务先原样把错误发下去）。

- [ ] **Step 5: 提交** `feat(server): streaming passthrough with commit point`

---

### Task 10: 故障转移执行器（状态码判定）

**Files:**
- Modify: `src/forward.rs`、`src/handlers.rs`
- Test: `tests/forward.rs`（追加）

**Interfaces:**
- Produces:
  - `pub struct AttemptLog { pub attempt: u32, pub provider: String, pub model: String, pub status_code: Option<i32>, pub outcome: &'static str, pub error_message: Option<String>, pub first_token_ms: Option<i64>, pub duration_ms: i64 }`
  - `forward::execute(state, protocol, raw_model, inbound_headers, body: Value) -> Result<FinalResponse, FinalError>`
    - 取快照与 `resolve`；无目标 → 400 invalid_model。
    - 依次尝试（受 `circuit` 与 `max_attempts` 约束）：成功返回 `FinalResponse { upstream, attempts: Vec<AttemptLog> }`；流式在提交点前失败可继续下一目标；提交后失败返回已部分流（`FinalResponse` 带 `committed: true`）。
    - 全部耗尽 → `FinalError { status: 503, protocol, attempts }`；若最后错误是 4xx 不可转移类 → 原样返回该 4xx。
  - 判定：传输错误/连接超时/首字节超时 → transfer；`status ∈ failover.status` → transfer；`401/403` 且 `transfer_on_401_403` → transfer；其它 4xx → 停止并原样返回。
- 日志：每个 attempt 一行，最终 request 一行（`failover = attempts > 1`）。

- [ ] **Step 1: 写失败测试**

```rust
#[tokio::test]
async fn fails_over_on_500_to_second_target() {
    // 链 [p1, p2]；p1 返回 500，p2 返回 200；客户端看到 p2 的 body；
    // logs: request.final_provider=="p2"，attempts==2，failover==true；attempts 表 2 行 outcome ["http_status","success"]
}

#[tokio::test]
async fn does_not_fail_over_on_400() { /* p1 400 → 客户端收到 400；只 1 次尝试 */ }

#[tokio::test]
async fn fails_over_on_401_when_configured() { /* transfer_on_401_403=true → 尝试 p2 */ }

#[tokio::test]
async fn stream_failure_before_first_content_fails_over() {
    // p1 返回 200 SSE，含 error 事件；p2 正常；客户端只收到 p2 的事件流
}
```

- [ ] **Step 2-4: 失败 → 实现 → 通过**
- [ ] **Step 5: 提交** `feat(server): failover executor with status-based decisions`

---

### Task 11: Rhai 脚本判定

**Files:**
- Create: `crates/mix-core/src/script.rs`
- Modify: `src/forward.rs`、`src/config.rs`（校验接入）
- Test: `crates/mix-core/src/script.rs` + `tests/forward.rs`（追加）

**Interfaces:**
- Produces:
  - `pub struct Scripts { compiled: BTreeMap<String, rhai::AST>, default: Option<rhai::AST> }`
  - `Scripts::compile(cfg: &Config) -> Result<Scripts, Vec<ValidationError>>`（键为 mapped_model 名）
  - `pub struct ScriptInput<'a> { pub status: u16, pub error_message: &'a str, pub body: &'a str, pub headers: &'a [(String, String)], pub provider: &'a str, pub model: &'a str, pub attempt: u32, pub first_token_ms: i64 }`
  - `Scripts::should_transfer(&self, mapped_model: &str, input: &ScriptInput) -> ScriptDecision`；`ScriptDecision { Transfer(bool), FromScript(bool), Error(Option<String>) }`——无脚本时 `Transfer(false)`；脚本返回 true → `Transfer(true), FromScript(true)`；脚本报错/超时 → `Transfer(false), Error(Some(..))`。
  - 引擎限制：`Engine::new()` + `set_max_operations(100_000)`；`on_progress` 超 10ms 返回 false 中止。
  - 作用域变量名与 spec §9.4 一致（`status`、`error_message`、`body`、`headers`、`provider`、`model`、`attempt`、`first_token_ms`；`headers` 为 `rhai::Map`）。
  - 转移语义：脚本仅裁决「内容类」条件（2xx 且提交前 SSE error 已默认转移的基础上，脚本可额外触发或抑制）；状态码/传输判定不受脚本影响。实现为 `if script.transfer { transfer } else { default_content_decision }`，其中 `default_content_decision` 对 2xx 且提交前 SSE error 为 true。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn script_transfers_on_status_or_body() {
    let s = Scripts::from_source("status == 500 || body.contains(\"overloaded\")").unwrap();
    assert!(s.should_transfer("m", &input_with(500, "")).transfer);
    assert!(s.should_transfer("m", &input_with(200, "overloaded")).transfer);
    assert!(!s.should_transfer("m", &input_with(200, "ok")).transfer);
}

#[test]
fn script_error_does_not_transfer_and_reports() {
    let s = Scripts::from_source("this is not rhai").err(); // compile error at config validation
    // 运行期报错（如 body.foo() 类型错误）→ transfer=false 且 Error 为 Some
}

#[test]
fn script_timeout_is_bounded() {
    // 脚本 `let x = 0; loop { x += 1; }`（或近似死循环）→ 在 <1s 内返回 false
}
```

`tests/forward.rs` 追加：`script_triggered_failover_on_body_text`（p1 200 且 body 含 `"rate limited"`，脚本命中 → p2）。

- [ ] **Step 2-4: 失败 → 实现 → 通过**
- [ ] **Step 5: 提交** `feat(core): rhai failover scripts`

---

### Task 12: 熔断器

**Files:**
- Create: `crates/mix-core/src/circuit.rs`
- Modify: `src/lib.rs`、`src/forward.rs`
- Test: `crates/mix-core/src/circuit.rs` + `tests/forward.rs`

**Interfaces:**
- Produces:
  - `pub struct Circuits { ... }`，`Circuits::new(&FailoverConfig)`,
  - `pub fn is_open(&self, provider: &str, now: Instant) -> bool`
  - `pub fn record_success(&mut self, provider: &str, now: Instant)`
  - `pub fn record_failure(&mut self, provider: &str, now: Instant)`
  - `pub fn state(&self, provider: &str, now: Instant) -> CircuitView`（`Closed | Open { until: Instant } | HalfOpen`）——TUI 用；`pub fn last_error(&self, provider) -> Option<String>`
  - 半开：冷却结束后第一次 `is_open` 返回 false 且标记探测中；探测成功关闭，失败重新打开。
  - 状态存于 `std::sync::Mutex<Circuits>`，`AppState` 持有；重启清零。
- 转发：跳过 `is_open` 的 provider；**链上全部打开时直接返回 503 归一化错误**，不发起上游请求（含最后错误列表）。
- 日志 attempt outcome 增加 `"circuit_open"`。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn opens_after_consecutive_failures_and_recovers_half_open() { /* 4 次失败 → open；冷却后 is_open false（half-open）；失败→open；成功→closed */ }

#[test]
fn opens_on_error_rate_with_min_requests() { /* 10 次中 7 次失败 → open；不足 10 次不评估错误率 */ }
```

`tests/forward.rs` 追加：
```rust
#[tokio::test]
async fn all_targets_open_returns_503_without_upstream_call() { /* 先打满 4 次失败，再请求；假上游请求计数不增加；body 含每个 provider 的最后错误 */ }
```
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(core): circuit breaker`

---

### Task 13: 二进制入口（serve + TUI 占位）

**Files:**
- Create: `crates/mix-llm-proxy/Cargo.toml`, `src/main.rs`；`crates/mix-tui/Cargo.toml`, `src/lib.rs`（先只打印占位）

**Interfaces:**
- Produces:
  - `mix-llm-proxy` clap：默认子命令 `tui`、`serve [--config PATH] [--port N]`、`config-path`、`probe <provider>`（打印探测结果）。
  - `mix_tui::run(config_path: PathBuf) -> anyhow::Result<()>`（本任务仅初始化日志并立即返回）。
  - `serve`：读配置 → `LogStore::open` → `Server::start` → 等 Ctrl+C。

- [ ] **Step 1: 写失败测试**（`crates/mix-llm-proxy/tests/cli.rs`：`config-path` 输出以 `/config.toml` 结尾；`serve` 在缺配置时退出码非 0 且 stderr 含 `config`）
- [ ] **Step 2-4: 失败 → 实现 → 通过**
- [ ] **Step 5: 提交** `feat(bin): clap entry with serve and placeholder tui`

---

### Task 14: TUI 终端宿主与外壳

**Files:**
- Create: `crates/mix-tui/src/lib.rs`（终端宿主）、`src/app.rs`、`src/keys.rs`、`src/state.rs`
- Modify: `crates/mix-llm-proxy/src/main.rs`（调用 `mix_tui::run`）
- Test: `crates/mix-tui/tests/render.rs` 用 `nsh_platform_tui` 的 `TestBackend`

**Interfaces:**
- Produces:
  - `pub fn run(config_path: PathBuf) -> anyhow::Result<()>`：crossterm 进 alternate screen + raw mode；`AppOptions { wake: Some(broadcast->Redraw), limits: Limits::standalone(), ..Default::default() }`；`AppView::new` → `view.load(App::Rust(Root::of::<App>()))` → `nsh_platform_tui::run_app(&mut terminal, &mut view, poll)`；退出恢复终端。
  - `pub enum Page { Overview, Providers, Models, Agents, Logs, Settings }`，`pub static PAGES: [(Page, &str); 6]`（中文标题）。
  - `pub struct UiState`：signals `page: Signal<Page>`、`draft: Signal<Config>`、`status_message: Signal<Option<String>>`、`server_events` 排空器。
  - `#[component] pub fn App() -> impl IntoElement`：页头（运行状态/端口/uptime）、标签栏（`on_press` 切换）、内容区按 Page 分发、底部状态栏（当前预设的快捷键提示）。
  - `keys.rs`：`pub fn bind_preset(state: &UiState)`；预设表 `traditional` / `vim` 的 `(动作名, 键列表)`；`[keys.bindings]` 覆盖合并；动作常量表 `pub const ACTIONS: &[&str]`。
  - 关键动作：`list.up/down/top/bottom`、`page.next/prev`、`item.edit/add/delete`、`item.move_up/move_down`、`save`、`refresh`、`agent.apply`、`agent.revert`、`logs.pause/follow`、`help`、`quit`。
  - `state.rs`：`pub fn start_server(shared: SharedConfig, logs: LogStore, config_path: PathBuf) -> ServerHandleBundle`（后台线程 tokio runtime）；`UiState::drain_events()`；`Config` 文件 mtime 监听线程 → `ConfigReloaded` 事件。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn renders_header_tabs_and_status_bar() {
    // TestBackend 100x30；load Root::of::<App>()；draw 直到出现 "概览"、"供应商"、"映射模型"、"日志"、"q 退出"
}

#[test]
fn key_preset_maps_actions() {
    assert_eq!(keys::binding("traditional", "list.down"), vec!["down"]);
    assert_eq!(keys::binding("vim", "list.down"), vec!["j"]);
    // 覆盖：bindings["list.down"]=["x"] → binding == ["x"]
}
```

- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(tui): terminal host, shell, configurable key presets`

---

### Task 15: 供应商页

**Files:**
- Create: `crates/mix-tui/src/pages/providers.rs`
- Test: `crates/mix-tui/tests/render.rs`（追加）

**Interfaces:**
- Consumes: `UiState.draft`、`probe_provider`（经后台任务）、`Page`
- Produces: `pub fn providers_page(state: &UiState) -> impl IntoElement`；列表行显示「名称 · base · 协议徽标 · 熔断状态」；`a` 新增（名称/base/sk 三个输入框），`Enter` 编辑，`d` 删除（二次确认），`r` 重新探测（结果写回 `ProbeCache` 并显示模型数）。

- [ ] **Step 1: 写失败测试**（渲染含两个供应商名称与 base；探测缓存命中时显示 `messages,responses,chat`）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(tui): providers page`

---

### Task 16: 映射模型页

**Files:**
- Create: `crates/mix-tui/src/pages/mapped_models.rs`；Modify: `src/state.rs`（探测模型缓存读取）
- Test: `crates/mix-tui/tests/render.rs`（追加）

**Interfaces:**
- Produces: `pub fn mapped_models_page(state: &UiState) -> impl IntoElement`：左侧模型列表；右侧按协议三栏，每栏目标链列表 `provider / model`；`J/K` 上移/下移（数组重排）；`a` 添加目标（先选 provider，再从该 provider 的探测模型里选，支持手输）；`d` 删除目标；底部 `failover_script` 编辑区（多行文本框）。
- 与 `UiConfig` 无关；操作 `draft.mapped_models[name].{protocol}`。

- [ ] **Step 1: 写失败测试**（渲染显示 `opendesign / deepseek-v4.1-flash`；`J` 后顺序交换）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(tui): mapped models page with reorderable chains`

---

### Task 17: Agent 页

**Files:**
- Create: `crates/mix-tui/src/pages/agents.rs`
- Test: `crates/mix-tui/tests/render.rs`（追加）

**Interfaces:**
- Produces: `pub fn agents_page(state: &UiState) -> impl IntoElement`：三个 agent 区块。
  - codex/dsh：`enabled` 开关、`mapped_models` 多选列表、`roles`（codex 只有 `default`；dsh 为 `default` + `profiles` 多选）。
  - claude：只读，显示「不代理 Claude」与四个角色行（禁用态）。
  - 「应用 / 还原」按钮对 codex、dsh 可用；claude 按钮 disabled。
  - 状态徽标：已应用 / 待应用 / 漂移（数据来自 `state.rs` 的 `takeover_status`）。

- [ ] **Step 1: 写失败测试**（claude 区块含「不代理」且两个按钮不可按；codex 勾选两个模型时渲染两行）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(tui): agents page`

---

### Task 18: 日志页与概览页

**Files:**
- Create: `crates/mix-tui/src/pages/logs.rs`, `src/pages/overview.rs`
- Test: `crates/mix-tui/tests/render.rs`（追加）

**Interfaces:**
- Produces:
  - `logs_page`：最近 200 条（`LogStore::recent`，每 500ms 刷新，`logs.pause` 暂停）；过滤条（协议/模型/状态/仅转移/文本）；`Enter` 打开详情（attempts 列表）；顶部统计（今日总数/成功率/平均首字/转移数）。
  - `overview_page`：运行状态、监听地址、暴露模型数与协议数、各 agent 接管状态、今日统计、最近 3 条错误。

- [ ] **Step 1: 写失败测试**（预置 3 条日志后渲染出模型名与状态码；overview 显示监听地址）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(tui): logs and overview pages`

---

### Task 19: 设置页与保存/热重载

**Files:**
- Create: `crates/mix-tui/src/pages/settings.rs`；Modify: `src/app.rs`（保存动作）、`src/state.rs`
- Test: `crates/mix-tui/tests/render.rs` + `crates/mix-core/src/config.rs`（已覆盖保存）

**Interfaces:**
- Produces: `settings_page`：端口、四个超时、`inject_stream_usage`、熔断五项、按键预设、语言、日志保留天数。`save` 动作：`draft.validate()` → 失败则状态栏显示第一条错误且不写盘；成功则 `Config::save(config_path)`，服务器线程经文件监听热重载，状态栏显示「已保存」。

- [ ] **Step 1: 写失败测试**（改端口后 `save`，重新 `Config::load` 断言端口已变；非法配置 save 不写盘）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(tui): settings page with validated save`

---

### Task 20: Agent 接管 —— codex

**Files:**
- Create: `crates/mix-core/src/takeover/mod.rs`, `src/takeover/codex.rs`, `src/takeover/backup.rs`
- Modify: `src/lib.rs`
- Test: `src/takeover/codex.rs`（tempdir）

**Interfaces:**
- Produces:
  - `pub const ROUTE_NAME: &str = "mix-llm-proxy";`
  - `pub enum TakeoverStatus { Applied, PendingApply, Drifted, Conflict(String), NotInstalled }`
  - `pub struct TakeoverPaths { pub home: PathBuf }`（测试注入；默认 `~`）
  - `pub fn desired_codex(cfg: &Config, base: &str) -> CodexDesired { model_provider: "mix-llm-proxy", model: Option<String>(roles["default"]), provider_table }`
  - `pub fn apply_codex(paths: &TakeoverPaths, cfg: &Config) -> Result<TakeoverReport>`：用 `toml_edit` 读 `~/.codex/config.toml`；在托管块 `# BEGIN mix_llm_proxy managed` / `# END mix_llm_proxy managed` 内写 `[model_providers.mix-llm-proxy]`（`base_url = http://127.0.0.1:<port>/v1`、`wire_api = "responses"`、`requires_openai_auth = false`、`experimental_bearer_token = <inbound_token 或 "PROXY_MANAGED">`）；顶层 `model_provider`/`model` 冲突检测：若已有非我方值 → 返回 `Conflict`，不写。
  - `pub fn revert_codex(paths) -> Result<()>`：删除托管块与两个顶层键（仅当值指向我们时）。
  - `pub fn status_codex(paths, cfg) -> TakeoverStatus`
  - `backup::save(paths, agent: &str, file: &Path) -> Result<PathBuf>`（`~/.mix_llm_proxy/backups/<agent>-<ts>-<filename>`，保留 20 份）；`backup::latest(paths, agent, filename) -> Option<PathBuf>`。
  - 测试用 `MIX_LLM_PROXY_HOME` 与 `CODEX_HOME` 指向 tempdir。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn apply_writes_managed_block_and_is_idempotent() { /* 写两次，配置里托管块只一份 */ }

#[test]
fn apply_refuses_top_level_conflict() { /* 现有 model_provider="ccr" → Conflict，文件未变 */ }

#[test]
fn revert_restores_previous_content_exactly() { /* apply 后 revert，字节等于原始 */ }
```

- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(core): codex config takeover`

---

### Task 21: Agent 接管 —— dsh

**Files:**
- Create: `src/takeover/dsh.rs`
- Modify: `src/takeover/mod.rs`
- Test: `src/takeover/dsh.rs`（tempdir 伪造 profile）

**Interfaces:**
- Produces:
  - `pub fn apply_dsh(paths: &TakeoverPaths, cfg: &Config) -> Result<Vec<TakeoverReport>>`：对 `cfg.agents.dsh.profiles` 每个 profile：
    1. `~/.dsh/profiles/<p>/cordis.patch.yml`：`serde_yaml` 读为 `Vec<serde_yaml::Value>`；若原文含非注释 `!!js` → `Conflict`；否则改/插入 `id: llm-pi-ai` 的 `config.providers.mix-llm-proxy`（`api: anthropic-messages`、`baseURL: http://127.0.0.1:<port>/v1`、`apiKeyEnv: MIX_LLM_PROXY_API_KEY`、`models: [{id, name?, contextWindow?}]`，模型为该 agent 勾选的 mapped_models）与 `id: agent-default-model` 的 `config.{provider: "mix-llm-proxy", model: <roles.default>}`。整体重写。
    2. `~/.dsh/.credentials.yaml`：YAML 顶层 `records` 下写 `MIX_LLM_PROXY_API_KEY`（形如 `{kind: api-key, payload: {value: <token>}}`；若现有文件用 env-var 形式则照其结构，测试文件按此形状构造）。权限 0600。
    3. `~/.dsh-tui/model.json`：`{"provider":"mix-llm-proxy","model":<roles.default>}`。
    - 三处文件写前各自备份；`revert_dsh` 从备份恢复。
  - `pub fn status_dsh(paths, cfg) -> TakeoverStatus`

- [ ] **Step 1: 写失败测试**（apply 后 patch 含 route、baseURL 以 `/v1` 结尾、models 非空；`model.json` provider 正确；revert 后与原始字节一致；含 `!!js` 的 patch → Conflict 且未写）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat(core): dsh takeover (patch, credentials, model.json)`

---

### Task 22: 启动自检与接管动作接线

**Files:**
- Modify: `src/takeover/mod.rs`、`crates/mix-tui/src/pages/agents.rs`、`src/state.rs`、`crates/mix-llm-proxy/src/main.rs`
- Test: `crates/mix-core/tests/takeover_status.rs`

**Interfaces:**
- Produces:
  - `takeover::status_all(paths, cfg) -> BTreeMap<AgentKind, TakeoverStatus>`；`AgentKind { Codex, Dsh, Claude }`；claude 恒为 `NotInstalled` 并带备注。
  - `takeover::apply(paths, cfg, kind) -> Result<()>` 对 claude 返回 `Err(ClaudeNotSupported)`。
  - TUI「应用/还原」调用这些函数并刷新状态；**只有用户按「应用」才写盘**，启动时只计算状态。
  - `main.rs` 启动时打印/记录自检结果（`serve` 模式写 tracing；TUI 模式进状态栏）。

- [ ] **Step 1: 写失败测试**（apply 后 status == Applied；手工改坏 base_url → Drifted；未启用 agent → PendingApply；claude apply 返回错误且未创建任何文件）
- [ ] **Step 2-5: 失败 → 实现 → 通过 → 提交** `feat: takeover status and TUI wiring`

---

### Task 23: 端到端 —— codex 成功路径

**Files:**
- Create: `scripts/e2e-codex.sh`
- Test: 脚本本身（手动运行，退出码断言）

**Interfaces:**
- 使用 `cargo build --release` 产物；启动 `MIX_LLM_PROXY_HOME=<tmp>` 的 `serve`，配置一个假上游（脚本里用 `python3 -m` 起一个最小 SSE/JSON 假服务，或复用 `tests/common` 的二进制 helper——本任务写成独立 `scripts/fake_upstream.py`，仅标准库）。
- 客户端：`CODEX_HOME=<tmp>` 的 `codex exec -c model_provider=... -c 'model_providers...'` 指向本服务，跑一个极小 prompt。断言：退出码 0；日志 db 中有一条 protocol=responses、status 200。

- [ ] **Step 1: 写脚本与假上游**
- [ ] **Step 2: 运行 `bash scripts/e2e-codex.sh`**（失败则修）
- [ ] **Step 3: 提交** `test: e2e codex success path`

---

### Task 24: 端到端 —— 故障转移与 503

**Files:**
- Modify: `scripts/e2e-codex.sh`（或 `scripts/e2e-failover.sh`）
- Test: 脚本

**Interfaces:**
- 假上游 A 返回 500，B 正常；配置链 [A, B]；断言 codex 成功且日志有 2 次 attempt；再把 A/B 都设为 500 打满熔断，断言客户端收到 503 错误体且无第 3 次上游请求。

- [ ] **Step 1-3: 写脚本 → 运行通过 → 提交** `test: e2e failover and all-open 503`

---

### Task 25: 硬化（超时矩阵、错误归一、保留清理、README）

**Files:**
- Modify: `src/forward.rs`（首字节/空闲超时）、`src/lib.rs`（启动清理）、`README.md`
- Test: `tests/forward.rs`（追加超时用例）

**Interfaces:**
- 首字节超时：流式开始后 `stream_first_byte_timeout_ms` 内无任何字节 → 视作 Timeout 可转移（提交前）。
- 空闲超时：已提交后 `stream_idle_timeout_ms` 无事件 → 以 SSE error 收尾并断开。
- 启动时 `logs.prune(now - retention_days)`。
- 错误归一：上游非 JSON 错误体 → 包装为协议标准错误（保留原 body 于 `error.message` 尾部截断 1KB）。
- README：安装、配置示例、codex/dsh 接入片段、故障转移语义。

- [ ] **Step 1: 写失败测试**（假上游延迟首字节 → 触发转移；延迟中段 → 客户端收到 error 后 EOF）
- [ ] **Step 2-4: 失败 → 实现 → 通过**
- [ ] **Step 5: 提交** `feat: timeouts, error normalization, log retention`

---

## Self-Review

- **Spec 覆盖**：§7 配置 → Task 2/19；§8 探测 → Task 3/15/16；§9 路由与故障转移 → Task 4/10/11/12/25；§10 日志 → Task 5/18；§11 TUI → Task 14-19；§12 接管 → Task 20-22；§13 结构 → Task 1；§14 测试 → 各任务 + Task 23/24；§15 分阶段 P0-P5 一一对应。
- **类型一致性**：`ResolvedTarget`、`ProbeReport`、`ScriptDecision`、`TakeoverStatus` 在后续任务中复用同名。
- **Review Focus**：五条均已在 Task 4/9/10/6/2 的测试中钉住。
