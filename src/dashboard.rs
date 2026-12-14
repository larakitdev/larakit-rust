use std::future::Future;
use std::sync::Arc;

use laravel::db::Builder;
use laravel::http::Request;
use laravel::model::Model;
use serde::Serialize;
use serde_json::{Value, json};

use crate::action::BoxFuture;
use crate::column::{TONES, cells};
use crate::dates::{CHOSEN, DateRange};
use crate::filter::Filter;
use crate::permission::{Gate, allows};
use crate::plugin::Installed;
use crate::resource::Column;

#[laravel::query]
struct Chosen {
    from: Option<String>,
    to: Option<String>,
}

type Load = Arc<dyn Fn(&Request) -> BoxFuture<laravel::Result<Value>> + Send + Sync>;

/// One box on the dashboard.
#[derive(Clone)]
pub struct Widget {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    kind: &'static str,
    wide: bool,
    poll: u32,
    limit: u64,
    types: Vec<&'static str>,
    allow: Arc<dyn Fn(&Request) -> bool + Send + Sync>,
    pub(crate) gate: Gate,
    load: Load,
    screen: &'static str,
    links: Vec<Value>,
    empty: Option<String>,
    filters: Arc<Vec<Filter>>,
    defer_filters: bool,
    assistive: Option<String>,
    stacked: bool,
    /// The application's React component that draws a [`component_widget`].
    component: &'static str,
    /// Whether the visitor may see a screen of the panel, for a list that opens one.
    pub(crate) sees: Option<Sees>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WidgetDef<'a> {
    name: &'a str,
    label: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    wide: bool,
    poll: u32,
    screen: &'a str,
    links: &'a [Value],
    #[serde(skip_serializing_if = "Option::is_none")]
    empty: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    filters: Vec<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    defer_filters: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    assistive: Option<&'a str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stacked: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    component: &'a str,
}

pub(crate) type Sees = Arc<dyn Fn(&Request, &str) -> bool + Send + Sync>;

/// One number on the dashboard.
pub struct Stat {
    label: String,
    value: Value,
    note: String,
    screen: &'static str,
    href: String,
    icon: &'static str,
    color: &'static str,
    chart: Vec<Value>,
}

impl Stat {
    /// `value` is a number, which the browser formats, or text.
    pub fn new(label: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            note: String::new(),
            screen: "",
            href: String::new(),
            icon: "",
            color: "",
            chart: Vec::new(),
        }
    }

    /// Small text under the value.
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    /// The name of the screen the number links to.
    pub fn screen(mut self, screen: &'static str) -> Self {
        self.screen = screen;
        self
    }

    /// Where the number links to instead of a screen: an address in the panel, such as
    /// `orders/12` or `orders?filter.status=pending`, or a full web address.
    pub fn href(mut self, href: impl Into<String>) -> Self {
        self.href = href.into();
        self
    }

    /// An icon beside the label.
    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    /// Colors the note and the chart: gray, primary, info, success, warning or danger.
    pub fn color(mut self, color: &'static str) -> Self {
        self.color = color;
        self
    }

    /// A small line under the number, oldest value first. Values are numbers, such as `u64` or `f64`.
    pub fn chart(mut self, values: impl IntoIterator<Item = impl Into<Value>>) -> Self {
        self.chart = values.into_iter().map(Into::into).collect();
        self
    }
}

/// One bar of a bar chart, one point of a line chart or one slice of a doughnut/pie.
pub struct Point {
    label: String,
    value: Value,
    href: String,
}

impl Point {
    /// `value` is a number, such as a `u64` or an `f64`.
    pub fn new(label: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            href: String::new(),
        }
    }

    /// Where the bar or slice links to: an address in the panel, such as
    /// `orders?filter.status=cancelled`, or a full web address.
    pub fn href(mut self, href: impl Into<String>) -> Self {
        self.href = href.into();
        self
    }
}

/// One line of a line chart, or one color of a bar/area chart. It has a value for each label.
pub struct Series {
    label: String,
    values: Vec<Value>,
}

