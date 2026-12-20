# mix_llm_proxy 设计文档

日期：2026-12-12（2026-12-13 按三层模型修订）
状态：已实现

## 1. 意图

做一个常驻本机的统一 LLM 网关，配一个 TUI 管理界面。它对外只提供**一套标准 HTTP API**（Anthropic Messages、OpenAI Responses、OpenAI Chat Completions），配置分为供应商、映射模型、Harness 三层，支持优先级与故障转移。

存在的理由：
- cc-switch 的代理是**按 app 分开**的（claude 一份、codex 一份、各自独立端口与路由），且每个 app 只能选自己的供应商。想「同一个模型在多个供应商间自动容错」「一份映射给所有 agent 复用」做不到。
- 把映射与路由从 agent 配置里抽出来，agent 只负责「指向本服务 + 选一个模型」。

## 2. 目标

1. 供应商层：一条供应商记录保存 base URL、API key、自动探测到的协议、模型清单与用量。模型协议能力属于供应商模型，不属于映射模型。
2. 映射模型层：`mapped_model` = 一个对外标准模型 id，对应一条全局有序目标链 `(provider, 远端模型名)[]`。同一对外模型可跨多个供应商、也可同供应商多模型。
3. 故障转移：请求到达时先按入站协议过滤目标链，只在支持该协议的供应商模型间按原顺序尝试；默认按 HTTP 状态码/传输错误判定，另支持脚本按响应内容判定。
4. Harness 层：每个 Harness 可有多套命名配置，状态为「关闭 / 仅 HTTP / 接管」。同一 Harness 最多一个接管配置；所有配置共用同一端口，通过 `/{harness}/{配置名}/v1/...` 区分。
5. Harness 内置角色：Claude Code 的 `default/sonnet/opus/fable/haiku` 等角色通过下拉框映射到已选择的外部模型；其它 Harness 至少支持 `default`。
6. 日志：参考 cc-switch 的请求日志（含 tokens、耗时、首字延迟、状态码、错误摘要、成本字段留空/可选），TUI 实时查看与过滤。
7. TUI 用 nsh（Rust 模板 + `nsh run --target tui`），一个二进制同时跑 HTTP 服务与界面；快捷键可配置，内置 traditional / vim 两套预设。

## 3. 非目标

- **不做协议翻译**。Anthropic 请求只走 Messages 链，OpenAI 请求只走对应链。
- **不代理 claude**。不读写 `~/.claude`、不修改 claude 的 `settings.json`、不生成 claude 的可用配置；claude 仅作为「角色映射」的数据模型存在（永久 disabled）。
- **不修改 cc-switch**。cc-switch 的 SQLite 只读用于取测试用 sk 和参考。
- 不做多用户/远程访问；只监听 `127.0.0.1`。
- 不做计费/账单，不抓取定价；日志保留成本字段但默认不计算。
- 不做负载均衡/加权随机；链顺序即优先级，一次请求内按序尝试。

## 4. 反目标（即使能跑也算失败）

- 开发或测试过程中让 claude 的请求经过本服务，导致 Claude Code 不可用。
- 测试时改动真实 agent 配置（`~/.codex/config.toml`、`~/.dsh/profiles/*`、`~/.claude/*`）。
- 故障转移跨越协议。
- 流式响应在已向客户端输出内容后中途切换供应商。

## 5. 约束

- Rust，edition 2024，MSRV 1.97（nsh 0.5 要求）。
- TUI 使用 nsh 0.5：`nsh-platform-tui`（`run-app` feature）、`nsh-core`、`nsh-base`；以 `nsh_platform_tui::run_app` + `App::Rust(Root::new::<Root>())` 方式起 TUI，不依赖 dev server。`nsh init --template rust` 生成骨架，`nsh run --target tui` 开发。
- 项目位于 `/Users/jsen/Documents/git/mix_llm_proxy`，cargo workspace。
- 默认端口 `127.0.0.1:15722`（cc-switch 占 15721）。
- 配置为单一 TOML 文件（`~/.mix_llm_proxy/config.toml`），TUI 编辑写回，外部手改支持热重载。
- 日志落在 `~/.mix_llm_proxy/logs.db`（SQLite）。
- 所有上游请求经 reqwest；HTTP 服务用 axum；脚本用 rhai。

