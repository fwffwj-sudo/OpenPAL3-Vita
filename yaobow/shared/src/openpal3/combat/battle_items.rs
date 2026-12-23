//! Retail 1.04 item packets, 0x106. The command owns the bag debit and
//! temporary actor hold. This module only resolves the captured slots.
use super::*;
use fileformats::pal3::gdb::ItemDefinition;

/// GDB category 1 is split over menu pages 14 and 15, category 2 uses page 2.
/// Reject fields absent from the retail battle lists instead of silently
/// accepting a different use of the same item number in another database.
fn supported_item(item: &ItemDefinition) -> bool {
    let scope = match (item.category, item.use_kind, item.id) {
        (1, 0, 6201..=6234) => 1,
        (2, 0, 6101..=6104 | 6106 | 6107 | 6109 | 6112 | 6115..=6118) | (2, 1, 6113) => 3,
        (2, 0, 6105 | 6108 | 6110 | 6111 | 6119..=6124) | (2, 1, 6125) | (2, 2, 6114) => 4,
        _ => return false,
    };
    item.use_scope == scope
        && item.use_context & 1 != 0
        && item.amounts[3..].iter().all(|&n| n == 0)
        && item.modes[..3].iter().all(|&n| n <= 1)
        && item
            .conditions
            .iter()
            .enumerate()
            .all(|(i, &request)| match request {
                0 => true,
                1 => matches!(i + 1, 1..=13 | 20..=22),
                2 => matches!(i + 1, 1..=5 | 14..=19 | 24 | 25),
                _ => false,
            })
}

/// 0x4eef20 uses the *user's* equipment percentage for all positive changes.
/// The game first rounds the bonus to an integer, then truncates the percentage
/// of maximum HP/MP. For example 10% + 10% equipment on 1003 HP gives 110.
fn item_amount(raw: i32, bonus_percent: f32, maximum: i32, percent_of_maximum: bool) -> i32 {
    let amount = if raw > 0 {
        let bonus = (f64::from(raw) * f64::from(bonus_percent) * f64::from(0.01f32)) as f32;
        raw.wrapping_add(native_integer(bonus))
    } else {
        raw
    };
    if percent_of_maximum {
        maximum.wrapping_mul(amount) / 100
    } else {
        amount
    }
}

impl BattleState {
    /// 0x4f7500 plus the highlights from 0x4fd3d0. Stock and pearl counters
    /// are checked separately. Repeated / automatic actions use other masks.
    pub(in crate::openpal3::combat) fn party_item_targets(
        &self,
        source: usize,
        item: &ItemDefinition,
    ) -> Option<[bool; ACTOR_SLOTS]> {
        let user = self.actor(source)?;
        if source >= 5
            || !user.vitals.enabled
            || user.vitals.removed
            || user.item_sealed()
            || !supported_item(item)
        {
            return None;
        }
        let mask = std::array::from_fn(|i| {
            self.actor(i).is_some_and(|actor| {
                if item.use_scope == 1 {
                    // No requirement for missing HP or matching ailments.
                    // Clears of condition 25 may also target a live member.
                    i < 5 && (actor.vitals.enabled || item.conditions[24] == 2)
                } else {
                    i >= 5
                        && actor.vitals.enabled
                        && !actor.vitals.removed
                        && !actor.escaping
                        && !actor.fire_hidden()
                }
            })
        });
        mask.contains(&true).then_some(mask)
    }

    /// 0x4d9130 validates +0c first, even on a group that previously picked
    /// up an anchor during retargeting. +1d is inspected only for +0c == -1.
    /// Neither check requires the enabled flag. Live inventory is the caller's
    /// responsibility, as on the manual path.
    pub(in crate::openpal3::combat) fn repeat_item_targets(
        &self,
        source: usize,
        item: &ItemDefinition,
        selected: Option<usize>,
        previous: [bool; ACTOR_SLOTS],
        force: bool,
    ) -> Option<(Option<usize>, [bool; ACTOR_SLOTS])> {
        let user = self.actor(source)?;
        if source >= 5
            || !user.vitals.enabled
            || user.vitals.removed
            || user.item_sealed()
            || !supported_item(item)
        {
            return None;
        }
        Some(self.repeat_action_targets(
            item.category == 2,
            item.use_scope,
            selected,
            previous,
            force,
        ))
    }

