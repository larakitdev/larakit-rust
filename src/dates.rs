use laravel::http::Request;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan, tz::TimeZone};
use laravel::validation::InvalidInput;

const MAX_DAYS: usize = 3660; // keeps a visitor from asking for endless work

tokio::task_local! {
    pub(crate) static CHOSEN: DateRange;
}

/// The days that the dashboard shows. Days start at midnight UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateRange {
    first: Date,
    last: Date,
}

/// The range that the visitor chose on the dashboard. Without a date filter, and in tasks that a
/// widget spawns, it is the last 7 days.
pub fn dates() -> DateRange {
    CHOSEN
        .try_with(|d| *d)
        .unwrap_or_else(|_| DateRange::last_days(7))
}

fn start(day: Date) -> Timestamp {
    day.to_zoned_datetime(TimeZone::UTC)
        .expect("UTC has every midnight")
        .timestamp()
}

impl DateRange {
    pub(crate) fn last_days(n: u32) -> Self {
        let last = laravel::now().date();
        Self {
            first: last - i64::from(n.max(1) - 1).days(),
            last,
        }
    }

    /// The start of the first day.
    pub fn from(&self) -> Timestamp {
        start(self.first)
    }

    /// The start of the day after the last one, so use `lt` with it.
    pub fn until(&self) -> Timestamp {
        start(self.last + 1.day())
    }

    /// Each day in the range, oldest first.
    pub fn days(&self) -> Vec<Date> {
        self.first
            .series(1.day())
            .take_while(|d| *d <= self.last)
            .collect()
    }

    /// The range of the same length just before this one.
    pub fn previous(&self) -> Self {
        let n = i64::try_from(self.days().len()).expect("a range is short");
        Self {
            first: self.first - n.days(),
            last: self.last - n.days(),
        }
    }

    /// Reads the range from a request.
    pub(crate) fn parse(request: &Request, first: &str, last: &str) -> laravel::Result<Self> {
        let day =
            |text: &str, name: &'static str| {
                let digits = text.len() == 10 && text.is_ascii();
                match text.parse::<Date>() {
                    Ok(d) if digits && (1970..=9000).contains(&d.year()) => Ok(d),
                    _ => Err(InvalidInput::new()
                        .with(name, crate::words::say(request, "server.notDate"))),
                }
            };
        let range = Self {
            first: day(first, "from")?,
            last: day(last, "to")?,
        };
        let wrong = |problem| Err(InvalidInput::new().with("to", problem).into());
        if range.last < range.first {
            return wrong(&crate::words::say(request, "server.lastBeforeFirst"));
        }
        if range
            .first
            .series(1.day())
            .nth(MAX_DAYS)
            .is_some_and(|d| d <= range.last)
        {
            return wrong(&crate::words::say(request, "server.tenYears"));
        }
        Ok(range)
    }
}
