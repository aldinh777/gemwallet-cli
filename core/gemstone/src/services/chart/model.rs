use super::rules;
use crate::formatted_number::GemFormattedNumber;
use primitives::{ChartDateValue, Currency, DateTime};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GemChartValueType {
    Price,
    PriceChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GemChartStyle {
    Line,
    Candles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GemChartDateStyle {
    Relative,
    DayTime,
    Day,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemChartHeader {
    pub value: GemFormattedNumber,
    pub secondary_value: Option<GemFormattedNumber>,
    pub change: Option<GemFormattedNumber>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemChartData {
    pub value_type: GemChartValueType,
    pub base: f64,
    pub shows_secondary_value: bool,
    pub currency: Currency,
    pub values: Vec<ChartDateValue>,
    pub header: Option<GemChartHeader>,
    pub bounds: GemChartBounds,
    pub date_style: GemChartDateStyle,
    pub start: DateTime,
    pub end: DateTime,
    pub is_zoomed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemChartSelection {
    pub header: GemChartHeader,
    pub date: DateTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GemChartBounds {
    pub lower_index: usize,
    pub upper_index: usize,
    pub y_min: f64,
    pub y_max: f64,
    pub low: GemFormattedNumber,
    pub high: GemFormattedNumber,
}

impl GemChartData {
    pub fn selection(&self, index: usize) -> Option<GemChartSelection> {
        let point = self.values.get(index).filter(|point| (self.start..=self.end).contains(&point.date))?;
        Some(GemChartSelection {
            header: rules::header(self, point.value, None),
            date: point.date,
        })
    }

    pub fn index_at(&self, fraction: f64) -> Option<usize> {
        rules::nearest_index(self.values.iter().map(|point| point.date), self.start..=self.end, fraction)
    }
}