    fn apply_item_conditions(
        &mut self,
        item: &ItemDefinition,
        target: usize,
        hit: &mut SpellTargetReport,
    ) {
        // 0x4f2310 uses +274 before the ordered requests. The escape command
        // for 6114 is issued by the command layer, once per captured target.
        if item.use_kind == 1 {
            hit.poison_changed = self.random_poison_on_hit(target);
        }
        for (index, &request) in item.conditions[..25].iter().enumerate() {
            let number = index + 1;
            if request == 0 || !self.apply_party_condition(target, number, request == 1) {
                continue;
            }
            if number <= 5 {
                hit.poison_changed = true;
            }
            let label = match (number, request) {
                (6 | 8 | 10 | 12, 1) if item.id == 6234 => Some(SpellStatus::AllAttributesUp),
                (6, 1) => Some(SpellStatus::AttackUp),
                (7, 1) => Some(SpellStatus::AttackDown),
                (8, 1) => Some(SpellStatus::DefenseUp),
                (9, 1) => Some(SpellStatus::DefenseDown),
                (10, 1) => Some(SpellStatus::LuckUp),
                (11, 1) => Some(SpellStatus::LuckDown),
                (12, 1) => Some(SpellStatus::SpeedUp),
                (13, 1) => Some(SpellStatus::SpeedDown),
                (14..=16, 2) => Some(SpellStatus::Cleanse),
                (17..=19, 2) => Some(SpellStatus::ClearMind),
                (20, 1) => Some(SpellStatus::Mirror),
                (21, 1) => Some(SpellStatus::PhysicalBarrier),
                (22, 1) => Some(SpellStatus::MagicBarrier),
                _ => None,
            };
            hit.status_applied = label.or(hit.status_applied);
        }
    }

    /// 0x4f1a30 -> 0x4f2750 -> 0x4f2310 / 0x4ef4a0 / 0x4eef20. The native
    /// handler treats healing, status and offensive items as the same packet.
    pub(in crate::openpal3::combat) fn resolve_attack_item(
        &mut self,
        source: usize,
        item: &ItemDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
    ) -> SpellReport {
        let mask = match targets {
            SpellTargets::Single(slot) => std::array::from_fn(|i| i == slot),
            SpellTargets::Group(mask) => mask,
        };
        // 0x4f05a0 consults the definition, not the packet's selection byte.
        let group = match item.use_scope {
            0 => matches!(targets, SpellTargets::Group(_)), // synthetic tests
            mode => matches!(mode, 2 | 4),
        };
        let bonus = self
            .actor(source)
            .filter(|_| source < 5)
            .map_or(0.0, |user| user.item_heal_bonus_percent);
        let mut report = SpellReport::default();
        for (target, selected) in mask.into_iter().enumerate() {
            if !selected || self.actor(target).is_none() {
                continue;
            }
            let mut hit = SpellTargetReport {
                target,
                missed: !group && !at_rest[target] && item.conditions[24] != 2,
                hp_change: 0,
                hp_delta: 0,
                poison_changed: false,
                status_applied: None,
                charge_restarted: false,
            };
            if hit.missed {
                report.targets.push(hit);
                continue;
            }
            if item.id == 6230 && !self.actor(target).unwrap().poison.active.contains(&true) {
                // 0x4f2750 submits a special unattributed hit and returns zero.
                // It bypasses the ordinary condition and preparation checks.
                (hit.hp_change, hit.hp_delta) = self.apply_hp_packet(target, -99_999_999, -1);
                report.targets.push(hit);
                continue;
            }
            self.apply_item_conditions(item, target, &mut hit);
            let max = self.actor(target).unwrap().vitals.maximum;
            let mut negative = false;
            for (i, maximum) in [max.hp, max.qi, max.mp].into_iter().enumerate() {
                let raw = i32::from(item.amounts[i]);
                if raw == 0 {
                    continue;
                }
                let amount = item_amount(raw, bonus, maximum, item.modes[i] == 1);
                negative = match i {
                    0 => {
                        (hit.hp_change, hit.hp_delta) =
                            self.apply_hp_packet(target, amount, source as i32);
                        hit.hp_return_negative()
                    }
                    1 => {
                        self.actors[target]
                            .as_mut()
                            .unwrap()
                            .vitals
                            .change_qi(amount)
                            < 0
                    }
                    _ => {
                        self.actors[target]
                            .as_mut()
                            .unwrap()
                            .vitals
                            .change_mp(amount)
                            < 0
                    }
                };
            }
            hit.charge_restarted = negative && self.recoil_charge(target, true);
            report.targets.push(hit);
        }
        report
    }
}

