use super::deal::{DealCart, DealConfig};
use crate::openpal3::{
    loaders::stats::StatsData,
    states::{inventory::STACK_LIMIT, persistent_state::PersistentState},
};
use fileformats::pal3::gdb::ItemDefinition;

// PAL3 0x472aa0 -> 0x40d5d8. A price is not sufficient evidence of eligibility.
// In particular, removing an equipped pearl through the shop bypasses SCE cleanup.
pub(crate) fn resale(item: &ItemDefinition) -> Option<i32> {
    sale_group(item)?;
    (item.price >= 0).then_some(item.price / 2)
}

pub(super) fn sale_group(item: &ItemDefinition) -> Option<usize> {
    match item.category {
        1 => Some(1),
        3 if !matches!(item.id, 6408..=6413 | 6427) => Some(2),
        2 if !matches!(item.id, 6119..=6125 | 6427) => Some(3),
        5 | 12 => Some(4),
        4 => Some(5),
        7..=11 if !matches!(item.id, 8146 | 8147 | 8149..=8152) => Some(6),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Supplies,
    Gear,
    Sell,
}

impl Mode {
    fn allowed(self, config: &DealConfig) -> bool {
        match self {
            Self::Supplies => matches!(config.st, 0 | 1 | 3),
            Self::Gear => matches!(config.st, 1..=3),
            Self::Sell => true,
        }
    }

    pub fn rows(self, config: &DealConfig, data: &StatsData, state: &PersistentState) -> Vec<u32> {
        if self == Self::Sell {
            return state
                .inventory()
                .stacks()
                .iter()
                .filter(|s| s.count > 0 && data.item(s.id).and_then(resale).is_some())
                .map(|s| s.id)
                .collect();
        }
        if !self.allowed(config) {
            return vec![];
        }
        let ids = if self == Self::Gear {
            &config.equip
        } else {
            &config.prop
        };
        let mut rows = Vec::with_capacity(ids.len());
        for &id in ids {
            if id > 0
                && data.item(id as u32).is_some_and(|item| item.price >= 0)
                && !rows.contains(&(id as u32))
            {
                rows.push(id as u32);
            }
        }
        rows
    }

    pub fn price(self, item: &ItemDefinition) -> Option<i32> {
        if self == Self::Sell {
            resale(item)
        } else {
            (item.price >= 0).then_some(item.price)
        }
    }

    // The chooser limits stock. Affordability is checked on the complete order,
    // so an unaffordable quantity never silently becomes a smaller purchase.
    pub fn limit(self, state: &PersistentState, id: u32) -> i32 {
        let owned = state.inventory().quantity(id);
        if owned < 0 {
            return 0;
        }
        if self == Self::Sell {
            owned.min(STACK_LIMIT)
        } else {
            (STACK_LIMIT - owned).max(0)
        }
    }

    pub fn settle(
        self,
        cart: &DealCart,
        config: &DealConfig,
        data: &StatsData,
        state: &mut PersistentState,
        discount: i32,
    ) -> Option<i32> {
        if !self.allowed(config) || cart.lines().is_empty() {
            return None;
        }
        if self == Self::Gear {
            return cart.settle(config, state, data, discount);
        }
        if discount != -1 {
            return None;
        }
        let buying = self == Self::Supplies;
        let mut next = state.clone();
        let mut total = 0i32;
        let mut remaining = cart.lines().len();
        // New stacks follow the script list even when the player clicked in reverse.
        for id in self.rows(config, data, state) {
            let count = cart.quantity(id);
            if count == 0 {
                continue;
            }
            let unit = self.price(data.item(id)?)?;
            // Only a validated catalog row can grant a zero-price purchase.
            // Direct trades still reject caller-supplied free items.
            if buying && unit == 0 {
                let owned = next.inventory().quantity(id);
                if owned < 0 || count <= 0 || count > STACK_LIMIT - owned {
                    return None;
                }
                next.inventory_mut().add_stack(id, count);
            } else if !next.trade_shop_item(id, unit, count, buying) {
                return None;
            }
            total = total.checked_add(unit.checked_mul(count)?)?;
            remaining = remaining.checked_sub(1)?;
        }
        if remaining != 0 {
            return None;
        }
        *state = next;
        Some(total)
    }
}
