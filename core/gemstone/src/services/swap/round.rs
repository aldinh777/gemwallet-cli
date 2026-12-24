use std::time::{Duration, Instant};

use futures::{StreamExt, stream::FuturesUnordered};
use num_bigint::BigUint;
use primitives::{Asset, Wallet};
use swapper::{SwapperError, SwapperProvider};

use super::session::GemSwapQuoteInput;
use super::{GemSwapProviderAnswer, GemSwapRequest, GemSwapService, GemSwapSession};
use crate::config::swap_config::get_swap_config;

const QUOTE_DEBOUNCE: Duration = Duration::from_millis(300);
const QUOTE_REFRESH: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum GemSwapQuoteEvent {
    Providers(Result<Vec<SwapperProvider>, SwapperError>),
    Answer(GemSwapRequest, Box<GemSwapProviderAnswer>),
}

#[derive(Debug, Default)]
pub struct GemSwapQuoteRound {
    pub session: GemSwapSession,
    pub quoted_at: Option<Instant>,
    first_quote_at: Option<Instant>,
    refresh_at: Option<Instant>,
}

impl GemSwapQuoteRound {
    pub fn change_input(&mut self, session: GemSwapSession, available: &BigUint, now: Instant) -> Result<(), &'static str> {
        if session.input.as_ref().is_some_and(|input| input.request.value > *available) {
            *self = Self::default();
            return Err("Amount exceeds the available balance of the pay account");
        }
        *self = Self {
            refresh_at: session.input.as_ref().map(|_| now + QUOTE_DEBOUNCE),
            session: GemSwapSession {
                selected_provider: self.session.selected_provider,
                quotes: None,
                selected_quote: None,
                answers: None,
                ..session
            },
            ..Self::default()
        };
        Ok(())
    }

    pub fn start(&mut self, now: Instant) -> Option<GemSwapQuoteInput> {
        let input = self.session.input.clone()?;
        self.quoted_at = Some(now);
        self.first_quote_at = None;
        self.refresh_at = Some(now + QUOTE_REFRESH);
        self.session = GemSwapSession {
            quotes: None,
            selected_quote: None,
            ..self.session.on_refresh_resumed().on_quote_start(input.request.clone())
        };
        Some(input)
    }

    pub fn on_event(&mut self, event: GemSwapQuoteEvent, now: Instant) {
        let Some(input) = &self.session.input else { return };
        self.session = match event {
            GemSwapQuoteEvent::Providers(Ok(providers)) => self.session.on_quotes_requested(input.request.clone(), providers),
            GemSwapQuoteEvent::Providers(Err(error)) => self.session.on_quotes_failed(input.request.clone(), error),
            GemSwapQuoteEvent::Answer(request, answer) => {
                if answer.quote().is_some() && self.first_quote_at.is_none() && self.session.answers.as_ref().is_some_and(|answers| answers.request == request && !answers.first_quote_wait_ended) {
                    self.first_quote_at = Some(now);
                }
                self.session.on_provider_answer(request, *answer)
            }
        };
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some((first, input)) = self.first_quote_at.zip(self.session.input.as_ref()) {
            let wait = get_swap_config().quote_round.timing(input.request.pay_asset_id.chain, input.request.receive_asset_id.chain).first_quote_wait_ms;
            if now.saturating_duration_since(first) >= Duration::from_millis(wait) {
                self.session = self.session.on_first_quote_wait_ended(input.request.clone());
                self.first_quote_at = None;
            }
        }
    }

    pub fn refresh_due(&self, now: Instant) -> bool {
        self.refresh_at.is_some_and(|time| now >= time) && self.session.refreshes_quotes(true)
    }
}

impl GemSwapService {
    pub async fn request_quotes(&self, wallet: &Wallet, assets: &(Asset, Asset), input: GemSwapQuoteInput, recipient: Option<&str>, mut send: impl FnMut(GemSwapQuoteEvent) -> bool) {
        let result = match self.quote_providers_to(wallet, &assets.0, &assets.1, &input, recipient) {
            Ok(result) => result,
            Err(error) => {
                send(GemSwapQuoteEvent::Providers(Err(error)));
                return;
            }
        };
        if !send(GemSwapQuoteEvent::Providers(Ok(result.providers.clone()))) {
            return;
        }
        let request = &result.request;
        let mut quotes = result
            .providers
            .into_iter()
            .map(|provider| async move {
                if recipient.is_some() {
                    self.quote_for_other_wallet(request, provider).await
                } else {
                    self.quote(request, provider).await
                }
            })
            .collect::<FuturesUnordered<_>>();
        while let Some(answer) = quotes.next().await {
            if !send(GemSwapQuoteEvent::Answer(input.request.clone(), Box::new(answer))) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;
    use primitives::Chain;
    use swapper::testkit::MockSwapper;
    use swapper::{Quote, SwapperChainAsset};

    use super::*;

    #[test]
    fn test_quote_round_rejects_a_provider_replacing_the_other_wallet_destination() {
        let provider = SwapperProvider::NearIntents;
        let swapper = MockSwapper::new(provider, |request| {
            let mut quote = Quote::mock_with_request(request);
            quote.request.destination_address = "other".into();
            Ok(quote)
        })
        .with_other_wallet()
        .with_supported_assets(vec![SwapperChainAsset::All(Chain::Ethereum), SwapperChainAsset::All(Chain::Solana)]);
        let service = GemSwapService::mock_with_swappers(vec![Box::new(swapper)]);
        let wallet = Wallet::mock_with_chains(&[Chain::Ethereum]);
        let assets = (Asset::from_chain(Chain::Ethereum), Asset::from_chain(Chain::Solana));
        let mut round = GemSwapQuoteRound {
            session: GemSwapSession::mock_ready(),
            ..Default::default()
        };
        let now = Instant::now();
        let input = round.start(now).unwrap();
        block_on(service.request_quotes(&wallet, &assets, input, Some("11111111111111111111111111111111"), |event| {
            round.on_event(event, now);
            true
        }));
        assert_eq!(round.session.quote(), None);
        assert_eq!(round.session.answers.unwrap().answers, vec![GemSwapProviderAnswer::Failed { provider, error: SwapperError::InvalidRoute }]);
    }

    #[test]
    fn test_changing_swap_input_discards_old_quotes_and_debounces_the_next_round() {
        let now = Instant::now();
        let mut round = GemSwapQuoteRound {
            session: GemSwapSession::mock_ready(),
            ..Default::default()
        };
        let available = BigUint::from(100u32);
        round.change_input(round.session.clone(), &available, now).unwrap();
        assert_eq!(round.session.quote(), None);
        assert!(!round.refresh_due(now));
        assert!(round.refresh_due(now + QUOTE_DEBOUNCE));
        let start = now + QUOTE_DEBOUNCE;
        assert_eq!(round.start(start).unwrap().request, GemSwapRequest::mock());
        assert_eq!(round.quoted_at, Some(start));
        assert!(!round.refresh_due(start));
        assert!(round.change_input(round.session.clone(), &BigUint::ZERO, start).is_err());
        assert_eq!(round.session, GemSwapSession::default());
        assert_eq!(round.quoted_at, None);
        assert!(!round.refresh_due(start + QUOTE_REFRESH));
    }
}
