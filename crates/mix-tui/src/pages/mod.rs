//! The six pages plus the actions their key bindings call.

pub mod agents;
pub mod health;
pub mod logs;
pub mod mapped_models;
pub mod modals;
pub mod overview;
pub mod providers;
pub mod settings;

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{PAGES, Page, Pane, Ui};

/// The target cursor of `model`.
pub fn chain_cursor(ui: &Rc<Ui>, model: &str) -> usize {
    ui.draft
        .with(|draft| draft.chain_cursor.get(model).copied().unwrap_or(0))
}

fn set_chain_cursor(ui: &Rc<Ui>, model: &str, index: usize) {
    ui.draft.update(|draft| {
        draft.chain_cursor.insert(model.to_string(), index);
    });
}

/// Length of the selected model's target chain.
fn selected_chain_len(ui: &Rc<Ui>) -> (String, usize) {
    let index = ui.selected_index(Page::Models);
    ui.draft.with(|draft| {
        let name = draft
            .config
            .mapped_models
            .keys()
            .nth(index)
            .cloned()
            .unwrap_or_default();
        let len = draft
            .config
            .mapped_models
            .get(&name)
            .map(|model| model.targets.len())
            .unwrap_or(0);
        (name, len)
    })
}

/// Move the keyboard hour cursor of the overview completed-hours chart.
/// `delta = 1` selects a newer hour (toward now), `-1` an older one.
fn move_overview_hour(ui: &Rc<Ui>, delta: isize) {
    let current = ui.overview_pinned_hour.get_untracked();
    let current_hour = mix_core::logstore::now_ms().div_euclid(mix_core::logstore::HOUR_MS)
        * mix_core::logstore::HOUR_MS;
    let visible = ui.overview_visible_hours() as i64;
    let first = current_hour - visible * mix_core::logstore::HOUR_MS;
    let last = current_hour - mix_core::logstore::HOUR_MS;
    let next = match current {
        Some(start) => (start + delta as i64 * mix_core::logstore::HOUR_MS).clamp(first, last),
        None => last,
    };
    ui.overview_pinned_hour.set(Some(next));
    announce_overview_hour(ui, next);
}

fn announce_overview_hour(ui: &Rc<Ui>, start: i64) {
    let end = start + mix_core::logstore::HOUR_MS;
    ui.status.set(format!(
        "已选 {}–{}",
        crate::format::hour_minute(start),
        crate::format::hour_minute(end)
    ));
}

/// Scroll both of the overview's bottom panels a page at a time from the
/// keyboard. Wheel scrolling remains independent per panel.
pub fn scroll_overview(ui: &Rc<Ui>, direction: isize) {
    if ui.page.get() != Page::Overview
        || ui.sidebar_focused()
        || ui.help_open.get()
        || ui.kit.with(|kit| kit.is_some())
        || ui.detail.with(|detail| detail.is_some())
    {
        return;
    }
    let visible = ui.overview_bottom_rows.get_untracked().max(1);
    let step = visible.saturating_sub(1).max(1) as isize * direction;
    let harness_total = mix_core::takeover::AgentKind::all().count();
    let errors_total = ui
        .gateway
        .logs
        .recent(
            200,
            &mix_core::logstore::LogFilter {
                min_status: Some(400),
                ..Default::default()
            },
        )
        .map(|rows| rows.len())
        .unwrap_or(0);
    let advance = |current: usize, total: usize| -> usize {
        let max = total.saturating_sub(visible);
        (current as isize + step).clamp(0, max as isize) as usize
    };
    ui.overview_harness_scroll.set(advance(
        ui.overview_harness_scroll.get_untracked(),
        harness_total,
    ));
    ui.overview_errors_scroll.set(advance(
        ui.overview_errors_scroll.get_untracked(),
        errors_total,
    ));
    ui.status.set(
        if direction < 0 {
            "概览底部向上滚动"
        } else {
            "概览底部向下滚动"
        }
        .into(),
    );
}

