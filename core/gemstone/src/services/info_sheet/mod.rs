pub mod model;
pub mod rules;

pub use model::{GemInfoAction, GemInfoAmount, GemInfoDescription, GemInfoImage, GemInfoSheet, GemInfoTitle};

use crate::models::list::GemInfoTopic;
use crate::services::confirm::error::GemConfirmErrorInfo;

impl GemInfoTopic {
    pub fn sheet(&self) -> GemInfoSheet {
        rules::sheet(self)
    }
}

impl GemInfoSheet {
    pub fn button(&self, handles_actions: bool) -> Option<GemInfoAction> {
        self.action.clone().filter(|action| matches!(action, GemInfoAction::LearnMore { .. }) || handles_actions)
    }
}

impl GemConfirmErrorInfo {
    pub fn sheet(&self) -> GemInfoSheet {
        rules::confirm_error_sheet(self)
    }
}
