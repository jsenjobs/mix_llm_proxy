//! The six pages plus the actions their key bindings call.

pub mod agents;
pub mod logs;
pub mod mapped_models;
pub mod overview;
pub mod providers;
pub mod settings;

use std::rc::Rc;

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
        _ => 0,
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
