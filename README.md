# mix_llm_proxy

一个常驻本机的统一 LLM 网关 + TUI。对外提供 Anthropic Messages、OpenAI Responses、OpenAI Chat Completions 三种标准端点，按「供应商模型 → 外部映射模型 → Harness」三层配置路由，带故障转移、脚本判定、熔断和 SQLite 请求日志。

## 特性

- **供应商层**：一条供应商记录保存 base URL、API key、探测到的协议、模型清单与用量；保存或启动时自动探测并持久化模型能力。每个供应商可配置一段 JSON 对象形式的自定义 Headers（如 `{"x-foo":"bar"}`），出站请求时按名称覆盖入站/鉴权头。
- **映射模型层**：一个外部模型 id 对应一条有序供应商模型链；链路本身不携带协议，运行时按供应商模型的协议能力过滤，同协议目标按配置顺序故障转移。
- **故障转移**：默认按状态码（408/429/500/502/503/504）与传输/首字节超时；401/403 可配；也可写 Rhai 脚本按响应内容判断。
- **熔断**：按「映射模型 × 供应商模型」独立计数，连续失败或错误率超阈值 → 冷却 → 半开探测；冷却支持 `Retry-After` 且连续重开时指数退避（上限 30 分钟），全链冷却时直接返回归一化 503，不空打上游。
- **流式**：首个内容事件前可转移；一旦提交只透传，长时间上游静默期间每 10 秒发送协议安全的保活事件（Anthropic 为 `event: ping`，其余为 SSE 注释），超过空闲超时以协议形状的 SSE error 收尾，不再硬断开连接；无终止事件的提前 EOF、传输中断和无空闲都会计入该目标熔断失败。
- **Harness 层**：每个 Harness 可有多套命名配置。配置状态分为「关闭 / 仅提供 HTTP / 接管」；同一 Harness 最多一套接管配置。所有配置共用同一个监听端口，通过 `/{harness}/{配置名}/v1/...` 路径区分。
- **日志**：SQLite（requests + attempts），TUI 实时查看、过滤和每次尝试；记录本地时间、Harness/配置、客户端、会话、流式/非流式、供应商与实际模型、状态、首字延迟、总耗时、输入/输出/缓存/推理 tokens，并按生成阶段计算 `tps`。
- **TUI**：nsh（Native Shell）渲染在终端上；快捷键内置 `traditional`（方向键 + 字母）与 `vim`（`hjkl`）两套，可逐项覆盖。底部提示会同时显示相反方向（如 `j/k`、`↑/↓`），保存键跟随当前预设（两套预设均为 `s`，文本框内按 Enter 也可保存）；未保存的草稿修改可用 `Ctrl+Z` 撤销、`Ctrl+Shift+Z` 重做（vim 预设也支持 `u` / `Ctrl+R`），保存后历史清空。映射模型页中 Enter（或预设的进入键）进入下级故障转移链，外部模型自身用 `e` 编辑。概览的 Token 图按整点小时聚合已完结的 n 小时（按图表宽度铺满、每列一小时，空闲小时保留基线点，自下而上依次绘制缓存、非缓存输入、输出），当前小时每 5 秒采样绘制实时输入/输出点阵图；`↑/↓` 选择小时、Enter 固定/取消，`PgUp/PgDn` 滚动底部的 Harness 接管与最近错误面板。推荐用 **Rex** 管理该常驻 TUI（见下文）。

## 构建

```bash
cargo build --release
```

要求 Rust 1.97+（nsh 0.5 的下限）。

## 安装（macOS / Linux / Windows）

推送 `v*.*.*` 标签会触发 `.github/workflows/release.yml`：先运行完整 workspace 测试，再为 Linux（x86_64 / arm64）、Windows（x86_64 / arm64）和 macOS（x86_64 / arm64）构建发布包（`.tar.gz`、`.zip`、Debian `.deb` 与 Scoop manifest）、创建带 `SHA256SUMS.txt` 的 GitHub Release，并发布到各平台包管理器：

- Homebrew：`scripts/publish-homebrew.sh` 更新 Homebrew tap 中的 `Formula/mix-llm-proxy.rb`（同时支持 Apple Silicon 与 Intel macOS）。
- APT：`scripts/publish-apt-repo.sh` 把 amd64/arm64 的 `.deb` 发布到本仓库的 `apt-repo` 分支（flat APT 仓库）。
- Scoop：Release 中附带可直接安装的 `mix-llm-proxy.json` manifest。

