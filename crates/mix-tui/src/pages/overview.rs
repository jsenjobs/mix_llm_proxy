//! Overview: service status, today's stats, protocol routing, harness
//! takeover and the most recent errors, as rounded panels.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::app::{LiveTokenSample, Ui, state};
use crate::components::{self, Tone, badge, key_value};

pub fn overview_page() -> impl IntoElement {
    let ui = state();
    let gateway = ui.gateway.clone();
    let overview_stats = ui.overview_stats;
    view()
        .flex_1()
        .flex_col()
        .gap_2()
        .min_h(px(0.0))
        .child(dynamic(move || {
            let stats = overview_stats.get();
            let stats_24h = stats.last_24h.as_ref();
            let stats_7d = stats.last_7d.as_ref();
            let stats_30d = stats.last_30d.as_ref();
            let listen = gateway.config.load().server.listen.clone();

            let requests_card = {
                let value = stats_24h
                    .map(|stats| stats.total.to_string())
                    .unwrap_or_else(|| "—".into());
                let extra = stats_24h.map(|stats| {
                    view()
                        .flex_col()
                        .gap_1()
                        .child(badge(format!("成功 {}", stats.ok), Tone::Good))
                        .child(badge(format!("转移 {}", stats.failover), Tone::Muted))
                        .into_element()
                });
                stat_card("近24h 请求", value, extra)
            };

            let token_card = {
                let qps = stats_24h
                    .map(|stats| crate::format::qps(stats.qps))
                    .unwrap_or_else(|| "—".into());
                let mut body = view().flex_col().gap_1();
                for (label, stats) in [
                    ("24h", &stats_24h),
                    ("7天", &stats_7d),
                    ("30天", &stats_30d),
                ] {
                    let total = stats
                        .map(|stats| crate::format::tokens(stats.total_tokens))
                        .unwrap_or_else(|| "—".into());
                    body = body.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(label.to_string())
                                    .w(px(44.0))
                                    .flex_shrink_0()
                                    .text_size(px(11.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            )
                            .child(
                                text(total)
                                    .text_size(px(14.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().primary),
                            ),
                    );
                }
                components::panel(
                    "Token 用量",
                    false,
                    badge(format!("QPS {qps}"), Tone::Muted),
                    body,
                )
            };

            let avg_card = {
                let value = stats_24h
                    .and_then(|stats| stats.avg_duration_ms)
                    .map(|ms| crate::format::duration(ms as i64))
                    .unwrap_or_else(|| "—".into());
                let extra = stats_24h.map(|stats| {
                    badge(
                        format!(
                            "首字 {}",
                            stats
                                .avg_first_token_ms
                                .map(|ms| crate::format::duration(ms as i64))
                                .unwrap_or_else(|| "—".into())
                        ),
                        Tone::Muted,
                    )
                    .into_element()
                });
                stat_card("平均耗时", value, extra)
            };

            view()
                .flex_row()
                .gap_2()
                .h(px(112.0))
                .min_h(px(112.0))
                .max_h(px(112.0))
                .flex_shrink_0()
                .overflow_hidden()
                .child(stat_card("监听地址", listen, None))
                .child(requests_card)
                .child(token_card)
                .child(avg_card)
                .into_element()
        }))
        .child(
            view()
                .h(px(176.0))
                .min_h(px(176.0))
                .max_h(px(176.0))
                .flex_shrink_0()
                .flex_row()
                .gap_2()
                .overflow_hidden()
                .child(
                    view()
                        .flex_grow(1.6)
                        .flex_col()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(live_token_panel(ui.clone())),
                )
                .child(
                    view()
                        .flex_grow(1.0)
                        .flex_col()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(completed_token_panel(ui.clone())),
                ),
        )
        .child(
            // Let the routing/resource row take only the height its content
            // needs, so nothing in it is clipped and the scrollable Harness
            // and recent-error panels receive the rest of the viewport.
            view()
                .flex_row()
                .gap_2()
                .flex_shrink_0()
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(route_panel(ui.clone())),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(inventory_panel(ui.clone())),
                ),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(agent_panel(ui.clone())),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(errors_panel(ui.clone())),
                ),
        )
}

fn stat_card(
    title: &'static str,
    value: String,
    extra: Option<nsh_core::element::AnyElement>,
) -> View {
    let mut body = view().flex_col().gap_1().child(
        text(value)
            .text_size(px(20.0))
            .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
            .text_color(nsh_base::theme().primary),
    );
    if let Some(extra) = extra {
        body = body.child(extra);
    }
    components::panel(title, false, view(), body)
}

/// The three stacked series of the completed-hours chart, drawn upward from
/// the baseline: cached input first, then non-cached input, then output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenSeries {
    Input,
    Cache,
    Output,
}

impl TokenSeries {
    const STACK: [TokenSeries; 3] = [TokenSeries::Cache, TokenSeries::Input, TokenSeries::Output];

    fn color(self) -> AdaptiveColor {
        let theme = nsh_base::theme();
        match self {
            TokenSeries::Input => theme.chart_1,
            TokenSeries::Cache => theme.chart_4,
            TokenSeries::Output => theme.chart_3,
        }
    }

    /// The segment value drawn in a bar.
    fn segment_value(self, bucket: &mix_core::logstore::HourlyTokens) -> i64 {
        match self {
            TokenSeries::Input => bucket.input_tokens,
            TokenSeries::Cache => bucket.cache_tokens,
            TokenSeries::Output => bucket.output_tokens,
        }
    }
}

/// How many terminal rows a full-height hourly bar spans.
const CHART_ROWS: usize = 7;
/// Height of one terminal row in points used by the chart layout.
const CELL_HEIGHT: f32 = 16.0;
/// Width of the y-axis label column in points.
const Y_AXIS_WIDTH: f32 = 56.0;