impl Series {
    /// `values` are numbers, such as `u64` or `f64`.
    pub fn new(
        label: impl Into<String>,
        values: impl IntoIterator<Item = impl Into<Value>>,
    ) -> Self {
        Self {
            label: label.into(),
            values: values.into_iter().map(Into::into).collect(),
        }
    }
}

/// Reads a widget filter value from `filter_<key>`, `filter.<key>`, or the JSON `filters` query parameter.
pub fn widget_filter(request: &Request, key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let query = request.uri().query()?;
    let prefixed = format!("filter_{key}");
    let dotted = format!("filter.{key}");
    let mut filters_json = None;
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        if (k == prefixed || k == dotted) && !v.is_empty() {
            return Some(v.into_owned());
        } else if k == "filters" && !v.is_empty() {
            filters_json = Some(v.into_owned());
        }
    }
    let raw = filters_json?;
    let Value::Object(map) = serde_json::from_str::<Value>(&raw).ok()? else {
        return None;
    };
    match map.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Shows numbers. `load` runs each time the widget is shown.
pub fn stats<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Stat>>> + Send + 'static,
{
    stats_with_request(name, label, move |_| load())
}

/// Like [`stats`], passing the current [`Request`] so callbacks can read filters or tenant context.
pub fn stats_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Stat>>> + Send + 'static,
{
    Widget::new(name, label, "stats", move |request| {
        let stats = load(request);
        Box::pin(async move {
            let stats = stats.await?;
            for s in &stats {
                if !s.color.is_empty() && !TONES.contains(&s.color) {
                    return Err(laravel::Error::msg(format!(
                        "larakit: widget {name}: {:?} has the color {:?}, use one of {TONES:?}",
                        s.label, s.color
                    )));
                }
                if !s.chart.iter().all(Value::is_number) {
                    return Err(laravel::Error::msg(format!(
                        "larakit: widget {name}: a chart value of {:?} is not a finite number",
                        s.label
                    )));
                }
            }
            let stats: Vec<Value> = stats
                .into_iter()
                .map(|s| {
                    json!({ "label": s.label, "value": s.value, "note": s.note, "screen": s.screen,
                        "href": s.href, "icon": s.icon, "color": s.color, "chart": s.chart })
                })
                .collect();
            Ok(json!({ "stats": stats }))
        })
    })
}

/// Compares values side by side.
pub fn bar_chart<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart("bar", name, label, load)
}

/// Request-aware variant of [`bar_chart`].
pub fn bar_chart_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request("bar", name, label, load)
}

/// Shows how a value changes, oldest point first.
pub fn line_chart<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart("line", name, label, load)
}

/// Request-aware variant of [`line_chart`].
pub fn line_chart_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request("line", name, label, load)
}

/// Compares values in upright bars, often one for each day or month.
pub fn column_chart<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart("column", name, label, load)
}

/// Request-aware variant of [`column_chart`].
pub fn column_chart_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request("column", name, label, load)
}

/// Shows how a whole is split. Values can't be below zero. Past 4 slices, the smallest are
/// shown together as "Other".
pub fn doughnut_chart<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart("doughnut", name, label, load)
}

/// Request-aware variant of [`doughnut_chart`].
pub fn doughnut_chart_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request("doughnut", name, label, load)
}

/// Shows how a whole is split in a pie chart. Values can't be below zero.
pub fn pie_chart<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart("pie", name, label, load)
}

/// Request-aware variant of [`pie_chart`].
pub fn pie_chart_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request("pie", name, label, load)
}

/// Shows how a value changes with a filled area below the curve, oldest point first.
pub fn area_chart<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart("area", name, label, load)
}

/// Request-aware variant of [`area_chart`].
pub fn area_chart_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request("area", name, label, load)
}

/// Compares up to 4 values for each label in upright bars. `load` answers the labels and the series.
pub fn column_series<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart("column", name, label, load)
}

/// Request-aware variant of [`column_series`].
pub fn column_series_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart_with_request("column", name, label, load)
}

/// Compares up to 4 values for each label. `load` answers the labels and the series.
pub fn bar_series<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart("bar", name, label, load)
}

