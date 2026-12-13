# mix_llm_proxy

一个常驻本机的统一 LLM 网关 + TUI。对外提供 Anthropic Messages、OpenAI Responses、OpenAI Chat Completions 三种标准端点，对内按「对外模型 × 协议」的有序目标链路由到多个第三方供应商，带故障转移、脚本判定、熔断和 SQLite 请求日志。

## 特性

- **供应商**：只填 base URL + API key。协议与模型清单自动探测（保存/启动/手动刷新时）。
- **映射模型**：一个 `mapped_model` = 一个对外模型 id；每个协议一条有序目标链，同协议同模型的多个供应商自动故障转移。
- **故障转移**：默认按状态码（408/429/500/502/503/504）与传输/首字节超时；401/403 可配；也可写 Rhai 脚本按响应内容判断。
- **熔断**：连续失败或错误率超阈值 → 冷却 → 半开探测；全链冷却时直接返回归一化 503，不空打上游。
- **流式**：首个内容事件前可转移；一旦提交只透传，错误以 SSE 事件收尾。
- **Agent 接管**：codex、claude、opencode、dsh 都可一键写入/还原配置（先备份）；只有开启代理并点应用才写文件。
- **日志**：SQLite（requests + attempts），TUI 实时查看、过滤、看每次尝试。
- **TUI**：nsh（Native Shell）渲染在终端上；快捷键内置 `traditional` 与 `vim` 两套，可逐项覆盖。

## 构建

```bash
cargo build --release
```

要求 Rust 1.97+（nsh 0.5 的下限）。

## 用法

```bash
mix-llm-proxy                 # 打开 TUI（同时启动网关）
mix-llm-proxy serve           # 只跑网关，无界面
mix-llm-proxy db-path         # 打印数据库路径
mix-llm-proxy probe opendesign  # 探测某个供应商支持哪些协议、模型与用量
```

**没有配置文件。** 设置、请求日志、探测缓存全部存在**一个 SQLite 数据库**里：

- macOS / Linux：`$XDG_DATA_HOME/mix-llm-proxy/mix-llm-proxy.db`，默认 `~/.local/share/mix-llm-proxy/mix-llm-proxy.db`
- Windows：`%LOCALAPPDATA%\mix-llm-proxy\mix-llm-proxy.db`
- `MIX_LLM_PROXY_HOME` 可覆盖数据目录（测试与便携安装）

默认监听 `127.0.0.1:15722`。表：`settings`（配置）、`requests`、`attempts`、`probe_cache`。

## 配置

配置在 TUI 里编辑（供应商页、映射模型页、Agent 页、设置页），保存即写入数据库的 `settings` 表并热切换，无需重启。

数据库里的配置就是以下 TOML 结构（`SELECT value FROM settings WHERE key='config'`）：

```toml
[server]
listen = "127.0.0.1:15722"

[providers.opendesign]
base_url = "https://amr-link.open-design.ai/v1"
api_key = "sk-..."

[mapped_models."deepseek-v4.1-flash"]
display_name = "DeepSeek V4.1 Flash"

[[mapped_models."deepseek-v4.1-flash".responses]]
provider = "opendesign"
model = "deepseek-v4.1-flash"
[[mapped_models."deepseek-v4.1-flash".responses]]
provider = "opendesign"
model = "deepseek-v4.1-flash-eco"

[[mapped_models."deepseek-v4.1-flash".messages]]
provider = "opendesign"
model = "deepseek-v4.1-flash"

# 可选：按响应内容判断是否转移
failover_script = '''
status == 500 || error_message.contains("overloaded")
'''

[agents.codex]
enabled = true
mapped_models = ["deepseek-v4.1-flash"]
[agents.codex.roles]
default = "deepseek-v4.1-flash"

[agents.dsh]
enabled = true
mapped_models = ["deepseek-v4.1-flash"]
profiles = ["tui"]
[agents.dsh.roles]
default = "deepseek-v4.1-flash"

[keys]
preset = "traditional"   # 或 "vim"
```