/// Scale maximum of the visible completed hours. Like the live graph it uses
/// the actual maximum among the visible buckets, so a new peak shrinks earlier
/// hours in proportion and an hour rolling off lets the rest grow back.
fn hourly_axis_max(buckets: &[mix_core::logstore::HourlyTokens]) -> i64 {
    buckets
        .iter()
        .map(mix_core::logstore::HourlyTokens::total_tokens)
        .max()
        .unwrap_or(0)
}

/// Each big dot is a 2x2 group of Braille dots, including the space between
/// them, while the untouched Braille grid keeps the original tight gaps.
const COMPLETED_BIG_DOT: &str = "⣿";

/// How many completed hour columns fit in the chart for the measured width.
/// Each hour occupies one terminal column, so changing the terminal width
/// changes the number of visible hours instead of stretching each bar.
fn visible_hour_count(cells: usize, total: usize) -> usize {
    let wanted = if cells == 0 { 24 } else { cells.max(1) };
    wanted.clamp(1, total.max(1))
}

fn visible_completed_buckets(
    buckets: &[mix_core::logstore::HourlyTokens],
    columns: usize,
) -> &[mix_core::logstore::HourlyTokens] {
    &buckets[buckets.len().saturating_sub(columns)..]
}

fn hour_start_at_position(
    buckets: &[mix_core::logstore::HourlyTokens],
    columns: usize,
    x: f32,
    cell_width: f32,
) -> Option<i64> {
    if columns == 0 || cell_width <= 0.0 || x < 0.0 {
        return None;
    }
    let column = (x / cell_width).floor() as usize;
    if column >= columns {
        return None;
    }
    let first = buckets.len().checked_sub(columns)?;
    buckets.get(first + column).map(|bucket| bucket.start_ms)
}

/// One hourly bar as chart rows from top to bottom. Every nonzero segment
/// gets at least one row so small input/output segments stay visible beside
/// a large cache segment; the remaining rows follow the token proportions.
fn hourly_bar_rows(
    bucket: &mix_core::logstore::HourlyTokens,
    max_total: i64,
) -> [Option<TokenSeries>; CHART_ROWS] {
    let mut rows = [None; CHART_ROWS];
    let series = TokenSeries::STACK;
    let values = series.map(|series| series.segment_value(bucket).max(0));
    let total: i64 = values.iter().sum();
    if total <= 0 || max_total <= 0 {
        return rows;
    }
    let nonzero = values.iter().filter(|value| **value > 0).count();
    let scaled = ((total as f64 / max_total as f64) * CHART_ROWS as f64)
        .ceil()
        .clamp(1.0, CHART_ROWS as f64) as usize;
    let height = scaled.max(nonzero).min(CHART_ROWS);

    let mut cells = [0usize; 3];
    for index in 0..3 {
        if values[index] > 0 {
            cells[index] = 1;
        }
    }
    let remaining = height.saturating_sub(nonzero);
    if remaining > 0 {
        let mut exact = [0.0f64; 3];
        let mut allocated = 0usize;
        for index in 0..3 {
            exact[index] = values[index] as f64 / total as f64 * remaining as f64;
            let extra = exact[index].floor() as usize;
            cells[index] += extra;
            allocated += extra;
        }
        let mut left = remaining.saturating_sub(allocated);
        let mut bumped = [false; 3];
        while left > 0 {
            let best = (0..3)
                .filter(|index| values[*index] > 0 && !bumped[*index])
                .max_by(|a, b| exact[*a].fract().total_cmp(&exact[*b].fract()));
            let Some(index) = best else {
                break;
            };
            bumped[index] = true;
            cells[index] += 1;
            left -= 1;
        }
    }

    let mut used = 0usize;
    for (index, cell_count) in cells.iter().enumerate() {
        for _ in 0..*cell_count {
            if used < height {
                rows[CHART_ROWS - 1 - used] = Some(series[index]);
                used += 1;
            }
        }
    }
    rows
}

