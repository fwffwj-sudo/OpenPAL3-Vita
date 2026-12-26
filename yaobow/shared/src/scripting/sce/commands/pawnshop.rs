//! PAL3 UI 7. Adapted to this branch's inventory/serde APIs from OpenPAL3
//! 99ff2c94 (commands/hockshop.rs, hockshop_buy.rs and hockshop_sale.rs).
//! See docs/reverse/PAWNSHOP.md for retail offsets and differences.
use crate::openpal3::states::pawnshop::MAX_PRINCIPAL;
pub(super) use crate::openpal3::states::pawnshop::PawnshopState;
use crate::openpal3::{
    loaders::stats::StatsData,
    states::{inventory::InventoryState, persistent_state::PersistentState},
};
use common::store_ext::StoreExt2;
use fileformats::pal3::gdb::{ItemDefinition, read_items};

mod config;
#[cfg(test)]
mod tests;

use config::Level;
const PAYOUT_GLOBAL: i16 = -32719; // init.scs record 49, HockShop_Gut
pub(super) const SALE: u8 = 1;
pub(super) const BUY: u8 = 2;
const DIVIDEND: u8 = 4;
pub(super) const MANAGEMENT: u8 = 8;
pub(super) const INVEST: u8 = 16;

#[derive(Debug, Clone)]
pub(crate) struct PawnshopLevels {
    levels: [Level; 5],
    // StatsData is a HashMap. Keep the GDB order and ineligible rows for rand() % count.
    catalog: Vec<(u32, Option<usize>)>,
}

impl PawnshopLevels {
    pub fn load(vfs: &mini_fs::MiniFs) -> anyhow::Result<Self> {
        let text = vfs
            .read_to_end_from_gbk("/basedata/basedata/SubGame/HockShop/Data/HockShopLevel.hsl")
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let levels = config::parse(&text)?;
        let db = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let catalog = read_items(&db)?
            .iter()
            .map(|item| (item.id, stock_category(item)))
            .collect();
        Ok(Self { levels, catalog })
    }

    pub fn flags(&self, shop: &PawnshopState) -> u8 {
        if shop.valid() {
            self.levels[shop.grade()].flags
        } else {
            0
        }
    }

    pub fn investment_max(&self, state: &PersistentState) -> i32 {
        if self.flags(&state.pawnshop) & INVEST == 0 {
            return 0;
        }
        state
            .money()
            .max(0)
            .min(MAX_PRINCIPAL - state.pawnshop.principal)
    }

    pub fn invest(&self, state: &mut PersistentState, amount: i32) -> bool {
        self.invest_with(state, amount, &mut Draws(rand::random()), || {
            // Cube PAL3patch+0x16a80 returns a DWORD millisecond clock.
            // The port does not know the offset of the original process.
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u32
        })
    }

    fn invest_with(
        &self,
        state: &mut PersistentState,
        amount: i32,
        chance: &mut Draws,
        mut tick: impl FnMut() -> u32,
    ) -> bool {
        if !(1..=self.investment_max(state)).contains(&amount) {
            return false;
        }
        let grade = state.pawnshop.grade();
        state.add_money(-amount);
        state.pawnshop.principal += amount;
        let new_grade = state.pawnshop.grade();
        // 0x5210b3–0x5210ce. Re-entering or adding a small amount does not restock.
        if new_grade > grade {
            let level = &self.levels[new_grade];
            state.pawnshop.stock = std::array::from_fn(|policy| {
                // 0x5210d5 re-seeds rand() per list, separate from the category draws.
                self.stock(level, policy, state.inventory(), chance, &mut Draws(tick()))
            });
            state.pawnshop.displayed.clear();
        }
        true
    }