/// Move the list cursor on the current page (or the chain cursor when the
/// detail panel owns the keyboard) by `delta` rows.
pub fn move_selection(ui: &Rc<Ui>, delta: isize) {
    if ui.sidebar_focused() {
        next_page(ui, delta);
        return;
    }
    let page = ui.page.get();
    if page == Page::Overview {
        move_overview_hour(ui, delta);
        return;
    }
    if page == Page::Models && ui.detail_focused() {
        let (name, len) = selected_chain_len(ui);
        if len == 0 {
            return;
        }
        let current = chain_cursor(ui, &name) as isize;
        let next = (current + delta).clamp(0, len as isize - 1) as usize;
        set_chain_cursor(ui, &name, next);
        return;
    }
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
    ui.goto(PAGES[next].0);
}

/// Move one level to the right: sidebar → page list → detail → edit.
pub fn enter_level(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some())
        || ui.help_open.get()
        || ui.detail.with(|detail| detail.is_some())
    {
        return;
    }
    let page = ui.page.get();
    let next = match ui.pane.get() {
        Pane::Sidebar => Some(Pane::List),
        Pane::List if page.has_detail() => Some(Pane::Detail),
        Pane::List | Pane::Detail => None,
    };
    if let Some(next) = next {
        ui.pane.set(next);
        ui.status.set(
            match next {
                Pane::Sidebar => "焦点：左侧菜单",
                Pane::List => "焦点：页面列表",
                Pane::Detail => "焦点：详情",
            }
            .into(),
        );
    } else {
        edit_selected(ui);
    }
}

/// Move one level to the left: detail → page list → sidebar.
pub fn back_level(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some())
        || ui.help_open.get()
        || ui.detail.with(|detail| detail.is_some())
    {
        return;
    }
    let next = match ui.pane.get() {
        Pane::Detail => Pane::List,
        Pane::List => Pane::Sidebar,
        Pane::Sidebar => return,
    };
    ui.pane.set(next);
    ui.status.set(
        match next {
            Pane::Sidebar => "焦点：左侧菜单",
            Pane::List => "焦点：页面列表",
            Pane::Detail => "焦点：详情",
        }
        .into(),
    );
}

/// Tab cycles the hierarchy forward; Shift+Tab cycles it backward.
pub fn cycle_pane(ui: &Rc<Ui>, forward: bool) {
    let page = ui.page.get();
    let levels: &[Pane] = if page.has_detail() {
        &[Pane::Sidebar, Pane::List, Pane::Detail]
    } else {
        &[Pane::Sidebar, Pane::List]
    };
    let current = levels
        .iter()
        .position(|level| *level == ui.pane.get())
        .unwrap_or(0) as isize;
    let delta = if forward { 1 } else { -1 };
    let next = levels[(current + delta).rem_euclid(levels.len() as isize) as usize];
    ui.pane.set(next);
    ui.status.set(
        match next {
            Pane::Sidebar => "焦点：左侧菜单",
            Pane::List => "焦点：页面列表",
            Pane::Detail => "焦点：详情",
        }
        .into(),
    );
}

/// How many rows a page's list shows (0: no list).
pub fn row_count(ui: &Rc<Ui>, page: Page) -> usize {
    match page {
        Page::Providers => ui.draft.with(|d| d.config.providers.len()),
        Page::Models => ui.draft.with(|d| d.config.mapped_models.len()),
        Page::Agents => ui.draft.with(|draft| agents::refs(&draft.config).len()),
        Page::Settings => settings::ROWS.len(),
        Page::Logs => ui.log_rows.with(|rows| rows.len()),
        Page::Overview => 0,
    }
}

/// Move the selected item within its ordered list.
pub fn move_item(ui: &Rc<Ui>, delta: isize) {
    if ui.page.get() != Page::Models || ui.kit.with(|kit| kit.is_some()) {
        return;
    }
    if !ui.detail_focused() {
        let enter = crate::keys::action_keys(&ui.gateway.config.load().keys, "focus.enter");
        ui.status
            .set(format!("按 {enter} 进入详情后可调整链路顺序"));
        return;
    }
    let (name, len) = selected_chain_len(ui);
    if len <= 1 {
        return;
    }
    let cursor = chain_cursor(ui, &name).min(len - 1);
    let to = (cursor as isize + delta).clamp(0, len as isize - 1) as usize;
    if to == cursor {
        return;
    }
    ui.draft.update(|draft| {
        let Some(model) = draft.config.mapped_models.get(&name) else {
            return;
        };
        if cursor >= model.targets.len() || to >= model.targets.len() {
            return;
        }
        draft.checkpoint();
        let Some(model) = draft.config.mapped_models.get_mut(&name) else {
            return;
        };
        if cursor < model.targets.len() && to < model.targets.len() {
            let target = model.targets.remove(cursor);
            model.targets.insert(to, target);
        }
        draft.chain_cursor.insert(name.clone(), to);
        draft.dirty = true;
    });
    ui.status.set(format!("{} 链路：第 {} 位", name, to + 1));
}

