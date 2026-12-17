use std::{error::Error, time::Duration};

use gem_client::{Client, ClientExt};
use primitives::{Currency, DateTime, DurationExt};
use serde::Deserialize;

use super::mapper::{FiatQuote, daily_quotes};

pub const API_URL: &str = "https://api.frankfurter.dev";

#[derive(Deserialize)]
pub(super) struct Observation {
    pub date: String,
    pub base: Currency,
    pub quote: Currency,
    pub rate: f64,
}

pub async fn get_fiat_rates(client: &impl Client, now: DateTime) -> Result<Vec<FiatQuote>, Box<dyn Error + Send + Sync>> {
    let (year, month, day) = (now - Duration::days(8)).date();
    let path = format!("/v2/rates?base=USD&quotes=EUR,IDR,JPY&providers=ecb&from={year:04}-{month:02}-{day:02}");
    let observations = client.get::<Vec<Observation>>(&path).await?;
    let quotes = daily_quotes(observations, now);
    if quotes.is_empty() {
        return Err("Frankfurter returned no usable ECB rates".into());
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::testkit::MockClient;

    #[tokio::test]
    async fn uses_the_last_published_rate_at_each_cutoff() {
        let client = MockClient::new().with_get(|path| {
            assert_eq!(path, "/v2/rates?base=USD&quotes=EUR,IDR,JPY&providers=ecb&from=2025-11-30");
            Ok(include_bytes!("../../../testdata/frankfurter.json").to_vec())
        });
        let now = DateTime::parse_rfc3339("2025-12-08T18:00:00Z").unwrap();
        let quotes = get_fiat_rates(&client, now).await.unwrap();
        let idr = quotes.iter().find(|quote| quote.symbol == Currency::IDR).unwrap();
        assert_eq!(idr.rate, 16693.0);
        assert_eq!(idr.previous.as_ref().unwrap().0, "2025-12-05");
        assert!((idr.benchmark_change().unwrap() - (16671.0 / 16693.0 - 1.0) * 100.0).abs() < 1e-10);
        assert_eq!(quotes.iter().find(|quote| quote.symbol == Currency::JPY).unwrap().benchmark_change(), None);
        assert_eq!(quotes.len(), 2);
    }

    #[tokio::test]
    async fn before_publication_uses_the_preceding_reference_day() {
        let client = MockClient::new().with_get(|_| Ok(include_bytes!("../../../testdata/frankfurter.json").to_vec()));
        let now = DateTime::parse_rfc3339("2025-12-06T09:00:00Z").unwrap();
        let quotes = get_fiat_rates(&client, now).await.unwrap();
        assert_eq!(quotes[0].date, "2025-12-05");
        assert_eq!(quotes[0].previous.as_ref().unwrap().0, "2025-12-04");
    }

    #[tokio::test]
    async fn does_not_repeat_fridays_move_on_sunday() {
        let client = MockClient::new().with_get(|_| Ok(include_bytes!("../../../testdata/frankfurter.json").to_vec()));
        let now = DateTime::parse_rfc3339("2025-12-07T12:00:00Z").unwrap();
        let quotes = get_fiat_rates(&client, now).await.unwrap();
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].rate, 16671.0);
        assert_eq!(quotes[0].benchmark_change(), Some(0.0));
        assert!(get_fiat_rates(&client, now + Duration::days(12)).await.is_err());
    }
}

#[cfg(all(test, feature = "price_integration_tests"))]
mod price_integration_tests {
    use super::*;
    use gem_reqwest::ReqwestClient;

    #[tokio::test]
    async fn frankfurter_fiat_history() {
        let quotes = get_fiat_rates(&ReqwestClient::new_test_client(API_URL.into()), DateTime::now()).await.unwrap();
        assert_eq!(quotes.len(), 3);
        assert!(quotes.iter().all(|quote| quote.benchmark_change().is_some()));
    }
}