// Compatibility path for callers with a predecoded recovery effect.
// Native inventory commands carry an ItemDefinition and use 0x106 above.
#[cfg(test)]
impl RecoveryEffect {
    fn clears_status(self, actor: &PhysicalActor) -> bool {
        actor
            .status()
            .is_some_and(|status| self.clear_control.get(status as usize - 14) == Some(&true))
    }

    fn deltas(self, maximum: Resources) -> [i32; 3] {
        let maxima = [maximum.hp, maximum.qi, maximum.mp];
        std::array::from_fn(|i| {
            item_amount(self.amounts[i], 0., maxima[i], self.percent_of_maximum[i])
        })
    }
}

#[cfg(test)]
impl BattleState {
    pub(in crate::openpal3::combat) fn can_receive_recovery(
        &self,
        target: usize,
        effect: RecoveryEffect,
    ) -> bool {
        self.actor(target).is_some_and(|actor| {
            let v = &actor.vitals;
            let [hp, qi, mp] = effect.deltas(v.maximum);
            if effect.revive {
                return !v.enabled
                    && !v.removed
                    && !v.invulnerable
                    && v.current.hp == 0
                    && v.maximum.hp > 0
                    && effect.amounts[0] > 0;
            }
            v.enabled
                && !v.removed
                && !v.invulnerable
                && v.current.hp > 0
                && ((hp > 0 && v.current.hp < v.maximum.hp)
                    || (qi > 0 && v.current.qi < v.maximum.qi)
                    || (mp > 0 && v.current.mp < v.maximum.mp)
                    || effect.clears_status(actor)
                    || actor
                        .poison
                        .active
                        .iter()
                        .zip(effect.clear_poison)
                        .any(|(&active, clear)| active && clear))
        })
    }

