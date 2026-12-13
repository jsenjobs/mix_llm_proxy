//! The six pages plus the actions their key bindings call.

pub mod agents;
pub mod logs;
pub mod mapped_models;
pub mod modals;
pub mod overview;
pub mod providers;
pub mod settings;

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{PAGES, Page, Ui};

/// Move the list cursor on the current page by `delta` rows.
pub fn move_selection(ui: &Rc<Ui>, delta: isize) {
    let page = ui.page.get();
    let count = row_count(ui, page);
    if count == 0 {
        return;
    }
    // The logs page has as many rows as the database currently returns.
    let count = if page == Page::Logs {
        log_row_count(ui).min(count)
    } else {
        count
    };
    if count == 0 {
        return;
    }
    let current = ui.selected_index(page) as isize;
    let next = (current + delta).clamp(0, count as isize - 1) as usize;
    ui.select(page, next);
}

/// Switch to the next (`delta = 1`) or previous page, wrapping.
pub fn next_page(ui: &Rc<Ui>, delta: isize) {
    let current = PAGES
        .iter()
        .position(|(page, _)| *page == ui.page.get())
        .unwrap_or(0) as isize;
    let count = PAGES.len() as isize;
    let next = (current + delta).rem_euclid(count) as usize;
    ui.page.set(PAGES[next].0);
}

/// How many rows a page's list shows (0: no list).
pub fn row_count(ui: &Rc<Ui>, page: Page) -> usize {
    match page {
        Page::Providers => ui.draft.with(|d| d.config.providers.len()),
        Page::Models => ui.draft.with(|d| d.config.mapped_models.len()),
        Page::Agents => 4,
        Page::Settings => crate::pages::settings::ROW_COUNT,
        Page::Logs => crate::pages::logs::LOG_ROWS,
        Page::Overview => 0,
    }
}

/// Move the selected item within its ordered list (provider order is a map,
/// so only mapped-model chains and agent selections move).
pub fn move_item(ui: &Rc<Ui>, delta: isize) {
    match ui.page.get() {
        Page::Models => {
            let index = ui.selected_index(Page::Models);
            let protocol = ui.protocol_tab.get();
            ui.draft.update(|draft| {
                let name = draft
                    .config
                    .mapped_models
                    .keys()
                    .nth(index)
                    .cloned()
                    .unwrap_or_default();
                if let Some(model) = draft.config.mapped_models.get_mut(&name) {
                    let chain = model.chain_mut(protocol);
                    let target_index = draft.chain_cursor.get(&(name.clone(), protocol.key().to_string())).copied().unwrap_or(0);
                    if chain.len() > 1 {
                        let to = (target_index as isize + delta).clamp(0, chain.len() as isize - 1) as usize;
                        if to != target_index {
                            let target = chain.remove(target_index);
                            chain.insert(to, target);
                            draft
                                .chain_cursor
                                .insert((name, protocol.key().to_string()), to);
                        }
                    }
                    draft.dirty = true;
                }
            });
        }
        Page::Agents => {
            // Agent 0 = codex, 1 = dsh; ordering is the mapped_models list
            // itself, so J/K on an agent page does nothing yet.
        }
        _ => {}
    }
}

/// How many rows the logs list actually has right now.
pub fn log_row_count(ui: &Rc<Ui>) -> usize {
    let filter = ui.log_filter.get();
    ui.gateway
        .logs
        .recent(crate::pages::logs::LOG_ROWS, &filter)
        .map(|rows| rows.len())
        .unwrap_or(0)
}

/// Open the detail modal for the log row under the cursor.
pub fn open_log_detail(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Logs);
    let filter = ui.log_filter.get();
    let rows = ui.gateway.logs.recent(crate::pages::logs::LOG_ROWS, &filter).unwrap_or_default();
    let Some(row) = rows.into_iter().nth(index) else {
        return;
    };
    let attempts = ui.gateway.logs.attempts(&row.request_id).unwrap_or_default();
    ui.detail.set(Some((row, attempts)));
}

/// Move the cursor to the first (`last = false`) or last row of the page.
pub fn jump_selection(ui: &Rc<Ui>, last: bool) {
    let page = ui.page.get();
    let count = row_count(ui, page);
    if count == 0 {
        return;
    }
    let count = if page == Page::Logs {
        log_row_count(ui).min(count)
    } else {
        count
    };
    if count == 0 {
        return;
    }
    ui.select(page, if last { count - 1 } else { 0 });
}