## 6. 已选方案（讨论结论）

| 议题 | 选择 | 备选与理由 |
|---|---|---|
| 协议处理 | C：请求体按 `serde_json::Value` 改 `model` 后转发；响应字节透传；SSE 仅解析 usage/模型名事件 | A 纯透传拿不到 usage；B 全类型化维护成本高 |
| 进程形态 | A：单进程，tokio 后台 + TUI | B daemon+客户端 需管理面协议，v1 不值得 |
| 日志存储 | A：SQLite | JSONL 过滤统计要全量读 |
| 映射粒度 | B：`mapped_model` 实例含多模型；agent 选多个实例 | 每实例含多模型，复用灵活 |
| 故障转移状态 | 熔断（cc-switch 风格）：连续失败/错误率超阈值 → 冷却 → 半开探测 | 无状态会让死供应商持续吃延迟；熔断+兜底 v1 不需要 |
| 脚本引擎 | Rhai（沙箱、限步数/时限、纯 Rust） | Lua 带 C 链；外部命令每次 spawn；DSL 表达力不足 |
| Agent 接管 | 一键 apply / revert + 启动自检；**仅在 agent 代理开启时**写配置；退出不还原（常驻语义） | 启动即写/退出还原在 kill -9 后留死端口 |

## 7. 配置模型

```toml
[server]
listen = "127.0.0.1:15722"
# 入站鉴权：为空则接受任意 token（只监听本机）
inbound_token = ""
connect_timeout_ms = 10_000
stream_first_byte_timeout_ms = 60_000
stream_idle_timeout_ms = 120_000
non_stream_timeout_ms = 600_000
inject_stream_usage = true      # chat 协议流式：客户端未设 stream_options 时注入 include_usage

[providers.opendesign]
base_url = "https://amr-link.open-design.ai/v1"
api_key  = "sk-..."
# 可选：按协议覆盖 base URL；可选自定义鉴权头
# base_url_overrides = { messages = "..." }
# auth_header = "authorization" | "x-api-key"  # 默认按协议推断
# inject_stream_usage = false                 # 供应商级关闭 usage 注入
protocols = ["messages", "responses", "chat"]  # 探测后自动保存
[[providers.opendesign.models]]                # /models 探测后自动保存
id = "deepseek-v4.1-flash"
context_window = 128000
protocols = ["messages", "responses", "chat"]

[providers.commandcode]
base_url = "https://api.commandcode.ai/provider/v1"
api_key  = "user_..."

[failover]
status = [408, 429, 500, 502, 503, 504]
transfer_on_401_403 = true      # 凭证问题，下一家可能可用
circuit_failure_threshold = 4   # 连续失败次数
circuit_error_rate = 0.6        # 错误率阈值
circuit_min_requests = 10       # 错误率计算的最小样本
circuit_window_secs = 90
circuit_cooldown_secs = 60
max_attempts = 0                # 0 = 链长（每个目标一次）

[mapped_models."deepseek-v4.1-flash"]
# 可选：请求发出前执行；true = 跳过当前目标
request_script = '''
provider == "opendesign" && body.contains("unsupported")
'''
# 可选：响应后执行；true = 转移到下一目标
response_script = '''
status == 500 || error_message.contains("overloaded")
'''

[[mapped_models."deepseek-v4.1-flash".targets]]
provider = "opendesign"
model    = "deepseek-v4.1-flash"
log_io_on_failure = false        # 开启后仅失败时保存完整请求/响应
[[mapped_models."deepseek-v4.1-flash".targets]]
provider = "opendesign"
model    = "deepseek-v4.1-flash-eco"
[[mapped_models."deepseek-v4.1-flash".targets]]
provider = "commandcode"
model    = "deepseek/deepseek-v4.1-flash"

[agents.codex]
[[agents.codex.configs]]
name = "default"
status = "takeover"
mapped_models = ["deepseek-v4.1-flash"]
[agents.codex.configs.roles]
default = "deepseek-v4.1-flash"

[agents.dsh]
[[agents.dsh.configs]]
name = "default"
status = "takeover"
mapped_models = ["deepseek-v4.1-flash"]
profiles = []                   # 留空 = 接管 ~/.dsh/profiles 下所有已安装 profile
[agents.dsh.configs.roles]
default = "deepseek-v4.1-flash"

[agents.claude]
[[agents.claude.configs]]
name = "default"
status = "http"
mapped_models = ["deepseek-v4.1-flash"]
[agents.claude.configs.roles]
sonnet = "deepseek-v4.1-flash"
opus   = "deepseek-v4.1-flash"
fable  = "deepseek-v4.1-flash"
haiku  = "deepseek-v4.1-flash"

[keys]
preset = "traditional"          # traditional | vim
# 单项覆盖，动作名见 §11
# [keys.bindings]
# "list.down" = ["j", "down"]

[ui]
language = "zh"
```