fn legend_item(series: TokenSeries, label: &str, total: i64) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(text("■").text_size(px(9.0)).text_color(series.color()))
        .child(
            text(format!("{label} {}", crate::format::tokens(total)))
                .text_size(px(10.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}

fn chart_y_axis(max_total: i64, width: f32) -> View {
    let mut axis = view()
        .flex_col()
        .items_end()
        .w(px(width))
        .flex_shrink_0()
        .child(
            text(crate::format::tokens(max_total))
                .text_size(px(9.0))
                .text_color(nsh_base::theme().muted_foreground),
        );
    for _ in 0..CHART_ROWS.saturating_sub(2) {
        axis = axis.child(text(" ").text_size(px(9.0)));
    }
    axis.child(
        text("0")
            .text_size(px(9.0))
            .text_color(nsh_base::theme().muted_foreground),
    )
}

fn completed_chart_rows(buckets: &[mix_core::logstore::HourlyTokens], columns: usize) -> View {
    let visible = visible_completed_buckets(buckets, columns);
    let max_total = hourly_axis_max(visible);
    let rows_by_hour: Vec<[Option<TokenSeries>; CHART_ROWS]> = visible
        .iter()
        .map(|bucket| hourly_bar_rows(bucket, max_total))
        .collect();
    let cell_width = nsh_core::element::cell_size()
        .map(|size| size.width.0)
        .unwrap_or(8.0)
        .max(1.0);
    let row_width = columns as f32 * cell_width;
    let theme = nsh_base::theme();
    let baseline_color = theme.chart_2;
    let mut chart = view()
        .flex_col()
        .items_start()
        .w(px(row_width))
        .h(px(CHART_ROWS as f32 * CELL_HEIGHT));
    for row in 0..CHART_ROWS {
        let bottom = row + 1 == CHART_ROWS;
        // One rich-text paragraph per row with a span per hour column keeps
        // every Braille cell and lets each hour carry its own series color.
        let mut line = text("")
            .w(px(row_width))
            .h(px(CELL_HEIGHT))
            .text_size(px(10.0));
        for column in 0..columns {
            let series = rows_by_hour.get(column).and_then(|rows| rows[row]);
            match series {
                Some(series) => {
                    line = line.child(
                        text(COMPLETED_BIG_DOT)
                            .font_weight(nsh_core::element::FontWeight::BOLD)
                            .text_color(series.color()),
                    );
                }
                None if bottom => {
                    line = line.child(
                        text(COMPLETED_BIG_DOT)
                            .font_weight(nsh_core::element::FontWeight::BOLD)
                            .text_color(baseline_color),
                    );
                }
                None => {
                    line = line.child(text(" "));
                }
            }
        }
        chart = chart.child(line);
    }
    chart
}

fn hourly_bars(ui: Rc<Ui>) -> View {
    let hourly = ui.overview_hourly;
    let chart_cells = ui.token_chart_cells;
    let hovered = ui.overview_hover_hour;
    let pinned = ui.overview_pinned_hour;
    let cell_width = nsh_core::element::cell_size()
        .map(|size| size.width.0)
        .unwrap_or(8.0)
        .max(1.0);
    let hover_hour = move |x: f32| -> Option<i64> {
        let columns = visible_hour_count(
            chart_cells.get_untracked(),
            hourly.with(|buckets| buckets.len()),
        );
        hourly.with(|buckets| hour_start_at_position(buckets, columns, x, cell_width))
    };
    view()
        .flex_1()
        .min_w(px(0.0))
        .h(px(CHART_ROWS as f32 * CELL_HEIGHT))
        .on_layout(move |frame: &Bounds<Points>| {
            let count = measured_cells(frame);
            if count > 0 && chart_cells.get_untracked() != count {
                chart_cells.set(count);
            }
        })
        .on_mouse_move(move |event: &MouseEvent| {
            if let Some(start) = hover_hour(event.position.x.0) {
                if hovered.get_untracked() != Some(start) {
                    hovered.set(Some(start));
                }
            }
        })
        .on_mouse_up(move |event: &MouseEvent| {
            if event.button == Some(MouseButton::Left) {
                if let Some(start) = hover_hour(event.position.x.0) {
                    pinned.update(|current| {
                        *current = if *current == Some(start) {
                            None
                        } else {
                            Some(start)
                        };
                    });
                }
            }
        })
        .on_mouse_leave(move |_event: &MouseEvent| {
            if hovered.get_untracked().is_some() {
                hovered.set(None);
            }
        })
        .child(dynamic(move || {
            let buckets = hourly.get();
            let cells = chart_cells.get();
            let columns = visible_hour_count(cells, buckets.len());
            completed_chart_rows(&buckets, columns).into_element()
        }))
}

/// Narrow completed panels use a condensed header legend, shorter time range
/// and compact token values so nothing wraps after the live chart takes the
/// wider side.
const COMPACT_CHART_COLUMNS: usize = 40;

fn compact_legend_item(series: TokenSeries, total: i64) -> View {
    view()
        .flex_row()
        .items_center()
        .child(text("■").text_size(px(9.0)).text_color(series.color()))
        .child(
            text(crate::format::tokens_compact(total))
                .text_size(px(9.0))
                .text_color(nsh_base::theme().muted_foreground),
        )
}

fn compact_hour_range(start_ms: i64) -> String {
    let start = crate::format::hour_minute(start_ms);
    let end = crate::format::hour_minute(start_ms + mix_core::logstore::HOUR_MS);
    let start_hour = start.split(':').next().unwrap_or("--");
    let end_hour = end.split(':').next().unwrap_or("--");
    format!("{start_hour}–{end_hour}")
}

/// Completed clock hours as a btop-style dot-matrix stacked chart: one hour
/// per terminal column, filling the available width; idle hours keep a single
/// baseline dot, then cache, non-cached input and output stack upward.
fn completed_token_panel(ui: Rc<Ui>) -> View {
    let header = {
        let hourly = ui.overview_hourly;
        let cells = ui.token_chart_cells;
        dynamic(move || {
            let buckets = hourly.get();
            let columns = visible_hour_count(cells.get(), buckets.len());
            let visible = visible_completed_buckets(&buckets, columns);
            let input_total: i64 = visible
                .iter()
                .map(mix_core::logstore::HourlyTokens::prompt_tokens)
                .sum();
            let cache_total: i64 = visible.iter().map(|bucket| bucket.cache_tokens).sum();
            let output_total: i64 = visible.iter().map(|bucket| bucket.output_tokens).sum();
            if columns < COMPACT_CHART_COLUMNS {
                return view()
                    .flex_row()
                    .items_center()
                    .child(compact_legend_item(TokenSeries::Input, input_total))
                    .child(compact_legend_item(TokenSeries::Cache, cache_total))
                    .child(compact_legend_item(TokenSeries::Output, output_total))
                    .into_element();
            }
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(legend_item(TokenSeries::Input, "输入", input_total))
                .child(legend_item(TokenSeries::Cache, "缓存", cache_total))
                .child(legend_item(TokenSeries::Output, "输出", output_total))
                .into_element()
        })
    };
    let y_axis = {
        let hourly = ui.overview_hourly;
        let cells = ui.token_chart_cells;
        dynamic(move || {
            let buckets = hourly.get();
            let columns = visible_hour_count(cells.get(), buckets.len());
            let visible = visible_completed_buckets(&buckets, columns);
            chart_y_axis(hourly_axis_max(visible), Y_AXIS_WIDTH).into_element()
        })
    };
    let bars = hourly_bars(ui.clone());
    let chart = view()
        .flex_row()
        .items_start()
        .gap_1()
        .pr_1()
        .child(y_axis)
        .child(bars);
    let axis = {
        let hourly = ui.overview_hourly;
        let cells = ui.token_chart_cells;
        let hovered = ui.overview_hover_hour;
        let pinned = ui.overview_pinned_hour;
        dynamic(move || {
            let columns = visible_hour_count(cells.get(), mix_core::logstore::TOKEN_HISTORY_HOURS);
            let buckets = hourly.get();
            let visible = visible_completed_buckets(&buckets, columns);
            let active_hour = hovered.get().or(pinned.get());
            let compact = columns < COMPACT_CHART_COLUMNS;
            if let Some(bucket) =
                active_hour.and_then(|start| visible.iter().find(|b| b.start_ms == start))
            {
                let range = if compact {
                    compact_hour_range(bucket.start_ms)
                } else {
                    let start = crate::format::hour_minute(bucket.start_ms);
                    let end =
                        crate::format::hour_minute(bucket.start_ms + mix_core::logstore::HOUR_MS);
                    format!("{start}–{end}")
                };
                let detail = if compact {
                    format!(
                        "输入{} 缓存{} 输出{}",
                        crate::format::tokens_compact(bucket.prompt_tokens()),
                        crate::format::tokens_compact(bucket.cache_tokens),
                        crate::format::tokens_compact(bucket.output_tokens),
                    )
                } else {
                    format!(
                        "输入{} 缓存{} 输出{}",
                        crate::format::tokens(bucket.prompt_tokens()),
                        crate::format::tokens(bucket.cache_tokens),
                        crate::format::tokens(bucket.output_tokens),
                    )
                };
                let mut row = view().flex_row().items_center().gap_1();
                if !compact {
                    row = row.child(view().w(px(Y_AXIS_WIDTH)).flex_shrink_0());
                }
                return row
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                text(range)
                                    .text_size(px(9.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            )
                            .child(
                                text(detail)
                                    .text_size(px(9.0))
                                    .text_color(nsh_base::theme().muted_foreground),
                            ),
                    )
                    .into_element();
            }
            let now = mix_core::logstore::now_ms();
            let hour_start =
                now.div_euclid(mix_core::logstore::HOUR_MS) * mix_core::logstore::HOUR_MS;
            let first_hour = hour_start - columns as i64 * mix_core::logstore::HOUR_MS;
            let half_hours = (columns / 2) as i64;
            let middle_hour = hour_start - half_hours * mix_core::logstore::HOUR_MS;
            let middle_label = if !compact && half_hours > 0 {
                format!(
                    "{half_hours}小时前 {}",
                    crate::format::hour_minute(middle_hour)
                )
            } else {
                String::new()
            };
            let first_label = if compact {
                format!("{columns}h前 {}", crate::format::hour_minute(first_hour))
            } else {
                format!("{columns}小时前 {}", crate::format::hour_minute(first_hour))
            };
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(view().w(px(Y_AXIS_WIDTH)).flex_shrink_0())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            text(first_label)
                                .text_size(px(9.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            text(middle_label)
                                .text_size(px(9.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            text(format!("现在 {}", crate::format::hour_minute(hour_start)))
                                .text_size(px(9.0))
                                .text_color(nsh_base::theme().muted_foreground),
                        ),
                )
                .into_element()
        })
    };
    let hovered = ui.overview_hover_hour;
    let body = view()
        .flex_col()
        .flex_grow(1.0)
        .min_h(px(0.0))
        .gap_1()
        .child(chart)
        .child(axis)
        .on_mouse_leave(move |_event: &MouseEvent| {
            if hovered.get_untracked().is_some() {
                hovered.set(None);
            }
        });
    let title_cells = ui.token_chart_cells;
    let title = move || {
        let columns =
            visible_hour_count(title_cells.get(), mix_core::logstore::TOKEN_HISTORY_HOURS);
        format!("已完结{columns}小时")
    };
    components::panel_live_title(title, false, header, body)
}

const LIVE_GRAPH_ROWS: usize = 6;
/// Braille cells carry a 2x4 dot grid, so each terminal cell holds two
/// adjacent sample columns and four vertical dot positions. Using the full
/// grid keeps the dot spacing square and dense, like btop's network graph.
const LIVE_DOT_COLUMNS_PER_CELL: usize = 2;
/// One shared baseline dot row at the bottom of the input half.
const LIVE_BASE_DOT: usize = 11;
/// Dots available above the baseline for input.
const LIVE_INPUT_DOTS: usize = 11;
/// Dots available below the baseline for output (rows 12..=23).
const LIVE_OUTPUT_DOTS: usize = 12;
const LIVE_LABEL_WIDTH: f32 = 32.0;

fn measured_cells(frame: &Bounds<Points>) -> usize {
    let cell_width = nsh_core::element::cell_size()
        .map(|size| size.width.0)
        .unwrap_or(8.0);
    if cell_width > 0.0 {
        (frame.size.width.0 / cell_width).floor().max(0.0) as usize
    } else {
        0
    }
}

fn live_visible_samples(samples: &[LiveTokenSample], columns: usize) -> &[LiveTokenSample] {
    &samples[samples.len().saturating_sub(columns)..]
}

/// Scale maximum for one direction: only the samples currently visible in
/// the graph count, so a new peak shrinks earlier columns and a peak that
/// scrolls off the left lets the remaining columns grow back. Input and
/// output are scaled independently so both halves fill their own space.
fn live_visible_max(samples: &[LiveTokenSample], pick: fn(&LiveTokenSample) -> i64) -> i64 {
    samples
        .iter()
        .map(|sample| pick(sample).max(0))
        .max()
        .unwrap_or(0)
}

/// Map a sample value to whole braille dots in one direction of a live graph
/// column: zero has no extension beyond the baseline and any positive value
/// gets at least one dot so it stays visible.
fn live_fill_dots(value: i64, max_value: i64, max_dots: usize) -> usize {
    if value <= 0 || max_value <= 0 || max_dots == 0 {
        return 0;
    }
    (((value as f64 / max_value as f64) * max_dots as f64).ceil() as usize).clamp(1, max_dots)
}

/// Fill counts for each visible graph dot column, oldest first; columns
/// before the newest samples are zero padding. Every column still draws the
/// shared baseline, so the graph spans its full width even while idle.
fn live_column_fills(
    samples: &[LiveTokenSample],
    pick: fn(&LiveTokenSample) -> i64,
    columns: usize,
    max_value: i64,
    max_dots: usize,
) -> Vec<usize> {
    let visible = live_visible_samples(samples, columns);
    let mut fills = vec![0; columns.saturating_sub(visible.len())];
    fills.extend(
        visible
            .iter()
            .map(|sample| live_fill_dots(pick(sample).max(0), max_value, max_dots)),
    );
    fills
}

/// Braille dot bits for the four vertical positions, left then right column.
const LIVE_DOT_BITS_LEFT: [u8; 4] = [0x01, 0x02, 0x04, 0x40];
const LIVE_DOT_BITS_RIGHT: [u8; 4] = [0x08, 0x10, 0x20, 0x80];

/// Build the braille dot mask for one dot column of a cell. Every column
/// always shows one baseline dot; input extends above it and output extends
/// below it.
fn live_column_mask(row: usize, input_filled: usize, output_filled: usize, bits: [u8; 4]) -> u8 {
    let mut mask = 0u8;
    for (local, bit) in bits.iter().enumerate() {
        let dot = row * 4 + local;
        let active = dot == LIVE_BASE_DOT
            || (input_filled > 0 && dot < LIVE_BASE_DOT && dot >= LIVE_BASE_DOT - input_filled)
            || (output_filled > 0 && dot > LIVE_BASE_DOT && dot <= LIVE_BASE_DOT + output_filled);
        if active {
            mask |= bit;
        }
    }
    mask
}

/// Build the braille mask for one terminal cell, combining its left and
/// right dot columns (two adjacent samples).
fn live_cell_mask(
    row: usize,
    left_input: usize,
    left_output: usize,
    right_input: usize,
    right_output: usize,
) -> u8 {
    live_column_mask(row, left_input, left_output, LIVE_DOT_BITS_LEFT)
        | live_column_mask(row, right_input, right_output, LIVE_DOT_BITS_RIGHT)
}

fn braille_from_mask(mask: u8) -> char {
    if mask == 0 {
        ' '
    } else {
        char::from_u32(0x2800 + mask as u32).unwrap_or(' ')
    }
}

fn live_graph(samples: &[LiveTokenSample], columns: usize, measure: Option<Signal<usize>>) -> View {
    let cells = columns.max(1);
    let dot_columns = cells * LIVE_DOT_COLUMNS_PER_CELL;
    let visible = live_visible_samples(samples, dot_columns);
    let input_max = live_visible_max(visible, |sample| sample.input_tokens);
    let output_max = live_visible_max(visible, |sample| sample.output_tokens);
    let input_fills = live_column_fills(
        samples,
        |sample| sample.input_tokens,
        dot_columns,
        input_max,
        LIVE_INPUT_DOTS,
    );
    let output_fills = live_column_fills(
        samples,
        |sample| sample.output_tokens,
        dot_columns,
        output_max,
        LIVE_OUTPUT_DOTS,
    );
    let cell_width = nsh_core::element::cell_size()
        .map(|size| size.width.0)
        .unwrap_or(8.0)
        .max(1.0);
    let row_width = cells as f32 * cell_width;
    let mut graph = view()
        .flex_col()
        .items_end()
        .flex_1()
        .min_w(px(0.0))
        .h(px(LIVE_GRAPH_ROWS as f32 * CELL_HEIGHT));
    if let Some(measure) = measure {
        graph = graph.on_layout(move |frame: &Bounds<Points>| {
            let count = measured_cells(frame);
            if count > 0 && measure.get_untracked() != count {
                measure.set(count);
            }
        });
    }
    let theme = nsh_base::theme();
    let half_rows = LIVE_GRAPH_ROWS / 2;
    for row in 0..LIVE_GRAPH_ROWS {
        let downward = row >= half_rows;
        let distance = if downward {
            row - half_rows
        } else {
            half_rows - 1 - row
        };
        let height = distance as f32 / (half_rows - 1).max(1) as f32;
        // Two color styles: input runs green -> yellow, output runs teal ->
        // purple, each starting at the shared green/teal baseline.
        let row_color = if downward {
            mix_color(theme.chart_1, theme.chart_4, height)
        } else {
            mix_color(theme.chart_2, theme.chart_3, height)
        };
        // One text paragraph per row: Braille cells drawn as separate
        // neighboring text nodes are cleared by the terminal renderer when
        // the next text node paints, which collapsed multiple samples into
        // one column. Spans inside one paragraph keep every column. Each
        // cell packs two sample dot columns into one Braille glyph.
        let mut line = text("")
            .w(px(row_width))
            .h(px(CELL_HEIGHT))
            .text_size(px(10.0));
        for cell in 0..cells {
            let left = cell * LIVE_DOT_COLUMNS_PER_CELL;
            let right = left + 1;
            let mask = live_cell_mask(
                row,
                input_fills[left],
                output_fills[left],
                input_fills[right],
                output_fills[right],
            );
            line = line.child(text(braille_from_mask(mask).to_string()).text_color(row_color));
        }
        graph = graph.child(line);
    }
    graph
}

fn mix_color(low: AdaptiveColor, high: AdaptiveColor, t: f32) -> AdaptiveColor {
    let t = t.clamp(0.0, 1.0);
    AdaptiveColor::new(low.light.mix(high.light, t), low.dark.mix(high.dark, t))
}

fn live_graph_with_labels(graph: View) -> View {
    let theme = nsh_base::theme();
    let half_height = LIVE_GRAPH_ROWS as f32 / 2.0 * CELL_HEIGHT;
    let label = |text_value: &'static str| {
        view()
            .h(px(half_height))
            .flex_shrink_0()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                text(text_value)
                    .text_size(px(10.0))
                    .text_color(theme.muted_foreground),
            )
    };
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            view()
                .w(px(LIVE_LABEL_WIDTH))
                .h(px(LIVE_GRAPH_ROWS as f32 * CELL_HEIGHT))
                .flex_shrink_0()
                .flex_col()
                .child(label("输入"))
                .child(label("输出")),
        )
        .child(graph)
}

/// Current clock hour as one btop-style dot-matrix chart: input grows upward
/// from a shared baseline and output grows downward, sampled every five
/// seconds with distinct green-to-yellow and teal-to-purple gradients. Below
/// the chart sits the hour's cumulative text summary.
fn live_token_panel(ui: Rc<Ui>) -> impl IntoElement {
    let samples_signal = ui.overview_live_samples;
    let hour_signal = ui.overview_live_hour;
    let cells_signal = ui.overview_live_cells;
    dynamic(move || {
        let samples = samples_signal.get();
        let measured = cells_signal.get();
        let columns = if measured == 0 { 24 } else { measured };
        let theme = nsh_base::theme();
        let graph = live_graph(&samples, columns, Some(cells_signal));
        let hour = hour_signal.get();
        let (input, cache, output) = match hour {
            Some(hour) => (
                crate::format::tokens(hour.prompt_tokens()),
                crate::format::tokens(hour.cache_tokens),
                crate::format::tokens(hour.output_tokens),
            ),
            None => ("—".into(), "—".into(), "—".into()),
        };
        let stats = view()
            .flex_col()
            .gap_1()
            .child(
                text(format!("输入 {input} · 其中缓存 {cache}"))
                    .text_size(px(11.0))
                    .text_color(theme.foreground),
            )
            .child(
                text(format!("输出 {output}"))
                    .text_size(px(11.0))
                    .text_color(theme.muted_foreground),
            );
        let body = view()
            .flex_col()
            .flex_grow(1.0)
            .min_h(px(0.0))
            .gap_1()
            .child(live_graph_with_labels(graph))
            .child(stats);
        components::panel(
            "当前小时实时",
            false,
            badge("5s采样".to_string(), Tone::Muted),
            body,
        )
        .into_element()
    })
}

fn route_panel(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    dynamic(move || {
        let config = draft.with(|draft| draft.config.clone());
        let mut body = view().flex_col().gap_1();
        for protocol in mix_core::protocol::Protocol::ALL {
            let count = mix_core::route::exposed_models_for(&config, protocol).len();
            body = body.child(key_value(
                protocol.display_name(),
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        text(format!("{count} 个模型"))
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(badge(
                        if count == 0 { "未暴露" } else { "已暴露" }.to_string(),
                        if count == 0 { Tone::Muted } else { Tone::Good },
                    )),
            ));
        }
        body = body.child(
            text("协议能力来自供应商模型；故障转移只在同协议目标间发生")
                .text_size(px(10.0))
                .text_color(nsh_base::theme().muted_foreground),
        );
        components::panel("协议路由", false, view(), body).into_element()
    })
}

fn inventory_panel(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    dynamic(move || {
        let config = draft.with(|draft| draft.config.clone());
        let exposed = mix_core::route::exposed_models(&config).len();
        let harnesses = config
            .agents
            .iter()
            .flat_map(|(_, configs)| configs.active())
            .count();
        let body = view()
            .flex_col()
            .gap_1()
            .child(key_value(
                "供应商",
                text(format!("{} 个上游", config.providers.len()))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "供应商模型",
                text(format!(
                    "{} 个",
                    config
                        .providers
                        .values()
                        .map(|provider| provider.models.len())
                        .sum::<usize>()
                ))
                .text_size(px(12.0))
                .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "映射模型",
                text(format!("{} 个对外模型", config.mapped_models.len()))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "已暴露",
                text(format!("{exposed} 个"))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ))
            .child(key_value(
                "Harness HTTP",
                text(format!("{harnesses} 套开启"))
                    .text_size(px(12.0))
                    .text_color(nsh_base::theme().foreground),
            ));
        components::panel("资源概览", false, view(), body).into_element()
    })
}

fn scroll_offset_rows(event: &ScrollEvent) -> usize {
    let cell_height = nsh_core::element::cell_size()
        .map(|size| size.height.0)
        .unwrap_or(CELL_HEIGHT)
        .max(1.0);
    (event.offset.y.0 / cell_height).round().max(0.0) as usize
}

fn scroll_indicator(scroll: usize, visible: usize, total: usize) -> impl IntoElement {
    if total > visible {
        badge(
            format!(
                "滚动 {}-{} / {}",
                scroll + 1,
                (scroll + visible).min(total),
                total
            ),
            Tone::Muted,
        )
        .into_element()
    } else {
        view().into_element()
    }
}

fn agent_panel(ui: Rc<Ui>) -> impl IntoElement {
    let draft = ui.draft;
    let bottom_rows = ui.overview_bottom_rows;
    let scroll_state = ui.overview_harness_scroll;
    dynamic(move || {
        let config = draft.with(|draft| draft.config.clone());
        let kinds: Vec<_> = mix_core::takeover::AgentKind::all().collect();
        let total = kinds.len();
        let visible = bottom_rows.get().max(1);
        let offset = scroll_state.get().min(total.saturating_sub(visible));
        let mut rows = view().flex_col();
        for kind in kinds {
            let configs = config.agents.get(kind.key());
            let active = configs.map(|configs| configs.active().count()).unwrap_or(0);
            let status = match configs {
                None => "未配置".into(),
                Some(configs) => match configs.takeover() {
                    Some(profile) => format!("接管 {}", profile.name),
                    None if active > 0 => format!("{active} 套 HTTP"),
                    None => "关闭".into(),
                },
            };
            let tone = match configs {
                Some(configs) if configs.takeover().is_some() => Tone::Good,
                Some(_) if active > 0 => Tone::Accent,
                _ => Tone::Muted,
            };
            rows = rows.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(16.0))
                    .flex_shrink_0()
                    .child(
                        view()
                            .w(px(136.0))
                            .flex_shrink_0()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(crate::logos::harness_logo(
                                kind,
                                16.0,
                                nsh_base::theme().foreground,
                            ))
                            .child(
                                text(kind.key())
                                    .truncate()
                                    .text_size(px(12.0))
                                    .font_weight(nsh_core::element::FontWeight::SEMIBOLD)
                                    .text_color(nsh_base::theme().foreground),
                            ),
                    )
                    .child(view().flex_1())
                    .child(badge(status.to_string(), tone)),
            );
        }
        let scroller = scroll()
            .flex_grow(1.0)
            .min_h(px(0.0))
            .min_w(px(0.0))
            .scrollbar(false)
            .content_offset(Point::new(Points(0.0), Points(offset as f32 * CELL_HEIGHT)))
            .on_layout(components::measure_rows(bottom_rows))
            .on_scroll(move |event: &ScrollEvent| {
                let rows = scroll_offset_rows(event);
                if scroll_state.get_untracked() != rows {
                    scroll_state.set(rows);
                }
            })
            .child(rows);
        components::panel(
            "Harness 接管",
            false,
            scroll_indicator(offset, visible, total),
            scroller,
        )
        .into_element()
    })
}