/// Pause or resume the logs page's automatic refresh.
pub fn toggle_logs_paused(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Logs {
        return;
    }
    let paused = !ui.logs_paused.get();
    ui.logs_paused.set(paused);
    ui.status.set(if paused {
        "日志已暂停".into()
    } else {
        "日志恢复实时".into()
    });
}

/// Resume the logs page's live refresh (a no-op elsewhere).
pub fn resume_logs(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Logs {
        return;
    }
    ui.logs_paused.set(false);
    ui.status.set("日志恢复实时".into());
}

/// Apply or revert an agent's managed configuration, then refresh status.
pub fn takeover_action(ui: &Rc<Ui>, kind: mix_core::takeover::AgentKind, apply: bool) {
    let config = ui.draft.with(|draft| draft.config.clone());
    let paths = mix_core::takeover::TakeoverPaths::system();
    let result = if apply {
        mix_core::takeover::apply(&paths, &config, kind)
    } else {
        mix_core::takeover::revert(&paths, kind)
    };
    match result {
        Ok(()) => ui.status.set(format!(
            "{} {}",
            kind.key(),
            if apply { "已应用" } else { "已还原" }
        )),
        Err(error) => ui.status.set(format!("{} 操作失败: {error}", kind.key())),
    }
    refresh_takeover(ui);
}

/// Add a new provider row and open it for editing.
pub fn add_provider(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Providers {
        return;
    }
    ui.draft.update(|draft| {
        let mut index = draft.config.providers.len() + 1;
        let mut name = format!("provider{index}");
        while draft.config.providers.contains_key(&name) {
            index += 1;
            name = format!("provider{index}");
        }
        draft
            .config
            .providers
            .insert(name, mix_core::config::Provider::default());
        draft.dirty = true;
    });
    let index = row_count(ui, Page::Providers).saturating_sub(1);
    ui.select(Page::Providers, index);
    edit_selected(ui);
}

/// Delete the selected provider after clearing its references.
pub fn delete_selected(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Providers {
        return;
    }
    let index = ui.selected_index(Page::Providers);
    let Some(name) = ui
        .draft
        .with(|d| d.config.providers.keys().nth(index).cloned())
    else {
        return;
    };
    let used: Vec<String> = ui.draft.with(|d| {
        let mut used = Vec::new();
        for (model, mapped) in &d.config.mapped_models {
            for protocol in [
                mix_core::protocol::Protocol::Messages,
                mix_core::protocol::Protocol::Responses,
                mix_core::protocol::Protocol::Chat,
            ] {
                if mapped.chain(protocol).iter().any(|t| t.provider == name) {
                    used.push(format!("{model}/{}", protocol.key()));
                }
            }
        }
        used
    });
    if !used.is_empty() {
        ui.status
            .set(format!("{name} 仍被引用（{}），先删除这些目标", used.join(", ")));
        return;
    }
    let removed = ui.draft.with(|draft| draft.config.providers.contains_key(&name));
    if removed {
        ui.draft.update(|draft| {
            draft.config.providers.remove(&name);
            draft.dirty = true;
        });
    }
    if removed {
        let count = row_count(ui, Page::Providers);
        ui.select(Page::Providers, index.min(count.saturating_sub(1)));
        ui.status.set(format!("已删除 {name}，按保存键写入配置"));
    }
}

/// Re-probe the selected provider (protocols, models, usage).
pub fn probe_selected(ui: &Rc<Ui>) {
    let page = ui.page.get();
    let name = match page {
        Page::Providers => {
            let index = ui.selected_index(Page::Providers);
            ui.draft
                .with(|d| d.config.providers.keys().nth(index).cloned())
        }
        _ => None,
    };
    let Some(name) = name else {
        return;
    };
    let config = ui.draft.with(|d| d.config.clone());
    let (tx, rx) = crossbeam_channel::unbounded();
    crate::state::spawn_probe(name.clone(), config, ui.gateway.home.clone(), tx);
    ui.status.set(format!("正在探测 {name}"));
    let ui = ui.clone();
    set_interval(std::time::Duration::from_millis(100), move || {
        if let Ok(crate::state::ServerEvent::ProbeDone { provider, report }) = rx.try_recv() {
            ui.probe_cache.update(|cache| {
                cache.0.insert(provider.clone(), report.clone());
            });
            let usage = report
                .usage
                .as_ref()
                .map(|u| u.lines.join(" · "))
                .unwrap_or_else(|| "无用量接口".into());
            ui.status.set(format!(
                "{}: {} 个模型, {} 项非空协议, 用量 {}",
                provider,
                report.models.len(),
                report.protocols.len(),
                usage
            ));
        }
    });
}