规则：
- 键名是模型 id 时必须加引号（`mapped_models."deepseek-v4.1-flash"`）。
- 映射模型没有协议属性；某协议是否暴露由目标链中是否存在支持该协议的供应商模型决定。
- 每个命名配置有独立 HTTP 模型集合；`status = "off"` 不开放路由，`http` 只开放路由，`takeover` 还会写 Harness 默认配置。
- 同一 `mapped_model` 可被多个 agent 引用；运行时不分调用方，链全局唯一。
- 配置校验失败时服务不启动新配置，继续用旧配置并报错到日志/TUI。

## 8. 供应商能力探测

- 供应商记录保存 `base_url`、`api_key`、探测到的协议、模型清单与用量；模型清单同时写入配置和 `probe_cache`。
- 协议探测：对 `{base}/messages`、`{base}/responses`、`{base}/chat/completions` 各发一次空 JSON `POST`：
  - `404` → 该协议不支持；
  - `400/401/403/422` 等「端点存在但请求不合法」→ 支持；
  - 传输错误/5xx/429/超时 → 标记 unknown，沿用上次结果。
- 若 `GET {base}/models` 返回 `supported_endpoints`（如 commandcode），按供应商模型级覆盖供应商协议集合。
- 探测时机：保存/修改供应商连接信息时、服务启动时、TUI 手动「重新探测」；结果写入 `probe_cache`，启动时回填到配置。
- TUI 供应商详情提供「r 刷新供应商」按钮；一次同时刷新协议探测、模型清单与用量，刷新成功时用本次 `/models` 结果整体覆盖模型清单与协议集合，失败时保留上次成功结果。
- 编辑 `mapped_model` 时从所有已探测供应商模型的下拉列表中选择；协议能力仅用于运行时过滤和展示，不是映射模型的字段。

## 9. 路由与故障转移

### 9.1 请求分类

Harness 使用同一监听端口的命名空间路径，不再提供无前缀 `/v1/...`：

| 路径 | 协议 | 用途 |
|---|---|---|
| `/{harness}/{配置名}/v1/models` | Harness 对应协议 | 该命名配置独有的模型列表 |
| `/{harness}/{配置名}/v1/messages` | messages | claude / dsh 配置 |
| `/{harness}/{配置名}/v1/responses` | responses | codex 配置 |
| `/{harness}/{配置名}/v1/chat/completions` | chat | opencode / openclaw / pi / hermes 配置 |
| `/{harness}/{配置名}/v1beta/models/{model}:generateContent` | gemini | gemini / agy 配置 |

