//! PAL3 sword releases (0x10d) and combined actions (0x10e). The native
//! command dispatcher tests eligibility before entering the animation.
//! The eventual effect uses the saved slot mask without checking it again.

use super::*;
use fileformats::pal3::gdb::CombinedActionDefinition;

fn validate_sword(spell: &MagicDefinition) -> Result<(), SpellError> {
    if !(2201..=2224).contains(&spell.id)
        || spell.kind != 4
        || !matches!(spell.target_mode, 2 | 4)
        || spell.special_effect != 0
    {
        return Err(SpellError::UnsupportedKind);
    }
    if spell.prerequisite != -1 || spell.qi_cost != 0 || spell.mp_cost != 0 {
        return Err(SpellError::UnsupportedPrerequisite);
    }
    if spell.resource_amounts[1] != 0
        || spell.resource_amounts[3..].iter().any(|&n| n != 0)
        || (spell.resource_amounts == [0; 12] && spell.conditions == [0; 25])
    {
        return Err(SpellError::UnsupportedResources);
    }
    for (index, &request) in spell.conditions.iter().enumerate() {
        match (index + 1, request) {
            (_, 0) | (6 | 8 | 10 | 12, 1) | (1..=5 | 7 | 9 | 11 | 13..=19 | 24 | 25, 2) => {}
            _ => return Err(SpellError::UnsupportedConditions),
        }
    }
    Ok(())
}

fn new_hit(target: usize) -> SpellTargetReport {
    SpellTargetReport {
        target,
        missed: false,
        hp_change: 0,
        hp_delta: 0,
        poison_changed: false,
        status_applied: None,
        charge_restarted: false,
    }
}

fn party_slot(role: u32) -> Option<usize> {
    match role {
        101 => Some(0),
        104 => Some(1),
        105 | 106 => Some(2),
        107 => Some(3),
        102 => Some(4),
        _ => None,
    }
}

fn party_role(slot: usize, actor: &PhysicalActor) -> u32 {
    actor.role_id.unwrap_or([101, 104, 106, 107, 102][slot])
}

fn matches_position(selector: u8, actual: Option<u8>) -> bool {
    match selector {
        0 => true,
        1..=6 => actual == Some(selector),
        7 => matches!(actual, Some(2..=4)),
        8 => matches!(actual, Some(1 | 2 | 5)),
        _ => false,
    }
}

/// A combined-action selector is one less than the corresponding combat
/// condition, except that 26 is the special any-poison predicate.
fn matches_condition(selector: i32, actor: &PhysicalActor) -> bool {
    match selector {
        -1 => true,
        0..=4 => actor.poison.active[selector as usize],
        5..=12 => {
            let delta = actor.turn_effects.attributes[(selector as usize - 5) / 2];
            if selector % 2 == 1 {
                delta > 0
            } else {
                delta < 0
            }
        }
        13..=22 => actor.status().is_some_and(|s| s as i32 == selector + 1),
        23 => actor.low_hp_latched,
        // 0x4f3d90 reads +48e directly. Even zero HP plus +242 off
        // cannot substitute for the condition before it is published.
        24 => actor.death_condition,
        25 => actor.poison_immune,
        26 => actor.poison.active.contains(&true),
        _ => false,
    }
}

impl BattleState {
    /// 0x4f0830 / 0x4f0360 capture a side by presence and removal only.
    /// Neither the dead nor the currently hidden are excluded here.
    /// 0x514220 / 0x514610 still allocate their group if everyone left
    /// after the menu selection. An empty mask resolves with no recipients.
    fn technique_group(&self, allies: bool) -> SpellTargets {
        let mask = std::array::from_fn(|slot| {
            (slot < 5) == allies && self.actor(slot).is_some_and(|a| !a.vitals.removed)
        });
        SpellTargets::Group(mask)
    }

    pub(in crate::openpal3::combat) fn party_sword_targets(
        &self,
        source: usize,
        spell: &MagicDefinition,
    ) -> Result<SpellTargets, SpellError> {
        let caster = self.actor(source).ok_or(SpellError::InvalidActor)?;
        if source != 0
            || !caster.vitals.enabled
            || caster.vitals.removed
            || caster.vitals.current.hp <= 0
        {
            return Err(SpellError::InvalidActor);
        }
        if caster.unsupported_equipment {
            return Err(SpellError::UnsupportedEquipment);
        }
        let charge = caster.magic_sword_charge.ok_or(SpellError::NotOwned)?;
        if !caster.magic_sword || charge.spell_id == 0 || charge.spell_id != spell.id {
            return Err(SpellError::NotOwned);
        }
        if !charge.can_release() {
            return Err(SpellError::InsufficientMp);
        }
        validate_sword(spell)?;
        Ok(self.technique_group(spell.target_mode == 2))
    }

