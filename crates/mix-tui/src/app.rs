//! The root component: sidebar navigation, a page header, the page body and
//! a key-hint status bar.
//!
//! The look follows the terminal idiom (lazygit's panels, btop's status
//! line): a quiet sidebar, rounded module panels with one-cell list rows,
//! one focused panel drawn with an accent border, and every binding shown
//! where it applies instead of in a manual.

use std::sync::Arc;
use std::sync::OnceLock;

use nsh_core::prelude::*;

pub use crate::components::{Tone as BadgeTone, badge};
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
    (Page::Agents, "Harness"),
    (Page::Logs, "日志"),
    (Page::Settings, "设置"),
];

/// Which level of the app owns the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    /// The left page menu.
    #[default]
    Sidebar,
    /// The page's primary list.
    List,
    /// A master page's detail panel.
    Detail,
}

impl Page {
    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Overview => "网关状态 · 24h 请求 · Token 用量 · Harness 接管",
            Page::Providers => "上游供应商与探测结果",
            Page::Models => "对外模型 → 供应商模型故障转移链",
            Page::Agents => "把配置写入 Codex / Claude Code / opencode / dsh",
            Page::Logs => "SQLite 请求与每次尝试",
            Page::Settings => "服务、故障转移、熔断与按键",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Overview => "󰕮",
            Page::Providers => "󰒋",
            Page::Models => "󰡨",
            Page::Agents => "󰚩",
            Page::Logs => "󰌷",
            Page::Settings => "󰒓",
        }
    }

    /// Master-detail pages switch the keyboard between two panels with Tab.
    pub fn has_detail(self) -> bool {
        matches!(self, Page::Providers | Page::Models | Page::Agents)
    }
}

/// The log-detail modal payload: request row, attempts, per-attempt circuits.
pub type LogDetail = (
    mix_core::logstore::RequestRow,
    Vec<mix_core::logstore::AttemptRecord>,
    Vec<mix_core::circuit::TargetHealth>,
);

/// One 5-second sample of the live token-usage graph in the overview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveTokenSample {
    /// Prompt tokens (including cached tokens) consumed during this sample.
    pub input_tokens: i64,
    /// Output tokens consumed during this sample.
    pub output_tokens: i64,
}

/// The overview live graph samples once every five seconds.
pub const LIVE_SAMPLE_INTERVAL_MS: i64 = 5_000;
/// Keep a full clock hour of live samples; the graph windows the newest
/// columns that fit and rescales from only those visible samples.
pub const LIVE_SAMPLE_HISTORY: usize = 12 * 60;

/// Windowed request stats shown on the overview. Queried off the render
/// path so ticking the frame clock never rescans the request log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewStats {
    pub last_24h: Option<mix_core::logstore::Stats>,
    pub last_7d: Option<mix_core::logstore::Stats>,
    pub last_30d: Option<mix_core::logstore::Stats>,
}

fn load_overview_stats(gateway: &Gateway) -> OverviewStats {
    let now = mix_core::logstore::now_ms();
    let day = 24 * 3600 * 1000i64;
    OverviewStats {
        last_24h: gateway.logs.stats_since(now - day).ok(),
        last_7d: gateway.logs.stats_since(now - 7 * day).ok(),
        last_30d: gateway.logs.stats_since(now - 30 * day).ok(),
    }
}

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
    /// Frozen rows while logs are paused; refreshed live otherwise.
    pub log_rows: Signal<Vec<mix_core::logstore::RequestRow>>,
    pub log_top: Signal<Option<String>>,
    /// First `q` asks for confirmation; the next one exits.
    pub confirm_quit: Signal<bool>,
    /// The master or detail side of the current page owns the keyboard.
    pub pane: Signal<Pane>,
    /// A global frame counter: pages read it so a slow timer still refreshes
    /// live statistics even when nothing else changed.
    pub tick: Signal<u64>,
    /// Measured rows of the master list panel currently on screen.
    pub list_rows: Signal<usize>,
    /// Measured rows of a detail panel's list (the model chain).
    pub detail_rows: Signal<usize>,
    /// Measured width in terminal cells of the overview hourly chart.
    pub token_chart_cells: Signal<usize>,
    /// Completed clock-hour token buckets shown by the overview chart.
    pub overview_hourly: Signal<Vec<mix_core::logstore::HourlyTokens>>,
    /// Recent error rows shown by the overview bottom panel.
    pub overview_errors: Signal<Vec<mix_core::logstore::RequestRow>>,
    /// Hour column currently under the pointer in the overview chart.
    pub overview_hover_hour: Signal<Option<i64>>,
    /// Hour column clicked/pinned in the overview chart.
    pub overview_pinned_hour: Signal<Option<i64>>,
    /// Live token-usage samples for the current hour (newest last).
    pub overview_live_samples: Signal<Vec<LiveTokenSample>>,
    /// Current-hour cumulative token totals.
    pub overview_live_hour: Signal<Option<mix_core::logstore::HourlyTokens>>,
    /// Measured width in terminal cells of the overview live graph.
    pub overview_live_cells: Signal<usize>,
    /// Cached overview window stats, refreshed on a timer.
    pub overview_stats: Signal<OverviewStats>,
    /// Cached logs-page 24h stats, refreshed on a timer.
    pub log_stats: Signal<Option<mix_core::logstore::Stats>>,
    /// Scroll offsets of the overview Harness and recent-error panels.
    pub overview_harness_scroll: Signal<usize>,
    pub overview_errors_scroll: Signal<usize>,
    /// Measured visible rows in the overview bottom panels.
    pub overview_bottom_rows: Signal<usize>,
    /// Set by the quit action; read by the host loop.
    pub quit_flag: QuitFlag,
    /// Per-target circuit state, keyed by `(mapped_model, provider, model)`,
    /// refreshed continuously from the gateway's circuit breaker.
    pub circuit_health: Signal<
        std::collections::BTreeMap<mix_core::circuit::TargetKey, mix_core::circuit::TargetHealth>,
    >,
    /// The `?` help overlay is showing.
    pub help_open: Signal<bool>,
    /// The log detail modal: the request row, its attempts and each
    /// attempt's current circuit health, when open.
    pub detail: Signal<Option<LogDetail>>,
    /// In-progress multi-field editor state; one shape for every modal.
    pub kit: Signal<Option<crate::kit::KitState>>,
    /// The option chooser opened above the active form, if any.
    pub chooser: Signal<Option<crate::kit::ChooserState>>,
    /// Whether harness logos render as terminal images; fixed per process.
    pub logos: bool,
}