/// Request-aware variant of [`bar_series`].
pub fn bar_series_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart_with_request("bar", name, label, load)
}

/// Shows how up to 4 values change, oldest label first. `load` answers the labels and the series.
pub fn line_series<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart("line", name, label, load)
}

/// Request-aware variant of [`line_series`].
pub fn line_series_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart_with_request("line", name, label, load)
}

/// Shows up to 4 filled/stacked area series, oldest label first. `load` answers the labels and the series.
pub fn area_series<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart("area", name, label, load)
}

/// Request-aware variant of [`area_series`].
pub fn area_series_with_request<F>(
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart_with_request("area", name, label, load)
}

fn series_chart<F>(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    series_chart_with_request(kind, name, label, move |_| load())
}

fn series_chart_with_request<F>(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<(Vec<String>, Vec<Series>)>> + Send + 'static,
{
    Widget::new(name, label, kind, move |request| {
        let loading = load(request);
        Box::pin(async move {
            let (labels, series) = loading.await?;
            let fail = |problem: String| {
                Err(laravel::Error::msg(format!(
                    "larakit: widget {name}: {problem}"
                )))
            };
            if series.len() > 4 {
                return fail(format!(
                    "{} series, at most 4 can be told apart",
                    series.len()
                ));
            }
            for s in &series {
                let (has, needs) = (s.values.len(), labels.len());
                if has != needs {
                    return fail(format!("{:?} has {has} values for {needs} labels", s.label));
                }
                if !s.values.iter().all(Value::is_number) {
                    return fail(format!("a value of {:?} is not a finite number", s.label));
                }
            }
            let series: Vec<Value> = series
                .into_iter()
                .map(|s| json!({ "label": s.label, "values": s.values }))
                .collect();
            Ok(json!({ "labels": labels, "series": series }))
        })
    })
}

fn chart<F>(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    chart_with_request(kind, name, label, move |_| load())
}

fn chart_with_request<F>(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Vec<Point>>> + Send + 'static,
{
    Widget::new(name, label, kind, move |request| {
        let points = load(request);
        Box::pin(async move {
            let points = points.await?;
            // JSON has no NaN or infinity, so those arrive here as null.
            if let Some(p) = points.iter().find(|p| !p.value.is_number()) {
                return Err(laravel::Error::msg(format!(
                    "larakit: widget {name}: the value of {:?} is not a finite number",
                    p.label
                )));
            }
            if matches!(kind, "doughnut" | "pie")
                && let Some(p) = points.iter().find(|p| p.value.as_f64() < Some(0.0))
            {
                return Err(laravel::Error::msg(format!(
                    "larakit: widget {name}: the value of {:?} is below zero",
                    p.label
                )));
            }
            let points: Vec<Value> = points
                .into_iter()
                .map(|p| json!({ "label": p.label, "value": p.value, "href": p.href }))
                .collect();
            Ok(json!({ "points": points }))
        })
    })
}

/// Shows up to `limit` records. `query` chooses and orders them, and loads the
/// relationships that the columns read.
pub fn list<M: Model>(
    name: &'static str,
    label: &'static str,
    limit: u64,
    query: impl Fn() -> Builder<M> + Send + Sync + 'static,
    columns: impl IntoIterator<Item = impl Into<Column<M>>>,
) -> Widget {
    list_with_request(name, label, limit, move |_| query(), columns)
}

/// Request-aware variant of [`list`].
pub fn list_with_request<M: Model>(
    name: &'static str,
    label: &'static str,
    limit: u64,
    query: impl Fn(&Request) -> Builder<M> + Send + Sync + 'static,
    columns: impl IntoIterator<Item = impl Into<Column<M>>>,
) -> Widget {
    let columns: Arc<Vec<Column<M>>> = Arc::new(columns.into_iter().map(Into::into).collect());
    let types = columns.iter().map(|c| c.kind).collect();
    let mut widget = Widget::new(name, label, "list", move |request| {
        let (query, columns) = (query(request).limit(limit), columns.clone());
        let words = crate::words::of(request);
        Box::pin(async move {
            let rows: Vec<Value> = query
                .get()
                .await?
                .iter()
                .map(|m| {
                    let cells = cells(&columns, m);
                    json!({ "id": M::META.key.get(m).to_string(), "cells": cells })
                })
                .collect();
            let heads: Vec<Value> = columns.iter().map(|c| c.define(&words)).collect();
            Ok(json!({ "columns": heads, "rows": rows }))
        })
    });
    widget.limit = limit;
    widget.types = types;
    widget
}

/// Shows data with a plugin's component. `kind` is `plugin/name`, and the data a JSON object.
pub fn custom_widget<F>(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    custom_widget_with_request(kind, name, label, move |_| load())
}

/// Request-aware variant of [`custom_widget`].
pub fn custom_widget_with_request<F>(
    kind: &'static str,
    name: &'static str,
    label: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    Widget::new(name, label, kind, move |request| Box::pin(load(request)))
}

/// A widget that the application's own React component draws:
/// `component_widget("revenue", "Revenue", "widgets/Revenue", load)` is drawn by
/// `resources/js/larakit/components/widgets/Revenue.tsx`, which gets `load`'s answer, a JSON
/// object, as `data`, with `reload`. Larakit draws the card, the title, the links, the filters,
/// loading and errors around it, and the widget takes every option of a widget, such as `wide`,
/// `poll`, `filters`, `link` and `allow`. Unlike [`custom_widget`], whose type names a plugin's
/// component (`stars/average`), it names a file of the application: its type is `component`.
pub fn component_widget<F>(
    name: &'static str,
    label: &'static str,
    component: &'static str,
    load: impl Fn() -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    component_widget_with_request(name, label, component, move |_| load())
}

/// Request-aware variant of [`component_widget`].
pub fn component_widget_with_request<F>(
    name: &'static str,
    label: &'static str,
    component: &'static str,
    load: impl Fn(&Request) -> F + Send + Sync + 'static,
) -> Widget
where
    F: Future<Output = laravel::Result<Value>> + Send + 'static,
{
    let mut widget = Widget::new(name, label, "component", move |request| {
        Box::pin(load(request))
    });
    widget.component = component;
    widget
}

impl Widget {
    /// The application's component that draws the widget, empty for Larakit's own.
    pub(crate) fn component(&self) -> &'static str {
        self.component
    }

    fn new(
        name: &'static str,
        label: &'static str,
        kind: &'static str,
        load: impl Fn(&Request) -> BoxFuture<laravel::Result<Value>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name,
            label,
            kind,
            wide: false,
            poll: 0,
            limit: 1,
            types: Vec::new(),
            allow: Arc::new(|_| true),
            gate: None,
            load: Arc::new(load),
            screen: "",
            links: Vec::new(),
            sees: None,
            empty: None,
            filters: Arc::default(),
            defer_filters: false,
            assistive: None,
            stacked: false,
            component: "",
        }
    }

    /// Makes the rows of a [`list`] open their records on that screen.
    pub fn screen(mut self, name: &'static str) -> Self {
        self.screen = name;
        self
    }

    /// Adds a link to the widget's top corner, such as "View all". `href` is an address in the
    /// panel, such as `orders` or `orders?filter.status=pending`, or a full web address.
    pub fn link(mut self, label: impl Into<String>, href: impl Into<String>) -> Self {
        self.links
            .push(json!({ "label": label.into(), "href": href.into() }));
        self
    }

    /// Makes the widget as wide as the page.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Loads the widget again and again while the page is visible. The shortest time is 5 seconds.
    pub fn poll(mut self, seconds: u32) -> Self {
        self.poll = seconds;
        self
    }

    /// Decides who may see the widget. The default is everyone in the panel.
    pub fn allow(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.allow = Arc::new(check);
        self
    }

    /// Sets the message shown when the widget has no data.
    pub fn empty(mut self, msg: impl Into<String>) -> Self {
        let msg = msg.into();
        self.empty = (!msg.is_empty()).then_some(msg);
        self
    }

    /// Attaches filter controls to this widget; callbacks read them via [`widget_filter`].
    pub fn filters(mut self, filters: impl IntoIterator<Item = Filter>) -> Self {
        self.filters = Arc::new(filters.into_iter().collect());
        self
    }

    /// Requires clicking Apply before widget filter changes re-query the widget.
    pub fn defer_filters(mut self, defer: bool) -> Self {
        self.defer_filters = defer;
        self
    }

    /// Sets screen-reader / assistive description text for the widget.
    pub fn assistive(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.assistive = (!text.is_empty()).then_some(text);
        self
    }

    /// Renders multi-series charts (such as [`area_series`]) stacked.
    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    /// The component types the widget uses, such as `("widget", "stars/average")`.
    pub(crate) fn types(&self) -> Vec<(&'static str, &'static str)> {
        let columns = self.types.iter().map(|k| ("column", *k));
        let filter_fields = self.filters.iter().map(|f| ("field", f.field.kind));
        std::iter::once(("widget", self.kind))
            .chain(columns)
            .chain(filter_fields)
            .collect()
    }

    pub(crate) fn icons(&self) -> Vec<&'static str> {
        self.filters.iter().flat_map(|f| f.field.icons()).collect()
    }

    pub(crate) fn check(&self, installed: &Installed) -> Result<(), String> {
        installed.check("widget", self.kind)?;
        if self.kind == "component" {
            if self.component.is_empty() {
                return Err(format!(
                    "larakit: widget {}: create a widget that the application draws with component_widget",
                    self.name
                ));
            }
            crate::custom::check(&format!("widget {}", self.name), self.component, None, "")?;
        }
        if !self.screen.is_empty() && self.kind != "list" {
            return Err(format!(
                "larakit: widget {}: only a list opens records of a screen",
                self.name
            ));
        }
        for kind in &self.types {
            installed.check("column", kind)?;
        }
        for (i, f) in self.filters.iter().enumerate() {
            f.check()?;
            if self.filters[..i].iter().any(|b| b.field.key == f.field.key) {
                return Err(format!(
                    "larakit: widget {} has two filters named {}",
                    self.name, f.field.key
                ));
            }
            installed.check("field", f.field.kind)?;
        }
        if (1..5).contains(&self.poll) {
            return Err(format!(
                "larakit: widget {} can't poll more often than every 5 seconds",
                self.name
            ));
        }
        if !(1..=100).contains(&self.limit) {
            return Err(format!(
                "larakit: widget {}: the limit must be from 1 to 100",
                self.name
            ));
        }
        Ok(())
    }

    pub(crate) fn allowed(&self, request: &Request) -> bool {
        // A list that opens the records of a screen shows them only to those who may see it.
        let screen = self.screen.is_empty()
            || self
                .sees
                .as_ref()
                .is_none_or(|sees| sees(request, self.screen));
        screen
            && allows(&self.gate, request, &format!("widget.{}", self.name))
            && (self.allow)(request)
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let filters: Vec<Value> = self
            .filters
            .iter()
            .map(|f| f.field.define(request))
            .collect();
        let def = WidgetDef {
            name: self.name,
            label: self.label,
            kind: self.kind,
            wide: self.wide,
            poll: self.poll,
            screen: self.screen,
            links: &self.links,
            empty: self.empty.as_deref(),
            filters,
            defer_filters: self.defer_filters,
            assistive: self.assistive.as_deref(),
            stacked: self.stacked,
            component: self.component,
        };
        serde_json::to_value(def).expect("widget definition always serializes")
    }

    /// `days` is how many the date filter starts with, 0 without one.
    pub(crate) async fn data(&self, days: u32, request: &Request) -> laravel::Result<Value> {
        if !self.allowed(request) {
            return Err(laravel::abort(403));
        }
        if days == 0 {
            return (self.load)(request).await;
        }
        let chosen: Chosen = request.query().await?;
        let range = match (chosen.from.as_deref(), chosen.to.as_deref()) {
            (None | Some(""), None | Some("")) => DateRange::last_days(days),
            (first, last) => DateRange::parse(request, first.unwrap_or(""), last.unwrap_or(""))?,
        };
        CHOSEN
            .scope(range, async { (self.load)(request).await })
            .await
    }
}