### macOS（Homebrew）

```bash
brew tap jsenjobs/tap
brew install mix-llm-proxy
```

### Linux（Debian / Ubuntu，apt）

直接安装 Release 中的 `.deb`：

```bash
sudo apt install ./mix-llm-proxy_<version>_<amd64|arm64>.deb
```

或添加 APT 仓库（flat 仓库未签名，使用 `trusted=yes`）：

```bash
echo 'deb [trusted=yes] https://raw.githubusercontent.com/jsenjobs/mix_llm_proxy/apt-repo ./' | sudo tee /etc/apt/sources.list.d/mix-llm-proxy.list
sudo apt-get update
sudo apt-get install mix-llm-proxy
```

### Windows（Scoop）

```powershell
scoop install https://github.com/jsenjobs/mix_llm_proxy/releases/latest/download/mix-llm-proxy.json
```

发版：

```bash
git tag v0.1.0
git push origin v0.1.0
```

首次配置 Homebrew 自动发布（仓库维护者）：

1. 在 GitHub 创建 `jsenjobs/homebrew-tap` 仓库（`main` 分支，可只放一个 README）。
2. 创建一个 fine-grained PAT，只授权该 tap 仓库的 `Contents: Read and write`。
3. 在源码仓库的 Actions secrets 中添加 `HOMEBREW_TAP_TOKEN`。
4. 可选：在 Actions variables 中添加 `HOMEBREW_TAP_REPOSITORY`（默认 `<owner>/homebrew-tap`，可用 `owner/repo` 指定其他 tap）。

## 用法

```bash
mix-llm-proxy                 # 打开 TUI（同时启动网关）
mix-llm-proxy serve           # 只跑网关，无界面
mix-llm-proxy db-path         # 打印数据库路径
mix-llm-proxy probe opendesign  # 探测某个供应商支持哪些协议、模型与用量
```

### 建议用 Rex 管理 TUI

`mix-llm-proxy` 的 TUI 同时承载网关进程，直接关掉终端窗口会连带停止网关。建议用 **Rex**（macOS 终端会话/分屏管理器）把 TUI 作为常驻应用管理：在独立的 session/tab/pane 中运行 `mix-llm-proxy`，用 Rex 保持会话、切换视图和查看输出，避免误关窗口。只需要后台网关时，可以在 Rex 里运行 `mix-llm-proxy serve`。

**没有配置文件。** 设置、请求日志、探测缓存全部存在**一个 SQLite 数据库**里：

- macOS / Linux：`$XDG_DATA_HOME/mix-llm-proxy/mix-llm-proxy.db`，默认 `~/.local/share/mix-llm-proxy/mix-llm-proxy.db`
- Windows：`%LOCALAPPDATA%\mix-llm-proxy\mix-llm-proxy.db`
- `MIX_LLM_PROXY_HOME` 可覆盖数据目录（测试与便携安装）

默认监听 `127.0.0.1:15722`。表：`settings`（配置）、`requests`、`attempts`、`probe_cache`。

## 配置

配置在 TUI 里编辑（供应商页、映射模型页、Harness 页、设置页），保存即写入数据库的 `settings` 表并热切换，无需重启。

### 供应商模型：保存的快照，不是每次打开页面实时拉取

- 请求 `/models` 的探测完成后，模型清单会写入 `providers.<name>.models`，同时写入 `probe_cache`，因此服务重启后可直接恢复。
- 自动探测时机：启动时、供应商连接信息保存时。
- 手动刷新：供应商页按 `r`，或点击详情右上角「r 刷新供应商」——一次同时刷新用量、协议探测和模型清单。
- 刷新成功后，用新的 `/models` 结果**整体覆盖**该供应商的模型清单，协议集合与用量同步刷新；`/models` 失败时保留上次成功清单。
- 协议探测只把明确的 `404` 视为「不支持」；429/401/403/5xx/超时/断连等都视为端点存在，不会把已支持的协议刷掉。
- 如果 `/models` 请求失败，会保留上一次成功清单，避免一次网络故障清空映射下拉框。

