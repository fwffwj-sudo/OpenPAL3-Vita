use crate::openpal3::loaders::stats::StatsData;
use fileformats::pal3::gdb::RoleDefinition;

use super::{
    CombatRng,
    automatic::Control,
    battle::{PhysicalActor, enemy_effects},
    magic::{
        POISON_CHOICES, POISON_SELECTOR, SpellStatus, condition_packet, enemy_hp_recovery,
        poison_spell,
    },
    timeline::ACTOR_SLOTS,
};

#[derive(Debug, Clone, Copy)]
pub struct EnemyAiProfile {
    pub role_id: u32,
    pub spells: [u32; 4],
    pub uses_items: bool,
}

impl EnemyAiProfile {
    pub(super) fn stale_form(&self, actor: &PhysicalActor) -> bool {
        (matches!(self.role_id, 738 | 739) || matches!(actor.role_id, Some(738 | 739)))
            && actor.role_id != Some(self.role_id)
    }

    pub fn from_role(role: &RoleDefinition) -> Self {
        Self {
            role_id: role.id,
            spells: role.spells,
            uses_items: false,
        }
    }

    pub(super) fn validate_trial_spells(&self, data: &StatsData) -> Result<(), AiError> {
        for &id in self.spells.iter().filter(|&&id| id != 0) {
            let spell = data.magic(id).ok_or(AiError::UnknownSpell)?;
            if id == POISON_SELECTOR
                && (!poison_spell(spell)
                    || !POISON_CHOICES
                        .iter()
                        .all(|&choice| data.magic(choice).is_some_and(poison_spell)))
            {
                return Err(AiError::UnsupportedSpellKind);
            }
            let offensive = spell.kind == 2 && matches!(spell.target_mode, 3 | 4);
            if !offensive
                && !enemy_hp_recovery(spell)
                && !condition_packet(spell)
                && !enemy_effects::is_call(spell)
            {
                return Err(AiError::UnsupportedSpellKind);
            }
            if spell.prerequisite != -1 {
                return Err(AiError::UnsupportedSpellPrerequisite);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiError {
    InvalidActor,
    UnsupportedCasting,
    UnsupportedItems,
    UnsupportedBoss,
    InvalidVitals,
    UnsupportedStatusOrFormation,
    UnsupportedOnHitEffect,
    UnsupportedPresentation,
    UnsupportedEquipment,
    UnknownSpell,
    UnsupportedSpellKind,
    UnsupportedSpellPrerequisite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnemyAction {
    Physical {
        target: usize,
    },
    /// None targets the whole side specified by the spell.
    Spell {
        spell_id: u32,
        target: Option<usize>,
    },
}

/// Native 0x4d7120 selects healthy/wounded/critical non-casting decision trees.
/// No decision is a real native outcome; it does not consume the ready meter.
/// All actor presentations must be at rest. Other decision trees/capabilities
/// are rejected without advancing RNG.
pub fn choose_noncasting_physical(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    source: usize,
    profile: &EnemyAiProfile,
    rng: &mut CombatRng,
) -> Result<Option<usize>, AiError> {
    choose_noncasting_physical_with_rest(actors, source, profile, rng, [true; ACTOR_SLOTS])
}

/// Uses the animation host's actual rest-position predicates (native 0x50a700).
/// Moving candidates remain in sampling/caches but fail physical proposals.
/// The host checks source idleness separately (0x50a6f0).
pub fn choose_noncasting_physical_with_rest(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    source: usize,
    profile: &EnemyAiProfile,
    rng: &mut CombatRng,
    at_rest: [bool; ACTOR_SLOTS],
) -> Result<Option<usize>, AiError> {
    choose_noncasting(
        actors,
        source,
        profile,
        rng,
        at_rest,
        initial_skip_mask(actors),
    )
}

pub(super) fn choose_noncasting(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    source: usize,
    profile: &EnemyAiProfile,
    rng: &mut CombatRng,
    at_rest: [bool; ACTOR_SLOTS],
    skip: [bool; ACTOR_SLOTS],
) -> Result<Option<usize>, AiError> {
    choose_action(actors, source, profile, rng, at_rest, None, None, skip).map(|choice| {
        choice.map(|action| match action {
            EnemyAction::Physical { target } => target,
            EnemyAction::Spell { .. } => unreachable!("non-casting profile"),
        })
    })
}

/// Native enemy proposal, including healing, cleansing, support and special
/// orders. Admission and the eventual target effects are separate callbacks.
pub fn choose_offensive_action(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    source: usize,
    profile: &EnemyAiProfile,
    rng: &mut CombatRng,
    at_rest: [bool; ACTOR_SLOTS],
    data: &StatsData,
) -> Result<Option<EnemyAction>, AiError> {
    choose_action(
        actors,
        source,
        profile,
        rng,
        at_rest,
        Some(data),
        None,
        initial_skip_mask(actors),
    )
}

/// 0x4ed250 sets actor 3's +247 when any starting enemy is 魔披风.
/// Snapshot once. Killing or replacing that enemy does not clear the byte.
pub(super) fn initial_skip_mask(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
) -> [bool; ACTOR_SLOTS] {
    let mut skip = [false; ACTOR_SLOTS];
    skip[3] = actors[5..]
        .iter()
        .flatten()
        .any(|actor| actor.role_id == Some(708));
    skip
}

// 0x4d94f0 stores priorities before the next slot scan. A lethal tick
// clears poison immediately but cannot remove the cached support roll.
pub(super) struct EnemyPriorities {
    wounded: [bool; ACTOR_SLOTS],
    harmful: [bool; ACTOR_SLOTS],
    control: [Option<usize>; ACTOR_SLOTS],
}

impl EnemyPriorities {
    pub(super) fn capture(actors: &[Option<PhysicalActor>; ACTOR_SLOTS]) -> Self {
        let slot_zero_enabled = actors[0].as_ref().is_some_and(|a| a.vitals.enabled);
        Self {
            wounded: actors.each_ref().map(|unit| {
                unit.as_ref().is_some_and(|a| {
                    // 0x4d94f0 counts occupied slots, even after +598 is set.
                    a.vitals.current.hp < a.vitals.maximum.hp / 2
                })
            }),
            harmful: actors.each_ref().map(|unit| {
                unit.as_ref()
                    .is_some_and(PhysicalActor::has_negative_status)
            }),
            control: actors.each_ref().map(|unit| {
                unit.as_ref()
                    .filter(|_| slot_zero_enabled)
                    .and_then(PhysicalActor::first_harmful_control)
            }),
        }
    }
}

pub(super) fn choose_action(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    source: usize,
    profile: &EnemyAiProfile,
    rng: &mut CombatRng,
    at_rest: [bool; ACTOR_SLOTS],
    data: Option<&StatsData>,
    priorities: Option<&EnemyPriorities>,
    skip: [bool; ACTOR_SLOTS],
) -> Result<Option<EnemyAction>, AiError> {
    let actor = actors
        .get(source)
        .and_then(Option::as_ref)
        .ok_or(AiError::InvalidActor)?;
    if source < 5 || !actor.vitals.enabled || actor.vitals.removed || actor.vitals.current.hp <= 0 {
        return Err(AiError::InvalidActor);
    }
    if profile.stale_form(actor) {
        return Err(AiError::UnsupportedBoss);
    }
    if data.is_none() && profile.spells.iter().any(|&id| id != 0) {
        return Err(AiError::UnsupportedCasting);
    }
    if profile.uses_items {
        return Err(AiError::UnsupportedItems);
    }
    if !actor.supports_enemy_normal_attack() {
        return Err(AiError::UnsupportedOnHitEffect);
    }
    if actor.unsupported_weapon_on_hit {
        return Err(AiError::UnsupportedOnHitEffect);
    }
    for (slot, actor) in actors.iter().enumerate() {
        let Some(actor) = actor else { continue };
        if slot >= 5 && actor.vitals.removed {
            continue;
        }
        if actor.unsupported_equipment {
            return Err(AiError::UnsupportedEquipment);
        }
        if actor.vitals.maximum.hp <= 0
            || actor.vitals.current.hp < 0
            // 0x4f2c70 records a death before 0x4f7880 clears enabled.
            || (actor.vitals.current.hp == 0 && actor.vitals.enabled && actor.death_credit.is_none())
            || actor.vitals.current.hp > actor.vitals.maximum.hp
        {
            return Err(AiError::InvalidVitals);
        }
        if actor.vitals.removed
            || (actor.vitals.invulnerable && !actor.fire_hidden())
            // 0x4d9740 checks 21 AND 20 together. A normal barrier is
            // exclusive with mirror and only blocks at the hit callback.
            || actor.reflect
            || actor.cannot_evade
            || actor.double_damage
            || (data.is_none() && actor.element_table.iter().any(|&value| value != 0))
            || (data.is_none() && actor.poison.active.contains(&true))
        {
            return Err(AiError::UnsupportedStatusOrFormation);
        }
    }
    if let Some(data) = data {
        profile.validate_trial_spells(data)?;
    }
    let source_hp = actor.vitals.current.hp;
    let source_max = actor.vitals.maximum.hp;
    let healthy = source_hp >= source_max / 2;
    let critical = !healthy && source_hp < source_max / 4;
    // Cache 0x4d94f0 counts present party members in bands 3..5, including
    // disabled dead actors. Two or more enable an area-action attempt.
    let current;
    let priorities = match priorities {
        Some(cache) => cache,
        None => {
            current = EnemyPriorities::capture(actors);
            &current
        }
    };
    let party_needs_area_action = priorities.wounded[..5].iter().filter(|&&low| low).count() >= 2;
    let living_party: Vec<_> = actors[..5]
        .iter()
        .flatten()
        .filter(|actor| actor.vitals.enabled)
        .collect();
    let average_hp = if living_party.is_empty() {
        0
    } else {
        living_party
            .iter()
            .fold(0i32, |sum, actor| sum.wrapping_add(actor.vitals.current.hp))
            / living_party.len() as i32
    };
    let mp = actor.vitals.current.mp;
    let boss_model = actor.boss_model;
    let control = actor.automatic_control();
    let berserk = control == Some(Control::Berserk);
    let magic_blocked = actor.silenced() || berserk;
    let group_heal = priorities.wounded[5..].iter().filter(|&&low| low).count() >= 2;
    let cleanse = profile
        .spells
        .iter()
        .filter_map(|&id| data?.magic(id))
        .find_map(|spell| {
            let status = SpellStatus::from_magic(spell)?;
            (!magic_blocked && spell.mp_cost <= mp && status.clears().is_some())
                .then_some((spell.id, status))
        });
    let recovery = |mode, missing: i32| {
        if magic_blocked {
            return None;
        }
        select_recovery_spell(profile, data?, mp, mode, missing, cleanse.map(|(id, _)| id))
    };
    // 0x4db160 precedes ordinary draws, berserk checks and target counts.
    // Confusion routes to 0x4d8580 before the special order. Silence is
    // checked by the preparation task after this special order is queued.
    if control != Some(Control::Confused)
        && profile.role_id == 739
        && healthy
        && mp == actor.vitals.maximum.mp
        && profile.spells[3] == 7709
    {
        return Ok(Some(EnemyAction::Spell {
            spell_id: 7709,
            target: None,
        }));
    }
    let select = |area: bool, hp: i32| {
        // 0x4f7500 filters sealed casters during ordinary selection.
        if magic_blocked {
            return None;
        }
        data.and_then(|data| select_offensive_spell(profile, data, mp, area, hp))
    };
    let single = |slot, hp, rng: &mut CombatRng| {
        // 0x4d9ba0 checks current HP before the single-target selector.
        if hp <= 0 {
            return None;
        }
        let chosen = select(false, hp)?;
        // Only 0x4d9ba0 translates the winning single-target ID. The
        // replacement is already fixed when the order starts preparing.
        let spell_id = if chosen == POISON_SELECTOR {
            POISON_CHOICES[rng.next_u15() as usize % POISON_CHOICES.len()]
        } else {
            chosen
        };
        Some(EnemyAction::Spell {
            spell_id,
            target: Some(slot),
        })
    };
    if control == Some(Control::Confused) {
        // 0x4d8580 samples a present slot before choosing an operation.
        // Fallen actors still terminate the search. A failed choice is final.
        let mut slot = source;
        for _ in 0..512 {
            slot = rng.next_u15() as usize % ACTOR_SLOTS;
            if slot != source && actors[slot].is_some() {
                break;
            }
        }
        let Some(target) = &actors[slot] else {
            return Ok(None);
        };
        let enabled = target.vitals.enabled;
        let single_order = |spell_id| EnemyAction::Spell {
            spell_id,
            target: Some(slot),
        };
        let group_order = |spell_id| EnemyAction::Spell {
            spell_id,
            target: None,
        };
        return Ok(match rng.next_u15() % 8 {
            1 => recovery(2, 0).map(group_order),
            2 if enabled => {
                recovery(1, target.vitals.maximum.hp - target.vitals.current.hp).map(single_order)
            }
            4 if average_hp != 0 => select(true, average_hp).map(group_order),
            5 if enabled => single(slot, target.vitals.current.hp, rng),
            0 | 3 | 6 | 7
                if enabled && source != slot && at_rest[slot] && !target.fire_hidden() =>
            {
                Some(EnemyAction::Physical { target: slot })
            }
            _ => None,
        });
    }
    // The original samples each slot in order, including absent slots, rather
    // than choosing uniformly among living party members.
    let mut start = ACTOR_SLOTS;
    for (slot, actor) in actors.iter().enumerate() {
        if rng.next_u15() % 3 == 1 && actor.is_some() {
            start = slot;
            break;
        }
    }
    if start == 10 {
        start = 0;
    }
    for (slot, actor) in actors.iter().enumerate().skip(start) {
        let Some(actor) = actor else { continue };
        // 0x4d71e0 / 0x4d7820 / 0x4d7ef0 test +247 only during the scan,
        // after the start roll. This leaves area masks and confusion intact.
        // 0x4ed010 checks +241 and +242. Finishing an escape sets +598
        // but keeps these bytes, so single-target proposals can still occur.
        if !actor.vitals.enabled || skip[slot] {
            continue;
        }
        // The critical tree tries an ordinary hit before any spell attempt.
        // The first berserk roll is gated by a cached attack score.
        // Same-side slots retain 100 and cannot pass this early check.
        if berserk && slot >= 5 {
            rng.next_u15();
        }
        if critical && slot < 5 && at_rest[slot] && !actor.fire_hidden() {
            return Ok(Some(EnemyAction::Physical { target: slot }));
        }
        // 0x4d94f0 / 0x4d9920. A successful recovery preempts the
        // support rolls. Mild injuries stay in the same band as full HP.
        let wounded = slot >= 5 && priorities.wounded[slot];
        if group_heal && let Some(spell_id) = recovery(2, 0) {
            return Ok(Some(EnemyAction::Spell {
                spell_id,
                target: None,
            }));
        }
        if wounded
            && let Some(spell_id) = recovery(1, actor.vitals.maximum.hp - actor.vitals.current.hp)
        {
            return Ok(Some(EnemyAction::Spell {
                spell_id,
                target: Some(slot),
            }));
        }
        // 0x4d8090 -> 0x4d80a4. On reaching its own slot the critical
        // caster can use group healing even if it is the only injured unit.
        if critical
            && slot == source
            && let Some(spell_id) = recovery(2, 0)
        {
            return Ok(Some(EnemyAction::Spell {
                spell_id,
                target: None,
            }));
        }
        if slot >= 5 && priorities.harmful[slot] {
            // 0x4dadd0 asks for the first harmful flag. 0x4f3dc0 tests
            // slot zero's enabled byte even when scanning an enemy ally.
            if rng.next_u15() % 1024 < 512
                && let Some(control) = priorities.control[slot]
                && let Some((spell_id, status)) = cleanse
                && status
                    .clears()
                    .is_some_and(|range| range.contains(&control))
            {
                return Ok(Some(EnemyAction::Spell {
                    spell_id,
                    target: Some(slot),
                }));
            }
        }
        if party_needs_area_action {
            // The cached area attempt draws even if no eligible spell exists.
            let roll = rng.next_u15() % 1024;
            if roll < if healthy { 379 } else { 256 } && average_hp != 0 {
                if let Some(spell_id) = select(true, average_hp) {
                    return Ok(Some(EnemyAction::Spell {
                        spell_id,
                        target: None,
                    }));
                }
            }
            // 0x4d7513 / 0x4d7b53 / 0x4d81e9. A B-model caster rolls
            // again even when the first roll skipped the area attempt.
            // The optional 0x4014f0 callback always returns false.
            if boss_model {
                rng.next_u15();
            }
        }
        if slot < 5 {
            // A 15%/10% casting attempt prefers area, then single-target,
            // before physical fallback. Unavailable casting still draws.
            let roll = rng.next_u15() % 1024;
            if roll < if healthy { 154 } else { 102 } {
                if average_hp != 0 {
                    if let Some(spell_id) = select(true, average_hp) {
                        return Ok(Some(EnemyAction::Spell {
                            spell_id,
                            target: None,
                        }));
                    }
                }
                if let Some(order) = single(slot, actor.vitals.current.hp, rng) {
                    return Ok(Some(order));
                }
            }
        }
        // 0x4d7681 / 0x4d76f8. Only the healthy tree tries this branch.
        // The scanned ally (including self) remains the target.
        if slot >= 5 && healthy && rng.next_u15() % 1024 < 307 {
            // 0x4d9e20 checks HP after both chance rolls, before 0x4f5330.
            if rng.next_u15() % 1024 < 307
                && !magic_blocked
                && actor.vitals.current.hp > 0
                && let Some(data) = data
                && let Some(index) = select_support_slot(profile, data, mp, rng, actors)
            {
                // A filtered spell must not donate its chance to a different
                // spell. In particular 7389 has both 213 and 244.
                let spell_id = profile.spells[index];
                return Ok((spell_id != 0).then_some(EnemyAction::Spell {
                    spell_id,
                    target: Some(slot),
                }));
            }
        }
        // The second 19 check draws even on the caster's own slot.
        if (slot < 5 || (berserk && rng.next_u15() % 10 >= 8))
            && source != slot
            && at_rest[slot]
            && !actor.fire_hidden()
        {
            return Ok(Some(EnemyAction::Physical { target: slot }));
        }
    }
    Ok(None)
}

/// 0x4f4da0 ranks kind 3 even when its base HP effect is zero.
fn select_recovery_spell(
    profile: &EnemyAiProfile,
    data: &StatsData,
    mp: i32,
    mode: u8,
    missing: i32,
    cleanse: Option<u32>,
) -> Option<u32> {
    profile
        .spells
        .iter()
        .filter_map(|&id| data.magic(id))
        .filter(|spell| {
            spell.target_mode == mode
                && spell.mp_cost <= mp
                && (enemy_hp_recovery(spell) || Some(spell.id) == cleanse)
        })
        .min_by_key(|spell| (i32::from(spell.resource_amounts[0]) - missing).unsigned_abs())
        .map(|spell| spell.id)
}

/// The five selector calls used in 4d9920, 4d9ba0 and 4d9e20.
#[cfg(test)]
pub(super) fn probe_selectors(
    profile: &EnemyAiProfile,
    data: &StatsData,
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    mp: i32,
    amount: i32,
) -> [u32; 5] {
    let cleanse = profile
        .spells
        .iter()
        .filter_map(|&id| data.magic(id))
        .find_map(|spell| {
            let status = SpellStatus::from_magic(spell)?;
            (spell.mp_cost <= mp && status.clears().is_some()).then_some(spell.id)
        });
    let mut rng = CombatRng::new(1);
    [
        select_recovery_spell(profile, data, mp, 1, amount, cleanse).unwrap_or(0),
        select_recovery_spell(profile, data, mp, 2, amount, cleanse).unwrap_or(0),
        select_offensive_spell(profile, data, mp, false, amount).unwrap_or(0),
        select_offensive_spell(profile, data, mp, true, amount).unwrap_or(0),
        select_support_slot(profile, data, mp, &mut rng, actors)
            .map_or(0, |index| profile.spells[index]),
    ]
}

/// 0x4d9e20 calls 0x4f5330 with area=false. Retain authored order and
/// duplicate slots. Even a single eligible spell consumes the selection roll.
fn select_support_slot(
    profile: &EnemyAiProfile,
    data: &StatsData,
    mp: i32,
    rng: &mut CombatRng,
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
) -> Option<usize> {
    let mut candidates = [0; 4];
    let mut count = 0;
    let authored = data.combat_role(profile.role_id);
    for (index, &available) in profile.spells.iter().enumerate() {
        let id = if available == 0 {
            authored.map_or(0, |role| role.spells[index])
        } else {
            available
        };
        if let Some(spell) = data.magic(id)
            && spell.kind == 1 && spell.target_mode == 1 && spell.mp_cost <= mp
            && spell.prerequisite == -1 && spell.qi_cost == 0
            // 0x4f7500 excludes 7710 before the support selection roll.
            && (id != enemy_effects::CALL_ALLIES || enemy_effects::can_call(actors))
        {
            candidates[count] = index;
            count += 1;
        }
    }
    (count > 0).then(|| candidates[rng.next_u15() as usize % count])
}

/// Native 0x4f5070: nearest signed base effect to requested HP, first tie wins.
/// Affordability compares raw MP cost, even when spending discounts exist.
fn select_offensive_spell(
    profile: &EnemyAiProfile,
    data: &StatsData,
    mp: i32,
    area: bool,
    hp: i32,
) -> Option<u32> {
    let mut best = None;
    let mut distance = i32::MAX;
    for &id in profile.spells.iter().filter(|&&id| id != 0) {
        let spell = data.magic(id).unwrap();
        if spell.kind != 2 || spell.target_mode != if area { 4 } else { 3 } || spell.mp_cost > mp {
            continue;
        }
        let delta = i32::from(spell.base_effect)
            .wrapping_abs()
            .wrapping_sub(hp.wrapping_abs())
            .wrapping_abs();
        if delta < distance {
            distance = delta;
            best = Some(id);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::states::stats::{Attributes, Resources};

    fn actor() -> PhysicalActor {
        let mut actor = PhysicalActor::new(
            20,
            Attributes {
                hp: 100,
                qi: 100,
                mp: 100,
                attack: 30,
                defense: 10,
                speed: 3,
                luck: 2,
                ..Default::default()
            },
            Resources {
                hp: 100,
                qi: 0,
                mp: 0,
            },
        );
        actor.normal_attack = 924;
        actor
    }

    fn profile() -> EnemyAiProfile {
        EnemyAiProfile {
            role_id: 701,
            spells: [0; 4],
            uses_items: false,
        }
    }

    #[test]
    fn tianyaohuang_call_requires_free_slots_before_the_support_selection_draw() {
        use crate::openpal3::loaders::stats::test_data_with_magic;
        use fileformats::pal3::gdb::MagicDefinition;

        let profile = EnemyAiProfile {
            role_id: 720,
            spells: [252, 7710, 0, 0],
            uses_items: false,
        };
        let data = test_data_with_magic(&[
            MagicDefinition {
                id: 252,
                kind: 2,
                target_mode: 4,
                mp_cost: 35,
                prerequisite: -1,
                base_effect: -90,
                ..Default::default()
            },
            MagicDefinition {
                id: 7710,
                kind: 1,
                target_mode: 1,
                special_effect: 29,
                mp_cost: 20,
                prerequisite: -1,
                ..Default::default()
            },
        ]);
        // Cube 1.04, seed 12. Both initial physical proposals fail at distance 14.
        let call = Some(EnemyAction::Spell {
            spell_id: 7710,
            target: Some(10),
        });
        for (hp, mp, ally, expected, draws, state) in [
            (8000, 300, None, call, 16, 1_793_743_260),
            (4000, 20, None, call, 16, 1_793_743_260),
            (8000, 19, None, None, 15, 1_618_711_309),
            (3999, 300, None, None, 13, 2_453_231_291),
            (8000, 300, Some(true), None, 16, 1_793_743_260),
            (8000, 300, Some(false), call, 16, 1_793_743_260),
        ] {
            let mut actors = std::array::from_fn(|_| None);
            for (slot, hp) in [(0, 300), (1, 240)] {
                let mut member = actor();
                member.vitals.current.hp = hp;
                member.vitals.maximum.hp = hp;
                actors[slot] = Some(member);
            }
            if let Some(enabled) = ally {
                let mut unit = actor();
                unit.vitals.enabled = enabled;
                if !enabled {
                    unit.vitals.current.hp = 0;
                }
                actors[8] = Some(unit);
            }
            let mut caster = actor();
            caster.role_id = Some(720);
            caster.boss_model = true;
            caster.vitals.maximum.hp = 8000;
            caster.vitals.maximum.mp = 300;
            caster.vitals.current.hp = hp;
            caster.vitals.current.mp = mp;
            actors[10] = Some(caster);
            let mut rng = CombatRng::new(12);
            let rest = std::array::from_fn(|slot| slot >= 5);
            assert_eq!(
                choose_offensive_action(&actors, 10, &profile, &mut rng, rest, &data),
                Ok(expected)
            );
            assert_eq!((rng.draws(), rng.state()), (draws, state));
        }
    }

    #[test]
    fn zhonglou_full_mp_priority_precedes_normal_area_selection() {
        use crate::openpal3::loaders::stats::test_data_with_magic;
        use fileformats::pal3::gdb::MagicDefinition;

        let profile = EnemyAiProfile {
            role_id: 739,
            spells: [247, 246, 0, 7709],
            uses_items: false,
        };
        let spells = [(247, 40, -180), (246, 36, -180), (7709, 80, -360)];
        let data = test_data_with_magic(&spells.map(|(id, mp_cost, base_effect)| MagicDefinition {
            id,
            kind: 2,
            target_mode: 4,
            base_effect,
            mp_cost,
            prerequisite: -1,
            ..Default::default()
        }));
        for (hp, mp, party_hp, expected, draws) in [
            (17500, 500, 300, 7709, 0),
            (17499, 500, 300, 247, 2),
            (35000, 499, 300, 247, 2), // Average 270, tie goes to the first spell.
            (35000, 499, 302, 7709, 2),
            (35000, 39, 300, 246, 2),
        ] {
            let mut actors = std::array::from_fn(|_| None);
            for (slot, value) in [(0, party_hp), (1, 240)] {
                let mut unit = actor();
                unit.vitals.current.hp = value;
                unit.vitals.maximum.hp = value;
                actors[slot] = Some(unit);
            }
            let mut boss = actor();
            boss.role_id = Some(739);
            boss.vitals.maximum.hp = 35000;
            boss.vitals.maximum.mp = 500;
            boss.vitals.current.hp = hp;
            boss.vitals.current.mp = mp;
            actors[10] = Some(boss);
            let mut rng = CombatRng::new(7);
            let result = choose_offensive_action(&actors, 10, &profile, &mut rng, [true; 11], &data);
            assert_eq!(result, Ok(Some(EnemyAction::Spell { spell_id: expected, target: None })));
            assert_eq!(rng.draws(), draws);
        }
    }

    #[test]
    fn a_fled_enemy_does_not_block_the_remaining_enemies() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        let mut fled = actor();
        fled.vitals.removed = true;
        actors[6] = Some(fled);
        let mut rng = CombatRng::new(6);
        assert_eq!(choose_noncasting_physical(&actors, 5, &profile(), &mut rng), Ok(Some(0)));
        assert_eq!(choose_noncasting_physical(&actors, 6, &profile(), &mut rng), Err(AiError::InvalidActor));
    }

    #[test]
    fn enemy_recovery_targets_a_wounded_ally_only_when_affordable() {
        use crate::openpal3::loaders::stats::test_data_with_magic;
        use fileformats::pal3::gdb::MagicDefinition;

        let mut warm_mist = MagicDefinition {
            id: 202,
            kind: 3,
            target_mode: 1,
            mp_cost: 6,
            prerequisite: -1,
            ..Default::default()
        };
        warm_mist.resource_amounts[0] = 40;
        let data = test_data_with_magic(&[warm_mist]);
        let mut profile = profile();
        profile.spells[0] = 202;
        let mut actors = std::array::from_fn(|_| None);
        for slot in [0, 5, 6] {
            actors[slot] = Some(actor());
        }
        actors[0].as_mut().unwrap().vitals.current.hp = 80;
        actors[6].as_mut().unwrap().vitals.current.hp = 40;
        actors[5].as_mut().unwrap().vitals.current.mp = 6;
        let decide = |actors: &[Option<PhysicalActor>; ACTOR_SLOTS]| {
            choose_offensive_action(actors, 5, &profile, &mut CombatRng::new(0), [true; ACTOR_SLOTS], &data)
        };
        assert_eq!(decide(&actors), Ok(Some(EnemyAction::Spell { spell_id: 202, target: Some(6) })));
        actors[5].as_mut().unwrap().vitals.current.mp = 5;
        assert_eq!(decide(&actors), Ok(None));
        actors[5].as_mut().unwrap().vitals.current.mp = 6;
        actors[6].as_mut().unwrap().vitals.current.hp = 60;
        assert_eq!(decide(&actors), Ok(None));
    }

    #[test]
    fn native_no_decision_keeps_a_ready_enemy_waiting_instead_of_always_attacking() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        let mut rng = CombatRng::new(0);
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Ok(None)
        );
        assert_eq!(rng.draws(), 8);
        let mut rng = CombatRng::new(6);
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Ok(Some(0))
        );
        assert_eq!(rng.draws(), 2);
    }

    #[test]
    fn unsupported_decision_trees_do_not_mutate_rng_or_resources() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        let mut rng = CombatRng::new(1);
        let before = rng;
        let mut caster = profile();
        caster.spells[0] = 210;
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &caster, &mut rng),
            Err(AiError::UnsupportedCasting)
        );
        actors[0].as_mut().unwrap().unsupported_equipment = true;
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Err(AiError::UnsupportedEquipment)
        );
        actors[0].as_mut().unwrap().unsupported_equipment = false;
        actors[5].as_mut().unwrap().vitals.current.hp = 101;
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Err(AiError::InvalidVitals)
        );
        assert_eq!(rng, before);
        assert_eq!(actors[0].as_ref().unwrap().vitals.current.hp, 100);
    }

    #[test]
    fn quarter_health_boundary_changes_priority_without_forcing_an_attack() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        for (hp, draws) in [(50, 2), (25, 2), (24, 1), (1, 1)] {
            actors[5].as_mut().unwrap().vitals.current.hp = hp;
            let mut rng = CombatRng::new(6);
            assert_eq!(
                choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
                Ok(Some(0))
            );
            assert_eq!(rng.draws(), draws);
        }
        let mut rng = CombatRng::new(0);
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Ok(None)
        );
    }

    #[test]
    fn dead_present_party_members_affect_the_area_attempt_but_are_not_targets() {
        let mut actors = std::array::from_fn(|_| None);
        let mut wounded = actor();
        wounded.vitals.current.hp = 49;
        actors[0] = Some(wounded);
        let mut dead = actor();
        dead.vitals.current.hp = 0;
        dead.vitals.enabled = false;
        actors[1] = Some(dead);
        actors[5] = Some(actor());
        let mut rng = CombatRng::new(6);
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Ok(Some(0))
        );
        assert_eq!(rng.draws(), 3);
        actors[5].as_mut().unwrap().vitals.current.hp = 24;
        let mut rng = CombatRng::new(6);
        assert_eq!(
            choose_noncasting_physical(&actors, 5, &profile(), &mut rng),
            Ok(Some(0))
        );
        assert_eq!(rng.draws(), 1);
    }

    #[test]
    fn moving_targets_keep_native_attempt_draws_and_fall_through_to_resting_targets() {
        let mut actors = std::array::from_fn(|_| None);
        for slot in [0, 1, 2, 5] {
            actors[slot] = Some(actor());
        }
        for (hp, draws, no_target_draws) in [(100, 3, 6), (49, 5, 8), (24, 3, 8)] {
            for actor in actors.iter_mut().flatten() {
                actor.vitals.current.hp = hp;
            }
            let mut rest = [true; ACTOR_SLOTS];
            rest[0] = false;
            let mut rng = CombatRng::new(6);
            assert_eq!(
                choose_noncasting_physical_with_rest(&actors, 5, &profile(), &mut rng, rest),
                Ok(Some(1))
            );
            assert_eq!(rng.draws(), draws);
            rest[..3].fill(false);
            let mut rng = CombatRng::new(6);
            assert_eq!(
                choose_noncasting_physical_with_rest(&actors, 5, &profile(), &mut rng, rest),
                Ok(None)
            );
            assert_eq!(rng.draws(), no_target_draws);
        }
    }

    #[test]
    #[ignore = "requires PAL3_AI_ORACLE"]
    fn original_noncasting_health_bands_match_proposals_and_rng() {
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct Actor {
            hp: i32,
            max_hp: i32,
            enabled: bool,
            #[serde(default = "default_rest")]
            at_rest: bool,
        }
        #[derive(Deserialize)]
        struct ResultState {
            proposal: Option<[i32; 4]>,
            returned: u8,
            seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Case {
            actors: [Option<Actor>; ACTOR_SLOTS],
            source: usize,
            seed: u32,
            result: ResultState,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        fn default_rest() -> bool {
            true
        }
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_AI_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty());
        for (index, case) in oracle.cases.iter().enumerate() {
            let actors = std::array::from_fn(|slot| {
                case.actors[slot].as_ref().map(|a| {
                    let mut result = actor();
                    result.vitals.current.hp = a.hp;
                    result.vitals.maximum.hp = a.max_hp;
                    result.vitals.enabled = a.enabled;
                    result
                })
            });
            let mut rng = CombatRng::new(case.seed);
            let rest = std::array::from_fn(|slot| {
                case.actors[slot].as_ref().is_none_or(|actor| actor.at_rest)
            });
            let choice = choose_noncasting_physical_with_rest(
                &actors,
                case.source,
                &profile(),
                &mut rng,
                rest,
            )
            .unwrap();
            assert_eq!(
                choice.map(|target| [0x103, 0, case.source as i32, target as i32]),
                case.result.proposal,
                "native decision {index}"
            );
            assert_eq!(
                (choice.is_some() as u8, rng.state(), rng.draws()),
                (case.result.returned, case.result.seed, case.result.draws),
                "native RNG {index}"
            );
        }
        eprintln!(
            "Compared {} native non-casting AI decisions",
            oracle.cases.len()
        );
    }

    #[test]
    fn unsupported_known_spell_categories_do_not_advance_rng() {
        use fileformats::pal3::gdb::MagicDefinition;
        let data = crate::openpal3::loaders::stats::test_data_with_magic(&[MagicDefinition {
            id: 206,
            kind: 1,
            target_mode: 1,
            prerequisite: -1,
            ..Default::default()
        }]);
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        let mut profile = profile();
        profile.spells[0] = 206;
        let mut rng = CombatRng::new(6);
        let before = rng;
        assert_eq!(
            choose_offensive_action(&actors, 5, &profile, &mut rng, [true; ACTOR_SLOTS], &data),
            Err(AiError::UnsupportedSpellKind)
        );
        assert_eq!(rng, before);
    }

    #[test]
    fn offensive_selection_uses_first_nearest_effect_and_raw_mana_cost() {
        use fileformats::pal3::gdb::MagicDefinition;
        let data = crate::openpal3::loaders::stats::test_data_with_magic(&[
            MagicDefinition {
                id: 207,
                kind: 2,
                target_mode: 3,
                mp_cost: 20,
                base_effect: -40,
                prerequisite: -1,
                ..Default::default()
            },
            MagicDefinition {
                id: 215,
                kind: 2,
                target_mode: 3,
                mp_cost: 20,
                base_effect: -60,
                prerequisite: -1,
                ..Default::default()
            },
        ]);
        let mut profile = profile();
        profile.spells = [207, 215, 0, 0];
        assert_eq!(
            select_offensive_spell(&profile, &data, 20, false, 50),
            Some(207)
        );
        assert_eq!(select_offensive_spell(&profile, &data, 19, false, 50), None);
    }

    #[test]
    #[ignore = "requires PAL3_OFFENSIVE_AI_ORACLE and original assets"]
    fn native_offensive_ai_matches_spell_targets_and_rng() {
        use common::store_ext::StoreExt2;
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct Actor {
            hp: i32,
            max_hp: i32,
            enabled: bool,
            at_rest: bool,
        }
        #[derive(Deserialize)]
        struct ResultState {
            proposal: Option<[i32; 4]>,
            returned: u8,
            seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Case {
            role_id: u32,
            mp: i32,
            actors: [Option<Actor>; ACTOR_SLOTS],
            source: usize,
            seed: u32,
            result: ResultState,
            #[serde(default)]
            poisons: Vec<(usize, usize)>,
            #[serde(default)]
            elements: Vec<(usize, [u32; 5])>,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_OFFENSIVE_AI_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty());
        for (index, case) in oracle.cases.iter().enumerate() {
            let mut actors = std::array::from_fn(|slot| {
                case.actors[slot].as_ref().map(|input| {
                    let mut result = actor();
                    result.vitals.current.hp = input.hp;
                    result.vitals.maximum.hp = input.max_hp;
                    result.vitals.enabled = input.enabled;
                    result
                })
            });
            actors[case.source].as_mut().unwrap().vitals.current.mp = case.mp;
            for &(slot, elements) in &case.elements {
                actors[slot].as_mut().unwrap().element_table = elements;
            }
            for &(slot, poison) in &case.poisons {
                actors[slot]
                    .as_mut()
                    .unwrap()
                    .poison
                    .set(poison - 1, true, false, false);
            }
            let rest =
                std::array::from_fn(|slot| case.actors[slot].as_ref().is_none_or(|a| a.at_rest));
            let profile = EnemyAiProfile::from_role(data.combat_role(case.role_id).unwrap());
            let mut rng = CombatRng::new(case.seed);
            let choice =
                choose_offensive_action(&actors, case.source, &profile, &mut rng, rest, &data)
                    .unwrap();
            let proposal = choice.map(|action| match action {
                EnemyAction::Physical { target } => [0x103, 0, case.source as i32, target as i32],
                EnemyAction::Spell { spell_id, target } => [
                    0x105,
                    spell_id as i32,
                    case.source as i32,
                    target.map_or(-1, |t| t as i32),
                ],
            });
            assert_eq!(proposal, case.result.proposal, "native caster {index}");
            assert_eq!(
                (choice.is_some() as u8, rng.state(), rng.draws()),
                (case.result.returned, case.result.seed, case.result.draws),
                "native caster RNG {index}"
            );
        }
        eprintln!(
            "Compared {} native offensive-caster decisions",
            oracle.cases.len()
        );
    }
}
