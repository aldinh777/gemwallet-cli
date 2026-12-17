use std::collections::{HashMap, VecDeque, hash_map::Entry};

use serde::{Deserialize, Serialize};
use serde_serializers::{deserialize_f64_from_str, deserialize_option_f64_from_str};

use super::super::token::SpotToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotMarket {
    pub tokens: Vec<i32>,
    pub name: String,
    pub index: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotMeta {
    pub tokens: Vec<SpotToken>,
    pub universe: Vec<SpotMarket>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotAssetContext {
    pub coin: String,
    #[serde(deserialize_with = "deserialize_f64_from_str")]
    pub mark_px: f64,
    #[serde(default, deserialize_with = "deserialize_option_f64_from_str")]
    pub mid_px: Option<f64>,
    #[serde(deserialize_with = "deserialize_f64_from_str")]
    pub prev_day_px: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotMetaAndAssetContexts(pub SpotMeta, pub Vec<SpotAssetContext>);

#[derive(Clone, Debug)]
pub struct SpotPriceLeg {
    pub market: String,
    pub inverted: bool,
}

#[derive(Debug)]
pub struct SpotQuote {
    pub current: f64,
    pub previous: Option<f64>,
    pub path: Vec<SpotPriceLeg>,
}

impl SpotMetaAndAssetContexts {
    pub fn usdc_prices(&self) -> HashMap<i32, (f64, Option<f64>)> {
        self.usdc_quotes().into_iter().map(|(index, quote)| (index, (quote.current, quote.previous))).collect()
    }

    pub fn usdc_quotes(&self) -> HashMap<i32, SpotQuote> {
        let contexts: HashMap<_, _> = self.1.iter().map(|context| (context.coin.as_str(), context)).collect();
        let mut markets = HashMap::<_, Vec<_>>::new();
        for market in &self.0.universe {
            let [base, quote] = market.tokens.as_slice() else { continue };
            let Some(context) = contexts.get(market.name.as_str()) else { continue };
            let current = context.mid_px.filter(|price| price.is_finite() && *price > 0.0).unwrap_or(context.mark_px);
            if !current.is_finite() || current <= 0.0 {
                continue;
            }
            let previous = (context.prev_day_px.is_finite() && context.prev_day_px > 0.0).then_some(context.prev_day_px);
            markets.entry(*quote).or_default().push((*base, current, previous, &market.name, false));
            markets.entry(*base).or_default().push((*quote, current.recip(), previous.map(f64::recip), &market.name, true));
        }

        let mut prices = HashMap::from([(
            0,
            SpotQuote {
                current: 1.0,
                previous: Some(1.0),
                path: Vec::new(),
            },
        )]);
        let mut pending = VecDeque::from([0]);
        while let Some(token) = pending.pop_front() {
            let SpotQuote { current, previous, path } = &prices[&token];
            let (current, previous, path) = (*current, *previous, path.clone());
            for &(other, exchange_rate, previous_rate, name, inverted) in markets.get(&token).into_iter().flatten() {
                let price = current * exchange_rate;
                if let Entry::Vacant(entry) = prices.entry(other)
                    && price.is_finite()
                    && price > 0.0
                {
                    let previous_price = previous.zip(previous_rate).map(|(price, rate)| price * rate).filter(|price| price.is_finite() && *price > 0.0);
                    let mut legs = path.clone();
                    legs.push(SpotPriceLeg { market: name.clone(), inverted });
                    entry.insert(SpotQuote {
                        current: price,
                        previous: previous_price,
                        path: legs,
                    });
                    pending.push_back(other);
                }
            }
        }
        prices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_usdc_prices_match_market_names_and_convert_quote_tokens() {
        let markets = SpotMetaAndAssetContexts(
            SpotMeta {
                tokens: vec![],
                universe: vec![
                    SpotMarket {
                        tokens: vec![197, 150],
                        name: "@234".into(),
                        index: 234,
                    },
                    SpotMarket {
                        tokens: vec![150, 0],
                        name: "@107".into(),
                        index: 107,
                    },
                    SpotMarket {
                        tokens: vec![197, 0],
                        name: "@142".into(),
                        index: 142,
                    },
                    SpotMarket {
                        tokens: vec![360, 150],
                        name: "@232".into(),
                        index: 232,
                    },
                ],
            },
            vec![
                SpotAssetContext {
                    coin: "@142".into(),
                    mark_px: 50_000.0,
                    mid_px: Some(49_000.0),
                    prev_day_px: 48_000.0,
                },
                SpotAssetContext {
                    coin: "@107".into(),
                    mark_px: 50.0,
                    mid_px: None,
                    prev_day_px: 40.0,
                },
                SpotAssetContext {
                    coin: "@232".into(),
                    mark_px: 0.5,
                    mid_px: None,
                    prev_day_px: 0.5,
                },
                SpotAssetContext {
                    coin: "@234".into(),
                    mark_px: 900.0,
                    mid_px: None,
                    prev_day_px: 900.0,
                },
            ],
        );

        let prices = markets.usdc_prices();
        assert_eq!(prices[&0], (1.0, Some(1.0)));
        assert_eq!(prices[&150], (50.0, Some(40.0)));
        assert_eq!(prices[&197], (49_000.0, Some(48_000.0)));
        assert_eq!(prices[&360], (25.0, Some(20.0)));
        assert!(!prices.contains_key(&42));
        let quotes = markets.usdc_quotes();
        assert_eq!(quotes[&197].path[0].market, "@142");
        assert_eq!(quotes[&360].path.iter().map(|leg| leg.market.as_str()).collect::<Vec<_>>(), ["@107", "@232"]);
    }
}