`GET /{harness}/{配置名}/v1/models` 只返回该命名配置的模型，OpenAI `{"object":"list","data":[...]}` 形状，元素含 `id`、`context_window`（探测可得时）。请求模型不在该配置的暴露集合 → 按协议返回标准错误（Anthropic 用 `{"type":"error","error":{...}}`，OpenAI 用 `{"error":{...}}`），HTTP 400，`code = invalid_model`，message 里列出该配置可用模型。

### 9.2 转发

- 解析出 `mapped_model` 后，按入站协议过滤其全局目标链：供应商模型声明支持该协议（或供应商未探测、沿用旧配置）的目标保留，顺序不变。
- 复制入站请求体，替换顶层 `model` 为目标的远端模型名；其余字段语义不变。唯一例外：chat 协议流式请求且客户端未设置 `stream_options` 时，注入 `stream_options.include_usage = true` 以取得 usage（默认开启，`[server] inject_stream_usage = false` 或供应商级 `inject_stream_usage = false` 可关闭）。
- 出站头：透传 `anthropic-*`、`openai-*`、`x-*`（`x-opencode-session` 等）、`user-agent` 保留并追加 `mix-llm-proxy/<ver>`；剔除 `host`、`content-length`、`authorization`、`x-api-key`，按供应商鉴权方式重设。
- 入站鉴权：`inbound_token` 非空时校验 `Authorization: Bearer` 或 `x-api-key`。

### 9.3 提交点（流式）

- 非流式：完整缓冲响应体，若需脚本判断则先跑脚本，判定转移则丢弃并换下一目标，客户端只看到最终结果。
- 流式：在**第一个内容事件**（TextDelta / ThinkingDelta / ToolUseDelta 等）之前不向客户端写字节；此区间内的非 2xx 状态、SSE `error` 事件、首字超时均可触发转移。第一个内容事件到达即「提交」，此后只透传，上游错误以 SSE `error` 事件收尾。
- 每次尝试有 `first_token` 计时，用于日志与 `first_byte_timeout`。

### 9.4 判定顺序

对每个目标：
1. 熔断器打开（冷却中）→ 跳过。若整条链都在冷却中，**不做任何上游尝试**，直接向客户端返回归一化错误：HTTP 503，协议对应的标准错误体（Anthropic `overloaded_error` / OpenAI `api_error`），message 列出每个供应商的最后错误。
2. 发起请求：
   - 传输错误 / 连接超时 / 首字节超时 → 转移；
   - 状态码在 `failover.status` → 转移；`401/403` 视 `transfer_on_401_403`；
   - 流式提交前出现 SSE `error` 事件 → 默认**直接转移**（无需脚本）；
   - 请求发出前先运行请求拦截脚本：`true` 时不发请求，直接尝试下一目标；
   - 2xx 且内容正常到达（非流式）或提交前内容异常（流式）时，若配置了响应脚本则运行脚本判断：脚本结果为内容类转移的最终裁决（可触发额外转移，也可返回 false 抑制默认的内容类判断）；状态码/传输错误类判定不受脚本影响；
   - 其他 4xx（400/404/413…）→ 不转移，原样返回给客户端。
3. 成功 → 记录日志，重置该供应商熔断计数。

脚本接口（Rhai）：
```rhai
// 变量（全部只读）
status: int          // 上游 HTTP 状态码；请求拦截/传输错误时为 0
error_message: str   // 从 JSON 体提取的 message；提取不到为空
body: str            // 请求拦截=出站 JSON；响应拦截=响应体/提交点前字节
headers: map         // 小写头名 → 字符串
provider: str
model: str           // 远端模型名
attempt: int         // 1 起
first_token_ms: int  // 未收到为 -1
// 返回 bool，true = 转移
```
- 缺省 `status == 0` 表示传输错误。
- 脚本编译在配置加载时完成；运行时限制 10ms / 10 万条指令，超时或抛错按 `false` 处理并记 `script_error` 日志。
- 请求脚本挂在 `[mapped_models.X].request_script` 和 `[failover].default_request_script`；响应脚本挂在 `response_script` / `default_script`。旧的 `failover_script` 自动兼容为 `response_script`。

