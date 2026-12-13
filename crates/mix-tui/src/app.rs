//! The root component: header, page tabs, page body and a status bar.

use std::sync::Arc;
use std::sync::OnceLock;

use nsh_core::prelude::*;

use crate::keys;
use crate::state::Gateway;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Page {
    #[default]
    Overview,
    Providers,
    Models,
    Agents,
    Logs,
    Settings,
}

pub const PAGES: [(Page, &str); 6] = [
    (Page::Overview, "概览"),
    (Page::Providers, "供应商"),
    (Page::Models, "映射模型"),
    (Page::Agents, "Agent"),
    (Page::Logs, "日志"),
    (Page::Settings, "设置"),
];

/// Signals shared by every page. nsh signals are runtime objects, so this
/// lives in a thread-local installed once per engine.
pub struct Ui {
    pub page: Signal<Page>,
    pub draft: Signal<ConfigDraft>,
    pub status: Signal<String>,
    pub gateway: Arc<Gateway>,
    pub probe_cache: Signal<mix_core::probe::ProbeCache>,
    pub takeover: Signal<std::collections::BTreeMap<String, String>>,
    pub selected: Signal<std::collections::BTreeMap<Page, usize>>,
    pub log_filter: Signal<mix_core::logstore::LogFilter>,
    pub logs_paused: Signal<bool>,
    /// Which protocol column is active on the mapped-models page.
    pub protocol_tab: Signal<mix_core::protocol::Protocol>,
    /// Set by the quit action; read by the host loop.
    pub quit_flag: QuitFlag,
    /// Per-provider health line ("正常" / "冷却中 · 12s" / "半开探测").
    pub health: Signal<std::collections::BTreeMap<String, String>>,
    /// The open inline editor, if any.
    pub editor: Signal<Option<Editor>>,
    pub editor_field: Signal<EditorField>,
    /// A settings row being edited in place (row index → text).
    pub setting_editor: Signal<Option<(usize, Signal<String>)>>,
    /// The agent editor (enable flag, mapped models, roles).
    pub agent_editor: Signal<Option<AgentEditor>>,
    /// The `?` help overlay is showing.
    pub help_open: Signal<bool>,
    /// The log detail modal: the request row and its attempts, when open.
    pub detail: Signal<Option<(mix_core::logstore::RequestRow, Vec<mix_core::logstore::AttemptRecord>)>>,
    /// In-progress multi-field editor state; one shape for every modal.
    pub kit: Signal<Option<crate::kit::KitState>>,
}


/// One field of the agent editor.
#[derive(Clone, PartialEq)]
pub struct AgentField {
    pub label: &'static str,
    pub value: Signal<String>,
}

/// An agent being edited in place.
#[derive(Clone, PartialEq)]
pub struct AgentEditor {
    pub kind: mix_core::takeover::AgentKind,
    pub fields: Vec<AgentField>,
    /// Focused field index.
    pub focus: Signal<usize>,
}

/// The provider field editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorField {
    #[default]
    Name,
    BaseUrl,
    ApiKey,
}

/// A provider being edited in place.
#[derive(Clone, PartialEq)]
pub struct Editor {
    pub name: String,
    pub name_value: Signal<String>,
    pub base_value: Signal<String>,
    pub key_value: Signal<String>,
}

/// A shareable handle to the UI signals for the pages module.
#[derive(Clone, PartialEq)]
pub struct ConfigDraft {
    pub config: mix_core::config::Config,
    pub dirty: bool,
    /// Cursor of the mapped-models chain editor: (model, protocol) → index.
    pub chain_cursor: std::collections::BTreeMap<(String, String), usize>,
}

impl Default for ConfigDraft {
    fn default() -> Self {
        Self {
            config: mix_core::config::Config::default(),
            dirty: false,
            chain_cursor: Default::default(),
        }
    }
}

static INSTALLED: std::sync::Mutex<Option<Arc<Gateway>>> = std::sync::Mutex::new(None);
static QUIT_FLAG: std::sync::Mutex<Option<QuitFlag>> = std::sync::Mutex::new(None);