    // UI events A01B22–25 store 1,2,3,0. Re-selecting a choice restores the default.
    pub fn select(&self, shop: &mut PawnshopState, group: usize, choice: usize) -> bool {
        if self.flags(shop) & MANAGEMENT == 0 {
            return false;
        }
        if group == 0 {
            let Some(&policy) = [1, 2, 3, 0].get(choice) else {
                return false;
            };
            shop.policy = if shop.policy == policy { 0 } else { policy };
            shop.displayed.clear();
        } else {
            if choice >= 3 {
                return false;
            }
            let value = match group {
                1 => &mut shop.term,
                2 => &mut shop.interest,
                3 => &mut shop.forfeiture,
                _ => return false,
            };
            *value = if *value == choice { 1 } else { choice };
        }
        true
    }

    fn dividend(&self, shop: &PawnshopState) -> Option<i32> {
        if self.flags(shop) & DIVIDEND == 0 {
            return None;
        }
        let level = &self.levels[shop.grade()];
        // 0x521067 stores the product as f32 before FISTP. 0x51f130 keeps the
        // next three additions and multiplication on the x87 stack until _ftol.
        let base = (shop.principal as f32 * level.rate).round_ties_even() as f64;
        let weights = &level.weights[shop.policy];
        let bonus = f64::from(weights[0][shop.term])
            + f64::from(weights[1][shop.interest])
            + f64::from(weights[2][shop.forfeiture]);
        Some((base + base * bonus) as i32)
    }

    pub fn claim_payout(&self, state: &mut PersistentState) -> Option<i32> {
        if state.get_global(PAYOUT_GLOBAL).unwrap_or(0) <= 0 {
            return None;
        }
        let amount = self.dividend(&state.pawnshop).filter(|&v| v > 0)?;
        state.money().checked_add(amount)?;
        state.add_money(amount);
        state.set_global(PAYOUT_GLOBAL, 0);
        Some(amount)
    }

    fn stock(
        &self,
        level: &Level,
        policy: usize,
        bag: &InventoryState,
        chance: &mut Draws,
        rows: &mut Draws,
    ) -> Vec<Option<u32>> {
        if self.catalog.is_empty() || level.flags & BUY == 0 {
            return Vec::new();
        }
        let quotas = level.quotas(policy, || chance.next() & 1023);
        let mut stock = Vec::new();
        for (kind, quota) in quotas.into_iter().enumerate() {
            let mut admitted = 0;
            // 0x521220, 0x5213f9, 0x521666. Rejections spend one attempt.
            // The quota check follows insertion, even when the quota is zero.
            for _ in 0..self.catalog.len() {
                let (id, category) = self.catalog[rows.next() % self.catalog.len()];
                if category != Some(kind)
                    || stock.contains(&Some(id))
                    || (kind == 2 && bag.contains(id))
                {
                    continue;
                }
                stock.push(Some(id));
                admitted += 1;
                if admitted >= quota {
                    break;
                }
            }
        }
        stock
    }

    fn price(&self, shop: &PawnshopState, item: &ItemDefinition) -> Option<i32> {
        stock_category(item)?;
        // 0x46de84, 0x46ff1d. Do not round the f32 discount product before _ftol.
        Some((f64::from(item.price) * f64::from(self.levels[shop.grade()].discount)) as i32)
    }

    // A malformed save must never create a second offer for the same object.
    // Keep slot numbers stable for valid saves, including after a partial sell-out.
    fn valid_offer(&self, shop: &PawnshopState, data: &StatsData, id: u32) -> Option<(usize, i32)> {
        let stock = &shop.stock[shop.policy];
        let slot = stock.iter().position(|&row| row == Some(id))?;
        if id == 0 || stock[slot + 1..].contains(&Some(id)) {
            return None;
        }
        Some((slot, self.price(shop, data.item(id)?)?))
    }