/// Reload the displayed log window. Pausing freezes this snapshot.
pub fn refresh_log_snapshot(ui: &Ui) {
    let rows = ui.log_rows.get_untracked();
    let top = rows.first().map(|row| row.request_id.clone());
    let previous = ui.log_top.get_untracked();
    if ui.page.get() == Page::Logs && !ui.logs_paused.get_untracked() && top != previous {
        let selected = ui.selected_index(Page::Logs);
        if selected > 0 {
            ui.select(Page::Logs, (selected + 1).min(rows.len().saturating_sub(1)));
        }
    }
    ui.log_top.set(top);
    ui.log_rows.set(rows);
}

/// Open the detail modal for the log row under the cursor.
pub fn open_log_detail(ui: &Rc<Ui>) {
    let filter = ui.log_filter.get();
    let rows = ui
        .gateway
        .logs
        .recent(logs::MAX_ROWS, &filter)
        .unwrap_or_default();
    if rows.is_empty() {
        ui.status.set("当前没有日志可查看".into());
        return;
    }
    let index = ui.selected_index(Page::Logs).min(rows.len() - 1);
    let Some(row) = rows.into_iter().nth(index) else {
        return;
    };
    let attempts = ui
        .gateway
        .logs
        .attempts(&row.request_id)
        .unwrap_or_default();
    let now = std::time::Instant::now();
    let circuits = ui.gateway.circuits.lock().unwrap();
    let target_circuits = attempts
        .iter()
        .map(|attempt| {
            let key = mix_core::circuit::TargetKey::new(
                &row.external_model,
                &attempt.provider,
                &attempt.model,
            );
            circuits.health(&key, now)
        })
        .collect();
    drop(circuits);
    ui.detail.set(Some((row, attempts, target_circuits)));
}

/// Move the cursor to the first (`last = false`) or last row of the page.
pub fn jump_selection(ui: &Rc<Ui>, last: bool) {
    if ui.sidebar_focused() {
        ui.goto(if last {
            PAGES[PAGES.len() - 1].0
        } else {
            PAGES[0].0
        });
        return;
    }
    let page = ui.page.get();
    if page == Page::Overview {
        let current_hour = mix_core::logstore::now_ms().div_euclid(mix_core::logstore::HOUR_MS)
            * mix_core::logstore::HOUR_MS;
        let visible = ui.overview_visible_hours() as i64;
        let hour = if last {
            current_hour - mix_core::logstore::HOUR_MS
        } else {
            current_hour - visible * mix_core::logstore::HOUR_MS
        };
        ui.overview_pinned_hour.set(Some(hour));
        announce_overview_hour(ui, hour);
        return;
    }
    if page == Page::Models && ui.detail_focused() {
        let (name, len) = selected_chain_len(ui);
        if len == 0 {
            return;
        }
        set_chain_cursor(ui, &name, if last { len - 1 } else { 0 });
        return;
    }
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
    if paused {
        refresh_log_snapshot(ui);
    }
    ui.logs_paused.set(paused);
    if !paused {
        refresh_log_snapshot(ui);
    }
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
    refresh_log_snapshot(ui);
    ui.status.set("日志恢复实时".into());
}

/// Toggle the "errors only" log filter.
pub fn toggle_log_errors(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Logs {
        return;
    }
    let active = ui.log_filter.with(|filter| filter.min_status.is_some());
    ui.log_filter.update(|filter| {
        filter.min_status = if active { None } else { Some(400) };
    });
    refresh_log_snapshot(ui);
    ui.select(Page::Logs, 0);
    ui.status.set(if active {
        "日志过滤：全部".into()
    } else {
        "日志过滤：仅错误（状态码 ≥ 400）".into()
    });
}

