use laravel::db::{self, AnyRow, Builder, Decode};
use laravel::model::Model;
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime, Time};
use serde_json::{Map, Number, Value, json};

use super::Column;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SummaryKind {
    Sum,
    Avg,
    Min,
    Max,
    Count,
}

impl SummaryKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::Min => "min",
            Self::Max => "max",
            Self::Count => "count",
        }
    }
}

/// An aggregate footer shown below a table column.
#[derive(Clone, Debug)]
pub struct Summary {
    pub(crate) kind: SummaryKind,
    label: &'static str,
    hidden_label: bool,
    format: &'static str,
    currency: &'static str,
    cents: bool,
    decimals: u8,
    prefix: &'static str,
    suffix: &'static str,
}

impl Summary {
    fn new(kind: SummaryKind) -> Self {
        Self {
            kind,
            label: "",
            hidden_label: false,
            format: "",
            currency: "",
            cents: false,
            decimals: 0,
            prefix: "",
            suffix: "",
        }
    }

    /// Sums the column across all matching rows.
    pub fn sum() -> Self {
        Self::new(SummaryKind::Sum)
    }

    /// Averages the column across all matching rows.
    pub fn avg() -> Self {
        Self::new(SummaryKind::Avg)
    }

    /// Finds the minimum value across all matching rows.
    pub fn min() -> Self {
        Self::new(SummaryKind::Min)
    }

    /// Finds the maximum value across all matching rows.
    pub fn max() -> Self {
        Self::new(SummaryKind::Max)
    }

    /// Counts the matching rows whose value is not empty (null).
    pub fn count() -> Self {
        Self::new(SummaryKind::Count)
    }

    /// Overrides the summary's display label.
    pub fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self
    }

    /// Hides the summary's label.
    pub fn hidden_label(mut self) -> Self {
        self.hidden_label = true;
        self
    }

    /// Formats the summary as currency, such as `EUR`.
    pub fn money(mut self, currency: &'static str) -> Self {
        self.format = "money";
        self.currency = currency;
        self
    }

    /// Marks the monetary summary value as stored in minor units (cents).
    pub fn cents(mut self) -> Self {
        self.cents = true;
        self
    }

    /// Formats the summary as a localized number with `decimals` decimal places.
    pub fn number(mut self, decimals: u8) -> Self {
        self.format = "number";
        self.decimals = decimals;
        self
    }

    /// Text shown before the summary value.
    pub fn prefix(mut self, text: &'static str) -> Self {
        self.prefix = text;
        self
    }

    /// Text shown after the summary value.
    pub fn suffix(mut self, text: &'static str) -> Self {
        self.suffix = text;
        self
    }

    pub(crate) fn check(&self, column: &str) -> Result<(), String> {
        let fail = |problem: &str| Err(format!("larakit: column {column} summary: {problem}"));
        if !self.currency.is_empty()
            && !(self.currency.len() == 3 && self.currency.bytes().all(|b| b.is_ascii_uppercase()))
        {
            return fail("a currency has three capital letters, such as EUR");
        }
        if self.cents && self.format != "money" {
            return fail("only money is in cents");
        }
        if self.decimals > 20 {
            return fail("the decimals must be from 0 to 20");
        }
        Ok(())
    }

    pub(crate) fn define(&self) -> Value {
        let mut v = json!({ "type": self.kind.as_str() });
        if !self.label.is_empty() {
            v["label"] = json!(self.label);
        }
        if self.hidden_label {
            v["hiddenLabel"] = json!(true);
        }
        if !self.format.is_empty() {
            v["format"] = json!(self.format);
        }
        if !self.currency.is_empty() {
            v["currency"] = json!(self.currency);
        }
        if self.cents {
            v["cents"] = json!(true);
        }
        if self.decimals > 0 {
            v["decimals"] = json!(self.decimals);
        }
        if !self.prefix.is_empty() {
            v["prefix"] = json!(self.prefix);
        }
        if !self.suffix.is_empty() {
            v["suffix"] = json!(self.suffix);
        }
        v
    }
}

impl<M> Column<M> {
    /// Attaches aggregate summaries to this column.
    pub fn summarize(mut self, summaries: impl IntoIterator<Item = Summary>) -> Self {
        self.summaries = summaries.into_iter().collect();
        self
    }
}

/// Decodes any scalar aggregate result (integer, float, decimal, string, or temporal) into JSON.
struct SummaryScalar(Value);

