/// Every way a simulation call can fail. The discriminants are the status codes
/// returned across the WASM boundary, where 0 means success. The Elixir and
/// TypeScript wrappers mirror them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum SimError {
    NotInitialised = 1,
    BadConfig = 2,
    BadMap = 3,
    BadState = 4,
    BadPlanEncoding = 5,
    BadPlayerCount = 6,
    PlanTooLong = 7,
    PlanBadMove = 8,
    PlanBadFlags = 9,
    // 10 was a turn that was too fast.
    BadPlayerIndex = 11,
    PlanBadZone = 12,
    PlanNoTimeForZone = 13,
    PlanBadThrow = 14,
    BadBotStyle = 15,
    BadTrace = 16,
    PlanActsAfterZone = 17,
}

impl SimError {
    pub fn code(self) -> u32 {
        self as u32
    }
}
