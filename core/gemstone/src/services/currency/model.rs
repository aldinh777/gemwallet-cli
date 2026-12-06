use primitives::Currency;

#[derive(Debug, Clone, PartialEq)]
pub struct GemCurrencyRow {
    pub currency: Currency,
    pub title: String,
    pub is_selected: bool,
}