fn errors_panel(ui: Rc<Ui>) -> impl IntoElement {
    let errors = ui.overview_errors;
    let bottom_rows = ui.overview_bottom_rows;
    let scroll_state = ui.overview_errors_scroll;
    dynamic(move || {
        let rows = errors.get();
        let total = rows.len();
        let visible = bottom_rows.get().max(1);
        let offset = scroll_state.get().min(total.saturating_sub(visible));
        if rows.is_empty() {
            return components::panel(
                "最近错误",
                false,
                view(),
                view().items_center().justify_center().flex_grow(1.0).child(
                    text("没有错误")
                        .text_size(px(12.0))
                        .text_color(nsh_base::theme().muted_foreground),
                ),
            )
            .into_element();
        }
        let mut list = view().flex_col();
        for row in rows {
            list = list.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(16.0))
                    .flex_shrink_0()
                    .child(
                        text(crate::format::clock(row.started_at_ms))
                            .w(px(72.0))
                            .flex_shrink_0()
                            .text_size(px(10.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    )
                    .child(badge(
                        row.status_code.to_string(),
                        if row.status_code >= 500 {
                            Tone::Warn
                        } else {
                            Tone::Muted
                        },
                    ))
                    .child(
                        text(row.external_model)
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(nsh_base::theme().foreground),
                    )
                    .child(
                        text(row.error_message.unwrap_or_default())
                            .truncate()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().destructive),
                    )
                    .child(
                        text(format!("{}ms", row.duration_ms))
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(nsh_base::theme().muted_foreground),
                    ),
            );
        }
        let scroller = scroll()
            .flex_grow(1.0)
            .min_h(px(0.0))
            .min_w(px(0.0))
            .scrollbar(false)
            .content_offset(Point::new(Points(0.0), Points(offset as f32 * CELL_HEIGHT)))
            .on_layout(components::measure_rows(bottom_rows))
            .on_scroll(move |event: &ScrollEvent| {
                let rows = scroll_offset_rows(event);
                if scroll_state.get_untracked() != rows {
                    scroll_state.set(rows);
                }
            })
            .child(list);
        components::panel(
            "最近错误",
            false,
            scroll_indicator(offset, visible, total),
            scroller,
        )
        .into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mix_core::logstore::HourlyTokens;

    #[test]
    fn hourly_axis_max_uses_the_visible_completed_hour_peak() {
        let bucket = |total: i64| HourlyTokens {
            start_ms: 0,
            input_tokens: total,
            output_tokens: 0,
            cache_tokens: 0,
        };
        assert_eq!(hourly_axis_max(&[]), 0);
        assert_eq!(
            hourly_axis_max(&[bucket(0), bucket(10_001), bucket(13_000)]),
            13_000
        );
        // A peak rolling out of the visible hours lets the axis shrink back
        // to the remaining maximum instead of keeping an old scale.
        assert_eq!(hourly_axis_max(&[bucket(4_000), bucket(2_000)]), 4_000);
    }

    #[test]
    fn completed_chart_columns_fill_the_measured_width() {
        assert_eq!(visible_hour_count(0, 720), 24);
        assert_eq!(visible_hour_count(45, 720), 45);
        assert_eq!(visible_hour_count(2000, 720), 720);
        let buckets: Vec<HourlyTokens> = (0..5)
            .map(|index| HourlyTokens {
                start_ms: index as i64 * mix_core::logstore::HOUR_MS,
                ..Default::default()
            })
            .collect();
        let hour = mix_core::logstore::HOUR_MS;
        assert_eq!(
            hour_start_at_position(&buckets, 2, 1.0, 8.0),
            Some(3 * hour)
        );
        assert_eq!(
            hour_start_at_position(&buckets, 2, 9.0, 8.0),
            Some(4 * hour)
        );
        assert_eq!(hour_start_at_position(&buckets, 2, 16.0, 8.0), None);
    }

    #[test]
    fn live_cells_share_a_baseline_and_grow_in_opposite_directions() {
        // Every cell always shows the shared baseline dot in both of its
        // Braille dot columns (dot row 11: row 2, bottom position).
        assert_eq!(live_cell_mask(2, 0, 0, 0, 0), 0xC0);
        assert_eq!(braille_from_mask(live_cell_mask(2, 0, 0, 0, 0)), '⣀');
        for row in [0, 1, 3, 4, 5] {
            assert_eq!(live_cell_mask(row, 0, 0, 0, 0), 0);
        }
        // One input dot sits above the baseline on the left dot column;
        // one output dot sits below it.
        assert_eq!(live_cell_mask(2, 1, 0, 0, 0), 0xC4);
        assert_eq!(live_cell_mask(3, 0, 0, 0, 0), 0);
        assert_eq!(live_cell_mask(3, 0, 1, 0, 0), 0x01);
        // Full input fills all three upper rows including the baseline;
        // full output fills all three lower rows.
        assert_eq!(
            live_cell_mask(0, LIVE_INPUT_DOTS, 0, LIVE_INPUT_DOTS, 0),
            0xFF
        );
        assert_eq!(
            live_cell_mask(
                LIVE_GRAPH_ROWS - 1,
                0,
                LIVE_OUTPUT_DOTS,
                0,
                LIVE_OUTPUT_DOTS
            ),
            0xFF
        );
    }

    #[test]
    fn live_samples_map_to_visible_braille_dots() {
        assert_eq!(live_fill_dots(0, 1_000, LIVE_INPUT_DOTS), 0);
        assert_eq!(live_fill_dots(1, 1_000, LIVE_INPUT_DOTS), 1);
        assert_eq!(live_fill_dots(500, 1_000, LIVE_OUTPUT_DOTS), 6);
        assert_eq!(
            live_fill_dots(1_000, 1_000, LIVE_INPUT_DOTS),
            LIVE_INPUT_DOTS
        );
        assert_eq!(
            live_fill_dots(1_000, 1_000, LIVE_OUTPUT_DOTS),
            LIVE_OUTPUT_DOTS
        );
        assert_eq!(live_fill_dots(1_000, 0, LIVE_INPUT_DOTS), 0);
    }

    #[test]
    fn live_columns_advance_by_padding_left_and_truncating_old_samples() {
        let samples: Vec<LiveTokenSample> = [1000, 3000, 0, 5000, 2000]
            .into_iter()
            .map(|tokens| LiveTokenSample {
                input_tokens: tokens,
                output_tokens: 0,
            })
            .collect();
        let pick = |sample: &LiveTokenSample| sample.input_tokens;
        let fills = live_column_fills(&samples, pick, 8, 5000, 11);
        assert_eq!(fills, vec![0, 0, 0, 3, 7, 0, 11, 5]);
        let fills = live_column_fills(&samples, pick, 3, 5000, 11);
        assert_eq!(fills, vec![0, 11, 5]);
    }

    #[test]
    fn live_scaling_tracks_visible_samples_per_direction() {
        let samples = vec![
            LiveTokenSample {
                input_tokens: 1_000,
                output_tokens: 10,
            },
            LiveTokenSample {
                input_tokens: 100,
                output_tokens: 50,
            },
        ];
        // With only the newest sample visible, the old peak no longer affects
        // either direction's scale, and input/output keep separate maxima.
        let visible = live_visible_samples(&samples, 1);
        assert_eq!(live_visible_max(visible, |sample| sample.input_tokens), 100);
        assert_eq!(live_visible_max(visible, |sample| sample.output_tokens), 50);
        assert_eq!(
            live_column_fills(visible, |s| s.input_tokens, 2, 100, LIVE_INPUT_DOTS),
            vec![0, LIVE_INPUT_DOTS]
        );
        assert_eq!(
            live_column_fills(visible, |s| s.output_tokens, 2, 50, LIVE_OUTPUT_DOTS),
            vec![0, LIVE_OUTPUT_DOTS]
        );
        // With both visible, the new peak shrinks the earlier input column
        // in proportion while output keeps its own scale.
        assert_eq!(live_visible_max(&samples, |s| s.input_tokens), 1_000);
        assert_eq!(
            live_column_fills(&samples, |s| s.input_tokens, 2, 1_000, LIVE_INPUT_DOTS),
            vec![LIVE_INPUT_DOTS, 2]
        );
    }

    #[test]
    fn stacked_rows_keep_small_segments_visible() {
        let bucket = HourlyTokens {
            start_ms: 0,
            input_tokens: 7_000,
            output_tokens: 3_000,
            cache_tokens: 1_000,
        };
        let rows = hourly_bar_rows(&bucket, 20_000);
        let input = rows
            .iter()
            .filter(|row| **row == Some(TokenSeries::Input))
            .count();
        let cache = rows
            .iter()
            .filter(|row| **row == Some(TokenSeries::Cache))
            .count();
        let output = rows
            .iter()
            .filter(|row| **row == Some(TokenSeries::Output))
            .count();
        assert!(input >= 1 && cache >= 1 && output >= 1, "{rows:?}");
        // Bottom-to-top stack: cache, non-cached input, output.
        assert_eq!(rows[CHART_ROWS - 1], Some(TokenSeries::Cache));
        assert_eq!(
            rows.iter().flatten().next().copied(),
            Some(TokenSeries::Output)
        );
    }
}