数据库里的配置就是以下 TOML 结构（`SELECT value FROM settings WHERE key='config'`）：

```toml
[server]
listen = "127.0.0.1:15722"

[providers.opendesign]
base_url = "https://amr-link.open-design.ai/v1"
api_key = "sk-..."
# 可选：自定义出站请求头，按名称覆盖入站转发/鉴权头（TUI 中填 JSON 对象）
[providers.opendesign.headers]
x-foo = "bar"
# 探测后自动写入，也会随 probe_cache 一起恢复
protocols = ["messages", "responses", "chat"]
[[providers.opendesign.models]]
id = "deepseek-v4.1-flash"
context_window = 128000
protocols = ["messages", "responses", "chat"]

[mapped_models."deepseek-v4.1-flash"]
# 可选；留空时按 1M（1000000）处理。接管配置会把该窗口写入各 Harness，
# Claude Code 对 1M 模型使用 `[1m]` 后缀
context_window = 1000000
# 可选：请求发出前拦截；返回 true 时跳过当前供应商模型
request_script = '''
provider == "opendesign" && request["max_tokens"] == 8000
'''
# 可选：响应返回后拦截；返回 true 时故障转移
response_script = '''
status == 400 && error_message.contains("unsupported")
'''

[[mapped_models."deepseek-v4.1-flash".targets]]
provider = "opendesign"
model = "deepseek-v4.1-flash"
# 默认 false；开启后仅该目标失败时保存完整请求/响应参数
log_io_on_failure = false
[[mapped_models."deepseek-v4.1-flash".targets]]
provider = "opendesign"
model = "deepseek-v4.1-flash-eco"

[agents.codex]
[[agents.codex.configs]]
name = "default"
status = "takeover"       # off | http | takeover
mapped_models = ["deepseek-v4.1-flash"]
[agents.codex.configs.roles]
default = "deepseek-v4.1-flash"

[[agents.codex.configs]]
name = "work"
status = "http"
mapped_models = ["deepseek-v4.1-flash"]
[agents.codex.configs.roles]
default = "deepseek-v4.1-flash"

[agents.dsh]
[[agents.dsh.configs]]
name = "default"
status = "takeover"
mapped_models = ["deepseek-v4.1-flash"]
# profiles 留空时接管 ~/.dsh/profiles 下所有已安装 profile（tui/web/desktop/headless/acp 等）
profiles = []
[agents.dsh.configs.roles]
default = "deepseek-v4.1-flash"

[keys]
preset = "traditional"   # 或 "vim"
```

## 接入客户端

### Harness HTTP 路径与三种状态

- `off`：不开放该配置的 HTTP 路由。
- `http`：开放 `/{harness}/{配置名}/v1/...`，但不修改 Harness 配置文件。启动 Harness 时临时指定这个 base URL 即可使用。
- `takeover`：开放同样的 HTTP 路由，并把该配置写入 Harness 默认配置（写前备份）。
- 同一个 Harness 只允许一个 `takeover` 配置；切换接管时会自动把原接管配置降为 `http`。
- Claude Code 与 Claude Desktop 的角色名 `default/sonnet/opus/fable/haiku` 是固定的（`default` 即无名默认模型），TUI 中只选择每个角色对应的映射模型，暴露列表自动由角色推导；其它 Harness 不需要角色名，编辑表单通过独立的「选择映射模型」多选弹层选择，表单里只平铺展示已选模型，未选的模型不显示。

例如：

```text
http://127.0.0.1:15722/codex/default/v1/responses
http://127.0.0.1:15722/codex/work/v1/models
http://127.0.0.1:15722/claude/default/v1/messages
http://127.0.0.1:15722/opencode/default/v1/chat/completions
http://127.0.0.1:15722/gemini/default/v1beta/models/gemini-2.5-flash:generateContent
http://127.0.0.1:15722/openclaw/default/v1/chat/completions
http://127.0.0.1:15722/pi/default/v1/chat/completions
http://127.0.0.1:15722/hermes/default/v1/chat/completions
http://127.0.0.1:15722/dsh/default/v1/messages
```