/// One undo/redo checkpoint of the unsaved configuration draft.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftSnapshot {
    pub config: mix_core::config::Config,
    pub chain_cursor: std::collections::BTreeMap<String, usize>,
    pub dirty: bool,
}

/// A shareable handle to the UI signals for the pages module.
#[derive(Clone, Default, PartialEq)]
pub struct ConfigDraft {
    pub config: mix_core::config::Config,
    pub dirty: bool,
    /// Cursor of the mapped-model target editor.
    pub chain_cursor: std::collections::BTreeMap<String, usize>,
    /// Checkpoints of edits not yet saved; the last entry is undone first.
    pub undo: Vec<DraftSnapshot>,
    /// Undone checkpoints available for redo, newest last.
    pub redo: Vec<DraftSnapshot>,
}

impl ConfigDraft {
    /// The maximum number of unsaved edits kept for undo.
    const HISTORY_LIMIT: usize = 50;

    pub fn snapshot(&self) -> DraftSnapshot {
        DraftSnapshot {
            config: self.config.clone(),
            chain_cursor: self.chain_cursor.clone(),
            dirty: self.dirty,
        }
    }

    /// Record the current state before a mutation and drop stale redo states.
    pub fn checkpoint(&mut self) {
        let snapshot = self.snapshot();
        self.push_undo(snapshot);
    }

