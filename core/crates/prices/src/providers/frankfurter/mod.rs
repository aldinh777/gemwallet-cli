mod client;
mod mapper;

pub use client::{API_URL, get_fiat_rates};
pub use mapper::FiatQuote;
