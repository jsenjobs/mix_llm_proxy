# TUI 与映射模型优化设计（2026-12-19）

状态：已与用户确认方案，进入实现

## 1. 意图

解决五个问题：Claude Harness 的固定角色映射交互、表单下拉选择造成的布局跳动、深色主题灰暗文字对比度不足、新增 `opcworker` 映射模型、以及故障转移脚本对请求 JSON 字段的结构化访问。

## 2. 目标

1. Harness 配置按“模型槽”选择映射模型：
   - Claude（内置角色 `default/sonnet/opus/fable/haiku`）显示固定的 5 个角色槽，角色名只读；其中 `default` 显示为“默认（无名）”；每个槽选择一个映射模型或“不映射”；该配置暴露的 `mapped_models` 由被选中的角色自动推导（去重、保持稳定顺序）。
   - 其余 Harness 不需要名字：保持“暴露映射模型”多选，不带角色名称；单 `default` 角色的 Harness 提交时仍把第一个暴露模型写入 `roles.default`（与现有接管适配器行为一致）；无角色的 Harness 不写 `roles`。
   - 存储继续使用现有 `AgentConfig { mapped_models, roles }`，兼容已有数据库配置，不引入迁移。
2. 表单下拉改为独立选择弹层：
   - 表单内只显示选择框当前值，布局固定；字段获得焦点只改变高亮，不改变几何布局。
   - 在选择字段上按 Enter/Space 打开一个独立的模态选择框（叠加在表单之上），支持输入关键字过滤、↑↓/j/k 移动高亮、Enter 确认、Esc 取消返回表单、点击选项确认。
   - 保留 ←/→ 在聚焦选择字段上直接切换选项（现有快捷键习惯）；↑/↓ 在表单中始终切换字段焦点（不再在选择字段上偷偷改值）。
3. 深色主题提高对比度：将 `muted-foreground` 提亮到接近白色（冷白，约 oklch 0.90），关键文字使用 `foreground`/亮色，`Tone::Muted` 徽章改为高对比组合。
4. 在用户数据库配置中新增 `mapped_models.opcworker`，目标依次连接四个供应商的 `deepseek-v4.1-flash`：
   opendesign / `deepseek-v4.1-flash` → r4 / `deepseek-v4.1-flash` → opencode / `deepseek-v4.1-flash` → commandcode / `deepseek/deepseek-v4.1-flash`。
   只取精确模型名，不包含 `-fast`、`-eco` 等变体。当前运行的 TUI 需要重启后生效，避免其内存旧配置回写覆盖。
5. 故障转移脚本：
   - 响应侧维持现有能力：`response_script = 'status == 400 && error_message.contains("…")'` 即可在 HTTP 400 且消息命中时故障转移（400 不在默认状态列表，需脚本命中）。
   - 请求侧：仅在映射模型配置了 `request_script` 时，把已解析的请求 JSON（`Value`，包含改写后的目标模型名）暴露给 Rhai 变量 `request`，支持 `request["field"] == "value"` 与嵌套访问；保留 `body` 原始字符串兼容。未配置 `request_script` 时不做任何 JSON 转换/解析。脚本返回 `true` 跳过当前目标。

## 3. 非目标

- 不做协议翻译、不改变故障转移顺序/熔断语义。
- 不重写所有页面，只调整编辑表单、选择弹层与主题颜色。
- 不改变 `opcworker` 以外任何现有映射模型配置。
- 不引入配置迁移或新的持久化字段。

## 4. 约束

- Rust 2024，nsh 0.5 TUI。
- 配置存于 SQLite `settings.config` TOML；现有测试（mix-core、mix-server、mix-tui render）必须继续通过或按新交互更新。
- 真实用户数据库修改需在应用停止/重启边界完成。

## 5. 方案选择

- 角色映射：考虑过新增持久化槽模型（需迁移、改接管适配器）与在现有 `roles`/`mapped_models` 上做 UI 推导。选择后者：向后兼容、改动集中在 TUI 提交逻辑与展示。
- 下拉：考虑过修复就地展开（仍会顶开布局）与侧边面板（查找成本高）。选择独立选择弹层：表单零位移、长列表可过滤、键鼠一致。
- 对比度：选择提亮主题 token 并消除 `Tone::Muted` 灰色徽章；不改动各页面布局。
- JSON：按用户要求，仅在存在请求脚本时转换请求 JSON，避免无脚本请求的额外成本。

## 6. 实现要点

- `crates/mix-tui/src/kit.rs`：`selector` 不再就地展开；新增选择弹层状态与渲染、过滤/高亮/确认/取消逻辑；弹层仍用共享模态卡片样式。
- `crates/mix-tui/src/app.rs`、`crates/mix-tui/src/pages/modals.rs`：Enter/Space/Esc/↑↓/Tab 路由优先处理弹层；聚焦词聚焦选择字段打开弹层；提交前推导角色/暴露列表；表单重新聚焦。
- `crates/mix-tui/src/theme.rs`、`components.rs`、相关硬编码 `muted_foreground` 处：高对比配色。
- `crates/mix-core/src/script.rs`、`crates/mix-tui/src/pages/modals.rs`（占位提示）：向请求脚本暴露 `request` 变量。
- `crates/mix-server/src/forward.rs`：仅在存在请求脚本时向脚本传递已解析请求 JSON。
- 数据：通过 SQLite 更新 `settings.config` 增加 `opcworker` 映射。
- 测试：新增/更新脚本单测、TUI 渲染交互测试（角色槽、选择弹层、过滤、取消、对比度 token）、保持已有测试通过。

## 7. 待实现者注意

- 修改用户数据库后提醒重启 TUI。
- 选择弹层打开时，Enter/Esc/Tab 不得误触发表单提交或关闭表单。