/// Open the inline editor for the selected provider.
pub fn edit_selected(ui: &Rc<Ui>) {
    // With a modal open, the edit key's job is to save it.
    if ui.kit.with(|kit| kit.is_some()) {
        modals::commit(ui);
        return;
    }
    if ui.detail.with(|detail| detail.is_some()) {
        ui.detail.set(None);
        return;
    }
    match ui.page.get() {
        Page::Settings => {
            modals::edit_setting(ui);
            return;
        }
        Page::Agents => {
            modals::edit_agent(ui);
            return;
        }
        Page::Providers => {
            modals::edit_provider(ui);
            return;
        }
        Page::Logs => {
            open_log_detail(ui);
            return;
        }
        _ => return,
    }
    #[allow(unreachable_code)]
    if ui.editor.get().is_some() {
        commit_editor(ui);
        return;
    }
    let index = ui.selected_index(Page::Providers);
    let Some((name, provider)) = ui.draft.with(|d| {
        d.config
            .providers
            .iter()
            .nth(index)
            .map(|(name, provider)| (name.clone(), provider.clone()))
    }) else {
        return;
    };
    let editor = crate::app::Editor {
        name: name.clone(),
        name_value: signal(name.clone()),
        base_value: signal(provider.base_url.clone()),
        key_value: signal(provider.api_key.clone()),
    };
    ui.editor_field.set(crate::app::EditorField::Name);
    ui.editor.set(Some(editor));
    ui.status.set(format!("编辑 {name}：Tab 切换字段，Enter 保存，Esc 取消"));
}

/// Write the open editor back into the draft.
pub fn commit_editor(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        modals::commit(ui);
        return;
    }
    if ui.page.get() == Page::Settings {
        crate::pages::settings::commit_editor(ui);
        return;
    }
    if ui.page.get() == Page::Agents {
        commit_agent_editor(ui);
        return;
    }
    let Some(editor) = ui.editor.get() else {
        return;
    };
    let new_name = editor.name_value.get().trim().to_string();
    let base = editor.base_value.get().trim().to_string();
    let key = editor.key_value.get().trim().to_string();
    if new_name.is_empty() {
        ui.status.set("供应商名称不能为空".into());
        return;
    }
    let old_name = editor.name.clone();
    ui.draft.update(|draft| {
        if let Some(mut provider) = draft.config.providers.remove(&old_name) {
            provider.base_url = base;
            provider.api_key = key;
            draft.config.providers.insert(new_name.clone(), provider);
        }
        draft.dirty = true;
    });
    ui.editor.set(None);
    ui.status.set(format!("{new_name} 已修改，按保存键写入配置"));
}

/// Open the selected agent for editing: enable flag, mapped models, roles.
pub fn edit_agent(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Agents {
        return;
    }
    if ui.agent_editor.with(|editor| editor.is_some()) {
        commit_agent_editor(ui);
        return;
    }
    let kind = selected_agent(ui);
    let config = ui.draft.with(|draft| draft.config.clone());
    let agent = match kind {
        mix_core::takeover::AgentKind::Codex => &config.agents.codex,
        mix_core::takeover::AgentKind::Dsh => &config.agents.dsh,
        mix_core::takeover::AgentKind::Claude => &config.agents.claude,
        mix_core::takeover::AgentKind::Opencode => &config.agents.opencode,
    };
    let role_names: &[&str] = match kind {
        mix_core::takeover::AgentKind::Claude => &["sonnet", "opus", "fable", "haiku"],
        _ => &["default"],
    };
    let mut fields = vec![crate::app::AgentField {
        label: "开启代理（true/false）",
        value: signal(if agent.enabled { "true" } else { "false" }.to_string()),
    }];
    fields.push(crate::app::AgentField {
        label: "映射模型（逗号分隔）",
        value: signal(agent.mapped_models.join(", ")),
    });
    for role in role_names {
        fields.push(crate::app::AgentField {
            label: match *role {
                "default" => "默认角色模型",
                "sonnet" => "sonnet 角色模型",
                "opus" => "opus 角色模型",
                "fable" => "fable 角色模型",
                _ => "haiku 角色模型",
            },
            value: signal(agent.roles.get(*role).cloned().unwrap_or_default()),
        });
    }
    ui.agent_editor.set(Some(crate::app::AgentEditor {
        kind,
        fields,
        focus: signal(0),
    }));
    ui.status.set(format!(
        "编辑 {}：Tab 切换字段，Enter 保存到草稿，Esc 取消",
        kind.key()
    ));
}