/// Add the item the current page creates: a provider, a mapped model, a
/// target on the detail panel, or an agent mapping.
pub fn add_selected(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        ui.status.set("请先保存或取消当前弹窗".into());
        return;
    }
    if ui.sidebar_focused() {
        let enter = crate::keys::action_keys(&ui.gateway.config.load().keys, "focus.enter");
        ui.status.set(format!("先按 {enter} 进入当前页面"));
        return;
    }
    match ui.page.get() {
        Page::Providers => add_provider(ui),
        Page::Models if ui.detail_focused() => modals::add_target(ui),
        Page::Models => modals::add_model(ui),
        Page::Agents => modals::add_agent(ui),
        _ => ui.status.set("本页没有可新增的内容".into()),
    }
}

/// Add a new provider row and open it for editing.
pub fn add_provider(ui: &Rc<Ui>) {
    if ui.page.get() != Page::Providers {
        return;
    }
    let mut added = None;
    ui.draft.update(|draft| {
        draft.checkpoint();
        let mut index = draft.config.providers.len() + 1;
        let mut name = format!("provider{index}");
        while draft.config.providers.contains_key(&name) {
            index += 1;
            name = format!("provider{index}");
        }
        draft
            .config
            .providers
            .insert(name.clone(), mix_core::config::Provider::default());
        draft.dirty = true;
        added = Some(name);
    });
    if let Some(name) = added {
        let index = ui
            .draft
            .with(|draft| draft.config.providers.keys().position(|key| key == &name));
        if let Some(index) = index {
            ui.select(Page::Providers, index);
        }
    }
    modals::edit_provider(ui);
    ui.status.set(format!(
        "已新增供应商：填入 Base URL 与 API Key，{} 保存",
        crate::keys::save_label(&ui.gateway.config.load().keys)
    ));
}

/// Delete the selected item (provider or mapped model).
pub fn delete_selected(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        return;
    }
    if ui.sidebar_focused() {
        let enter = crate::keys::action_keys(&ui.gateway.config.load().keys, "focus.enter");
        ui.status.set(format!("先按 {enter} 进入当前页面"));
        return;
    }
    match ui.page.get() {
        Page::Providers => delete_provider(ui),
        Page::Models if ui.detail_focused() => modals::delete_target(ui),
        Page::Models => delete_model(ui),
        Page::Agents => delete_harness_profile(ui),
        _ => ui.status.set("本页没有可删除的内容".into()),
    }
}

fn delete_harness_profile(ui: &Rc<Ui>) {
    let Some((selected, profile_config)) = agents::selected(ui) else {
        return;
    };
    if profile_config.status == mix_core::config::HarnessStatus::Takeover {
        let _ =
            mix_core::takeover::revert(&mix_core::takeover::TakeoverPaths::system(), selected.kind);
    }
    ui.draft.update(|draft| {
        draft.checkpoint();
        agents::configs_mut(selected.kind, &mut draft.config)
            .configs
            .retain(|profile| profile.name != selected.name);
        draft.dirty = true;
    });
    let count = row_count(ui, Page::Agents);
    ui.select(Page::Agents, count.saturating_sub(1));
    ui.pane.set(Pane::List);
    ui.status.set(format!(
        "已删除 {}/{}，按保存键写入配置",
        selected.kind.key(),
        selected.name
    ));
}