/// Hand the gateway to the component tree; `run` calls this before loading.
pub fn install(gateway: Arc<Gateway>, quit: QuitFlag) {
    *INSTALLED.lock().unwrap() = Some(gateway);
    *QUIT_FLAG.lock().unwrap() = Some(quit);
}

fn quit_flag() -> QuitFlag {
    QUIT_FLAG
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
}

fn gatey_probe_cache(gateway: &Arc<Gateway>) -> mix_core::probe::ProbeCache {
    gateway.probe_cache()
}

fn gateway() -> Arc<Gateway> {
    INSTALLED
        .lock()
        .unwrap()
        .clone()
        .expect("app::install called before the component mounted")
}

thread_local! {
    static UI: OnceLock<std::rc::Rc<Ui>> = const { OnceLock::new() };
}

/// The quit flag the UI sets and the host loop polls (plain atomics, so it
/// is safe on the host thread; nsh signals are engine-thread only).
pub type QuitFlag = std::sync::Arc<std::sync::atomic::AtomicBool>;

/// The UI signals, created on first access inside the engine.
pub fn state() -> std::rc::Rc<Ui> {
    UI.with(|slot| {
        slot.get_or_init(|| {
            let gateway = gateway();
            let config = gateway.config.load_full();
            let draft = ConfigDraft {
                config: (*config).clone(),
                dirty: false,
                chain_cursor: Default::default(),
            };
            let probe_cache = gatey_probe_cache(&gateway);
            std::rc::Rc::new(Ui {
                page: signal(Page::Overview),
                draft: signal(draft),
                status: signal(String::new()),
                probe_cache: signal(probe_cache),
                takeover: signal(Default::default()),
                selected: signal(Default::default()),
                log_filter: signal(mix_core::logstore::LogFilter::default()),
                logs_paused: signal(false),
                protocol_tab: signal(mix_core::protocol::Protocol::Responses),
                quit_flag: quit_flag(),
                health: signal(Default::default()),
                editor: signal(None),
                editor_field: signal(EditorField::Name),
                setting_editor: signal(None),
                agent_editor: signal(None),
                help_open: signal(false),
                detail: nsh_core::element::reactive::signal_with(
                    None,
                    nsh_core::element::reactive::SignalEquals::Never,
                ),
                kit: signal(None),
                gateway,
            })
        })
        .clone()
    })
}

impl Ui {
    /// Index of the selected row on `page`.
    pub fn selected_index(&self, page: Page) -> usize {
        self.selected.get().get(&page).copied().unwrap_or(0)
    }

    pub fn select(&self, page: Page, index: usize) {
        self.selected.update(|map| {
            map.insert(page, index);
        });
    }
}

#[component]
pub fn App() -> impl IntoElement {
    let ui = state();
    let page = ui.page;
    let status = ui.status;
    let gateway = ui.gateway.clone();
    let keys_gateway = gateway.clone();

    install_keys();

    view()
        .flex_1()
        .flex_col()
        .bg(nsh_base::theme().background)
        .text_color(nsh_base::theme().foreground)
        .text_size(px(14.0))
        .child(header(page))
        .child(tabs(page))
        .child(
            view()
                .flex_1()
                .flex_col()
                .px_4()
                .py_3()
                .child(dynamic(move || match page.get() {
                    Page::Overview => crate::pages::overview::overview_page().into_element(),
                    Page::Providers => crate::pages::providers::providers_page().into_element(),
                    Page::Models => crate::pages::mapped_models::mapped_models_page().into_element(),
                    Page::Agents => crate::pages::agents::agents_page().into_element(),
                    Page::Logs => crate::pages::logs::logs_page().into_element(),
                    Page::Settings => crate::pages::settings::settings_page().into_element(),
                })),
        )
        .child(status_bar(status, keys_gateway))
        .child(help_overlay(ui.help_open, ui.gateway.clone()))
        .child(
            // The overlay is positioned against the root surface, so the
            // stack sits directly on it (a bare `view()` wrapper collapsed
            // to zero height and the popup never showed).
            crate::pages::modals::modal_root(ui.clone()),
        )
}