当前内置 Harness 与 cc-switch 最新应用列表对齐：`claude`、`claude-desktop`、`codex`、`gemini`、`grokbuild`、`opencode`、`openclaw`、`hermes`、`pi`、`mcode`、`kimi`、`dsh`、`agy`、`omp`、`copilot`、`workbuddy`、`codebuddy`、`zcode`、`qoder`。Claude Desktop 的平台配置结构特殊，只提供 HTTP 路由、模型暴露与固定角色映射，不提供自动接管；其余 Harness 都有原生配置适配器。

### Harness 接管验证状态

**已在真实环境中验证的 Harness：`dsh`、`claude`。**

- `dsh`：真实 dsh 配置可加载、`mix-llm-proxy` 可选、默认模型生效、凭证 ref 与 `reasoningEfforts` 正常，并通过真实 dsh 请求确认网关日志与流式响应。已检查 `tui/web/desktop/headless/acp` 的配置写入，以及 `tui`/`web` 的 `--dump-config` 加载。
- `claude`：真实 Claude Code 接管已验证。接管只改 `~/.claude/settings.json` 的 `env` 块，`ANTHROPIC_BASE_URL` / token / 默认模型与各角色模型均生效；1M 窗口的映射模型会以 `[1m]` 后缀写入；旧的 `ANTHROPIC_MODEL`、`ANTHROPIC_DEFAULT_*_MODEL_NAME` 与 `CLAUDE_CODE_SUBAGENT_MODEL` 会被覆盖或移除，避免残留值继续指向网关未暴露的模型。

**其余 Harness 的接管尚未在真实客户端中验证**（包括 `codex`、`opencode`、`gemini`、`grokbuild`、`openclaw`、`hermes`、`pi`、`mcode`、`kimi`、`agy`、`omp`、`copilot`、`workbuddy`、`codebuddy`、`zcode`、`qoder`）。它们已有适配器代码、单元测试和本地假上游 E2E 脚本，但仍可能存在真实客户端版本/字段差异，使用前请先备份并在对应 Harness 中实际确认。Claude Desktop 不支持自动接管，仅提供 HTTP（不在本验证范围内）。

Harness 元数据统一登记在 `crates/mix-core/src/takeover/mod.rs` 的 `HARNESS_SPECS`：

```rust
HarnessSpec {
    key: "example",
    display_name: "Example CLI",
    icon: "◇",
    protocol: Protocol::Chat,
    roles: &["default"],
    apply: example::apply,
    revert: example::revert,
    status: example::status,
}
```

新增一个支持现有协议的 Harness 时，只需要实现对应 `apply/revert/status` 接管适配器并增加这一条注册项。配置存储使用 `agents.<key>` 映射，路由、profile 列表、角色选择、快捷键、HTTP 暴露和状态自检都由注册表驱动，不再需要修改固定枚举或 `AgentsConfig` 字段。需要新协议时，注册项里的 `protocol` 指向对应协议驱动即可。

### codex

```toml
# ~/.codex/config.toml
model_provider = "mix-llm-proxy"
model = "deepseek-v4.1-flash"
model_catalog_json = "/Users/<you>/.codex/mix-llm-proxy-model-catalog.json"

[model_providers.mix-llm-proxy]
name = "mix-llm-proxy"
base_url = "http://127.0.0.1:15722/codex/default/v1"
wire_api = "responses"
requires_openai_auth = false
experimental_bearer_token = "PROXY_MANAGED"
```

Codex 不会从 `GET /v1/models` 发现模型，而是读取 `model_catalog_json` 指向的模型目录 JSON。接管会同时写入 `~/.codex/mix-llm-proxy-model-catalog.json`（包含该配置暴露的模型及其上下文窗口），并把 `model_catalog_json` 设为该路径；如果 `config.toml` 已有指向别处的 `model_catalog_json`，接管会报冲突而不是覆盖。

或直接在 TUI 的 Harness 页选择 `codex/default` 后按 Space 切到「接管」，自动写入并备份原文件。

### dsh

TUI 的 Harness 页开启 dsh 接管会写三处：`~/.dsh/profiles/` 下所有已安装 profile 的 `cordis.patch.yml`（默认 `tui/web/desktop/headless/acp` 以及自定义 profile；`profiles` 非空时只写指定列表；provider `mix-llm-proxy` 的 `baseURL` 指向 `http://127.0.0.1:15722/dsh/<配置名>`，Anthropic 客户端会自行追加 `/v1/messages`，并声明 `reasoningEfforts`）、`~/.dsh/.credentials.yaml`（`refs.MIX_LLM_PROXY_API_KEY`）、`~/.dsh-tui/model.json`（provider/model）。三者缺一，dsh 会继续走旧路由，所以一起写。