/// Delete the selected provider after clearing its references.
pub fn delete_provider(ui: &Rc<Ui>) {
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
            if mapped.targets.iter().any(|target| target.provider == name) {
                used.push(model.clone());
            }
        }
        used
    });
    if !used.is_empty() {
        ui.status.set(format!(
            "{name} 仍被引用（{}），先删除这些目标",
            used.join(", ")
        ));
        return;
    }
    let removed = ui
        .draft
        .with(|draft| draft.config.providers.contains_key(&name));
    if removed {
        ui.draft.update(|draft| {
            draft.checkpoint();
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

/// Delete the selected mapped model and clean agent references.
fn delete_model(ui: &Rc<Ui>) {
    let index = ui.selected_index(Page::Models);
    let Some(name) = ui
        .draft
        .with(|d| d.config.mapped_models.keys().nth(index).cloned())
    else {
        return;
    };
    ui.draft.update(|draft| {
        draft.checkpoint();
        draft.config.mapped_models.remove(&name);
        for (_, configs) in draft.config.agents.iter_mut() {
            for profile in &mut configs.configs {
                profile.mapped_models.retain(|model| model != &name);
                profile.roles.retain(|_, model| model != &name);
            }
        }
        draft.chain_cursor.remove(&name);
        draft.dirty = true;
    });
    let count = row_count(ui, Page::Models);
    ui.select(Page::Models, index.min(count.saturating_sub(1)));
    ui.pane.set(Pane::List);
    ui.status
        .set(format!("已删除映射模型 {name}，按保存键写入配置"));
}

/// Cycle one named profile: off → HTTP-only → takeover → off. A harness can
/// have only one takeover profile; enabling takeover demotes the previous one
/// to HTTP-only.
pub fn toggle_selected(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) {
        crate::pages::modals::toggle_focused(ui);
        return;
    }
    if ui.sidebar_focused() {
        return;
    }
    if ui.page.get() != Page::Agents {
        return;
    }
    let Some((selected, _)) = agents::selected(ui) else {
        return;
    };
    let kind = selected.kind;
    let name = selected.name;
    let mut config = ui.draft.with(|draft| draft.config.clone());
    let previous = agents::profile(&config, kind, &name)
        .map(|profile| profile.status)
        .unwrap_or(mix_core::config::HarnessStatus::Off);
    let next = match previous {
        mix_core::config::HarnessStatus::Off => mix_core::config::HarnessStatus::Http,
        mix_core::config::HarnessStatus::Http if kind.supports_takeover() => {
            mix_core::config::HarnessStatus::Takeover
        }
        mix_core::config::HarnessStatus::Http => mix_core::config::HarnessStatus::Off,
        mix_core::config::HarnessStatus::Takeover => mix_core::config::HarnessStatus::Off,
    };
    let all_models: Vec<String> = config.mapped_models.keys().cloned().collect();
    {
        if next == mix_core::config::HarnessStatus::Takeover {
            for profile in &mut agents::configs_mut(kind, &mut config).configs {
                if profile.name != name
                    && profile.status == mix_core::config::HarnessStatus::Takeover
                {
                    profile.status = mix_core::config::HarnessStatus::Http;
                }
            }
        }
        if let Some(profile) = agents::profile_mut(&mut config, kind, &name) {
            if next != mix_core::config::HarnessStatus::Off && profile.mapped_models.is_empty() {
                if agents::has_named_roles(kind) {
                    if profile.roles.is_empty()
                        && let Some(first) = all_models.first()
                    {
                        profile.roles.insert("default".to_string(), first.clone());
                    }
                    let referenced: Vec<String> = profile.roles.values().cloned().collect();
                    profile.mapped_models = all_models
                        .iter()
                        .filter(|model| referenced.contains(model))
                        .cloned()
                        .collect();
                } else {
                    profile.mapped_models = all_models.clone();
                    if let (Some(role), Some(first)) =
                        (kind.roles().first(), profile.mapped_models.first())
                    {
                        profile.roles.insert((*role).to_string(), first.clone());
                    }
                }
            }
            profile.status = next;
        }
    }
    if let Some(error) = config.validate().into_iter().next() {
        ui.status.set(format!(
            "无法切换 {}/{}: {} — {}",
            kind.key(),
            name,
            error.field,
            error.message
        ));
        return;
    }
    let paths = mix_core::takeover::TakeoverPaths::system();
    let result = if next == mix_core::config::HarnessStatus::Takeover {
        mix_core::takeover::apply(&paths, &config, kind)
    } else if previous == mix_core::config::HarnessStatus::Takeover {
        mix_core::takeover::revert(&paths, kind)
    } else {
        Ok(())
    };
    if let Err(error) = result {
        ui.status
            .set(format!("{}/{} 切换失败: {error}", kind.key(), name,));
        return;
    }
    ui.draft.update(|draft| {
        draft.checkpoint();
        draft.config = config;
        draft.dirty = true;
    });
    save(ui);
    refresh_takeover(ui);
    ui.status
        .set(format!("{}/{}: {}", kind.key(), name, next.label()));
}

/// Re-probe the selected provider (protocols, models, usage) or, on a
/// model's target, that target's provider.
pub fn probe_selected(ui: &Rc<Ui>) {
    if ui.sidebar_focused() {
        let enter = crate::keys::action_keys(&ui.gateway.config.load().keys, "focus.enter");
        ui.status.set(format!("先按 {enter} 进入当前页面"));
        return;
    }
    let page = ui.page.get();
    let name = match page {
        Page::Providers => {
            let index = ui.selected_index(Page::Providers);
            ui.draft
                .with(|d| d.config.providers.keys().nth(index).cloned())
        }
        Page::Models if ui.detail_focused() => {
            let index = ui.selected_index(Page::Models);
            ui.draft.with(|draft| {
                let name = draft.config.mapped_models.keys().nth(index)?.clone();
                let model = draft.config.mapped_models.get(&name)?;
                model
                    .targets
                    .get(draft.chain_cursor.get(&name).copied().unwrap_or(0))
                    .map(|target| target.provider.clone())
            })
        }
        _ => None,
    };
    let Some(name) = name else {
        ui.status.set("先把光标放到一个供应商或目标上".into());
        return;
    };
    let config = ui.draft.with(|d| d.config.clone());
    let (tx, rx) = crossbeam_channel::unbounded();
    crate::state::spawn_probe(name.clone(), config, ui.gateway.home.clone(), tx);
    ui.status.set(format!("正在探测 {name}"));
    let ui = ui.clone();
    // One finite task per probe: an interval that is never cancelled (one
    // per manual probe) piles up timers for the lifetime of the app.
    spawn(async move {
        for _ in 0..1_200 {
            timer(std::time::Duration::from_millis(100)).await;
            let event = match rx.try_recv() {
                Ok(event) => event,
                Err(crossbeam_channel::TryRecvError::Empty) => continue,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    ui.status.set(format!("探测 {name} 已中止"));
                    return;
                }
            };
            let crate::state::ServerEvent::ProbeDone { provider, report } = event else {
                return;
            };
            ui.probe_cache.update(|cache| {
                cache.0.insert(provider.clone(), report.clone());
            });
            let was_dirty = ui.draft.with(|draft| draft.dirty);
            let snapshot = ui.draft.with(|draft| draft.snapshot());
            let mut snapshot = Some(snapshot);
            let changed = std::cell::Cell::new(false);
            ui.draft.update(|draft| {
                if draft.config.apply_probe_report(&provider, &report) {
                    if let Some(snapshot) = snapshot.take() {
                        draft.push_undo(snapshot);
                    }
                    draft.dirty = true;
                    changed.set(true);
                }
            });
            let snapshot = ui.probe_cache.get();
            ui.gateway.store_probe(&provider, &snapshot);
            if changed.get() && !was_dirty {
                save(&ui);
            }
            let usage = report
                .usage
                .as_ref()
                .map(mix_core::probe::UsageReport::summary)
                .unwrap_or_else(|| "无用量接口".into());
            let save_label = crate::keys::save_label(&ui.gateway.config.load().keys);
            let save_hint = format!(" · 按 {save_label} 保存配置");
            ui.status.set(format!(
                "{}: 已覆盖 {} 个模型, {} 项协议, 用量 {}{}",
                provider,
                report.models.len(),
                report.protocols.len(),
                usage,
                if changed.get() && was_dirty {
                    save_hint.as_str()
                } else {
                    ""
                }
            ));
            return;
        }
        ui.status.set(format!("探测 {name} 超时"));
    });
}

/// Open the editor for the selected item.
pub fn edit_selected(ui: &Rc<Ui>) {
    // With a modal open, Enter opens the chooser on a select field (or
    // confirms the open chooser), otherwise it saves the form.
    if ui.kit.with(|kit| kit.is_some()) {
        modals::enter_focused(ui);
        return;
    }
    if ui.detail.with(|detail| detail.is_some()) {
        ui.detail.set(None);
        return;
    }
    if ui.sidebar_focused() {
        enter_level(ui);
        return;
    }
    match ui.page.get() {
        Page::Settings => {
            modals::edit_setting(ui);
        }
        Page::Agents => {
            modals::edit_agent(ui);
        }
        Page::Providers => {
            modals::edit_provider(ui);
        }
        Page::Models if ui.detail_focused() => {
            modals::edit_target(ui);
        }
        Page::Models => {
            modals::edit_model(ui);
        }
        Page::Logs => {
            open_log_detail(ui);
        }
        Page::Overview => {
            let current_hour = mix_core::logstore::now_ms().div_euclid(mix_core::logstore::HOUR_MS)
                * mix_core::logstore::HOUR_MS;
            let next = match ui.overview_pinned_hour.get_untracked() {
                Some(_) => None,
                None => Some(current_hour - mix_core::logstore::HOUR_MS),
            };
            ui.overview_pinned_hour.set(next);
            match next {
                Some(hour) => announce_overview_hour(ui, hour),
                None => ui.status.set("已取消固定小时".into()),
            }
        }
    }
}

/// Edit the object itself without descending into its children. For mapped
/// models this is the external model; the enter key continues into the target chain.
pub fn edit_current_item(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) || ui.sidebar_focused() {
        return;
    }
    match ui.page.get() {
        Page::Models => modals::edit_model(ui),
        Page::Providers => modals::edit_provider(ui),
        Page::Agents => modals::edit_agent(ui),
        Page::Settings => modals::edit_setting(ui),
        _ => {}
    }
}