/// Write the agent editor back into the draft.
pub fn commit_agent_editor(ui: &Rc<Ui>) {
    let Some(editor) = ui.agent_editor.get() else {
        return;
    };
    let enabled_text = editor
        .fields
        .first()
        .map(|field| field.value.get())
        .unwrap_or_default();
    let enabled = match enabled_text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "开" | "yes" | "on" => true,
        "false" | "0" | "关" | "no" | "off" | "" => false,
        other => {
            ui.status.set(format!(
                "{}：开启代理只接受 true 或 false（收到 `{other}`）",
                editor.kind.key()
            ));
            return;
        }
    };
    let models: Vec<String> = editor
        .fields
        .get(1)
        .map(|field| {
            field
                .value
                .get()
                .split([',', '，'])
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let role_fields = &editor.fields[2.min(editor.fields.len())..];
    let roles: std::collections::BTreeMap<String, String> = role_fields
        .iter()
        .filter_map(|field| {
            let role = match field.label {
                "默认角色模型" => "default",
                "sonnet 角色模型" => "sonnet",
                "opus 角色模型" => "opus",
                "fable 角色模型" => "fable",
                "haiku 角色模型" => "haiku",
                _ => return None,
            };
            let value = field.value.get().trim().to_string();
            (!value.is_empty()).then(|| (role.to_string(), value))
        })
        .collect();
    ui.draft.update(|draft| {
        let agent = match editor.kind {
            mix_core::takeover::AgentKind::Codex => &mut draft.config.agents.codex,
            mix_core::takeover::AgentKind::Dsh => &mut draft.config.agents.dsh,
            mix_core::takeover::AgentKind::Claude => &mut draft.config.agents.claude,
            mix_core::takeover::AgentKind::Opencode => &mut draft.config.agents.opencode,
        };
        agent.enabled = enabled;
        agent.mapped_models = models;
        agent.roles = roles;
        draft.dirty = true;
    });
    ui.agent_editor.set(None);
    ui.status
        .set(format!("{} 已修改，按保存键写入配置", editor.kind.key()));
}

/// Move the agent editor's focus to the next field.
pub fn next_agent_field(ui: &Rc<Ui>) {
    let Some(editor) = ui.agent_editor.get() else {
        return;
    };
    let count = editor.fields.len().max(1);
    editor.focus.update(|focus| *focus = (*focus + 1) % count);
}

/// Leave the editor without saving.
pub fn cancel_editor(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) || ui.detail.with(|detail| detail.is_some()) {
        modals::cancel(ui);
        return;
    }
    if ui.agent_editor.with(|editor| editor.is_some()) {
        ui.agent_editor.set(None);
        ui.status.set("已取消编辑".into());
        return;
    }
    if ui.setting_editor.with(|editor| editor.is_some()) {
        ui.setting_editor.set(None);
        ui.status.set("已取消编辑".into());
        return;
    }
    ui.editor.set(None);
    ui.status.set("已取消编辑".into());
}

/// Move the editor's focus to the next field.
pub fn next_editor_field(ui: &Rc<Ui>) {
    let next = if ui.editor_field.get() == crate::app::EditorField::ApiKey {
        crate::app::EditorField::Name
    } else if ui.editor_field.get() == crate::app::EditorField::Name {
        crate::app::EditorField::BaseUrl
    } else {
        crate::app::EditorField::ApiKey
    };
    ui.editor_field.set(next);
}

/// The agent the Agent page's cursor points at, in the page's own order.
pub fn selected_agent(ui: &Rc<Ui>) -> mix_core::takeover::AgentKind {
    let index = ui.selected_index(Page::Agents);
    agents::AGENT_ORDER[index.min(agents::AGENT_ORDER.len() - 1)]
}

/// Recompute every agent's takeover status for display.
pub fn refresh_takeover(ui: &Rc<Ui>) {
    let config = ui.draft.with(|draft| draft.config.clone());
    let paths = mix_core::takeover::TakeoverPaths::system();
    let statuses = mix_core::takeover::status_all(&paths, &config);
    ui.takeover.update(|map| {
        map.clear();
        for (kind, status) in statuses {
            map.insert(kind.key().to_string(), status.label());
        }
    });
}

/// Validate the draft and save it through the gateway.
pub fn save(ui: &Rc<Ui>) {
    let config = ui.draft.with(|draft| draft.config.clone());
    let errors = config.validate();
    if let Some(first) = errors.first() {
        ui.status.set(format!("保存失败: {first}"));
        return;
    }
    match ui.gateway.save(&config) {
        Ok(()) => {
            ui.draft.update(|draft| draft.dirty = false);
            ui.status.set("已保存".into());
        }
        Err(error) => ui.status.set(format!("保存失败: {error}")),
    }
}
