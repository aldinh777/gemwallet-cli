use std::collections::{BTreeSet, HashMap};

use futures::{StreamExt, stream};
use gem_client::{Client, ClientExt};
use gem_hypercore::{models::spot::SpotPriceLeg, rpc::client::HyperCoreClient};
use gem_reqwest::{ReqwestClient, reqwest_client};
use primitives::{Chain, DateTime};
use serde::Deserialize;

use super::{WalletNetwork, XBT_LIVE_API_URL, XbtLiveSeriesResponse};

#[derive(Debug, Default)]
pub struct ReferenceMarkets {
    pub defi: HashMap<i64, f64>,
    pub xbt: Option<XbtReference>,
}

#[derive(Debug)]
pub struct XbtReference {
    pub price: f64,
    pub daily_open: bool,
}

#[derive(Deserialize)]
struct DailyReference {
    date: String,
    open_usd: f64,
}

async fn xbt_reference(client: &impl Client, cutoff: i64) -> Option<XbtReference> {
    // The year series also covers shorter ranges. XBT Live rejects 7d/30d/90d.
    if let Ok(series) = client.get::<XbtLiveSeriesResponse>("/api/series?m=price&p=1y").await {
        let target = cutoff as f64 * 1000.0;
        let distance = |point: &[f64; 2]| (point[0] - target).abs();
        if let Some(point) = series.points.iter().filter(|p| p[1].is_finite() && p[1] > 0.0).min_by(|a, b| distance(a).total_cmp(&distance(b)))
            && distance(point) <= 7_200_000.0
        {
            return Some(XbtReference { price: point[1], daily_open: false });
        }
    }
    // Some dates are missing from the intraday feed but have a finalized daily record.
    let (year, month, day) = DateTime::checked_from_timestamp(cutoff)?.date();
    let date = format!("{year:04}-{month:02}-{day:02}");
    let record = client.get::<DailyReference>(&format!("/api/v1/reference/day?date={date}")).await.ok()?;
    (record.date == date && record.open_usd.is_finite() && record.open_usd > 0.0).then_some(XbtReference { price: record.open_usd, daily_open: true })
}

async fn market_open<C: Client>(client: &HyperCoreClient<C>, market: &str, cutoff: i64) -> Option<f64> {
    // Hyperliquid retains 5,000 candles per interval. A 4h candle covers the full year.
    let (interval, seconds) = if DateTime::now().timestamp() - cutoff < 4900 * 3600 { ("1h", 3600) } else { ("4h", 14400) };
    let start = cutoff.div_euclid(seconds) * seconds;
    let candles = client.get_candlesticks(market, interval, start * 1000, (start + seconds) * 1000 - 1).await.ok()?;
    let candle = candles.iter().find(|c| c.s == market && c.i == interval && c.t.timestamp() == start)?;
    candle.o.parse::<f64>().ok().filter(|value| value.is_finite() && *value > 0.0)
}

async fn defi_prices<C: Client>(client: &HyperCoreClient<C>, paths: HashMap<i64, Vec<SpotPriceLeg>>, cutoff: i64) -> HashMap<i64, f64> {
    let markets = paths.values().flatten().map(|leg| leg.market.clone()).collect::<BTreeSet<_>>();
    let mut requests = stream::iter(markets)
        .map(|market| async move {
            {
                let price = market_open(client, &market, cutoff).await;
                (market, price)
            }
        })
        .buffer_unordered(4);
    let mut prices = HashMap::new();
    while let Some((market, price)) = requests.next().await {
        if let Some(price) = price {
            prices.insert(market, price);
        }
    }
    paths
        .iter()
        .filter_map(|(&index, path)| {
            let value = path.iter().try_fold(1.0, |value, leg| {
                let price = prices.get(leg.market.as_str())?;
                Some(if leg.inverted { value / price } else { value * price })
            })?;
            (value.is_finite() && value > 0.0).then_some((index, value))
        })
        .collect()
}

