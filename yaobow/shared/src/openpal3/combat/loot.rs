use fileformats::pal3::gdb::ItemDefinition;

use super::CombatRng;
use crate::openpal3::{loaders::stats::StatsData, states::inventory::{InventoryState, PearlUses}};

/// 0x4f2138 reads the same signed wallet three times. With a nonnegative
/// balance, 2 * (money / 200) - money / 100 is either 0 or -1. Even for
/// negative balances the remainder cannot make the final debit positive.
pub(super) fn enemy_money_attempt(money: i32, rng: &mut CombatRng) {
    let span = money / 200 - money / 100;
    if span > 0 {
        rng.next_u15();
    }
}

/// Native 0x40d010, filter 14 counts matching stacks regardless of quantity.
fn recovery_candidate(item: &ItemDefinition) -> bool {
    item.category == 1
        && (item.conditions[24] == 2
            || item.modes[..3].contains(&2)
            || item.amounts[..3].iter().any(|&amount| amount > 0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackLoss {
    pub index: usize,
    pub id: u32,
    pub count: i32,
}

struct BagEntry {
    id: u32,
    count: i32,
    candidate: bool,
}

/// Mirror the main bag in its original order so two hits in a single
/// animation update see each other's removals before the host gets reports.
#[derive(Default)]
pub(super) struct BattleBag {
    stacks: Vec<BagEntry>,
    pearls: PearlUses,
}

impl BattleBag {
    pub(super) fn load(&mut self, bag: &InventoryState, data: &StatsData) {
        self.pearls = bag.pearl_uses.clone();
        self.stacks.clear();
        self.stacks.extend(bag.stacks().iter().map(|stack| BagEntry {
            id: stack.id,
            count: stack.count,
            candidate: data.item(stack.id).is_some_and(recovery_candidate),
        }));
    }

    /// 0x4f5b70 compares absolute damage against the reference. The first
    /// matching stack wins ties. No item is reserved during selection.
    pub(super) fn attack_item(
        &self, data: &StatsData, area: bool, reference: i32, source_max_hp: i32,
    ) -> Option<u32> {
        self.stacks.iter().filter_map(|stack| {
            if stack.count <= 0 || self.pearls.remaining(stack.id) == Some(0) {
                return None;
            }
            let item = data.item(stack.id)?;
            if item.category != 2 || item.amounts[0] >= 0 || item.modes[0] > 1
                || !matches!((area, item.use_scope), (false, 1 | 3) | (true, 2 | 4))
            {
                return None;
            }
            let amount = i32::from(item.amounts[0]);
            let estimate = if item.modes[0] == 1 {
                source_max_hp.wrapping_mul(amount) / 100
            } else {
                amount
            };
            Some((item.id, estimate.abs().abs_diff(reference)))
        }).min_by_key(|&(_, distance)| distance).map(|(id, _)| id)
    }

    /// 0x514fe0 spends one at dispatch, even if the later effect misses.
    pub(super) fn spend_attack_item(&mut self, id: u32) -> bool {
        if self.pearls.remaining(id).is_some() {
            return self.pearls.spend(id);
        }
        self.consume_one(id)
    }

    pub(super) fn consume_one(&mut self, id: u32) -> bool {
        if let Some(index) = self.stacks.iter().position(|s| s.id == id) {
            if self.stacks[index].count <= 0 {
                return false;
            }
            if self.stacks[index].count <= 1 {
                self.stacks.remove(index);
            } else {
                self.stacks[index].count -= 1;
            }
            return true;
        }
        false
    }

    pub(super) fn take(&mut self, rng: &mut CombatRng) -> Option<StackLoss> {
        let candidates = self.stacks.iter().filter(|s| s.candidate).count();
        if candidates == 0 {
            return None;
        }
        // 0x4f2269 uses the filtered count, but 0x40cfe0 indexes the
        // unfiltered vector. 0x40cf60 subtracts the entire copied count.
        let index = rng.next_u15() as usize % candidates;
        let BagEntry { id, count, .. } = self.stacks.remove(index);
        Some(StackLoss { index, id, count })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StealPool {
    pub money: i32,
    pub item_id: u32,
    pub item_count: i32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TheftReport {
    pub money: i32,
    /// Immediate inventory publication; the host must apply this grant once.
    pub item: Option<(u32, i32)>,
    pub presented: bool,
}

impl StealPool {
    /// Native 0x4f17c0: money first, then items, one draw per positive pool.
    /// Both pools are depleted even if notice allocation fails. A successful
    /// money notice is reused for items; otherwise item allocation is retried.
    pub fn take(
        &mut self,
        rng: &mut CombatRng,
        mut allocate_notice: impl FnMut() -> bool,
    ) -> TheftReport {
        let mut report = TheftReport::default();
        if self.money > 0 {
            let amount = (rng.next_u15() % self.money as u32 + 1) as i32;
            self.money -= amount;
            report.presented = allocate_notice();
            if report.presented {
                report.money = amount;
            }
        }
        if self.item_id != 0 && self.item_count > 0 {
            let amount = (rng.next_u15() % self.item_count as u32 + 1) as i32;
            self.item_count -= amount;
            if !report.presented {
                report.presented = allocate_notice();
            }
            if report.presented {
                report.item = Some((self.item_id, amount));
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attack_914_filter_checks_category_revive_modes_and_signed_amounts() {
        let mut item = ItemDefinition { category: 1, ..Default::default() };
        item.conditions[0] = 2;
        item.amounts[0] = -1;
        item.amounts[3] = 5;
        assert!(!recovery_candidate(&item));
        for index in 0..3 {
            item.modes[index] = 2;
            assert!(recovery_candidate(&item));
            item.modes[index] = 0;
            item.amounts[index] = 1;
            assert!(recovery_candidate(&item));
            item.amounts[index] = 0;
        }
        item.conditions[24] = 2;
        assert!(recovery_candidate(&item));
        item.category = 2;
        assert!(!recovery_candidate(&item));
    }

    #[test]
    fn attack_items_filter_by_scope_break_ties_in_bag_order_and_share_indices_with_914() {
        use crate::openpal3::loaders::stats::test_data_with_combat_items;
        let items = [
            (6109, 2, 3, -600), (6113, 2, 3, 0), (6201, 1, 1, 100),
            (6106, 2, 3, -40), (6101, 2, 3, -40), (6110, 2, 4, -400),
            (6119, 2, 4, -1400), (6104, 2, 3, -200),
        ].map(|(id, category, use_scope, delta)| {
            let mut item = ItemDefinition { id, category, use_scope, ..Default::default() };
            item.amounts[0] = delta;
            item
        });
        let data = test_data_with_combat_items(&[], &[], &items);
        let mut bag = InventoryState::default();
        for item in &items {
            bag.add_stack(item.id, i32::from(item.id != 6109));
        }
        let mut mirror = BattleBag::default();
        mirror.load(&bag, &data);
        assert_eq!(mirror.attack_item(&data, false, 0, 1000), Some(6106));
        assert_eq!(mirror.attack_item(&data, false, 120, 1000), Some(6106));
        assert_eq!(mirror.attack_item(&data, false, 600, 1000), Some(6104));
        assert_eq!(mirror.attack_item(&data, true, 40, 1000), Some(6110));
        for _ in 0..3 {
            assert_eq!(mirror.attack_item(&data, true, 1400, 1000), Some(6119));
            assert!(mirror.spend_attack_item(6119));
        }
        assert!(!mirror.spend_attack_item(6119));
        assert_eq!(mirror.attack_item(&data, true, 1400, 1000), Some(6110));
        assert!(mirror.spend_attack_item(6106));
        assert_eq!(mirror.attack_item(&data, false, 40, 1000), Some(6101));
        let mut bag = InventoryState::default();
        bag.add_stack(6101, 1);
        bag.add_stack(6201, 2);
        mirror.load(&bag, &data);
        assert!(mirror.spend_attack_item(6101));
        assert!(!mirror.spend_attack_item(6101));
        assert_eq!(mirror.take(&mut CombatRng::new(0)), Some(StackLoss { index: 0, id: 6201, count: 2 }));
    }

    #[test]
    fn attack_914_uses_the_bag_after_manual_consumption() {
        use crate::openpal3::loaders::stats::test_data_with_combat_items;
        let mut herb = ItemDefinition { id: 6201, category: 1, ..Default::default() };
        herb.amounts[0] = 100;
        let data = test_data_with_combat_items(&[], &[], &[herb]);
        let mut bag = InventoryState::default();
        bag.add_stack(42, 1);
        bag.add_stack(6201, 2);
        let mut mirror = BattleBag::default();
        let mut rng = CombatRng::new(0);
        mirror.load(&bag, &data);
        mirror.consume_one(42);
        mirror.consume_one(6201);
        assert_eq!(mirror.take(&mut rng), Some(StackLoss { index: 0, id: 6201, count: 1 }));
        mirror.load(&bag, &data);
        mirror.consume_one(6201);
        mirror.consume_one(6201);
        assert_eq!(mirror.take(&mut rng), None);
        assert_eq!(rng.draws(), 1);
    }

    #[test]
    fn failed_notices_still_deplete_pools_and_item_notice_can_retry() {
        let pool = StealPool {
            money: 37,
            item_id: 6119,
            item_count: 11,
        };
        let mut failed = pool;
        let mut retry = pool;
        let mut failed_rng = CombatRng::new(6);
        let mut retry_rng = failed_rng;
        let report = failed.take(&mut failed_rng, || false);
        assert_eq!(report, TheftReport::default());
        assert!(failed.money < pool.money && failed.item_count < pool.item_count);
        let mut attempts = 0;
        let report = retry.take(&mut retry_rng, || {
            attempts += 1;
            attempts == 2
        });
        assert_eq!(retry, failed);
        assert_eq!(retry_rng, failed_rng);
        assert_eq!(report.money, 0);
        assert_eq!(
            report.item,
            Some((6119, pool.item_count - retry.item_count))
        );
        assert!(report.presented);
    }

    #[test]
    fn exhausted_or_ineligible_pools_do_not_draw_or_allocate() {
        let mut pool = StealPool {
            money: 1,
            item_id: 6119,
            item_count: 1,
        };
        let mut rng = CombatRng::new(6);
        let report = pool.take(&mut rng, || true);
        assert_eq!(report.money, 1);
        assert_eq!(report.item, Some((6119, 1)));
        let before = rng;
        assert_eq!(
            pool.take(&mut rng, || panic!("empty pools allocate no notice")),
            TheftReport::default()
        );
        pool.money = -1;
        pool.item_id = 0;
        pool.item_count = 11;
        assert_eq!(
            pool.take(&mut rng, || panic!("invalid pools allocate no notice")),
            TheftReport::default()
        );
        assert_eq!(rng, before);
    }

    #[test]
    #[ignore = "requires PAL3_THEFT_ORACLE"]
    fn original_theft_pools_awards_allocation_retries_and_rng_match() {
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct ResultState {
            pool: [i32; 3],
            wallet: i32,
            grants: Vec<(u32, i32)>,
            allocations: Vec<bool>,
            returned: bool,
            seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Case {
            pool: [i32; 3],
            seed: u32,
            wallet: i32,
            allocation_results: Vec<bool>,
            result: ResultState,
        }
        #[derive(Deserialize)]
        struct Oracle {
            helpers: Vec<Case>,
        }
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_THEFT_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.helpers.is_empty());
        for (index, case) in oracle.helpers.iter().enumerate() {
            let [money, item_id, item_count] = case.pool;
            let mut pool = StealPool {
                money,
                item_id: item_id as u32,
                item_count,
            };
            let mut rng = CombatRng::new(case.seed);
            let mut allocations = vec![];
            let report = pool.take(&mut rng, || {
                let available = case.allocation_results[allocations.len()];
                allocations.push(available);
                available
            });
            assert_eq!(
                [pool.money, pool.item_id as i32, pool.item_count],
                case.result.pool,
                "pool {index}"
            );
            assert_eq!(
                case.wallet.wrapping_add(report.money),
                case.result.wallet,
                "wallet {index}"
            );
            assert_eq!(
                report.item.into_iter().collect::<Vec<_>>(),
                case.result.grants,
                "items {index}"
            );
            assert_eq!(report.presented, case.result.returned, "return {index}");
            assert_eq!(allocations, case.result.allocations, "notices {index}");
            assert_eq!(
                (rng.state(), rng.draws()),
                (case.result.seed, case.result.draws),
                "RNG {index}"
            );
        }
        eprintln!(
            "Compared {} native theft helper cases",
            oracle.helpers.len()
        );
    }
}