    pub(in crate::openpal3::combat) fn apply_recovery(
        &mut self,
        target: usize,
        effect: RecoveryEffect,
    ) {
        for (index, clear) in effect.clear_poison.into_iter().enumerate() {
            if clear {
                self.apply_party_condition(target, index + 1, false);
            }
        }
        for (index, clear) in effect.clear_control.into_iter().enumerate() {
            if clear {
                self.apply_party_condition(target, index + 14, false);
            }
        }
        if effect.revive {
            self.apply_party_condition(target, 25, false);
        }
        let [hp, qi, mp] = effect.deltas(self.actor(target).unwrap().vitals.maximum);
        if effect.amounts[0] > 0 {
            self.apply_hp_packet(target, hp, -1);
        }
        let vitals = &mut self.actors[target].as_mut().unwrap().vitals;
        vitals.change_qi(qi);
        vitals.change_mp(mp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::store_ext::StoreExt2;
    use serde::Deserialize;
    use std::collections::{BTreeMap, BTreeSet};

    fn actor() -> PhysicalActor {
        PhysicalActor::new(
            20,
            Attributes {
                hp: 10000,
                qi: 100,
                mp: 1000,
                attack: 80,
                defense: 30,
                speed: 8,
                luck: 1,
                ..Default::default()
            },
            Resources {
                hp: 3000,
                qi: 100,
                mp: 500,
            },
        )
    }

    fn battle() -> BattleState {
        let actors = std::array::from_fn(|i| (i < 5 || i >= 9).then(actor));
        BattleState::new(actors, Opening::PartyReady, 1, 5000)
    }

    fn item(id: u32, use_scope: u8) -> ItemDefinition {
        ItemDefinition {
            id,
            use_scope,
            use_context: 1,
            category: if use_scope == 1 { 1 } else { 2 },
            use_kind: match id {
                6113 | 6125 => 1,
                6114 => 2,
                _ => 0,
            },
            ..Default::default()
        }
    }

    fn apply(b: &mut BattleState, def: &ItemDefinition, target: usize) -> SpellTargetReport {
        b.resolve_attack_item(0, def, SpellTargets::Single(target), [true; ACTOR_SLOTS])
            .targets[0]
    }

    #[test]
    fn manual_item_highlights_allow_live_revival_full_hp_and_unmatched_cures() {
        let mut b = battle();
        let mut revive = item(6211, 1);
        revive.conditions[24] = 2;
        let mut herb = item(6201, 1);
        herb.amounts[0] = 100;
        let mut cure = item(6217, 1);
        cure.conditions[16] = 2;
        let mut dart = item(6101, 3);
        dart.amounts[0] = -40;
        b.actors[1].as_mut().unwrap().vitals.current.hp = 10000;
        b.actors[2].as_mut().unwrap().vitals.current.hp = 0;
        b.normalize_resources();
        b.apply_party_condition(3, 23, true);
        b.apply_party_condition(10, 23, true);
        for def in [&cure, &herb, &revive] {
            let mask = b.party_item_targets(0, def).unwrap();
            assert!(mask[1] && mask[3]);
            assert_eq!(mask[2], def.id == 6211);
            assert!(!mask[9]);
        }
        let enemies = b.party_item_targets(0, &dart).unwrap();
        assert!(enemies[9] && !enemies[10]);
        b.apply_party_condition(0, 15, true);
        assert!(b.party_item_targets(0, &cure).is_some());
        b.apply_party_condition(0, 16, true);
        assert!(b.party_item_targets(0, &cure).is_none());
        assert!(b.party_item_targets(0, &dart).is_none());
    }

    #[test]
    fn repeated_item_checks_the_anchor_before_the_previous_group() {
        let mut b = battle();
        let pearl = item(6121, 4);
        let old = std::array::from_fn(|i| i == 9);
        b.actors[9].as_mut().unwrap().vitals.current.hp = 0;
        b.normalize_resources();
        let both = std::array::from_fn(|i| i >= 9);
        assert_eq!(
            b.repeat_item_targets(0, &pearl, None, old, false),
            Some((Some(10), both))
        );
        assert_eq!(
            b.repeat_item_targets(0, &pearl, Some(10), old, false),
            Some((Some(10), old))
        );
        b.actors[9].as_mut().unwrap().vitals.removed = true;
        assert_eq!(
            b.repeat_item_targets(0, &pearl, None, both, false),
            Some((None, both))
        );
        assert_eq!(
            b.repeat_item_targets(0, &pearl, None, both, true),
            Some((Some(10), std::array::from_fn(|i| i == 10))),
        );
    }

    #[test]
    fn poison_antidote_6230_kills_a_clean_target_without_credit() {
        let mut b = battle();
        let mut antidote = item(6230, 1);
        antidote.conditions[..5].fill(2);
        b.apply_party_condition(1, 5, true);
        let first = apply(&mut b, &antidote, 1);
        assert!(first.poison_changed && first.hp_change == 0);
        b.timeline.set_progress(1, 0, 321, true);
        let second = apply(&mut b, &antidote, 1);
        assert_eq!((second.hp_change, second.hp_delta), (-3000, -99_999_999));
        assert!(!second.charge_restarted);
        assert_eq!(
            b.actor(1).unwrap().death_credit.as_ref().unwrap().source,
            -1
        );
        assert!(!b.timeline.meter(1).unwrap().preparing);
        b.apply_party_condition(2, 23, true);
        assert_eq!(apply(&mut b, &antidote, 2).hp_change, 0);
        assert_eq!(b.rng.draws(), 0);
    }

    #[test]
    fn revival_bypasses_motion_clears_immunity_and_uses_caster_bonus_before_truncation() {
        let mut b = battle();
        let mut revive = item(6212, 1);
        revive.conditions[24] = 2;
        revive.amounts[0] = 50;
        revive.modes[0] = 1;
        b.actors[0].as_mut().unwrap().item_heal_bonus_percent = 10.;
        let target = b.actors[1].as_mut().unwrap();
        target.item_heal_bonus_percent = 20.;
        target.vitals.maximum.hp = 1003;
        target.vitals.current.hp = 0;
        target.poison_immune = true;
        b.normalize_resources();
        let hit = b
            .resolve_attack_item(0, &revive, SpellTargets::Single(1), [false; ACTOR_SLOTS])
            .targets[0];
        assert!(!hit.missed);
        assert_eq!(hit.hp_change, 551);
        assert!(b.actor(1).unwrap().vitals.enabled && !b.actor(1).unwrap().poison_immune);
        assert_eq!(b.timeline.meter(1).unwrap().ready, 7666);
        assert_eq!(apply(&mut b, &revive, 1).hp_change, 452);
    }

    #[test]
    fn item_states_can_replace_control_and_modify_both_speed_rates() {
        let mut b = battle();
        let mut mirror = item(6220, 1);
        mirror.conditions[19] = 1;
        b.apply_party_condition(1, 15, true);
        let hit = apply(&mut b, &mirror, 1);
        assert_eq!(hit.status_applied, Some(SpellStatus::Mirror));
        assert_eq!(
            b.actor(1).unwrap().turn_effects.status,
            Some((TimedStatus::Mirror, 3))
        );
        let mut buffs = item(6234, 1);
        for n in [6, 8, 10, 12] {
            b.apply_party_condition(1, n + 1, true);
            buffs.conditions[n - 1] = 1;
        }
        let hit = apply(&mut b, &buffs, 1);
        assert_eq!(hit.status_applied, Some(SpellStatus::AllAttributesUp));
        assert_eq!(b.actor(1).unwrap().turn_effects.attributes, [5; 4]);
        let meter = b.timeline.meter(1).unwrap();
        assert_eq!((meter.ready_rate, meter.action_rate), (70, 70));
        let mut slower = item(6117, 3);
        slower.conditions[12] = 1;
        assert_eq!(
            apply(&mut b, &slower, 1).status_applied,
            Some(SpellStatus::SpeedDown)
        );
        let meter = b.timeline.meter(1).unwrap();
        assert_eq!((meter.ready_rate, meter.action_rate), (50, 50));
    }

    #[test]
    fn gu_draws_once_per_susceptible_target_before_the_hidden_gate() {
        let mut b = battle();
        let gu = item(6113, 3);
        b.apply_party_condition(9, 26, true);
        assert!(!apply(&mut b, &gu, 9).poison_changed);
        assert_eq!(b.rng.draws(), 0);
        b.apply_party_condition(10, 23, true);
        assert!(!apply(&mut b, &gu, 10).poison_changed);
        assert_eq!(b.rng.draws(), 1);
        b.apply_party_condition(10, 23, false);
        assert!(apply(&mut b, &gu, 10).poison_changed);
        assert!(!apply(&mut b, &gu, 10).poison_changed);
        assert_eq!(b.rng.draws(), 2);
    }

    fn pc_items() -> BTreeMap<u32, ItemDefinition> {
        let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let db = fs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        fileformats::pal3::gdb::read_items(&db)
            .unwrap()
            .into_iter()
            .map(|item| (item.id, item))
            .collect()
    }

    fn path() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var("PAL3_ITEM_ORACLE").unwrap())
    }

