use std::time::Duration;

use primitives::{Currency, DateTime, DurationExt};

use super::client::Observation;

const ECB_PUBLICATION_UTC: Duration = Duration::from_hours(15);

#[derive(Debug, Clone)]
pub struct FiatQuote {
    pub symbol: Currency,
    pub rate: f64,
    pub date: String,
    pub previous: Option<(String, f64)>,
}

impl FiatQuote {
    pub fn benchmark_change(&self) -> Option<f64> {
        let previous = self.previous.as_ref()?.1;
        let change = (previous / self.rate - 1.0) * 100.0;
        (change.is_finite() && change > -100.0).then_some(change)
    }
}

pub(super) fn daily_quotes(observations: Vec<Observation>, now: DateTime) -> Vec<FiatQuote> {
    let today = now.truncated(Duration::days(1));
    let yesterday = today - Duration::days(1);
    let mut rates = observations
        .into_iter()
        .filter_map(|row| {
            let date = DateTime::parse_rfc3339(&format!("{}T00:00:00Z", row.date))?;
            (row.base == Currency::USD && row.rate.is_finite() && row.rate > 0.0 && date <= today && date >= today - Duration::days(8)).then_some((date, row))
        })
        .collect::<Vec<_>>();
    rates.sort_by_key(|(date, _)| *date);
    [Currency::EUR, Currency::IDR, Currency::JPY]
        .into_iter()
        .filter_map(|symbol| {
            let matching = || rates.iter().rev().filter(|(_, row)| row.quote == symbol);
            let (date, latest) = matching().next()?;
            if *date < today - Duration::days(5) {
                return None;
            }
            let cutoff = if *date == today || now >= today + ECB_PUBLICATION_UTC { yesterday } else { yesterday - Duration::days(1) };
            let previous = matching().find(|(date, _)| *date <= cutoff).map(|(_, row)| (row.date.clone(), row.rate));
            Some(FiatQuote {
                symbol,
                rate: latest.rate,
                date: latest.date.clone(),
                previous,
            })
        })
        .collect()
}
