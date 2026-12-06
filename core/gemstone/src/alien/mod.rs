pub mod client;
mod coalescing_provider;
pub mod provider;
pub mod target;

use std::sync::Arc;

pub use client::{AlienClient, new_alien_client};
pub use provider::{AlienProvider, AlienProviderWrapper, AlienRpcProvider};
pub use swapper::AlienError;
pub use target::{AlienHttpMethod, AlienResponse, AlienTarget};

pub(crate) fn coalescing_provider(provider: Arc<dyn AlienProvider>) -> Arc<dyn AlienProvider> {
    Arc::new(coalescing_provider::CoalescingAlienProvider::new(provider))
}
