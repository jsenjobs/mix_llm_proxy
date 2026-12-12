//! The six pages plus the actions their key bindings call.

pub mod agents;
pub mod logs;
pub mod mapped_models;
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
        Page::Agents => 2,
        Page::Settings => crate::pages::settings::ROW_COUNT,
        Page::Logs => 0,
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

/// Move the cursor to the first (`last = false`) or last row of the page.
pub fn jump_selection(ui: &Rc<Ui>, last: bool) {
    let page = ui.page.get();
    let count = row_count(ui, page);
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
    match ui.page.get() {
        Page::Settings => {
            crate::pages::settings::edit_selected(ui);
            return;
        }
        Page::Providers => {}
        _ => return,
    }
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
    if ui.page.get() == Page::Settings {
        crate::pages::settings::commit_editor(ui);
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

/// Leave the editor without saving.
pub fn cancel_editor(ui: &Rc<Ui>) {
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

/// The agent the Agent page's cursor points at (only codex and dsh act).
pub fn selected_agent(ui: &Rc<Ui>) -> mix_core::takeover::AgentKind {
    match ui.selected_index(Page::Agents) {
        1 => mix_core::takeover::AgentKind::Dsh,
        _ => mix_core::takeover::AgentKind::Codex,
    }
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