### 9.5 熔断

- 按「映射模型 × 供应商模型」维度（`(external_model, provider, model)`）计数：连续失败达阈值或 90s 窗口错误率 ≥ 0.6（样本 ≥ 10）→ 打开，冷却 60s。同一供应商模型在不同映射模型下是相互独立的熔断。
- 冷却支持上游 `Retry-After`（秒或 `retry-after-ms`）；连续重开未成功时冷却指数退避（1x、2x、4x…，上限 30 分钟，`Retry-After` 上限 24 小时），成功后清零。
- 冷却结束进入半开：放行 1 个探测请求，成功则关闭，失败则重新冷却。
- 被熔断跳过的目标在 attempts 日志中记为 `outcome = "circuit_open"`（熔断跳过），与实际请求出错（`http_status` / `transport` / `timeout` 等）区分；日志列表状态列显示「熔断」，详情弹窗注明「熔断跳过（冷却中，未请求上游）」。跳过不写入 requests.attempts / failover 统计。
- 流式提交点后的失败把对应 attempt 的 outcome 改写为 `transport` / `timeout` / `cancelled`；请求仍为 200 但带 error_message，日志列表标为「流断」/「取消」，不算成功。
- 状态在 TUI 实时显示：映射模型详情里每个目标一个四色圆点（灰=未请求、绿=正常、红=熔断、黄=半开校验）；供应商页显示汇总圆点（绿=所有目标健康、黄=有熔断/半开）。重启清零（不持久化）。

## 10. 日志

### 10.1 存储

`~/.mix_llm_proxy/logs.db`：

```sql
CREATE TABLE requests (
  request_id TEXT PRIMARY KEY,
  started_at_ms INTEGER NOT NULL,  -- unix ms
  protocol TEXT NOT NULL,          -- messages|responses|chat
  external_model TEXT NOT NULL,
  stream INTEGER NOT NULL,
  status_code INTEGER NOT NULL,
  final_provider TEXT,
  final_model TEXT,
  attempts INTEGER NOT NULL,
  failover INTEGER NOT NULL,       -- 是否发生过转移
  input_tokens INTEGER, output_tokens INTEGER,
  cache_read_tokens INTEGER, cache_creation_tokens INTEGER,
  reasoning_tokens INTEGER,
  latency_ms INTEGER, first_token_ms INTEGER, duration_ms INTEGER,
  error_message TEXT,
  client TEXT,                     -- 由 UA 推断：codex|claude|dsh|opencode
  session_id TEXT,
  harness TEXT,
  config_name TEXT
);
CREATE INDEX idx_requests_started ON requests(started_at_ms DESC);
CREATE INDEX idx_requests_model ON requests(external_model);
CREATE INDEX idx_requests_status ON requests(status_code);

CREATE TABLE attempts (
  request_id TEXT NOT NULL,
  attempt INTEGER NOT NULL,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  status_code INTEGER,
  outcome TEXT NOT NULL,           -- success|http_status|transport|timeout|script|circuit_open
  error_message TEXT,
  first_token_ms INTEGER,
  duration_ms INTEGER,
  request_body TEXT,               -- 目标开启 log_io_on_failure 且失败时
  response_body TEXT,
  PRIMARY KEY (request_id, attempt)
);
```

写入异步批处理（channel → 后台 task），失败不影响请求。保留策略：默认保留 30 天，启动时清理，可配。

### 10.2 TUI 日志页

- 实时 tail（最近 N 条，自动滚动，暂停键）。
- 过滤：协议、模型、供应商、状态码、是否转移、时间范围、文本搜索（错误信息/模型）。
- 列表：本地时间、状态、供应商/模型、流式标记、总耗时、生成速度、输入/输出 tokens、转移标记。
- 详情：完整时间、request id、Harness/配置、客户端、会话、协议、对外模型与实际供应商模型、首字延迟、生成耗时、输入/输出/缓存读/缓存写/推理 tokens、`tps`、错误和 attempts 列表。
- 顶部统计条：近 24h 请求数、成功数、转移次数、Token 总量（B/M 简化）、平均耗时、QPS、平均首字、聚合输出 `tps`、输入/输出 tokens。