    /// 0x4f1b20 -> 0x4f27b0 reverses the order used by spell-based revives.
    /// In particular, 2221 cannot apply its HP/MP gains to a disabled slot.
    pub(in crate::openpal3::combat) fn resolve_party_sword(
        &mut self,
        source: usize,
        spell: &MagicDefinition,
        targets: SpellTargets,
        cultivation: i32,
    ) -> Result<SpellReport, SpellError> {
        validate_sword(spell)?;
        if source != 0 || self.actor(0).is_none_or(|a| a.magic_sword_charge.is_none()) {
            return Err(SpellError::InvalidActor);
        }
        let SpellTargets::Group(mask) = targets else {
            return Err(SpellError::InvalidTarget);
        };
        if mask.iter().enumerate().any(|(slot, &bit)| {
            bit && (self.actor(slot).is_none() || (slot < 5) != (spell.target_mode == 2))
        }) {
            return Err(SpellError::InvalidTarget);
        }
        let mut report = SpellReport::default();
        for (target, selected) in mask.into_iter().enumerate() {
            if !selected {
                continue;
            }
            let mut hit = new_hit(target);
            let maximum = self.actor(target).unwrap().vitals.maximum;
            let raw = i32::from(spell.resource_amounts[0]);
            if raw != 0 {
                let amount = if spell.id == 2224 {
                    (f64::from(raw) * (1.0 + f64::from(cultivation) * 0.5)).trunc() as i32
                } else if target < 5 {
                    maximum.hp.wrapping_mul(raw) / 100
                } else {
                    raw
                };
                (hit.hp_change, hit.hp_delta) = self.apply_hp_packet(target, amount, source as i32);
            }
            let mp = i32::from(spell.resource_amounts[2]);
            if mp != 0 {
                let amount = if target < 5 {
                    maximum.mp.wrapping_mul(mp) / 100
                } else {
                    mp
                };
                self.actors[target]
                    .as_mut()
                    .unwrap()
                    .vitals
                    .change_mp(amount);
            }
            self.party_conditions(target, spell, &mut hit);
            hit.charge_restarted = hit.hp_return_negative() && self.recoil_charge(target, true);
            report.targets.push(hit);
        }
        // No PAL3 sword action costs MP or Qi. Reset once after the last slot.
        self.actors[0]
            .as_mut()
            .unwrap()
            .magic_sword_charge
            .as_mut()
            .unwrap()
            .charge = 0.;
        Ok(report)
    }

    /// 0x4eea70. Check even disabled and removed participants by presence.
    /// The leader's condition byte is ignored, but every weapon must match.
    pub(in crate::openpal3::combat) fn party_combined_trigger(
        &self,
        source: usize,
        action: u32,
        rule: &CombinedActionDefinition,
    ) -> bool {
        if source >= 5 || action != rule.action || party_slot(rule.roles[0]) != Some(source) {
            return false;
        }
        for (index, &role) in rule.roles.iter().enumerate() {
            if role == 0 {
                continue;
            }
            let Some(slot) = party_slot(role) else {
                return false;
            };
            let Some(actor) = self.actor(slot) else {
                return false;
            };
            if (index == 0 && party_role(slot, actor) != role)
                || !matches_position(rule.formations[index], self.formation_slots[slot])
                || actor.weapon_subtype != rule.weapons[index]
                || (index > 0 && !matches_condition(rule.conditions[index], actor))
            {
                return false;
            }
        }
        true
    }