## 接入客户端

### codex

```toml
# ~/.codex/config.toml
model_provider = "mix-llm-proxy"
model = "deepseek-v4.1-flash"

[model_providers.mix-llm-proxy]
name = "mix-llm-proxy"
base_url = "http://127.0.0.1:15722/v1"
wire_api = "responses"
requires_openai_auth = false
experimental_bearer_token = "PROXY_MANAGED"
```

或直接在 TUI 的 Agent 页选中 codex 后按应用键，自动写入并备份原文件。

### dsh

TUI 的 Agent 页应用 dsh 会写三处：profile 的 `cordis.patch.yml`（route 指向本服务）、`~/.dsh/.credentials.yaml`（`MIX_LLM_PROXY_API_KEY`）、`~/.dsh-tui/model.json`（provider/model）。三者缺一，dsh 会继续走旧路由，所以一起写。

### claude

TUI 的 Agent 页应用 claude 只改 `~/.claude/settings.json` 的 `env` 块：`ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` 和 `ANTHROPIC_DEFAULT_{SONNET,OPUS,FABLE,HAIKU}_MODEL`。其它键原样保留，写入前备份，还原时恢复原文件。

注意：**正在运行的 Claude Code 不会重读配置**，新配置对下次启动的 Claude 生效。本工具自身绝不读写运行中 Claude 的会话。

### opencode

TUI 的 Agent 页应用 opencode 会在 `~/.config/opencode/opencode.json`（或 `$OPENCODE_CONFIG_DIR` 指向的目录）加一个 `mix-llm-proxy` provider（`@ai-sdk/openai-compatible`，baseURL 指向本服务），并把默认 `model` 设为 `mix-llm-proxy/<映射模型>`。你自己的 provider 保持不动。

## 故障转移语义

1. 目标链按配置顺序尝试；熔断中的供应商跳过。
2. 传输错误/连接超时/首字节超时 → 下一目标。
3. 状态码在 `[failover].status` 内 → 下一目标；401/403 视 `transfer_on_401_403`。
4. 其它 4xx（请求本身的问题）→ 原样返回给客户端，不转移。
5. 非流式 200 但内容命中脚本 → 丢弃并换下一目标。
6. 流式在首个内容事件之前出错 → 换下一目标；之后只透传。
7. 全链失败 → 503，body 列出每个供应商的最后错误。

脚本可用的只读变量：`status`、`error_message`、`body`、`headers`、`provider`、`model`、`attempt`、`first_token_ms`，返回 `true` 表示转移。脚本编译在加载期完成，运行时限制 10ms / 10 万条指令；脚本报错按「不转移」处理并记日志。

## 测试

```bash
cargo test --workspace          # 单元 + 集成（假上游，无网络）
bash scripts/e2e-codex.sh success   # codex 端到端（临时 CODEX_HOME）
bash scripts/e2e-codex.sh failover
bash scripts/e2e-codex.sh all-fail
bash scripts/e2e-claude.sh          # claude 端到端（临时 CLAUDE_CONFIG_DIR，不碰真实配置）
bash scripts/e2e-opencode.sh        # opencode 端到端（临时 OPENCODE_CONFIG_DIR）
bash scripts/e2e-dsh.sh             # dsh 端到端（临时 DSH_HOME）
```

E2E 全部使用临时目录与本地假上游；不会接触真实的 `~/.codex`、`~/.dsh`、`~/.config/opencode`、`~/.claude` 或 cc-switch。Claude 的接管测试只在临时 HOME 里跑，不碰真实配置。

## 设计文档

- 设计：`docs/superpowers/specs/2026-12-12-mix-llm-proxy-design.md`
- 实施计划：`docs/superpowers/plans/2026-12-12-mix-llm-proxy.md`
