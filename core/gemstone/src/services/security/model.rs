#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GemLockPeriod {
    Immediate,
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    OneHour,
    SixHours,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GemAuthPromptOutcome {
    CancelledByUser,
    CancelledBySystem,
    Unavailable,
    LockedOut,
    Transient,
    Failed,
}