### claude

TUI 的 Harness 页开启 claude 接管只改 `~/.claude/settings.json` 的 `env` 块，其它键原样保留，写入前备份，还原时恢复原文件。

写入的变量：

- `ANTHROPIC_BASE_URL=http://127.0.0.1:15722/claude/<配置名>` 与 `ANTHROPIC_AUTH_TOKEN`。
- `ANTHROPIC_MODEL`：跟随 `default` 角色（未配置角色时取第一个映射模型）。
- `ANTHROPIC_DEFAULT_{SONNET,OPUS,FABLE,HAIKU}_MODEL` 及其旧别名 `…_MODEL_NAME`：按角色映射填写；未映射的角色回退到 `default`，只有一个映射模型时所有角色都用它。
- 上下文窗口为 1M 的映射模型写成 `<模型>[1m]`，Claude Code 据此使用 1M 预算；网关转发前会去掉该后缀。其它窗口保持裸模型名。
- 接管会移除旧的 `CLAUDE_CODE_SUBAGENT_MODEL` 等残留覆盖值，避免子代理继续请求网关未暴露的模型。

接管状态判定按解析后的 env 值比较；在 TUI 里保存配置（包括修改映射模型的 `context_window`）会自动重新应用当前处于接管状态的 Harness，无需再次手动切换。

注意：**正在运行的 Claude Code 不会重读配置**，新配置对下次启动的 Claude 生效。本工具自身绝不读写运行中 Claude 的会话。

### opencode

TUI 的 Harness 页开启 opencode 接管会在 `~/.config/opencode/opencode.json`（或 `$OPENCODE_CONFIG_DIR` 指向的目录）加一个 `mix-llm-proxy` provider（`@ai-sdk/openai-compatible`，baseURL 指向 `/opencode/<配置名>/v1`），并把默认 `model` 设为 `mix-llm-proxy/<映射模型>`。你自己的 provider 保持不动。

### OpenClaw

接管会修改 `~/.openclaw/openclaw.json`（或 `$OPENCLAW_CONFIG_PATH` / `$OPENCLAW_STATE_DIR`），在 `models.providers.mix-llm-proxy` 写入 OpenAI Chat 兼容 provider，并把 `agents.defaults.model.primary` 指向当前配置的默认映射模型。其他 provider 和渠道配置保持不变。

### Pi

接管会修改 `$PI_CODING_AGENT_DIR/models.json`（默认 `~/.pi/agent/models.json`），只追加 `providers.mix-llm-proxy`。Pi 自己持有默认 provider/model 选择，因此这里不覆盖它的全局默认值。

### Hermes

接管会修改 `$HERMES_HOME/config.yaml`（默认 `~/.hermes/config.yaml`），在 `custom_providers` 中维护 `mix-llm-proxy`，并设置 `model.provider` / `model.default`。其他 provider、记忆和插件配置保留。

### 用量接口

- **Command Code**：通过 `GET /alpha/whoami?limits=1`、`/alpha/billing/credits`、`/alpha/billing/subscriptions` 和 `/alpha/usage/summary` 读取 5 小时、周、月三档额度，并显示已用百分比、美元额度与重置倒计时。Command Code 对 User-Agent 敏感，请求会带 `mix-llm-proxy/<version>`。
- **OpenCode Go**：通过 `GET https://opencode.ai/zen/go/v1/usage` 读取 `rolling`、`weekly`、`monthly` 三档百分比和重置时间。
- **r4**：通过 `GET {base}/cli/usage`（如 `https://api.r4.codes/v1/cli/usage`，Bearer 鉴权）读取今日消费 `today.charged_usd_total`、请求数、token 数，并按 `series` 汇总近 N 天消费，同时显示 `refresh_after_ms` 对应的刷新倒计时。该接口只在供应商主机为 `api.r4.codes` 时请求，避免把密钥发往其它主机。
- **opendesign**：cc-switch 的 NewAPI usage script 已禁用，且 `/api/user/self` 当前返回 404；没有可用且稳定的额度接口。