    pub fn offers(&self, state: &mut PersistentState, data: &StatsData) -> Vec<(u32, i32)> {
        let shop = &mut state.pawnshop;
        shop.displayed.clear();
        if self.flags(shop) & BUY == 0 {
            return Vec::new();
        }
        let level = &self.levels[shop.grade()];
        let mut rng = Draws(rand::random());
        let count = level.min + rng.next() % (level.max - level.min);
        if shop.stock[shop.policy].len() > 50 {
            return vec![];
        }
        let mut stock: Vec<_> = shop.stock[shop.policy]
            .iter()
            .map(|row| row.filter(|&id| self.valid_offer(shop, data, id).is_some()))
            .collect();
        if stock.iter().flatten().count() <= count {
            shop.displayed.extend(stock.into_iter().flatten());
        } else {
            // The 15-bit generator has a finite period. Bound retries on malformed saves.
            for _ in 0..32768 {
                let index = rng.next() % stock.len();
                if let Some(id) = stock[index].take() {
                    shop.displayed.push(id);
                    if shop.displayed.len() == count {
                        break;
                    }
                }
            }
        }
        shop.displayed
            .iter()
            .filter_map(|&id| Some((id, self.price(shop, data.item(id)?)?)))
            .collect()
    }

    pub fn buy(&self, state: &mut PersistentState, data: &StatsData, ids: &[u32]) -> Option<i32> {
        let shop = &state.pawnshop;
        if self.flags(shop) & BUY == 0
            || ids.is_empty()
            || ids.len() > shop.displayed.len()
            || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
        {
            return None;
        }
        let mut total = 0i32;
        let mut entries = Vec::new();
        for &id in &shop.displayed {
            if !ids.contains(&id) {
                continue;
            }
            let (slot, price) = self.valid_offer(shop, data, id)?;
            if state.shop_quantity_limit(id, price, true) < 1 {
                return None;
            }
            total = total.checked_add(price)?;
            entries.push((id, slot));
        }
        if entries.len() != ids.len() || total > state.money() {
            return None;
        }
        // Commit in display order, independent of the order of clicks.
        let policy = shop.policy;
        for (id, slot) in entries {
            state.inventory_mut().add_stack(id, 1);
            state.pawnshop.stock[policy][slot] = None;
        }
        state.add_money(-total);
        state.pawnshop.displayed.clear();
        Some(total)
    }

    pub fn sale_price(&self, shop: &PawnshopState, item: &ItemDefinition) -> Option<i32> {
        if self.flags(shop) & SALE == 0 {
            return None;
        }
        super::shop::sale_price(item)
    }

    pub fn sell(
        &self,
        state: &mut PersistentState,
        data: &StatsData,
        lines: &[(u32, i32)],
    ) -> Option<i32> {
        if lines.is_empty() {
            return None;
        }
        let mut total = 0i32;
        for (index, &(id, count)) in lines.iter().enumerate() {
            let unit = self.sale_price(&state.pawnshop, data.item(id)?)?;
            if lines[..index].iter().any(|line| line.0 == id)
                || !(1..=state.shop_quantity_limit(id, unit, false)).contains(&count)
            {
                return None;
            }
            total = total.checked_add(unit.checked_mul(count)?)?;
        }
        state.money().checked_add(total)?;
        for &(id, count) in lines {
            for _ in 0..count {
                state.inventory_mut().remove_one(id);
            }
        }
        state.add_money(total);
        Some(total)
    }
}

fn stock_category(item: &ItemDefinition) -> Option<usize> {
    if item.id == 0 {
        return None;
    }
    match item.category {
        1 if item.price > 0 => Some(0),
        2 | 3 if item.price > 0 && !matches!(item.id, 6119..=6125 | 6408..=6413 | 6427) => Some(1),
        4 if item.price >= 0 && !matches!(item.id, 6001 | 6010 | 6021 | 6023 | 6025 | 6026) => {
            Some(2)
        }
        _ => None,
    }
}

// 0x521aa3 and 0x5541f8 use separate states with the same recurrence.
struct Draws(u32);

impl Draws {
    fn next(&mut self) -> usize {
        self.0 = self.0.wrapping_mul(214013).wrapping_add(2531011);
        ((self.0 >> 16) & 0x7fff) as usize
    }
}