## 11. TUI

### 11.1 页面

```
┌ mix_llm_proxy ── 运行中 127.0.0.1:15722 ── 上电 01:23:45 ─────────────┐
│ 概览 │ 供应商 │ 映射模型 │ Agent │ 日志 │ 设置                           │
├────────────────────────────────────────────────────────────────────────┤
│  … 当前页内容 …                                                         │
├────────────────────────────────────────────────────────────────────────┤
│ j/k 移动  Enter 编辑  a 新增  d 删除  J/K 上移/下移  s 保存  ? 帮助      │
└────────────────────────────────────────────────────────────────────────┘
```

1. **概览**：服务状态、端口、暴露模型数与协议、各 agent 接管状态、今日统计、最近错误。
2. **供应商**：列表（名称、base、探测到的协议徽标、熔断状态）；增删改；「重新探测」；编辑时展示该供应商模型（来自 `/models`）。
3. **映射模型**：左侧 `mapped_model` 列表；`e` 编辑外部模型自身，`l/Enter` 进入右侧故障转移链。链中每条 `provider / model` 可设置 `log_io_on_failure`；`J/K` 排序，`a` 从「探测到的供应商模型」里选。外部模型编辑表单包含 Req/Res 两层拦截脚本。
4. **Harness**：每个 Harness 可有多套命名配置；每套配置选择关闭、仅 HTTP 或接管；角色映射使用下拉框（Claude Code: sonnet/opus/fable/haiku 等）。
5. **日志**：§10.2。
6. **设置**：端口、超时、熔断参数、按键预设、语言、日志保留。

### 11.2 快捷键

- `[keys] preset` 选 `traditional` 或 `vim`，动作级覆盖见 `[keys.bindings]`。
- 动作名：`list.up/down/top/bottom`、`focus.enter/back`、`item.add/delete/toggle`、`item.move_up/move_down`、`save`、`refresh`、`logs.pause/follow/errors`、`help`、`quit`。
- 层级语义统一：左侧菜单 → 页面列表 → 详情 → 最终编辑。
- `j/k` 永远在当前列表中上下移动；在左侧菜单中即上下选择页面。
- `l`/Enter 永远进入下一层；到最终层时执行编辑/打开。`h`/Esc 永远返回上一层；Esc 同时关闭弹框。
- traditional：方向键上下移动、左右进出层级 + Enter 进入/编辑 + Esc 返回 + `a/d` 增删 + Shift+↑/↓ 排序 + Space 开关 + `s` 保存 + `?` 帮助 + `q` 退出。
- vim：`j/k` 移动 + `h/l` 进出层级 + Enter 进入/编辑 + Esc 返回 + `g/G` 首尾 + `a/x` 增删 + `J/K` 排序 + Space 开关 + `s` 保存 + `?` 帮助 + `q` 退出。
- 表单里 Tab 切换字段；文本输入框中 `j/k/a/x` 等按普通字符键入，不触发全局动作。
- 帮助浮层实时显示当前预设的实际绑定。

## 12. Agent 接管

### 12.1 语义

- `[[agents.X.configs]]` 中每套配置独立选择 `status = "off" | "http" | "takeover"`。
- `off`：不开放该配置的 HTTP 路由。
- `http`：开放 `/{harness}/{配置名}/v1/...`，但不写 Harness 配置；适合启动 Harness 时临时指定 base URL。
- `takeover`：开放 HTTP 路由并写入 Harness 默认配置；同一 Harness 最多一套 `takeover`。
- **写盘时机**：只有配置切换为 `takeover` 才覆盖 Harness 配置；切换为 `http`/`off` 时，如果原配置是接管状态，则恢复备份。
- 退出 TUI/进程**不自动还原**（服务常驻语义，与 cc-switch 一致）。
- 启动自检：服务启动时读取已接管 agent 的当前配置与期望值比对：
  - 一致 → 状态「已应用」；
  - 不一致且指向本服务 → 可一键重新应用；
  - 不一致且不指向本服务（用户手改）→ 标「漂移」，不自动覆盖，提示用户选择应用或还原。