    fn selected_slots(slots: [bool; ACTOR_SLOTS]) -> Vec<usize> {
        slots
            .into_iter()
            .enumerate()
            .filter_map(|(i, on)| on.then_some(i))
            .collect()
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and item_bounds.json adjacent to PAL3_ITEM_ORACLE"]
    fn pc_party_item_selection_and_repeat_match_x86() {
        #[derive(Deserialize)]
        struct Decision {
            anchor: Option<usize>,
            mask: Vec<usize>,
            group: bool,
        }
        #[derive(Deserialize)]
        struct Selection {
            id: u32,
            mode: String,
            slot: usize,
            targets: Vec<usize>,
        }
        #[derive(Deserialize)]
        struct Repeat {
            id: u32,
            mode: String,
            slot: usize,
            previous: Decision,
            result: Decision,
        }
        #[derive(Deserialize)]
        struct Bounds {
            pages: BTreeMap<u8, Vec<u32>>,
            selection: Vec<Selection>,
            repeat: Vec<Repeat>,
        }

        fn scenario(slot: usize, mode: &str) -> BattleState {
            let mut b = battle();
            match mode {
                "normal" | "force" | "partial" => {}
                "full" => {
                    let v = &mut b.actors[slot].as_mut().unwrap().vitals;
                    v.current = v.maximum;
                }
                "cond23" => {
                    b.apply_party_condition(slot, 23, true);
                }
                "off" => b.actors[slot].as_mut().unwrap().vitals.enabled = false,
                "removed" => b.actors[slot].as_mut().unwrap().vitals.removed = true,
                "escaping" => b.actors[slot].as_mut().unwrap().escaping = true,
                "dying" => b.actors[slot].as_mut().unwrap().vitals.current.hp = 0,
                "ties" => {
                    b.actors[slot].as_mut().unwrap().vitals.current.hp = 128;
                    b.actors[slot - 1].as_mut().unwrap().vitals.current.hp = 128;
                }
                "all_dead" | "dead" | "stale" | "anchor" => {
                    b.actors[slot].as_mut().unwrap().vitals.current.hp = 0;
                    if mode == "all_dead" {
                        b.actors[9].as_mut().unwrap().vitals.current.hp = 0;
                    }
                    b.normalize_resources();
                }
                _ => panic!("unexpected selector variant {mode}"),
            }
            b
        }

        let items = pc_items();
        let bounds: Bounds = serde_json::from_slice(
            &std::fs::read(path().with_file_name("item_bounds.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            (items.len(), bounds.selection.len(), bounds.repeat.len()),
            (408, 472, 533)
        );
        let menu: BTreeSet<_> = bounds.pages.values().flatten().copied().collect();
        assert_eq!(menu.len(), 59);
        for (&id, item) in &items {
            assert_eq!(supported_item(item), menu.contains(&id), "item {id}");
        }
        for row in bounds.selection {
            let b = scenario(row.slot, &row.mode);
            let mask = b.party_item_targets(0, &items[&row.id]).unwrap();
            assert_eq!(
                selected_slots(mask),
                row.targets,
                "manual {} {}",
                row.id,
                row.mode
            );
        }
        for row in bounds.repeat {
            let b = scenario(row.slot, &row.mode);
            let prior = std::array::from_fn(|i| row.previous.mask.contains(&i));
            let force = matches!(row.mode.as_str(), "force" | "ties");
            let (anchor, mask) = b
                .repeat_item_targets(0, &items[&row.id], row.previous.anchor, prior, force)
                .unwrap();
            assert_eq!(anchor, row.result.anchor, "anchor {} {}", row.id, row.mode);
            assert_eq!(row.result.group, items[&row.id].use_scope == 4);
            assert_eq!(
                selected_slots(mask),
                row.result.mask,
                "repeat {} {}",
                row.id,
                row.mode
            );
        }
        eprintln!("Compared 408 menu rows, 472 item selectors and 533 repeats");
    }

    #[derive(Deserialize)]
    struct Snapshot {
        hp: i32,
        maxhp: i32,
        qi: i32,
        mp: i32,
        active: u8,
        removed: u8,
        guard: u8,
        wallet: u8,
        bonus: f32,
        conditions: BTreeMap<usize, u16>,
        delay: [i16; 5],
        meter: [i32; 6],
    }

    impl Snapshot {
        fn actor(&self) -> PhysicalActor {
            let mut a = actor();
            a.vitals.current = Resources {
                hp: self.hp,
                qi: self.qi,
                mp: self.mp,
            };
            a.vitals.maximum.hp = self.maxhp;
            a.vitals.enabled = self.active != 0;
            a.vitals.removed = self.removed != 0;
            a.vitals.defending = self.guard != 0;
            a.vitals.money_shield = self.wallet != 0;
            a.item_heal_bonus_percent = self.bonus;
            for (&n, &turns) in &self.conditions {
                match n {
                    1..=5 => {
                        a.poison.set(n - 1, true, false, false);
                        a.poison.remaining[n - 1] = turns as i16;
                    }
                    6..=13 => {
                        a.turn_effects.attributes[(n - 6) / 2] =
                            turns as i8 * if n % 2 == 0 { 1 } else { -1 };
                    }
                    14..=23 => {
                        let status = [
                            TimedStatus::Immobilized,
                            TimedStatus::Silenced,
                            TimedStatus::ItemSealed,
                            TimedStatus::Asleep,
                            TimedStatus::Confused,
                            TimedStatus::Berserk,
                            TimedStatus::Mirror,
                            TimedStatus::PhysicalBarrier,
                            TimedStatus::MagicBarrier,
                            TimedStatus::Hidden,
                        ][n - 14];
                        a.turn_effects.status = Some((status, turns));
                        a.vitals.invulnerable = n == 23;
                    }
                    24 => a.low_hp_latched = true,
                    25 => a.death_condition = true,
                    26 => a.poison_immune = true,
                    _ => panic!("unexpected status {n}"),
                }
            }
            a.poison.delay = self.delay;
            a
        }

        fn check(&self, state: &BattleState, i: usize, name: &str) {
            let got = state.actor(i).unwrap();
            let expected = self.actor();
            assert_eq!(
                got.vitals.current, expected.vitals.current,
                "{name} resources slot {i}"
            );
            assert_eq!(
                got.vitals.enabled, expected.vitals.enabled,
                "{name} enabled slot {i}"
            );
            assert_eq!(
                got.vitals.defending, expected.vitals.defending,
                "{name} guard slot {i}"
            );
            assert_eq!(
                got.turn_effects.attributes, expected.turn_effects.attributes,
                "{name} attributes {i}"
            );
            assert_eq!(
                got.turn_effects.status, expected.turn_effects.status,
                "{name} status {i}"
            );
            assert_eq!(got.poison, expected.poison, "{name} poison {i}");
            assert_eq!(
                (got.low_hp_latched, got.death_condition, got.poison_immune),
                (
                    expected.low_hp_latched,
                    expected.death_condition,
                    expected.poison_immune
                ),
                "{name} flags {i}",
            );
            let m = state.timeline.meter(i).unwrap();
            assert_eq!(
                [
                    m.ready,
                    m.action,
                    m.ready_crossings,
                    i32::from(m.ready_rate),
                    i32::from(m.action_rate),
                    m.preparing as i32
                ],
                self.meter,
                "{name} meter {i}",
            );
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_ITEM_ORACLE from tools/pal3_party_items.py"]
    fn pc_party_item_packets_match_x86() {
        #[derive(Deserialize)]
        struct Observation {
            id: u32,
            mode: String,
            src: usize,
            targets: Vec<usize>,
            before: BTreeMap<usize, Snapshot>,
            after: BTreeMap<usize, Snapshot>,
            missed: bool,
            gold: i32,
            seed: u32,
            rng: u32,
            draws: u32,
        }

        let items = pc_items();
        let mut ids = BTreeSet::new();
        let mut count = 0;
        for line in std::fs::read_to_string(path()).unwrap().lines() {
            let o: Observation = serde_json::from_str(line).unwrap();
            let name = format!("item {} {} seed {}", o.id, o.mode, o.seed);
            let actors = std::array::from_fn(|i| o.before.get(&i).map(Snapshot::actor));
            let mut b = BattleState::new(actors, Opening::PartyReady, o.seed, 5000);
            for (&i, snapshot) in &o.before {
                let [ready, action, _, _, _, prep] = snapshot.meter;
                b.timeline.set_progress(i, ready, action, prep != 0);
            }
            let def = &items[&o.id];
            let targets = if def.use_scope == 4 {
                SpellTargets::Group(std::array::from_fn(|i| o.targets.contains(&i)))
            } else {
                SpellTargets::Single(o.targets[0])
            };
            let rest = [!matches!(o.mode.as_str(), "moving" | "dead_moving"); ACTOR_SLOTS];
            let report = b.resolve_attack_item(o.src, def, targets, rest);
            assert_eq!(report.targets.len(), o.targets.len(), "{name} target count");
            for (hit, &slot) in report.targets.iter().zip(&o.targets) {
                assert_eq!(
                    (hit.target, hit.missed),
                    (slot, o.missed),
                    "{name} accuracy"
                );
            }
            assert_eq!(
                (b.rng.draws(), b.rng.state()),
                (o.draws, o.rng),
                "{name} RNG"
            );
            assert_eq!(b.money() - 5000, o.gold, "{name} gold");
            for (&i, slot) in &o.after {
                slot.check(&b, i, &name);
            }
            ids.insert(o.id);
            count += 1;
        }
        assert_eq!((ids.len(), count), (59, 4256));
        eprintln!("Compared {count} PC item packets across {} IDs", ids.len());
    }
}