impl WalletNetwork {
    pub async fn reference_markets(&self, paths: HashMap<i64, Vec<SpotPriceLeg>>, include_xbt: bool, cutoff: i64) -> ReferenceMarkets {
        let xbt = async {
            if !include_xbt {
                return None;
            }
            xbt_reference(&ReqwestClient::new(XBT_LIVE_API_URL.into(), reqwest_client()), cutoff).await
        };
        let defi = async {
            if paths.is_empty() {
                return HashMap::new();
            }
            let client = HyperCoreClient::new(ReqwestClient::new(self.active_url(Chain::HyperCore), reqwest_client()));
            defi_prices(&client, paths, cutoff).await
        };
        let (defi, xbt) = tokio::join!(defi, xbt);
        ReferenceMarkets { defi, xbt }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gem_client::testkit::MockClient;

    #[tokio::test]
    async fn xbt_uses_only_nearby_prices_or_same_day_open() {
        let client = MockClient::new().with_get(|path| {
            let data = match path {
                "/api/series?m=price&p=1y" => r#"{"points":[[1797379200000,170],[1797393600000,180]]}"#,
                "/api/v1/reference/day?date=2026-12-10" => r#"{"date":"2026-12-10","open_usd":142.72}"#,
                "/api/v1/reference/day?date=2026-01-01" => r#"{"date":"2026-09-01","open_usd":90}"#,
                _ => panic!("unexpected path {path}"),
            };
            Ok(data.as_bytes().to_vec())
        });
        let reference = xbt_reference(&client, 1797379300).await.unwrap();
        assert!(!reference.daily_open);
        assert_eq!(reference.price, 170.0);
        let reference = xbt_reference(&client, DateTime::from_date(2026, 12, 10).unwrap().timestamp()).await.unwrap();
        assert!(reference.daily_open);
        assert_eq!(reference.price, 142.72);
        assert!(xbt_reference(&client, DateTime::from_date(2026, 1, 1).unwrap().timestamp()).await.is_none());
    }

    #[tokio::test]
    async fn spot_history_converts_via_quote_market_and_checks_candle_identity() {
        let client = HyperCoreClient::new(MockClient::new().with_post(|_, body| {
            let request: serde_json::Value = serde_json::from_slice(body).unwrap();
            let req = &request["req"];
            let market = req["coin"].as_str().unwrap();
            let price = if market == "@107" { "50" } else { "2" };
            let symbol = if market == "@bad" { "@other" } else { market };
            Ok(serde_json::to_vec(&serde_json::json!([{"s":symbol,"i":req["interval"],"t":req["startTime"],"o":price,"c":"4","h":"5","l":"2","v":"10"}])).unwrap())
        }));
        let leg = |market: &str, inverted| SpotPriceLeg { market: market.into(), inverted };
        let paths = HashMap::from([(150, vec![leg("@107", false)]), (360, vec![leg("@107", false), leg("@232", true)]), (888, vec![leg("@bad", false)])]);
        let prices = defi_prices(&client, paths, DateTime::now().timestamp() - 86400 * 7).await;
        assert_eq!(prices, HashMap::from([(150, 50.0), (360, 25.0)]));
    }

    #[tokio::test]
    #[ignore = "requires public Hyperliquid market data"]
    async fn live_hypercore_reference() {
        let client = HyperCoreClient::new(ReqwestClient::new("https://api.hyperliquid.xyz".into(), reqwest_client()));
        let markets = client.get_spot_meta_and_asset_contexts().await.unwrap();
        let quotes = markets.usdc_quotes();
        let paths: HashMap<_, _> = [150, 197].into_iter().map(|i| (i64::from(i), quotes[&i].path.clone())).collect();
        for index in [150, 197] {
            assert!(quotes[&index].current > 0.0 && quotes[&index].previous.is_some());
        }
        let now = DateTime::now();
        let ytd_days = (now.timestamp() - DateTime::from_date(now.date().0, 1, 1).unwrap().timestamp()) / 86400;
        for days in [7, 30, 90, ytd_days, 365] {
            let prices = defi_prices(&client, paths.clone(), DateTime::now().timestamp() - 86400 * days).await;
            assert!(prices.contains_key(&150) && prices.contains_key(&197), "missing HYPE or UBTC for {days}d");
        }
    }

    #[tokio::test]
    #[ignore = "requires XBT Live public price data"]
    async fn live_xbt_reference() {
        let client = ReqwestClient::new(XBT_LIVE_API_URL.into(), reqwest_client());
        let quote = super::super::fetch_xbt_usd_price(&client).await.unwrap();
        assert!(quote.price > 0.0 && quote.price_change_percentage_24h.is_finite());
        for days in [7, 30, 90] {
            assert!(xbt_reference(&client, DateTime::now().timestamp() - 86400 * days).await.is_some(), "no XBT price for {days}d");
        }
    }
}