### 12.2 各 agent 写入方式

Harness 公共元数据与接管驱动集中注册在 `HARNESS_SPECS`：key、显示名、icon、入站协议、内置角色，以及 `apply/revert/status` 三个接管回调。配置存储为 `agents.<key>` 映射，路由、TUI 列表、角色下拉、状态自检和删除模型时的引用清理都遍历注册表，因此新增支持现有协议的 Harness 时不需要增加固定枚举或 `AgentsConfig` 字段，只需增加注册项和对应接管适配器。Gemini/Antigravity 还需要先实现 Gemini 原生协议驱动。

| agent | 文件 | 方式 |
|---|---|---|
| codex | `~/.codex/config.toml` | `toml_edit` 保留格式：托管块写 `base_url=http://127.0.0.1:15722/codex/<配置名>/v1`、`wire_api="responses"`、顶层 `model_provider` 与 `model=<roles.default>` |
| dsh | 每个选中 dsh profile 的 `cordis.patch.yml` + `~/.dsh-tui/model.json` + credentials | route baseURL=`http://127.0.0.1:15722/dsh/<配置名>/v1`，写入该命名配置的模型列表与默认模型 |
| claude | `~/.claude/settings.json` | 只修改 `env` 块中的 base URL、token 与角色模型，其余键保留 |
| opencode | `~/.config/opencode/opencode.json` | 增加 OpenAI-compatible provider，并选择 `mix-llm-proxy/<model>` 为默认模型 |
| openclaw | `~/.openclaw/openclaw.json` | 在 `models.providers` 增加 `mix-llm-proxy`，设置 `agents.defaults.model.primary` |
| pi | `~/.pi/agent/models.json` | 仅追加 `providers.mix-llm-proxy`；默认 provider/model 仍由 Pi 管理 |
| hermes | `~/.hermes/config.yaml` | 在 `custom_providers` 中维护 `mix-llm-proxy`，设置 `model.provider/default` |

dsh 的三处文件中，`cordis.patch.yml` 与 `.credentials.yaml` 属「配置」，`~/.dsh-tui/model.json` 属「界面选择状态」；三者都在 apply/revert/备份范围内，仅当 dsh 代理开启时写。

- 每次写入前备份到 `~/.mix_llm_proxy/backups/<agent>-<timestamp>.<ext>`；「还原」从最近备份恢复；备份保留最近 20 份。
- 只改托管块/托管键，其他内容原样保留（toml_edit）。dsh 的 YAML 无保格式库，整体重写，但只动两个已知 entry 的 config，其余结构保持。
- 若目标文件不存在：codex 创建最小配置；dsh profile 不存在则跳过并报错。
- **codex 冲突**：`~/.codex/config.toml` 的顶层 `model_provider`/`model` 可能已被其他工具（如 CCR 托管块）占用。apply 不自动覆盖：先写 `[model_providers.mix-llm-proxy]` 表；若顶层键已存在且不属于我们 → 状态标「冲突」，提示三选一（覆盖并备份旧值 / 仅写 provider 表 / 取消）。
- **dsh patch 写回**：`cordis.patch.yml` 只做「读全文件 → 改 `llm-pi-ai` 与 `agent-default-model` 两个 entry 的 config → 整体重写」。因 patch 的 config 是整行替换而非深合并，我们总是基于当前文件的完整内容重建该 entry，不丢失其他 provider。文件若含非注释的 `!!js` 标签（serde_yaml 无法往返）→ 拒绝写入并报错，不尝试保留。当前用户五个 profile 实测均无真实 `!!js`（仅模板注释）。