/// Leave the editor without saving.
pub fn cancel_editor(ui: &Rc<Ui>) {
    if ui.kit.with(|kit| kit.is_some()) || ui.detail.with(|detail| detail.is_some()) {
        modals::cancel(ui);
    }
}

/// The named harness profile under the Harness page cursor.
pub fn selected_agent(ui: &Rc<Ui>) -> Option<agents::HarnessRef> {
    agents::selected(ui).map(|(selected, _)| selected)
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

/// Undo the newest unsaved draft edit.
pub fn undo(ui: &Rc<Ui>) {
    step_history(ui, false);
}

/// Redo the newest undone draft edit.
pub fn redo(ui: &Rc<Ui>) {
    step_history(ui, true);
}

fn step_history(ui: &Rc<Ui>, redo: bool) {
    if ui.kit.with(|kit| kit.is_some()) {
        ui.status
            .set("表单编辑中：先保存或 Esc 取消，再撤销/重做".into());
        return;
    }
    if ui.chooser.with(|chooser| chooser.is_some())
        || ui.help_open.get()
        || ui.detail.with(|detail| detail.is_some())
    {
        return;
    }
    let outcome = std::cell::Cell::new(None);
    ui.draft.update(|draft| {
        outcome.set(if redo {
            draft.redo_step()
        } else {
            draft.undo_step()
        });
    });
    let Some(remaining) = outcome.get() else {
        ui.status.set(if redo {
            "没有可重做的修改".into()
        } else {
            "没有可撤销的修改".into()
        });
        return;
    };
    // An undo can shrink a list; keep the page cursor inside it.
    let page = ui.page.get();
    let count = row_count(ui, page);
    let selected = ui.selected_index(page);
    if selected >= count && selected > 0 {
        ui.select(page, count.saturating_sub(1));
    }
    let action = if redo {
        "已重做修改"
    } else {
        "已撤销修改"
    };
    let more = if remaining > 0 {
        if redo {
            format!(" · 还可重做 {remaining} 步")
        } else {
            format!(" · 还可撤销 {remaining} 步")
        }
    } else {
        String::new()
    };
    if ui.draft.with(|draft| draft.dirty) {
        let save_key = crate::keys::save_label(&ui.gateway.config.load().keys);
        ui.status
            .set(format!("{action}{more} · 按 {save_key} 保存"));
    } else {
        ui.status.set(format!("{action}{more}"));
    }
}

/// Validate the draft and save it through the gateway.
pub fn save(ui: &Rc<Ui>) {
    let config = ui.draft.with(|draft| draft.config.clone());
    let errors = config.validate();
    if let Some(first) = errors.first() {
        ui.status
            .set(format!("保存失败: {} — {}", first.field, first.message));
        return;
    }
    match ui.gateway.save(&config) {
        Ok(()) => {
            ui.draft.update(|draft| {
                draft.dirty = false;
                draft.undo.clear();
                draft.redo.clear();
            });
            // A context-window or model change alters what takeover writes
            // (Claude's `[1m]` suffix and every harness's window field);
            // re-apply every profile that is currently taken over.
            let paths = mix_core::takeover::TakeoverPaths::system();
            for kind in mix_core::takeover::AgentKind::all() {
                let taken_over = config
                    .agents
                    .get(kind.key())
                    .is_some_and(|configs| configs.takeover().is_some());
                if taken_over && kind.supports_takeover() {
                    let _ = mix_core::takeover::apply(&paths, &config, kind);
                }
            }
            refresh_takeover(ui);
            ui.status.set("已保存并热切换".into());
        }
        Err(error) => ui.status.set(format!("保存失败: {error}")),
    }
}
