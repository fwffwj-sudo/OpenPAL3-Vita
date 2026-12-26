use fileformats::pal3::gdb::ItemDefinition;

use super::CombatRng;
use crate::openpal3::{loaders::stats::StatsData, states::inventory::{InventoryState, PearlUses}};

/// PAL3 role-table columns +340h, +344h and +348h. A successful roll
/// marks this occupant for one extra item when rewards are distributed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CorpseDrop {
    pub item: u32,
    pub spell: u32,
    pub chance: i16,
}

impl CorpseDrop {
    /// 0x4f125c / 0x4f1689, after one enemy's spell / skill effect. HP
    /// is re-read here: no positive-to-zero transition or kill credit is
    /// required. An occupied party center, including a KO, blocks the roll.
    /// None leaves any earlier drop in +444h intact.
    pub(super) fn roll(
        self,
        spell: u32,
        hp_after: i32,
        center_occupied: bool,
        rng: &mut CombatRng,
    ) -> Option<u32> {
        if hp_after > 0
            || center_occupied
            || self.item == 0
            || spell != self.spell
            || self.chance <= 0
        {
            return None;
        }
        let threshold = super::native_integer(f32::from(self.chance) * 10.24);
        ((rng.next_u15() % 1024) < threshold as u32).then_some(self.item)
    }
}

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
pub(super) fn recovery_candidate(item: &ItemDefinition) -> bool {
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

    /// A later attack in this scan can steal a newly received stack.
    pub(super) fn receive(&mut self, id: u32, count: i32, data: &StatsData) {
        use crate::openpal3::states::inventory::STACK_LIMIT;
        if let Some(stack) = self.stacks.iter_mut().find(|s| s.id == id) {
            stack.count = stack.count.wrapping_add(count).min(STACK_LIMIT);
        } else {
            self.stacks.push(BagEntry {
                id,
                count,
                candidate: data.item(id).is_some_and(recovery_candidate),
            });
        }
    }

    pub(super) fn has_party_item(&self, id: u32) -> bool {
        self.stacks
            .iter()
            .any(|stack| stack.id == id && stack.count > 0)
    }

    /// 0x4f7200 calls 0x40dcf0 for an ingredient. SceOp 46 can create
    /// zero or negative stacks, which still qualify for skills 4401..4405.
    pub(super) fn ingredient_present(&self, id: u32) -> bool {
        self.stacks.iter().any(|stack| stack.id == id)
    }

    /// At 0x4f2910 the lookup runs again. 0x40cf60 subtracts one as an
    /// i32 and erases the row when its new signed count is nonpositive.
    pub(super) fn consume_ingredient(&mut self, id: u32) -> bool {
        let Some(index) = self.stacks.iter().position(|stack| stack.id == id) else {
            return false;
        };
        let stack = &mut self.stacks[index];
        stack.count = stack.count.wrapping_sub(1);
        if stack.count <= 0 {
            self.stacks.remove(index);
        }
        true
    }

    pub(super) fn usable_item(&self, id: u32) -> bool {
        self.has_party_item(id) && self.pearls.remaining(id) != Some(0)
    }

    /// The list keeps exhausted pearls visible. This iterator preserves
    /// bag order and performs no sorting or filtering on live entries.
    pub(super) fn menu_entries(&self) -> impl Iterator<Item = (u32, i32, Option<u8>)> + '_ {
        self.stacks
            .iter()
            .map(|s| (s.id, s.count, self.pearls.remaining(s.id)))
    }

    /// 0x4f5970 / 0x4f61d0 / 0x4f6860 keep the first stack on a tie.
    pub(super) fn usable_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.stacks
            .iter()
            .filter(|s| s.count > 0 && self.pearls.remaining(s.id) != Some(0))
            .map(|s| s.id)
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
        // 0x515198 calls 0x40cf60 without a second stock check. An
        // existing row can have changed since the 0x4f6fb0 gate.
        self.consume_ingredient(id)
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
    fn corpse_gate_uses_post_effect_hp_and_does_not_roll_for_blocked_targets() {
        let rule = CorpseDrop {
            item: 6523,
            spell: 310,
            chance: 100,
        };
        let mut rng = CombatRng::new(1556);
        assert_eq!(rule.roll(310, 1, false, &mut rng), None);
        assert_eq!(rule.roll(310, 0, true, &mut rng), None);
        assert_eq!(rule.roll(309, 0, false, &mut rng), None);
        for invalid in [
            CorpseDrop { item: 0, ..rule },
            CorpseDrop { chance: 0, ..rule },
            CorpseDrop { chance: -1, ..rule },
        ] {
            assert_eq!(invalid.roll(310, 0, false, &mut rng), None);
        }
        assert_eq!(rng.draws(), 0);
        // The first draw is 1023. Even a guaranteed item advances the RNG.
        assert_eq!(rule.roll(310, 0, false, &mut rng), Some(6523));
        assert_eq!(rng.draws(), 1);
    }

    #[test]
    fn corpse_roll_compares_strictly_below_the_rounded_threshold() {
        for (chance, last_hit, first_miss) in [
            (10, 960, 333), // 101, 102
            (20, 678, 51),  // 204, 205
            (25, 380, 694), // 255, 256
            (30, 82, 396),  // 306, 307
            (50, 772, 145), // 511, 512
        ] {
            let rule = CorpseDrop {
                item: 6503,
                spell: 4205,
                chance,
            };
            for (seed, expected) in [(last_hit, Some(6503)), (first_miss, None)] {
                let mut rng = CombatRng::new(seed);
                assert_eq!(rule.roll(4205, 0, false, &mut rng), expected);
                assert_eq!(rng.draws(), 1);
            }
        }
    }

    #[test]
    fn party_item_gate_requires_positive_stock_in_the_live_battle_bag() {
        let mut bag = InventoryState::default();
        bag.add_stack(42, 1);
        bag.add_stack(6119, 0);
        bag.add_stack(6120, -1);
        let mut mirror = BattleBag::default();
        mirror.load(&bag, &crate::openpal3::loaders::stats::test_data());
        assert!(!mirror.has_party_item(6008));
        assert!(!mirror.has_party_item(6119));
        assert!(!mirror.has_party_item(6120));
        assert!(mirror.has_party_item(42));
        assert!(mirror.consume_one(42));
        assert!(!mirror.has_party_item(42));
    }

    #[test]
    fn queued_item_rechecks_row_presence_but_only_pearls_recheck_uses() {
        let data = crate::openpal3::loaders::stats::test_data();
        let mut mirror = BattleBag::default();
        for (count, expected) in [
            (i32::MIN, Some(i32::MAX)),
            (-1, None),
            (0, None),
            (1, None),
            (2, Some(1)),
        ] {
            let mut bag = InventoryState::default();
            bag.add_stack(6201, count);
            mirror.load(&bag, &data);
            assert_eq!(mirror.usable_item(6201), count > 0);
            assert!(mirror.spend_attack_item(6201));
            assert_eq!(mirror.menu_entries().next().map(|row| row.1), expected);
            assert!(!mirror.spend_attack_item(6202));
        }
        mirror.load(&InventoryState::default(), &data);
        assert!(!mirror.usable_item(6119));
        for _ in 0..3 {
            assert!(mirror.spend_attack_item(6119));
        }
        assert!(!mirror.spend_attack_item(6119));
    }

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
    #[ignore = "requires original assets and PAL3_STORAGE_TRACE"]
    fn original_storage_stack_limits_and_theft_match_pc() {
        use common::store_ext::StoreExt2;
        use serde::Deserialize;

        #[derive(Deserialize)]
        struct Trace {
            grants: Vec<Grant>,
            theft: Vec<Theft>,
            growth: Growth,
        }
        #[derive(Deserialize)]
        struct Grant {
            initial: Vec<(u32, i32)>,
            amount: i32,
            bag: Vec<(u32, i32)>,
        }
        #[derive(Deserialize)]
        struct Growth {
            items: Vec<u32>,
            roles: Vec<u32>,
        }
        #[derive(Deserialize)]
        struct Theft {
            seed: u32,
            initial: Vec<(u32, i32)>,
            role: u32,
            pool: [i32; 3],
            full: bool,
            hits: Vec<Hit>,
        }
        #[derive(Deserialize)]
        struct Hit {
            presented: bool,
            active: usize,
            grants: Vec<(u32, i32)>,
            bag: Vec<(u32, i32)>,
            pool: [i32; 3],
            wallet: i32,
            rng: [u32; 2],
        }

        fn bags(initial: &[(u32, i32)], data: &StatsData) -> (InventoryState, BattleBag) {
            let mut bag = InventoryState::default();
            for &(item, amount) in initial {
                bag.add_stack(item, amount);
            }
            let mut mirror = BattleBag::default();
            mirror.load(&bag, data);
            (bag, mirror)
        }

        fn assert_bags(bag: &InventoryState, mirror: &BattleBag, expected: &[(u32, i32)]) {
            let saved: Vec<_> = bag.stacks().iter().map(|s| (s.id, s.count)).collect();
            let battle: Vec<_> = mirror.stacks.iter().map(|s| (s.id, s.count)).collect();
            assert_eq!(saved, expected);
            assert_eq!(battle, expected);
        }

        let path = std::env::var("PAL3_STORAGE_TRACE").expect("PAL3_STORAGE_TRACE");
        let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let combat = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        let data = StatsData::load(&database, &combat).unwrap();
        assert_eq!((trace.grants.len(), trace.theft.len()), (63, 258));
        for update in trace.grants {
            let (mut bag, mut mirror) = bags(&update.initial, &data);
            bag.add_stack(6512, update.amount);
            mirror.receive(6512, update.amount, &data);
            assert_bags(&bag, &mirror, &update.bag);
        }

        let (mut bag, mut mirror) = bags(&[], &data);
        assert_eq!(trace.growth.items.len(), 408);
        let all: Vec<_> = trace.growth.items.iter().map(|&item| (item, 1)).collect();
        for &(item, amount) in &all {
            bag.add_stack(item, amount);
            mirror.receive(item, amount, &data);
        }
        assert_bags(&bag, &mirror, &all);

        let mut calls = 0;
        let mut roles = std::collections::BTreeSet::new();
        for case in trace.theft {
            let [money, item, item_count] = case.pool;
            if case.seed == 17 {
                roles.insert(case.role);
                let role = data.combat_role(case.role).unwrap();
                assert_eq!(i32::from(role.stealable_money), money);
                assert_eq!(role.stealable_item, item as u32);
                assert_eq!(i32::from(role.stealable_item_count), item_count);
            }
            let mut pool = StealPool {
                money,
                item_id: item as u32,
                item_count,
            };
            let (mut bag, mut mirror) = bags(&case.initial, &data);
            let mut rng = CombatRng::new(case.seed);
            let mut wallet = 500;
            let mut active = if case.full { 256 } else { 0 };
            for hit in case.hits {
                let report = pool.take(&mut rng, || !case.full);
                if report.presented {
                    active += 1;
                }
                assert_eq!(report.item.into_iter().collect::<Vec<_>>(), hit.grants);
                if let Some((id, count)) = report.item {
                    bag.add_stack(id, count);
                    mirror.receive(id, count, &data);
                }
                wallet += report.money;
                assert_eq!(
                    (wallet, active, report.presented),
                    (hit.wallet, hit.active, hit.presented)
                );
                assert_eq!([pool.money, pool.item_id as i32, pool.item_count], hit.pool);
                assert_eq!([rng.draws(), rng.state()], hit.rng);
                assert_bags(&bag, &mirror, &hit.bag);
                calls += 1;
            }
        }
        assert_eq!(roles.len(), 162);
        assert_eq!(roles, trace.growth.roles.into_iter().collect());
        assert_eq!(calls, 1024);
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