### 12.3 测试期例外

开发/集成测试**不写入真实配置**：
- codex：`CODEX_HOME=<临时目录>`，在临时 `config.toml` 里写 provider 指向本服务，用 `codex exec "..."` 验证。
- dsh：`DSH_HOME=<临时目录>` 复制 profile，用 `--patch` 覆盖或临时 patch 文件。
- 不使用 claude 作为任何测试客户端。

## 13. 项目结构

```
mix_llm_proxy/
  Cargo.toml                 # workspace
  crates/
    mix-core/                # 配置、探测、路由、故障转移、脚本、日志存储
      src/config.rs  provider.rs  route.rs  failover.rs  script.rs  logstore.rs
    mix-server/              # axum 协议面
      src/lib.rs  messages.rs  responses.rs  chat.rs  models.rs  auth.rs  sse.rs  errors.rs
    mix-tui/                 # nsh 界面
      src/lib.rs  app.rs  pages/{overview,providers,mapped_models,agents,logs,settings}.rs  keys.rs
    mix-llm-proxy/           # 二进制：启动 tokio + TUI；子命令 serve（无头）
      src/main.rs
  docs/superpowers/specs/
```

依赖：`tokio`、`axum`、`reqwest`（stream）、`serde`/`serde_json`、`toml`/`toml_edit`、`serde_yaml`、`rusqlite`（bundled）、`rhai`、`tracing`、`nsh-core`/`nsh-base`/`nsh-platform-tui`/`nsh-platform-*`。

二进制入口：`mix-llm-proxy`（默认启 TUI）与 `mix-llm-proxy serve`（仅服务，供开机自启）。两者读同一配置。

## 14. 测试策略

- 单元：配置解析/校验、探测结果解析、路由选择、熔断状态机、脚本执行（含超时与报错）、SSE 提交点判定（构造字节流）。
- 集成：本地假上游（axum）模拟 500/超时/首字慢/SSE error，断言转移与日志。
- 端到端（**只用 codex**）：临时 `CODEX_HOME` 配置指向本服务，运行 `codex exec` 一个短任务，断言日志中 requests 记录 status 200 且 protocol=responses。故障转移 E2E：链首目标指向假上游返回 500，断言第二次尝试成功。
- 不触碰 claude / 真实 `~/.codex`、`~/.dsh`。cc-switch 仅在**手动冒烟测试**时只读获取真实 sk（写进本项目的本地配置，配置目录 gitignore）；自动测试一律用假上游，不发起真实网络请求。
- TUI 用 `nsh-platform-tui` 的 `TestBackend` 做渲染断言；脚本逻辑不进 TUI 测试。

## 15. 分阶段

- **P0 骨架**：workspace、配置模型、命名空间 `models`/`messages` 端点、非流式透传单供应商、日志落库。
- **P1 三协议 + 流式**：responses/chat、SSE 透传与提交点、usage 提取。
- **P2 故障转移**：目标链、状态码判定、Rhai 脚本、熔断。
- **P3 TUI**：六页、键位预设、编辑保存与热重载。
- **P4 Agent 接管**：codex/dsh 写入、备份/还原、启动自检；claude 只读展示。
- **P5 硬化**：超时矩阵、错误归一、日志清理、e2e 故障转移用例。

## 16. 风险

- **nsh TUI 稳定性**：0.5.0 较新；若遇到阻塞，TUI 层退化为 ratatui 直写（nsh 组件层在 mix-tui 内隔离，可替换）。
- **上游字段漂移**：透传策略已把影响限制在 usage 提取，提取失败只丢日志字段，不影响转发。
- **供应商差异**：个别供应商对 `stream`/`tools` 支持不全，错误原样返回并记日志，不在代理层修补。
- **dsh patch 文件整体重写**：用户注释会丢失；以备份缓解，文档写明。