fn header(page: Signal<Page>) -> impl IntoElement {
    let _ = page;
    let gateway = state().gateway.clone();
    let started = gateway.started_at;
    let header_gateway = gateway.clone();
    // The uptime label must re-render on its own; nothing else re-reads it.
    let tick = signal(0u32);
    set_interval(std::time::Duration::from_secs(1), move || {
        tick.update(|value| *value = value.wrapping_add(1));
    });
    view()
        .h(px(34.0))
        .px_4()
        .flex_row()
        .items_center()
        .gap_3()
        .bg(nsh_base::theme().card)
        .border_b_1()
        .border_color(nsh_base::theme().border)
        .child(
            view()
                .w(px(10.0))
                .h(px(10.0))
                .rounded(px(5.0))
                .bg(nsh_base::theme().primary),
        )
        .child(
            text("mix_llm_proxy")
                .text_size(px(14.0))
                .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                .text_color(nsh_base::theme().foreground),
        )
        .child(
            text(move || {
                let _ = tick.get();
                let config = header_gateway.config.load();
                let uptime = started.elapsed().as_secs();
                format!(
                    "{}  ·  已运行 {:02}:{:02}:{:02}",
                    config.server.listen,
                    uptime / 3600,
                    (uptime / 60) % 60,
                    uptime % 60
                )
            })
            .text_size(px(12.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
}

fn tabs(page: Signal<Page>) -> impl IntoElement {
    let mut row = view()
        .h(px(38.0))
        .px_4()
        .flex_row()
        .items_center()
        .gap_1()
        .bg(nsh_base::theme().card)
        .border_b_1()
        .border_color(nsh_base::theme().border);
    for (target, label) in PAGES {
        row = row.child(
            view()
                .px_3()
                .py_1()
                .flex_row()
                .items_center()
                .rounded(px(6.0))
                .bg(move || {
                    if page.get() == target {
                        nsh_base::theme().primary
                    } else {
                        nsh_base::theme().card
                    }
                })
                .on_press(move || page.set(target))
                .child(
                    text(label.to_string())
                        .text_size(px(13.0))
                        .text_color(move || {
                            if page.get() == target {
                                nsh_base::theme().primary_foreground
                            } else {
                                nsh_base::theme().muted_foreground
                            }
                        }),
                ),
        );
    }
    row
}

fn status_bar(status: Signal<String>, gateway: Arc<Gateway>) -> impl IntoElement {
    view()
        .h(px(26.0))
        .px_4()
        .flex_row()
        .items_center()
        .gap_3()
        .bg(nsh_base::theme().card)
        .border_t_1()
        .border_color(nsh_base::theme().border)
        .child(
            text(move || status.get())
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(move || keys::hint(&gateway.config.load().keys))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}

/// The `?` overlay: every bound key, grouped by action.
fn help_overlay(open: Signal<bool>, gateway: Arc<Gateway>) -> impl IntoElement {
    dynamic(move || {
        if !open.get() {
            return view().into_element();
        }
        let table = keys::bindings(&gateway.config.load().keys);
        let mut rows = view().flex_col().gap_1();
        for action in keys::ACTIONS {
            let Some(bound) = table.get(*action) else {
                continue;
            };
            rows = rows.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        text(bound.join(" / "))
                            .w(px(160.0))
                            .text_size(px(13.0))
                            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                            .text_color(nsh_base::theme().primary),
                    )
                    .child(
                        text(keys::action_label(action))
                            .text_size(px(13.0))
                            .text_color(nsh_base::theme().foreground),
                    ),
            );
        }
        nsh_core::element::modal().child(
        view()
            .size_full()
            .bg(nsh_core::element::AdaptiveColor::from(nsh_base::theme().background))
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(px(520.0))
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded(px(10.0))
                    .bg(nsh_base::theme().card)
                    .border_1()
                    .border_color(nsh_base::theme().border)
                    .child(
                        text("快捷键（? 或 Esc 关闭）")
                            .text_size(px(14.0))
                            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(rows),
            ),
        )
        .into_element()
    })
}

/// A one-pixel rule between regions.
pub fn divider() -> impl IntoElement {
    view()
        .h(px(1.0))
        .flex_shrink_0()
        .bg(nsh_base::theme().border)
}

/// A small colored state pill.
pub fn badge(label: String, tone: BadgeTone) -> impl IntoElement {
    let theme = nsh_base::theme();
    let (background, foreground) = match tone {
        BadgeTone::Good => (theme.primary, theme.primary_foreground),
        BadgeTone::Warn => (theme.destructive, theme.background),
        BadgeTone::Muted => (theme.muted, theme.muted_foreground),
    };
    view()
        .px_2()
        .py(px(1.0))
        .rounded(px(8.0))
        .bg(background)
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(nsh_core::element::FontWeight::MEDIUM)
                .text_color(foreground),
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Good,
    Warn,
    Muted,
}

/// Bind the configured action table once per mount, and keep the running
/// gateway's event queue drained.
fn install_keys() {
    let ui = state();
    let config = ui.gateway.config.load();
    // Bind the union of both presets and every override, and check the
    // live config when the key fires: switching the preset in Settings
    // then takes effect at once, without remounting the app.
    let mut union: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for table in [keys::traditional(), keys::vim()] {
        for (action, keys) in table {
            for key in keys {
                union
                    .entry(action.to_string())
                    .or_default()
                    .insert(key.to_string());
            }
        }
    }
    for (action, keys) in &config.keys.bindings {
        if keys::ACTIONS.contains(&action.as_str()) {
            for key in keys {
                union.entry(action.clone()).or_default().insert(key.clone());
            }
        }
    }
    let bind = |action: &str, run: std::rc::Rc<dyn Fn()>| {
        for key in union.get(action).cloned().unwrap_or_default() {
            let run = run.clone();
            let action = action.to_string();
            let gateway = ui.gateway.clone();
            let pressed = key.clone();
            on_key(&key, move |_| {
                // Only the active preset's own keys act; the other
                // preset's keys stay inert.
                let config = gateway.config.load();
                if keys::binding(&config.keys, &action)
                    .iter()
                    .any(|k| k == &pressed)
                {
                    run();
                }
            });
        }
    };
    // While a modal is open the arrow keys drive its focus, not the page;
    // they must fire even with a text input focused, so `When::Always`.
    let bind_always = |action: &str, run: std::rc::Rc<dyn Fn()>| {
        for key in union.get(action).cloned().unwrap_or_default() {
            let run = run.clone();
            let action = action.to_string();
            let gateway = ui.gateway.clone();
            let pressed = key.clone();
            on_key_with(
                &key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                move |_| {
                    let config = gateway.config.load();
                    if keys::binding(&config.keys, &action)
                        .iter()
                        .any(|k| k == &pressed)
                    {
                        run();
                    }
                },
            );
        }
    };
    let nav = ui.clone();
    bind_always("list.down", std::rc::Rc::new(move || {
        if nav.kit.with(|kit| kit.is_some()) {
            crate::pages::modals::move_focus(&nav, 1);
        } else {
            crate::pages::move_selection(&nav, 1)
        }
    }));
    let nav = ui.clone();
    bind_always("list.up", std::rc::Rc::new(move || {
        if nav.kit.with(|kit| kit.is_some()) {
            crate::pages::modals::move_focus(&nav, -1);
        } else {
            crate::pages::move_selection(&nav, -1)
        }
    }));
    let nav = ui.clone();
    bind("page.next", std::rc::Rc::new(move || crate::pages::next_page(&nav, 1)));
    let nav = ui.clone();
    bind("page.prev", std::rc::Rc::new(move || crate::pages::next_page(&nav, -1)));
    let app = ui.clone();
    bind("item.edit", std::rc::Rc::new(move || crate::pages::edit_selected(&app)));
    // Enter commits the open editor even while a field has the keyboard
    // focus (a text input otherwise takes Return as its own submit). On a
    // two-state row (a switch, a model checkbox) it flips the row instead:
    // Tab moves the focus off switches, so Enter is how they change.
    let app = ui.clone();
    on_key_with(
        "enter",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            pass_through: true,
            ..Default::default()
        },
        move |_| crate::pages::edit_selected(&app),
    );
    let app = ui.clone();
    bind("item.add", std::rc::Rc::new(move || {
        if app.page.get() == Page::Agents {
            crate::pages::edit_agent(&app);
        } else {
            crate::pages::add_provider(&app);
        }
    }));
    let app = ui.clone();
    bind("item.delete", std::rc::Rc::new(move || crate::pages::delete_selected(&app)));
    let app = ui.clone();
    bind("refresh", std::rc::Rc::new(move || crate::pages::probe_selected(&app)));
    // Editor-local keys (registered last so they see the event first).
    let app = ui.clone();
    on_key_with(
        "tab",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            pass_through: true,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::next_field(&app);
            } else if app.agent_editor.with(|editor| editor.is_some()) {
                crate::pages::next_agent_field(&app);
            } else {
                crate::pages::next_editor_field(&app);
            }
        },
    );
    let app = ui.clone();
    on_key_with(
        "escape",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            pass_through: true,
            ..Default::default()
        },
        move |_| {
            if app.help_open.get() {
                app.help_open.set(false);
            } else {
                crate::pages::cancel_editor(&app);
            }
        },
    );
    // ←/→ in a modal cycle its selector; elsewhere they page.
    let app = ui.clone();
    on_key_with(
        "right",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::cycle_choice(&app, 1);
            }
        },
    );
    let app = ui.clone();
    on_key_with(
        "left",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::cycle_choice(&app, -1);
            }
        },
    );
    // Paging works the same under every preset: the preset's keys plus
    // ctrl+left/right (arrows never type, so they stay unambiguous).
    let app = ui.clone();
    on_key("ctrl+right", move |_| crate::pages::next_page(&app, 1));
    let app = ui.clone();
    on_key("ctrl+left", move |_| crate::pages::next_page(&app, -1));
    let app = ui.clone();
    bind("list.top", std::rc::Rc::new(move || crate::pages::jump_selection(&app, false)));
    let app = ui.clone();
    bind("list.bottom", std::rc::Rc::new(move || crate::pages::jump_selection(&app, true)));
    let app = ui.clone();
    bind("logs.pause", std::rc::Rc::new(move || {
        if app.kit.with(|kit| kit.is_some()) {
            crate::pages::modals::toggle_focused(&app);
        } else {
            crate::pages::toggle_logs_paused(&app)
        }
    }));
    let app = ui.clone();
    bind("logs.follow", std::rc::Rc::new(move || crate::pages::resume_logs(&app)));
    let app = ui.clone();
    bind("item.move_up", std::rc::Rc::new(move || crate::pages::move_item(&app, -1)));
    let app = ui.clone();
    bind("item.move_down", std::rc::Rc::new(move || crate::pages::move_item(&app, 1)));
    let app = ui.clone();
    bind("agent.apply", std::rc::Rc::new(move || {
        crate::pages::takeover_action(&app, crate::pages::selected_agent(&app), true)
    }));
    let app = ui.clone();
    bind("agent.revert", std::rc::Rc::new(move || {
        crate::pages::takeover_action(&app, crate::pages::selected_agent(&app), false)
    }));
    let app = ui.clone();
    bind("help", std::rc::Rc::new(move || {
        app.help_open.update(|open| *open = !*open);
    }));
    let app = ui.clone();
    bind("save", std::rc::Rc::new(move || crate::pages::save(&app)));
    let app = ui.clone();
    on_key_with(
        "ctrl+s",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::commit(&app);
            } else {
                crate::pages::save(&app);
            }
        },
    );
    let app = ui.clone();
    bind("quit", std::rc::Rc::new(move || {
        app.quit_flag
            .store(true, std::sync::atomic::Ordering::Relaxed)
    }));
    // Refresh takeover status on first mount.
    crate::pages::refresh_takeover(&ui);
    // Provider health from the circuit breaker, refreshed continuously.
    let health_ui = ui.clone();
    set_interval(std::time::Duration::from_millis(300), move || {
        let circuits = health_ui.gateway.circuits.lock().unwrap();
        let now = std::time::Instant::now();
        let mut map = std::collections::BTreeMap::new();
        let names: Vec<String> = health_ui
            .gateway
            .config
            .load()
            .providers
            .keys()
            .cloned()
            .collect();
        for name in names {
            let status = match circuits.state(&name, now) {
                mix_core::circuit::CircuitView::Closed => "正常".to_string(),
                mix_core::circuit::CircuitView::HalfOpen => "半开探测".to_string(),
                mix_core::circuit::CircuitView::Open { until } => {
                    let left = until.saturating_duration_since(now).as_secs();
                    match circuits.last_error(&name) {
                        Some(error) => format!("冷却中 {left}s · {}", shorten(&error, 40)),
                        None => format!("冷却中 {left}s"),
                    }
                }
            };
            map.insert(name, status);
        }
        health_ui.health.set(map);
    });
    // Re-probe providers' usage on a slow timer (and when a window resets).
    let usage_ui = ui.clone();
    let usage_last = std::rc::Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
    set_interval(std::time::Duration::from_secs(30), move || {
        let now = std::time::Instant::now();
        let cache = usage_ui.probe_cache.get();
        let due = match usage_last.get() {
            None => true,
            Some(last) => {
                let any_reset_soon = cache.0.values().any(|report| {
                    report.usage.as_ref().and_then(|u| u.resets_at_ms).is_some_and(|ms| {
                        let now_ms = mix_server::forward::now_ms();
                        ms > now_ms && ms - now_ms < 60_000
                    })
                });
                any_reset_soon || now.duration_since(last) > std::time::Duration::from_secs(300)
            }
        };
        if !due {
            return;
        }
        usage_last.set(Some(now));
        let config = usage_ui.gateway.config.load_full();
        for name in config.providers.keys() {
            let (tx, rx) = crossbeam_channel::unbounded();
            crate::state::spawn_usage_probe(name.clone(), (*config).clone(), tx);
            let ui = usage_ui.clone();
            set_interval(std::time::Duration::from_millis(200), move || {
                if let Ok(crate::state::ServerEvent::ProbeDone { provider, report }) = rx.try_recv() {
                    ui.probe_cache.update(|cache| {
                        if let Some(existing) = cache.0.get_mut(&provider) {
                            existing.usage = report.usage;
                        } else {
                            cache.0.insert(provider.clone(), report);
                        }
                    });
                    let snapshot = ui.probe_cache.get();
                    ui.gateway.store_probe(&provider, &snapshot);
                }
            });
        }
    });
    // Drain gateway events into the UI twice a second.
    let drained = ui.clone();
    set_interval(std::time::Duration::from_millis(200), move || {
        for event in drained.gateway.events.try_iter() {
            match event {
                crate::state::ServerEvent::ConfigReloaded => {
                    let config = drained.gateway.config.load_full();
                    drained.draft.update(|draft| draft.config = (*config).clone());
                }
                crate::state::ServerEvent::Error(error) => {
                    drained.status.set(format!("网关错误: {error}"));
                }
                crate::state::ServerEvent::Listening(addr) => {
                    // Do not clobber a user-facing message (edit hint, save result).
                    if drained.status.get().is_empty() {
                        drained.status.set(format!("已监听 {addr}"));
                    }
                }
                crate::state::ServerEvent::ProbeDone { provider, report } => {
                    drained.probe_cache.update(|cache| {
                        cache.0.insert(provider.clone(), report.clone());
                    });
                    let snapshot = drained.probe_cache.get();
                    drained.gateway.store_probe(&provider, &snapshot);
                    drained.status.set(format!(
                        "{provider}: {} 个模型",
                        report.models.len()
                    ));
                }
            }
        }
    });
}

fn shorten(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_string();
    }
    let head: String = chars[..limit.saturating_sub(1)].iter().collect();
    format!("{head}…")
}