    /// Record a snapshot that was captured before a mutation was applied.
    pub fn push_undo(&mut self, snapshot: DraftSnapshot) {
        self.undo.push(snapshot);
        if self.undo.len() > Self::HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Restore the previous checkpoint, returning how many undo steps remain.
    pub fn undo_step(&mut self) -> Option<usize> {
        let previous = self.undo.pop()?;
        let current = self.snapshot();
        self.redo.push(current);
        self.config = previous.config;
        self.chain_cursor = previous.chain_cursor;
        self.dirty = previous.dirty;
        Some(self.undo.len())
    }

    /// Reapply the newest undone checkpoint, returning how many redo steps remain.
    pub fn redo_step(&mut self) -> Option<usize> {
        let next = self.redo.pop()?;
        let current = self.snapshot();
        self.undo.push(current);
        if self.undo.len() > Self::HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.config = next.config;
        self.chain_cursor = next.chain_cursor;
        self.dirty = next.dirty;
        Some(self.redo.len())
    }
}

static INSTALLED: std::sync::Mutex<Option<Arc<Gateway>>> = std::sync::Mutex::new(None);
static QUIT_FLAG: std::sync::Mutex<Option<QuitFlag>> = std::sync::Mutex::new(None);
static LOGOS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Hand the gateway to the component tree; `run` calls this before loading.
pub fn install(gateway: Arc<Gateway>, quit: QuitFlag, logos: bool) {
    *INSTALLED.lock().unwrap() = Some(gateway);
    *QUIT_FLAG.lock().unwrap() = Some(quit);
    LOGOS.store(logos, std::sync::atomic::Ordering::Relaxed);
}

fn quit_flag() -> QuitFlag {
    QUIT_FLAG
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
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
/// The installed gateway handle, for tests that need to drive circuit state.
pub fn gateway_for_tests() -> Arc<Gateway> {
    gateway()
}

pub fn state() -> std::rc::Rc<Ui> {
    UI.with(|slot| {
        slot.get_or_init(|| {
            let gateway = gateway();
            let mut config = (*gateway.config.load_full()).clone();
            config.ensure_harness_defaults();
            let draft = ConfigDraft {
                config,
                dirty: false,
                chain_cursor: Default::default(),
                undo: Vec::new(),
                redo: Vec::new(),
            };
            let now = mix_core::logstore::now_ms();
            let initial_hourly = gateway
                .logs
                .hourly_tokens_for(now, mix_core::logstore::TOKEN_HISTORY_HOURS)
                .unwrap_or_default();
            let initial_errors = gateway
                .logs
                .recent(
                    200,
                    &mix_core::logstore::LogFilter {
                        min_status: Some(400),
                        ..Default::default()
                    },
                )
                .unwrap_or_default();
            let initial_live_hour = gateway.logs.current_hour_tokens(now).ok();
            let initial_overview_stats = load_overview_stats(&gateway);
            let initial_log_stats = gateway
                .logs
                .stats_since(now - 24 * 3600 * 1000)
                .ok();
            std::rc::Rc::new(Ui {
                page: signal(Page::Overview),
                draft: signal(draft),
                status: signal(String::new()),
                probe_cache: signal(gateway.probe_cache()),
                takeover: signal(Default::default()),
                selected: signal(Default::default()),
                log_filter: signal(mix_core::logstore::LogFilter::default()),
                logs_paused: signal(false),
                log_rows: signal(Vec::new()),
                log_top: signal(None),
                confirm_quit: signal(false),
                pane: signal(Pane::Sidebar),
                tick: signal(0),
                list_rows: signal(12),
                detail_rows: signal(12),
                token_chart_cells: signal(0),
                overview_hourly: signal(initial_hourly),
                overview_errors: signal(initial_errors),
                overview_hover_hour: signal(None),
                overview_pinned_hour: signal(None),
                overview_live_samples: signal(Vec::new()),
                overview_live_hour: signal(initial_live_hour),
                overview_live_cells: signal(0),
                overview_stats: signal(initial_overview_stats),
                log_stats: signal(initial_log_stats),
                overview_harness_scroll: signal(0),
                overview_errors_scroll: signal(0),
                overview_bottom_rows: signal(5),
                quit_flag: quit_flag(),
                circuit_health: signal(Default::default()),
                help_open: signal(false),
                detail: nsh_core::element::reactive::signal_with(
                    None,
                    nsh_core::element::reactive::SignalEquals::Never,
                ),
                kit: signal(None),
                chooser: signal(None),
                logos: LOGOS.load(std::sync::atomic::Ordering::Relaxed),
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

    /// Number of completed hour columns that fit in the overview chart for
    /// the current terminal width.
    pub fn overview_visible_hours(&self) -> usize {
        let cells = self.token_chart_cells.get_untracked();
        let wanted = if cells == 0 { 24 } else { cells.max(1) };
        wanted.clamp(1, mix_core::logstore::TOKEN_HISTORY_HOURS)
    }

    /// Whether the detail panel owns the keyboard on the current page.
    pub fn detail_focused(&self) -> bool {
        self.pane.get() == Pane::Detail && self.page.get().has_detail()
    }

    pub fn list_focused(&self) -> bool {
        self.pane.get() == Pane::List
    }

    pub fn sidebar_focused(&self) -> bool {
        self.pane.get() == Pane::Sidebar
    }

    /// Selection style for the page list panel: active while the list owns
    /// the keyboard, ancestor styling while the detail pane is active, and
    /// nothing while the sidebar or an unrelated pane is active.
    pub fn list_selection(&self) -> crate::components::RowSelection {
        match self.pane.get() {
            Pane::List => crate::components::RowSelection::Active,
            Pane::Detail => crate::components::RowSelection::Parent,
            Pane::Sidebar => crate::components::RowSelection::None,
        }
    }

    /// Change pages through the left menu. Mouse and keyboard navigation both
    /// use this path, so their active style cannot diverge.
    pub fn goto(&self, page: Page) {
        if self.page.get() != page {
            self.page.set(page);
            if page != Page::Overview {
                self.overview_hover_hour.set(None);
            } else {
                self.overview_harness_scroll.set(0);
                self.overview_errors_scroll.set(0);
            }
            if page == Page::Logs {
                self.logs_paused.set(false);
                self.select(Page::Logs, 0);
                crate::pages::refresh_log_snapshot(self);
            }
            self.refresh_page_stats();
        }
        self.pane.set(Pane::Sidebar);
    }

    /// Refresh the active page's cached database statistics. The periodic
    /// timers call this instead of querying SQLite from render closures.
    pub fn refresh_page_stats(&self) {
        match self.page.get_untracked() {
            Page::Overview => {
                let stats = load_overview_stats(&self.gateway);
                if self.overview_stats.get_untracked() != stats {
                    self.overview_stats.set(stats);
                }
            }
            Page::Logs => {
                let now = mix_core::logstore::now_ms();
                let stats = self.gateway.logs.stats_since(now - 24 * 3600 * 1000).ok();
                if self.log_stats.get_untracked() != stats {
                    self.log_stats.set(stats);
                }
            }
            _ => {}
        }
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
        .p_1()
        // The terminal surface needs one opaque base layer so cells are
        // cleared between frames; panels themselves stay border-only.
        .bg(nsh_base::theme().background)
        .text_color(nsh_base::theme().foreground)
        .text_size(px(13.0))
        .child(
            view()
                .flex_1()
                .flex_col()
                .min_h(px(0.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(nsh_base::theme().border)
                .bg(nsh_base::theme().background)
                .overflow_hidden()
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .min_h(px(0.0))
                        .child(sidebar(ui.clone()))
                        .child(
                            view()
                                .flex_1()
                                .flex_col()
                                .min_w(px(0.0))
                                .min_h(px(0.0))
                                .child(header(page))
                                .child(
                                    view()
                                        .flex_1()
                                        .flex_col()
                                        .min_h(px(0.0))
                                        .px_2()
                                        .py_2()
                                        .child(dynamic(move || match page.get() {
                                            Page::Overview => {
                                                crate::pages::overview::overview_page()
                                                    .into_element()
                                            }
                                            Page::Providers => {
                                                crate::pages::providers::providers_page()
                                                    .into_element()
                                            }
                                            Page::Models => {
                                                crate::pages::mapped_models::mapped_models_page()
                                                    .into_element()
                                            }
                                            Page::Agents => {
                                                crate::pages::agents::agents_page().into_element()
                                            }
                                            Page::Logs => {
                                                crate::pages::logs::logs_page().into_element()
                                            }
                                            Page::Settings => {
                                                crate::pages::settings::settings_page()
                                                    .into_element()
                                            }
                                        })),
                                )
                                .child(status_bar(status, keys_gateway)),
                        ),
                ),
        )
        .child(help_overlay(ui.help_open, ui.gateway.clone()))
        .child(quit_overlay(ui.confirm_quit))
        .child(crate::pages::modals::modal_root(ui.clone()))
        .child(crate::pages::modals::chooser_root(ui.clone()))
}

/// The left rail: brand, one entry per page, the current key mode and the
/// unsaved marker.
fn sidebar(ui: std::rc::Rc<Ui>) -> impl IntoElement {
    let page = ui.page;
    let pane = ui.pane;
    let draft = ui.draft;
    let mut nav = view().flex_col().gap(px(1.0));
    for (target, label) in PAGES {
        nav = nav.child(nav_item(ui.clone(), page, target, label));
    }
    view()
        .flex_shrink_0()
        .w(px(168.0))
        .flex_col()
        .min_h(px(0.0))
        .py_2()
        .px_2()
        .gap_2()
        .bg(nsh_base::theme().background)
        .text_color(nsh_base::theme().sidebar_foreground)
        .border_r_1()
        .border_color(move || {
            if pane.get() == Pane::Sidebar {
                nsh_base::theme().primary
            } else {
                nsh_base::theme().sidebar_border
            }
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(30.0))
                .child(
                    text("󰚩")
                        .text_size(px(14.0))
                        .text_color(nsh_base::theme().primary),
                )
                .child(
                    text("mix_llm_proxy")
                        .text_size(px(13.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().sidebar_foreground),
                ),
        )
        .child(
            text("供应商 · 映射 · Harness")
                .text_size(px(10.0))
                .px_2()
                .text_color(nsh_base::theme().muted_foreground),
        )
        .child(nav)
        .child(view().flex_1())
        .child(
            view()
                .flex_col()
                .gap_1()
                .px_2()
                .py_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(nsh_base::theme().sidebar_border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(dynamic({
                            let gateway = ui.gateway.clone();
                            move || {
                                badge(
                                    keys::preset_label(&gateway.config.load().keys).to_string(),
                                    crate::components::Tone::Accent,
                                )
                                .into_element()
                            }
                        }))
                        .child(
                            text(move || {
                                if draft.with(|d| d.dirty) {
                                    "有未保存修改"
                                } else {
                                    "配置已同步"
                                }
                                .to_string()
                            })
                            .text_size(px(10.0))
                            .text_color(nsh_base::theme().muted_foreground),
                        ),
                )
                .child(
                    text("? 快捷键 · q 退出")
                        .text_size(px(10.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
        )
}

fn nav_item(
    ui: std::rc::Rc<Ui>,
    page: Signal<Page>,
    target: Page,
    label: &'static str,
) -> impl IntoElement {
    let pane = ui.pane;
    view()
        .flex_shrink_0()
        .h(px(28.0))
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .bg(nsh_base::theme().background)
        .on_mouse_up(move |event: &MouseEvent| {
            if event.button == Some(MouseButton::Left) {
                ui.goto(target);
            }
        })
        .focusable(false)
        .child(dynamic(move || {
            let selected = page.get() == target;
            let active = selected && pane.get() == Pane::Sidebar;
            let parent = selected && pane.get() != Pane::Sidebar;
            text(if active {
                "▌"
            } else if parent {
                "›"
            } else {
                " "
            })
            .w(px(8.0))
            .text_size(px(11.0))
            .text_color(if active {
                nsh_base::theme().primary
            } else {
                nsh_base::theme().muted_foreground
            })
            .into_element()
        }))
        .child(dynamic(move || {
            let active = page.get() == target && pane.get() == Pane::Sidebar;
            text(target.icon())
                .w(px(14.0))
                .text_size(px(12.0))
                .text_color(if active {
                    nsh_base::theme().primary
                } else {
                    nsh_base::theme().muted_foreground
                })
                .into_element()
        }))
        .child(dynamic(move || {
            let selected = page.get() == target;
            let active = selected && pane.get() == Pane::Sidebar;
            text(label.to_string())
                .text_size(px(12.0))
                .font_weight(if active {
                    nsh_core::element::FontWeight::SEMIBOLD
                } else {
                    nsh_core::element::FontWeight::NORMAL
                })
                .text_color(if selected {
                    nsh_base::theme().foreground
                } else {
                    nsh_base::theme().sidebar_foreground
                })
                .into_element()
        }))
        .child(view().flex_1())
}

fn header(page: Signal<Page>) -> impl IntoElement {
    let gateway = state().gateway.clone();
    let started = gateway.started_at;
    let tick = state().tick;
    view()
        .flex_shrink_0()
        .h(px(38.0))
        .px_3()
        .flex_row()
        .items_center()
        .gap_2()
        .bg(nsh_base::theme().background)
        .border_b_1()
        .border_color(nsh_base::theme().border)
        .child(
            text(move || page.get().icon().to_string())
                .text_size(px(14.0))
                .text_color(nsh_base::theme().primary),
        )
        .child(
            text(move || {
                PAGES
                    .iter()
                    .find(|(target, _)| *target == page.get())
                    .map(|(_, label)| label.to_string())
                    .unwrap_or_default()
            })
            .text_size(px(15.0))
            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
            .text_color(nsh_base::theme().foreground),
        )
        .child(
            text(move || page.get().subtitle().to_string())
                .text_size(px(10.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(move || {
                let _ = tick.get();
                let elapsed = started.elapsed().as_secs();
                format!("已运行 {}", crate::format::uptime(elapsed))
            })
            .text_size(px(11.0))
            .max_w(px(430.0))
            .truncate()
            .text_color(nsh_base::theme().muted_foreground),
        )
        .child(dynamic({
            let gateway = gateway.clone();
            move || {
                badge(
                    gateway.config.load().server.listen.clone(),
                    crate::components::Tone::Muted,
                )
                .into_element()
            }
        }))
}

fn status_bar(status: Signal<String>, gateway: Arc<Gateway>) -> impl IntoElement {
    let ui = state();
    let hint_gateway = gateway.clone();
    let draft = ui.draft;
    let page = ui.page;
    let pane = ui.pane;
    let paused = ui.logs_paused;
    let filter = ui.log_filter;
    view()
        .flex_shrink_0()
        .h(px(24.0))
        .px_3()
        .flex_row()
        .items_center()
        .gap_2()
        .bg(nsh_base::theme().background)
        .border_t_1()
        .border_color(nsh_base::theme().border)
        .child(dynamic(move || {
            badge(
                keys::preset_label(&gateway.config.load().keys).to_string(),
                crate::components::Tone::Good,
            )
            .into_element()
        }))
        .child(
            text(move || {
                let message = status.get();
                if message.is_empty() {
                    "就绪".into()
                } else {
                    message
                }
            })
            .text_size(px(11.0))
            .text_color(nsh_base::theme().muted_foreground),
        )
        .child(dynamic(move || {
            if draft.with(|d| d.dirty) {
                badge("未保存".into(), crate::components::Tone::Warn).into_element()
            } else {
                view().into_element()
            }
        }))
        .child(dynamic(move || {
            if page.get() == Page::Logs {
                if paused.get() {
                    badge("日志已暂停".into(), crate::components::Tone::Warn).into_element()
                } else if filter.with(|f| f.min_status.is_some()) {
                    badge("仅错误".into(), crate::components::Tone::Accent).into_element()
                } else {
                    badge("实时".into(), crate::components::Tone::Good).into_element()
                }
            } else {
                view().into_element()
            }
        }))
        .child(view().flex_1())
        .child(
            text(move || keys::hint(&hint_gateway.config.load().keys, page.get(), pane.get()))
                .text_size(px(10.0))
                .max_w(px(540.0))
                .truncate()
                .text_color(nsh_base::theme().muted_foreground),
        )
}

/// The `?` overlay: every bound key, grouped by action.
fn help_overlay(open: Signal<bool>, gateway: Arc<Gateway>) -> impl IntoElement {
    dynamic(move || {
        if !open.get() {
            return view().into_element();
        }
        let key_config = gateway.config.load().keys.clone();
        let table = keys::bindings(&key_config);
        let move_hint = keys::action_keys(&key_config, "list.down");
        let enter_hint = keys::action_keys(&key_config, "focus.enter");
        let back_hint = keys::action_keys(&key_config, "focus.back");
        let mut rows = view().flex_col().gap(px(1.0));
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
                        text(if matches!(*action, "focus.enter" | "focus.back") {
                            keys::action_keys(&key_config, action)
                        } else {
                            bound
                                .iter()
                                .map(|key| keys::key_label(key))
                                .collect::<Vec<_>>()
                                .join(" / ")
                        })
                        .w(px(150.0))
                        .text_size(px(12.0))
                        .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                        .text_color(nsh_base::theme().primary),
                    )
                    .child(
                        text(keys::action_label(action))
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    ),
            );
        }
        nsh_core::element::modal()
            .child(
                view()
                    .flex_1()
                    .size_full()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        view()
                            .w(px(540.0))
                            .flex_col()
                            .gap_2()
                            .p_4()
                            .rounded(px(12.0))
                            .bg(nsh_base::theme().card)
                            .border_1()
                            .border_color(nsh_base::theme().primary)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text("快捷键")
                                            .text_size(px(14.0))
                                            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                            .text_color(nsh_base::theme().foreground),
                                    )
                                    .child(badge(
                                        keys::preset_label(&gateway.config.load().keys).to_string(),
                                        crate::components::Tone::Accent,
                                    ))
                                    .child(view().flex_1())
                                    .child(
                                        text("? 或 Esc 关闭")
                                            .text_size(px(10.0))
                                            .text_color(nsh_base::theme().muted_foreground),
                                    ),
                            )
                            .child(
                                text(format!(
                                    "{move_hint} 上下移动 · {back_hint} 返回 · {enter_hint} 进入/编辑"
                                ))
                                .text_size(px(10.0))
                                .text_color(nsh_base::theme().muted_foreground),
                            )
                            .child(
                                text("输入框内字母按键按普通字符输入 · Tab 切换表单字段")
                                    .text_size(px(10.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            )
                            .child(
                                text("Ctrl+Z 撤销未保存的修改 · Ctrl+Shift+Z 重做（表单内先保存或取消）")
                                    .text_size(px(10.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            )
                            .child(rows),
                    ),
            )
            .into_element()
    })
}

/// Quitting stops the HTTP gateway, so `q` asks before taking the service
/// down. A second `q` or Enter confirms; Esc cancels.
fn quit_overlay(open: Signal<bool>) -> impl IntoElement {
    dynamic(move || {
        if !open.get() {
            return view().into_element();
        }
        nsh_core::element::modal()
            .child(
                view()
                    .flex_1()
                    .size_full()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        view()
                            .w(px(420.0))
                            .flex_col()
                            .gap_2()
                            .p_4()
                            .rounded(px(10.0))
                            .bg(nsh_base::theme().card)
                            .border_1()
                            .border_color(nsh_base::theme().destructive)
                            .child(
                                text("退出 mix_llm_proxy？")
                                    .text_size(px(14.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            )
                            .child(
                                text("退出后本地 HTTP 代理会停止，Harness 将无法继续请求。")
                                    .text_size(px(12.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            )
                            .child(
                                text("再按 q / Enter 确认 · Esc 取消")
                                    .text_size(px(11.0))
                                    .text_color(nsh_base::theme().destructive),
                            ),
                    ),
            )
            .into_element()
    })
}

#[derive(Default)]
struct LiveSampleState {
    last_sample_ms: i64,
    hour_start: i64,
    /// When the completed-hours chart was last queried. Completed hours do
    /// not change every five seconds, so don't rescan 30 days of rows per
    /// live sample.
    last_hourly_ms: i64,
    previous: Option<mix_core::logstore::HourlyTokens>,
}

/// Bind the configured action table once per mount, and keep the running
/// gateway's event queue drained.
fn install_keys() {
    let ui = state();
    // One frame clock for the uptime readout. Pages refresh their own data
    // through signals so this tick does not re-run database queries.
    let tick = ui.tick;
    set_interval(std::time::Duration::from_secs(1), move || {
        tick.update(|value| *value = value.wrapping_add(1));
    });
    // Sample current-hour token usage into the overview live graph. A short
    // clock tick keeps the first sample immediate; the query itself runs only
    // once every five seconds.
    let live_ui = ui.clone();
    let live_state = std::rc::Rc::new(std::cell::RefCell::new(LiveSampleState::default()));
    set_interval(std::time::Duration::from_millis(250), move || {
        let now = mix_core::logstore::now_ms();
        let hour_start = now.div_euclid(mix_core::logstore::HOUR_MS) * mix_core::logstore::HOUR_MS;
        let due = {
            let state = live_state.borrow();
            state.last_sample_ms == 0
                || state.hour_start != hour_start
                || now - state.last_sample_ms >= LIVE_SAMPLE_INTERVAL_MS
        };
        if !due {
            return;
        }
        let Ok(current) = live_ui.gateway.logs.current_hour_tokens(now) else {
            return;
        };
        let mut state = live_state.borrow_mut();
        let hour_changed = state.hour_start != hour_start;
        if hour_changed {
            state.hour_start = hour_start;
            state.previous = None;
            live_ui.overview_live_samples.set(Vec::new());
        }
        state.last_sample_ms = now;
        let (input, output) = match &state.previous {
            Some(previous) if !hour_changed => (
                (current.prompt_tokens() - previous.prompt_tokens()).max(0),
                (current.output_tokens - previous.output_tokens).max(0),
            ),
            _ => (0, 0),
        };
        state.previous = Some(current.clone());
        let hourly_due =
            hour_changed || state.last_hourly_ms == 0 || now - state.last_hourly_ms >= 60_000;
        if hourly_due {
            state.last_hourly_ms = now;
            if let Ok(buckets) = live_ui
                .gateway
                .logs
                .hourly_tokens_for(now, mix_core::logstore::TOKEN_HISTORY_HOURS)
            {
                if live_ui.overview_hourly.get_untracked() != buckets {
                    live_ui.overview_hourly.set(buckets);
                }
            }
        }
        live_ui.overview_live_hour.set(Some(current));
        live_ui.overview_live_samples.update(|samples| {
            samples.push(LiveTokenSample {
                input_tokens: input,
                output_tokens: output,
            });
            if samples.len() > LIVE_SAMPLE_HISTORY {
                let excess = samples.len() - LIVE_SAMPLE_HISTORY;
                samples.drain(..excess);
            }
        });
    });
    let log_ui = ui.clone();
    set_interval(std::time::Duration::from_millis(400), move || {
        if log_ui.page.get() == Page::Logs && !log_ui.logs_paused.get_untracked() {
            crate::pages::refresh_log_snapshot(&log_ui);
        }
    });
    let errors_ui = ui.clone();
    set_interval(std::time::Duration::from_secs(1), move || {
        if errors_ui.page.get_untracked() != Page::Overview {
            return;
        }
        let rows = errors_ui
            .gateway
            .logs
            .recent(
                200,
                &mix_core::logstore::LogFilter {
                    min_status: Some(400),
                    ..Default::default()
                },
            )
            .unwrap_or_default();
        if errors_ui.overview_errors.get_untracked() != rows {
            errors_ui.overview_errors.set(rows);
        }
    });
    // Refresh aggregate stats for the visible page twice a second instead of
    // on every frame tick: these queries scan the request log window.
    let stats_ui = ui.clone();
    set_interval(std::time::Duration::from_secs(2), move || {
        stats_ui.refresh_page_stats();
    });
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
    for (action, keys) in &ui.gateway.config.load().keys.bindings {
        if keys::ACTIONS.contains(&action.as_str()) {
            for key in keys {
                union.entry(action.clone()).or_default().insert(key.clone());
            }
        }
    }
    let bind = |action: &str, run: std::rc::Rc<dyn Fn()>| {
        for key in union.get(action).cloned().unwrap_or_default() {
            // Arrow keys are handled by the universal binding below. A
            // second registration would move the cursor twice in traditional
            // mode, including selector menus inside modal forms.
            if matches!(key.as_str(), "up" | "down") {
                continue;
            }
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
    let nav = ui.clone();
    bind(
        "list.down",
        std::rc::Rc::new(move || {
            if nav.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::move_focus(&nav, 1);
            } else if nav.help_open.get() || nav.detail.with(|d| d.is_some()) {
                // The overlay owns the keys.
            } else {
                crate::pages::move_selection(&nav, 1)
            }
        }),
    );
    let nav = ui.clone();
    bind(
        "list.up",
        std::rc::Rc::new(move || {
            if nav.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::move_focus(&nav, -1);
            } else if nav.help_open.get() || nav.detail.with(|d| d.is_some()) {
            } else {
                crate::pages::move_selection(&nav, -1)
            }
        }),
    );
    // Arrow navigation is universal, including while a form field owns the
    // platform focus. Printable preset keys (j/k) stay Auto so text inputs
    // keep accepting those letters normally.
    for (key, delta) in [("down", 1isize), ("up", -1isize)] {
        let nav = ui.clone();
        on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            },
            move |_| {
                if nav.kit.with(|kit| kit.is_some()) {
                    crate::pages::modals::move_focus(&nav, delta);
                } else if !nav.help_open.get() && nav.detail.with(|d| d.is_none()) {
                    crate::pages::move_selection(&nav, delta);
                }
            },
        );
    }
    // Home/End stay with the text caret while a field is focused (Auto),
    // but jump the list or modal focus everywhere else.
    let nav = ui.clone();
    bind(
        "list.top",
        std::rc::Rc::new(move || {
            if nav.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::jump_focus(&nav, true);
            } else if !nav.help_open.get() && nav.detail.with(|d| d.is_none()) {
                crate::pages::jump_selection(&nav, false);
            }
        }),
    );
    let nav = ui.clone();
    bind(
        "list.bottom",
        std::rc::Rc::new(move || {
            if nav.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::jump_focus(&nav, false);
            } else if !nav.help_open.get() && nav.detail.with(|d| d.is_none()) {
                crate::pages::jump_selection(&nav, true);
            }
        }),
    );

    let nav = ui.clone();
    bind(
        "focus.enter",
        std::rc::Rc::new(move || crate::pages::enter_level(&nav)),
    );
    let nav = ui.clone();
    bind(
        "focus.back",
        std::rc::Rc::new(move || crate::pages::back_level(&nav)),
    );
    // Ctrl+Left/Right mirror the hierarchy keys; digits jump to a menu row.
    let nav = ui.clone();
    on_key("ctrl+right", move |_| {
        if !nav.kit.with(|kit| kit.is_some()) && !nav.help_open.get() {
            crate::pages::enter_level(&nav);
        }
    });
    let nav = ui.clone();
    on_key("ctrl+left", move |_| {
        if !nav.kit.with(|kit| kit.is_some()) && !nav.help_open.get() {
            crate::pages::back_level(&nav);
        }
    });
    for (index, (target, _)) in PAGES.iter().enumerate() {
        let nav = ui.clone();
        let target = *target;
        on_key(&format!("{}", index + 1), move |_| {
            if !nav.kit.with(|kit| kit.is_some())
                && !nav.help_open.get()
                && nav.detail.with(|d| d.is_none())
            {
                nav.goto(target);
            }
        });
    }

    // Enter commits the open editor even while a field has the keyboard
    // focus (a text input otherwise takes Return as its own submit).
    let app = ui.clone();
    on_key_with(
        "enter",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if app.confirm_quit.get() {
                app.quit_flag
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            } else if app.help_open.get() {
                app.help_open.set(false);
            } else if app.kit.with(|kit| kit.is_some())
                || app.detail.with(|detail| detail.is_some())
            {
                crate::pages::edit_selected(&app);
            } else {
                crate::pages::enter_level(&app)
            }
        },
    );
    let app = ui.clone();
    bind(
        "item.add",
        std::rc::Rc::new(move || crate::pages::add_selected(&app)),
    );
    let app = ui.clone();
    bind(
        "item.edit",
        std::rc::Rc::new(move || crate::pages::edit_current_item(&app)),
    );
    let app = ui.clone();
    bind(
        "item.delete",
        std::rc::Rc::new(move || crate::pages::delete_selected(&app)),
    );
    let app = ui.clone();
    bind(
        "item.toggle",
        std::rc::Rc::new(move || crate::pages::toggle_selected(&app)),
    );
    let app = ui.clone();
    bind(
        "refresh",
        std::rc::Rc::new(move || crate::pages::probe_selected(&app)),
    );
    // Editor-local keys (registered last so they see the event first).
    let app = ui.clone();
    // Tab is ours: it changes the pane on list pages and the focused field in
    // a modal. Text inputs move with `auto_focus`, so passing Tab to the
    // platform too only creates a second, competing focus owner.
    on_key_with(
        "tab",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::next_field(&app, 1);
            } else if !app.help_open.get() && app.detail.with(|d| d.is_none()) {
                crate::pages::cycle_pane(&app, true);
            }
        },
    );
    let app = ui.clone();
    on_key_with(
        "shift+tab",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            pass_through: true,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::next_field(&app, -1);
            } else if !app.help_open.get() && app.detail.with(|d| d.is_none()) {
                crate::pages::cycle_pane(&app, false);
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
            if app.confirm_quit.get() {
                app.confirm_quit.set(false);
                app.status.set("已取消退出".into());
            } else if app.help_open.get() {
                app.help_open.set(false);
            } else if app.kit.with(|kit| kit.is_some()) || app.detail.with(|d| d.is_some()) {
                crate::pages::cancel_editor(&app);
            } else if app.page.get() == Page::Overview
                && app.overview_pinned_hour.get_untracked().is_some()
            {
                app.overview_pinned_hour.set(None);
                app.status.set("已取消固定小时".into());
            } else {
                crate::pages::back_level(&app);
            }
        },
    );
    // ←/→ switch pages outside a modal and cycle a selector inside one.
    // Text inputs keep their caret keys because this binding is NotEditing.
    let app = ui.clone();
    on_key_with(
        "right",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::NotEditing,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::cycle_choice(&app, 1);
            } else if !app.help_open.get() && app.detail.with(|d| d.is_none()) {
                crate::pages::enter_level(&app);
            }
        },
    );
    let app = ui.clone();
    on_key_with(
        "left",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::NotEditing,
            ..Default::default()
        },
        move |_| {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::cycle_choice(&app, -1);
            } else if !app.help_open.get() && app.detail.with(|d| d.is_none()) {
                crate::pages::back_level(&app);
            }
        },
    );
    let app = ui.clone();
    bind(
        "logs.pause",
        std::rc::Rc::new(move || {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::toggle_focused(&app);
            } else {
                crate::pages::toggle_logs_paused(&app)
            }
        }),
    );
    let app = ui.clone();
    bind(
        "logs.follow",
        std::rc::Rc::new(move || crate::pages::resume_logs(&app)),
    );
    let app = ui.clone();
    bind(
        "logs.errors",
        std::rc::Rc::new(move || crate::pages::toggle_log_errors(&app)),
    );
    let app = ui.clone();
    bind(
        "overview.scroll_up",
        std::rc::Rc::new(move || crate::pages::scroll_overview(&app, -1)),
    );
    let app = ui.clone();
    bind(
        "overview.scroll_down",
        std::rc::Rc::new(move || crate::pages::scroll_overview(&app, 1)),
    );
    let app = ui.clone();
    bind(
        "item.move_up",
        std::rc::Rc::new(move || crate::pages::move_item(&app, -1)),
    );
    let app = ui.clone();
    bind(
        "item.move_down",
        std::rc::Rc::new(move || crate::pages::move_item(&app, 1)),
    );
    let app = ui.clone();
    bind(
        "help",
        std::rc::Rc::new(move || {
            app.help_open.update(|open| *open = !*open);
        }),
    );
    let app = ui.clone();
    bind(
        "save",
        std::rc::Rc::new(move || {
            if app.kit.with(|kit| kit.is_some()) {
                crate::pages::modals::commit(&app);
            } else {
                crate::pages::save(&app);
            }
        }),
    );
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
    bind("undo", std::rc::Rc::new(move || crate::pages::undo(&app)));
    let app = ui.clone();
    bind("redo", std::rc::Rc::new(move || crate::pages::redo(&app)));
    // Ctrl+Z / Ctrl+Shift+Z work in both presets with the same fallback
    // semantics as Ctrl+S: registered last so they also fire while the
    // preset points undo/redo at other keys.
    let app = ui.clone();
    on_key("ctrl+z", move |_| crate::pages::undo(&app));
    let app = ui.clone();
    on_key("ctrl+shift+z", move |_| crate::pages::redo(&app));
    let app = ui.clone();
    bind(
        "quit",
        std::rc::Rc::new(move || {
            if app.confirm_quit.get() {
                app.quit_flag
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            } else {
                app.confirm_quit.set(true);
                app.status.set("再按一次退出；Esc 取消".into());
            }
        }),
    );

    // Refresh takeover status on first mount.
    crate::pages::refresh_takeover(&ui);
    // Per-target circuit health from the circuit breaker, refreshed
    // continuously without touching the signal when nothing changed.
    let health_ui = ui.clone();
    set_interval(std::time::Duration::from_millis(400), move || {
        let config = health_ui.gateway.config.load();
        let mut keys: Vec<mix_core::circuit::TargetKey> = Vec::new();
        for (name, model) in &config.mapped_models {
            for target in &model.targets {
                keys.push(mix_core::circuit::TargetKey::new(
                    name.clone(),
                    target.provider.clone(),
                    target.model.clone(),
                ));
            }
        }
        drop(config);
        let circuits = health_ui.gateway.circuits.lock().unwrap();
        let now = std::time::Instant::now();
        let mut map = std::collections::BTreeMap::new();
        for key in keys {
            map.insert(key.clone(), circuits.health(&key, now));
        }
        drop(circuits);
        if health_ui.circuit_health.get_untracked() != map {
            health_ui.circuit_health.set(map);
        }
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
                    report
                        .usage
                        .as_ref()
                        .and_then(|u| u.resets_at_ms)
                        .is_some_and(|ms| {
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
        // Results come back as `UsageUpdated` events on the gateway stream,
        // drained by the single event interval below. Never create a new
        // `set_interval` per probe: those tasks have no cancel and pile up.
        let tx = usage_ui.gateway.events_tx.clone();
        for name in config.providers.keys() {
            crate::state::spawn_usage_probe(name.clone(), (*config).clone(), tx.clone());
        }
    });
    // Drain gateway events into the UI four times a second.
    let drained = ui.clone();
    set_interval(std::time::Duration::from_millis(200), move || {
        for event in drained.gateway.events.try_iter() {
            match event {
                crate::state::ServerEvent::ConfigReloaded => {
                    if !drained.draft.with(|draft| draft.dirty) {
                        let mut config = (*drained.gateway.config.load_full()).clone();
                        config.ensure_harness_defaults();
                        drained.draft.update(|draft| {
                            if draft.config != config {
                                draft.config = config;
                                draft.undo.clear();
                                draft.redo.clear();
                            }
                        });
                    }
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
                crate::state::ServerEvent::UsageUpdated { provider, usage } => {
                    let changed = drained.probe_cache.with(|cache| {
                        cache.0.get(&provider).map(|report| report.usage.as_ref())
                            != Some(usage.as_ref())
                    });
                    if changed {
                        drained.probe_cache.update(|cache| {
                            let entry = cache.0.entry(provider.clone()).or_default();
                            entry.usage = usage;
                        });
                        let snapshot = drained.probe_cache.get();
                        drained.gateway.store_probe(&provider, &snapshot);
                    }
                }
                crate::state::ServerEvent::ProbeDone { provider, report } => {
                    drained.probe_cache.update(|cache| {
                        cache.0.insert(provider.clone(), report.clone());
                    });
                    let was_dirty = drained.draft.with(|draft| draft.dirty);
                    let snapshot = drained.draft.with(|draft| draft.snapshot());
                    let mut snapshot = Some(snapshot);
                    let changed = std::cell::Cell::new(false);
                    drained.draft.update(|draft| {
                        if draft.config.apply_probe_report(&provider, &report) {
                            if let Some(snapshot) = snapshot.take() {
                                draft.push_undo(snapshot);
                            }
                            draft.dirty = true;
                            changed.set(true);
                        }
                    });
                    if changed.get() && !was_dirty {
                        crate::pages::save(&drained);
                    }
                    let snapshot = drained.probe_cache.get();
                    drained.gateway.store_probe(&provider, &snapshot);
                    drained
                        .status
                        .set(format!("{provider}: {} 个模型", report.models.len()));
                }
            }
        }
    });
}
