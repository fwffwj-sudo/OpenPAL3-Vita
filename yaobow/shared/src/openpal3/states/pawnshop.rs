//! PAL3 new pawnshop account. Only the current display selection is transient.
use serde::{Deserialize, Serialize};

pub(crate) const MAX_PRINCIPAL: i32 = 500_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PawnshopState {
    pub principal: i32,
    pub policy: usize,
    pub term: usize,
    pub interest: usize,
    pub forfeiture: usize,
    // Keep sold slots empty so the next display draw still uses the original indices.
    pub(crate) stock: [Vec<Option<u32>>; 4],
    #[serde(skip)]
    pub(crate) displayed: Vec<u32>,
}

impl Default for PawnshopState {
    fn default() -> Self {
        Self {
            principal: 0,
            policy: 0,
            term: 1,
            interest: 1,
            forfeiture: 1,
            stock: Default::default(),
            displayed: Vec::new(),
        }
    }
}

impl PawnshopState {
    pub fn grade(&self) -> usize {
        // 0x524b61–0x524c13 compares the invested fraction at .25, .50, .75, 1.
        (self.principal.clamp(0, MAX_PRINCIPAL) / (MAX_PRINCIPAL / 4)) as usize
    }

    pub fn valid(&self) -> bool {
        (0..=MAX_PRINCIPAL).contains(&self.principal)
            && self.policy < 4
            && self.term < 3
            && self.interest < 3
            && self.forfeiture < 3
    }
}