impl Decode for SummaryScalar {
    fn decode(row: &AnyRow, index: usize) -> laravel::Result<Self> {
        if let Ok(v) = i64::decode(row, index) {
            return Ok(Self(json!(v)));
        }
        if let Ok(v) = f64::decode(row, index) {
            return Ok(Self(Number::from_f64(v).map_or(Value::Null, Value::Number)));
        }
        if let Ok(v) = Decimal::decode(row, index) {
            if v.is_integer()
                && let Some(i) = v.to_i64()
            {
                return Ok(Self(json!(i)));
            }
            if let Some(f) = v.to_f64().filter(|f| f.is_finite()) {
                return Ok(Self(Number::from_f64(f).map_or(Value::Null, Value::Number)));
            }
            return Ok(Self(json!(v.to_string())));
        }
        if let Ok(v) = String::decode(row, index) {
            return Ok(Self(json!(v)));
        }
        if let Ok(v) = Timestamp::decode(row, index) {
            return Ok(Self(serde_json::to_value(v)?));
        }
        if let Ok(v) = Date::decode(row, index) {
            return Ok(Self(serde_json::to_value(v)?));
        }
        if let Ok(v) = DateTime::decode(row, index) {
            return Ok(Self(serde_json::to_value(v)?));
        }
        Time::decode(row, index).and_then(|v| Ok(Self(serde_json::to_value(v)?)))
    }
}

pub(crate) async fn compute_summaries<M: Model>(
    columns: &[Column<M>],
    q: &Builder<M>,
) -> laravel::Result<Map<String, Value>> {
    let mut out = Map::new();
    for col in columns {
        if col.summaries.is_empty() {
            continue;
        }
        let target = if col.key.contains('.') {
            db::col(col.key)
        } else {
            db::col(format!("{}.{}", M::META.table, col.key))
        };
        let mut map = Map::new();
        for summary in &col.summaries {
            let value = match summary.kind {
                SummaryKind::Count => json!(
                    q.clone()
                        .filter(target.clone().is_not_null())
                        .count()
                        .await?
                ),
                SummaryKind::Avg => q
                    .avg(target.clone())
                    .await?
                    .and_then(Number::from_f64)
                    .map_or(Value::Null, Value::Number),
                SummaryKind::Sum => q
                    .sum::<SummaryScalar>(target.clone())
                    .await?
                    .map_or_else(|| json!(0), |v| v.0),
                SummaryKind::Min => q
                    .min::<SummaryScalar>(target.clone())
                    .await?
                    .map_or(Value::Null, |v| v.0),
                SummaryKind::Max => q
                    .max::<SummaryScalar>(target.clone())
                    .await?
                    .map_or(Value::Null, |v| v.0),
            };
            map.insert(summary.kind.as_str().into(), value);
        }
        out.insert(col.key.into(), Value::Object(map));
    }
    Ok(out)
}

fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

fn compare_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (as_number(a), as_number(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => {
            let sa = a.as_str().map_or_else(|| a.to_string(), str::to_owned);
            let sb = b.as_str().map_or_else(|| b.to_string(), str::to_owned);
            sa.cmp(&sb)
        }
    }
}

pub(crate) fn compute_memory_summaries<M>(columns: &[Column<M>], rows: &[M]) -> Map<String, Value> {
    let mut out = Map::new();
    for col in columns {
        if col.summaries.is_empty() {
            continue;
        }
        let values: Vec<Value> = rows.iter().map(|r| (col.read)(r)).collect();
        let mut map = Map::new();
        for summary in &col.summaries {
            let value = match summary.kind {
                SummaryKind::Count => json!(values.iter().filter(|v| !v.is_null()).count() as u64),
                SummaryKind::Sum => {
                    let nums: Vec<f64> = values.iter().filter_map(as_number).collect();
                    if nums.is_empty() {
                        json!(0)
                    } else if values
                        .iter()
                        .all(|v| matches!(v, Value::Null) || v.as_i64().is_some())
                    {
                        let sum: i64 = values.iter().filter_map(Value::as_i64).sum();
                        json!(sum)
                    } else {
                        let sum: f64 = nums.into_iter().sum();
                        Number::from_f64(sum).map_or(Value::Null, Value::Number)
                    }
                }
                SummaryKind::Avg => {
                    let nums: Vec<f64> = values.iter().filter_map(as_number).collect();
                    if nums.is_empty() {
                        Value::Null
                    } else {
                        let avg = nums.iter().sum::<f64>() / nums.len() as f64;
                        Number::from_f64(avg).map_or(Value::Null, Value::Number)
                    }
                }
                SummaryKind::Min => values
                    .iter()
                    .filter(|v| !v.is_null() && !matches!(v, Value::String(s) if s.is_empty()))
                    .min_by(|a, b| compare_values(a, b))
                    .cloned()
                    .unwrap_or(Value::Null),
                SummaryKind::Max => values
                    .iter()
                    .filter(|v| !v.is_null() && !matches!(v, Value::String(s) if s.is_empty()))
                    .max_by(|a, b| compare_values(a, b))
                    .cloned()
                    .unwrap_or(Value::Null),
            };
            map.insert(summary.kind.as_str().into(), value);
        }
        out.insert(col.key.into(), Value::Object(map));
    }
    out
}