## 故障转移语义

1. 先按入站协议过滤映射模型链路，只在支持该协议的供应商模型间转移，再按配置顺序尝试；熔断中的目标（映射模型 + 供应商模型）跳过，日志中记为 `circuit_open`（熔断跳过），与实际请求出错区分。
2. 传输错误/连接超时/首字节超时 → 下一目标。
3. 状态码在 `[failover].status` 内 → 下一目标；401/403 视 `transfer_on_401_403`。
4. 其它 4xx（请求本身的问题）默认原样返回，不转移；配置了 `response_script` 时脚本命中可触发转移（例如 `status == 400 && error_message.contains("...")`）。
5. 非流式 200 但内容命中脚本 → 丢弃并换下一目标。
6. 流式在首个内容事件之前出错 → 换下一目标；之后只透传，但上游长时间静默时会向下游发保活事件，避免客户端看门狗误杀正常长思考；提交后失败以 SSE error 收尾并把该目标记为失败。
7. 全链失败 → 503，body 列出每个供应商的最后错误。
8. 错误日志记录完整错误链（外层文案 + `source()`）及上游响应头摘要；非流式响应体按 `stream_idle_timeout_ms` 检测空闲超时并保留已收到的部分内容；流式在提交点后中断也会把该次尝试标为失败（`transport` / `timeout` / `truncated` / `cancelled`），并回写该目标的熔断状态，`log_io_on_failure` 开启时保存请求与已收到的部分响应。流式空闲超时默认 10 分钟（旧配置中的 120 秒默认值会一次性迁移到新默认值）。

映射模型支持两层 Rhai 拦截：`request_script` 在请求发出前执行（`status == 0`、`body` 是出站请求 JSON），返回 `true` 跳过当前目标；`response_script` 在响应后执行，返回 `true` 触发故障转移。旧的 `failover_script` 会自动迁移为 `response_script`。

脚本可用的只读变量：`status`、`error_message`、`body`、`headers`、`provider`、`model`、`attempt`、`first_token_ms`。配置了 `request_script` 时额外提供解析后的请求 JSON 变量 `request`，可按字段访问（如 `request["max_tokens"] == 8000`、`request["metadata"]["user"] == "vip"`、`request["messages"][0]["role"] == "user"`）；未配置请求脚本时不做 JSON 解析/转换。脚本编译在加载期完成，运行时限制 10ms / 10 万条指令；脚本报错按「不转移」处理。

故障转移链中的每个目标都有 `log_io_on_failure`，默认关闭。开启后只有该目标失败时才记录请求 JSON 与响应原文（包括响应体读取失败/流式提交后中断时已收到的部分内容），日志详情中显示“请求参数/响应参数”；成功请求不会保存这些内容。请求 JSON 超过 256KB 会截断。

熔断跳过的目标仍会出现在日志的尝试列表中，但 outcome 为 `circuit_open`，不计入请求的 attempts / failover 统计；日志列表把流式提交后中断的 200 请求标为“流断”，统计里不再算作成功。

## 测试

```bash
cargo test --workspace          # 单元 + 集成（假上游，无网络）
bash scripts/e2e-codex.sh success   # codex 端到端（临时 CODEX_HOME）
bash scripts/e2e-codex.sh failover
bash scripts/e2e-codex.sh all-fail
bash scripts/e2e-claude.sh          # claude 端到端（临时 CLAUDE_CONFIG_DIR，不碰真实配置）
bash scripts/e2e-opencode.sh        # 命名空间 models + opencode models + 实际请求
bash scripts/e2e-dsh.sh             # dsh 端到端（临时 DSH_HOME）
```

E2E 全部使用临时目录与本地假上游；不会接触真实的 `~/.codex`、`~/.dsh`、`~/.config/opencode`、`~/.claude` 或 cc-switch。Claude 的接管测试只在临时 HOME 里跑，不碰真实配置。这些脚本用于验证适配器逻辑，不等同于真实 Harness 验证；目前只有 `dsh` 做过真实环境接管验证，详见上文「Harness 接管验证状态」。

## 设计文档

- 设计：`docs/superpowers/specs/2026-12-12-mix-llm-proxy-design.md`
- 实施计划：`docs/superpowers/plans/2026-12-12-mix-llm-proxy.md`