    /// 0x4f0360. A group-to-single conversion keeps the first saved bit.
    /// Only an original *single* ally triggers the boss / highest HP search.
    pub(in crate::openpal3::combat) fn party_combined_targets(
        &self,
        rule: &CombinedActionDefinition,
        original: SpellTargets,
    ) -> Option<SpellTargets> {
        match rule.target_mode {
            1 | 3 => Some(self.technique_group(rule.target_mode == 1)),
            2 => {
                let slot = match original {
                    SpellTargets::Group(mask) => {
                        // A forced repeat can supply -1 and no selected bits.
                        // 0x4f0360 clears the group flag but keeps -1. 0x514280
                        // still creates group 12 and 0x4ff4b7 skips staging a
                        // victim. Encode the missing single as an empty set.
                        let Some(first) = mask.iter().position(|&bit| bit) else {
                            return Some(SpellTargets::Group(mask));
                        };
                        first
                    }
                    SpellTargets::Single(slot) if slot >= 5 => slot,
                    SpellTargets::Single(_) => {
                        // 0x4f0360 local_4 starts at zero. With no enabled
                        // boss or positive HP enemy, 510 hits slot 0 itself.
                        let mut best = 0;
                        let mut highest = 0;
                        for slot in 5..ACTOR_SLOTS {
                            let Some(a) = self.actor(slot) else { continue };
                            if !a.vitals.enabled || a.vitals.removed {
                                continue;
                            }
                            if a.boss_model {
                                return Some(SpellTargets::Single(slot));
                            }
                            if a.vitals.current.hp > highest {
                                highest = a.vitals.current.hp;
                                best = slot;
                            }
                        }
                        best
                    }
                };
                (slot < ACTOR_SLOTS).then_some(SpellTargets::Single(slot))
            }
            _ => None,
        }
    }

    /// 0x4f2800 sums signed physical contributions in GDB order, doubles,
    /// then draws a second variance. 0x4eef20 retains only the authored sign.
    pub(in crate::openpal3::combat) fn resolve_party_combined(
        &mut self,
        source: usize,
        rule: &CombinedActionDefinition,
        targets: SpellTargets,
    ) -> Result<SpellReport, SpellError> {
        if source >= 5 || self.actor(source).is_none() || party_slot(rule.roles[0]) != Some(source)
        {
            return Err(SpellError::InvalidActor);
        }
        if rule.amounts[0] == 0 || rule.amounts[1..] != [0, 0] {
            return Err(SpellError::UnsupportedResources);
        }
        let mask = match (rule.target_mode, targets) {
            (1 | 3, SpellTargets::Group(bits)) => bits,
            // 0x4f1c40 visits no slot for a missing single. No contributor
            // lookup, accuracy roll, target reaction or original spell cost.
            (2, SpellTargets::Group(bits)) if !bits.contains(&true) => {
                return Ok(SpellReport::default());
            }
            (2, SpellTargets::Single(slot)) if slot < ACTOR_SLOTS => {
                std::array::from_fn(|i| i == slot)
            }
            _ => return Err(SpellError::InvalidTarget),
        };
        if mask.iter().enumerate().any(|(slot, &bit)| {
            bit && (self.actor(slot).is_none()
                || (rule.target_mode != 2 && (slot < 5) != (rule.target_mode == 1)))
        }) {
            return Err(SpellError::InvalidTarget);
        }
        let mut participants = [None; 4];
        for (index, &role) in rule.roles.iter().enumerate() {
            if role != 0 {
                // 0x4fa5f0 resolves by role at effect time. Do not silently
                // charge the next occupant for a participant who is absent.
                let slot = (0..5)
                    .find(|&i| self.actor(i).is_some_and(|a| party_role(i, a) == role))
                    .ok_or(SpellError::UnknownRole)?;
                participants[index] = Some(slot);
            }
        }
        let mut report = SpellReport::default();
        for (target, selected) in mask.into_iter().enumerate() {
            if !selected {
                continue;
            }
            let victim = self.actors[target].as_ref().unwrap();
            let mut sum = 0i32;
            if !victim.has_physical_barrier() && !victim.vitals.invulnerable {
                for slot in participants.into_iter().flatten() {
                    let attacker = self.actors[slot].as_ref().unwrap();
                    sum = sum.wrapping_add(physical_contribution(
                        attacker,
                        victim,
                        true,
                        &mut self.rng,
                    ));
                }
            }
            let value = vary_spell_value(sum.wrapping_mul(2), &mut self.rng).wrapping_abs();
            let delta = if rule.amounts[0] < 0 {
                value.wrapping_neg()
            } else {
                value
            };
            let mut hit = new_hit(target);
            (hit.hp_change, hit.hp_delta) = self.apply_hp_packet(target, delta, source as i32);
            hit.charge_restarted = hit.hp_return_negative() && self.recoil_charge(target, true);
            report.targets.push(hit);
        }
        Ok(report)
    }
}
