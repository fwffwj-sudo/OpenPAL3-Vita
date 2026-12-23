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
