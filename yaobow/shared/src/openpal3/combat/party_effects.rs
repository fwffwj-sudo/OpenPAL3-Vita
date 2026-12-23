//! PAL3 1.04 party packets not covered by the ordinary elemental attack path.
//! Admission reads the live bag and wallet. Resolution uses the captured slots,
//! then pays once, even if no individual recipient passed the hit checks.
use super::*;
use crate::openpal3::combat::magic::vary_spell_value;
use fileformats::pal3::gdb::MagicDefinition;

#[cfg(test)]
#[path = "party_admission_tests.rs"]
mod party_admission_tests;
#[path = "party_menu.rs"]
pub(in crate::openpal3::combat) mod party_menu;
#[cfg(test)]
#[path = "party_repeat_tests.rs"]
mod party_repeat_tests;
#[path = "party_techniques.rs"]
mod party_techniques;

const GU: u32 = 6113;

/// Only the shapes observed in PAL3. In particular PAL3A reuses some skill
/// numbers for different purposes, and 2201..2224 use a separate dispatcher.
pub(in crate::openpal3::combat) fn supports_party_extra(spell: &MagicDefinition) -> bool {
    let (kind, mode, special) = match spell.id {
        303 | 313 | 323 | 330 => (1, 1, 0),
        302 | 307 | 317 | 318 | 326..=328 => (3, 1, 0),
        320 | 324 => (3, 2, 0),
        4101 => (0, 3, 16),
        4102 | 4204 => (0, 2, 0),
        4103 | 4205 | 4401 | 4501 | 4502 | 4505 => (0, 3, 0),
        4104 | 4106 | 4301..=4303 | 4305 | 4403 | 4405 | 4503 | 4504 => (0, 4, 0),
        4105 | 4202 | 4203 | 4404 => (0, 1, 0),
        4201 => (0, 3, 17),
        4304 => (0, 3, 18),
        4402 => (0, 3, 19),
        _ => return false,
    };
    let prerequisite = match spell.id {
        4102 | 4305 => 10,
        4401..=4405 => 16,
        _ => -1,
    };
    (spell.kind, spell.target_mode, spell.special_effect) == (kind, mode, special)
        && spell.prerequisite == prerequisite
        && spell.mp_cost >= 0
        && spell.qi_cost >= 0
        && spell.resource_amounts[1] == 0
        && (spell.id == 4304 || spell.resource_amounts[2] == 0)
        && spell.resource_amounts[3..].iter().all(|&n| n == 0)
        && spell.resource_modes[0] == u8::from(matches!(spell.id, 326 | 4202))
        && spell.resource_modes[1..].iter().all(|&n| n == 0)
        && spell
            .conditions
            .iter()
            .enumerate()
            .all(|(index, &request)| {
                request == 0
                    || match request {
                        1 => matches!(index + 1, 6..=19 | 23),
                        2 => matches!(index + 1, 1..=5 | 14..=19 | 21..=23 | 25),
                        _ => false,
                    }
            })
}

impl BattleState {
    /// 0x4f7820. An in-range anchor succeeds unconditionally, even when
    /// the slot is now absent. Only an invalid anchor falls back to the
    /// captured mask. This check neither rewrites it nor rechecks HP.
    pub(in crate::openpal3::combat) fn packet_has_target(
        &self,
        anchor: Option<usize>,
        mask: [bool; ACTOR_SLOTS],
    ) -> bool {
        anchor.is_some_and(|i| i < ACTOR_SLOTS)
            || mask.iter().enumerate().any(|(i, &on)| {
                on && self.actor(i).is_some_and(|actor| {
                    actor.vitals.enabled && !actor.vitals.removed && !actor.escaping
                })
            })
    }

    /// 0x4fd3d0 copies the visible selection into the manual packet.
    /// 0x4f0830 belongs to automatic, retargeted and sword packets only.
    pub(in crate::openpal3::combat) fn manual_spell_targets(
        &self,
        spell: &MagicDefinition,
    ) -> [bool; ACTOR_SLOTS] {
        std::array::from_fn(|i| {
            self.actor(i).is_some_and(|actor| {
                match spell.target_mode {
                    // 0x4f6cd0 skips the disabled-slot filter for a reviver.
                    1 | 2 => i < 5 && (actor.vitals.enabled || spell.conditions[24] == 2),
                    // 0x4eecb0 permits 4401 alone to select a hidden enemy.
                    3 | 4 => {
                        i >= 5
                            && actor.vitals.enabled
                            && !actor.escaping
                            && !actor.vitals.removed
                            && (!actor.fire_hidden() || spell.id == 4401)
                    }
                    _ => false,
                }
            })
        })
    }

    /// 0x4d9130 checks +0c first, including an anchor left on a group by
    /// a previous retarget. 0x4f0640 checks the mask only for an absent
    /// anchor. A single surviving member keeps the entire original mask.
    fn keep_repeat_target(
        &self,
        selected: Option<usize>,
        previous: [bool; ACTOR_SLOTS],
        force: bool,
    ) -> bool {
        if force {
            return false;
        }
        let valid = |i| {
            self.actor(i)
                .is_some_and(|a| a.vitals.current.hp > 0 && !a.vitals.removed)
        };
        match selected.filter(|&i| i < ACTOR_SLOTS) {
            Some(i) => valid(i),
            None => previous.iter().enumerate().any(|(i, &on)| on && valid(i)),
        }
    }

    /// 0x4f3ad0 compares current HP, not the fraction used by 0x4d8f20.
    /// It ignores hidden status and can select a still-enabled zero HP slot.
    fn lowest_repeat_target(&self, enemies: bool) -> Option<usize> {
        let side = if enemies { 5..ACTOR_SLOTS } else { 0..5 };
        side.filter_map(|i| {
            let actor = self.actor(i)?;
            let v = &actor.vitals;
            (v.enabled && !v.removed && !actor.escaping && v.current.hp < i32::MAX)
                .then_some((i, v.current.hp))
        })
        .min_by_key(|&(_, hp)| hp)
        .map(|(i, _)| i)
    }

    pub(super) fn repeat_action_targets(
        &self,
        enemies: bool,
        scope: u8,
        selected: Option<usize>,
        previous: [bool; ACTOR_SLOTS],
        force: bool,
    ) -> (Option<usize>, [bool; ACTOR_SLOTS]) {
        let selected = selected.filter(|&i| i < ACTOR_SLOTS);
        if self.keep_repeat_target(selected, previous, force) {
            return (selected, previous);
        }
        let anchor = self.lowest_repeat_target(enemies);
        let mask = std::array::from_fn(|i| {
            matches!(scope, 2 | 4)
                && (i >= 5) == enemies
                && self.actor(i).is_some_and(|a| !a.vitals.removed)
        });
        (anchor, mask)
    }

    /// A failed 0x4f7500 triggers the physical fallback. A valid spell
    /// without a live target still queues with anchor -1 and possibly a mask.
    pub(in crate::openpal3::combat) fn repeat_spell_targets(
        &self,
        source: usize,
        spell: &MagicDefinition,
        magic: &MagicState,
        selected: Option<usize>,
        previous: [bool; ACTOR_SLOTS],
        force: bool,
    ) -> Option<(Option<usize>, [bool; ACTOR_SLOTS])> {
        let actor = self.actor(source)?;
        let v = &actor.vitals;
        if source >= 5
            || !v.enabled
            || v.removed
            || !spell.usable_by[source]
            || !matches!(spell.kind, 0..=3)
            || !matches!(spell.target_mode, 1..=4)
            || self
                .party_magic
                .as_ref()
                .unwrap_or(magic)
                .progress(source as i32, spell.id)
                .is_none()
            || !self.party_extra_available(source, spell)
            || if spell.kind == 0 {
                v.current.qi < spell.qi_cost
            } else {
                actor.silenced() || v.current.mp < spell.mp_cost
            }
        {
            return None;
        }
        Some(self.repeat_action_targets(
            spell.target_mode > 2,
            spell.target_mode,
            selected,
            previous,
            force,
        ))
    }

    /// True requests 0x4ef980 to rebuild the weapon pattern. False keeps the
    /// previous mask and its anchor, even if it was a multi-hit group.
    pub(in crate::openpal3::combat) fn repeat_attack_target(
        &self,
        selected: Option<usize>,
        previous: [bool; ACTOR_SLOTS],
        force: bool,
    ) -> (Option<usize>, bool) {
        if self.keep_repeat_target(selected, previous, force) {
            (selected.filter(|&i| i < ACTOR_SLOTS), false)
        } else {
            (self.lowest_repeat_target(true), true)
        }
    }

    /// 0x4d8f20 selects first, then 0x4d9740 makes a single attempt. Do not
    /// prefilter hidden, away, removed or shielded actors at this step.
    pub(in crate::openpal3::combat) fn fallback_attack_target(&mut self) -> Option<usize> {
        let mut count = 0;
        let mut best = 1.1f32;
        let mut selected = None;
        for i in 5..ACTOR_SLOTS {
            let Some(actor) = self.actor(i).filter(|a| a.vitals.enabled) else {
                continue;
            };
            count += 1;
            // FILD, FSTP current HP to f32, divide by integer maximum on
            // x87, compare *before* rounding the new best back to f32.
            let ratio =
                f64::from(actor.vitals.current.hp as f32) / f64::from(actor.vitals.maximum.hp);
            if ratio < f64::from(best) || ratio.is_nan() || best.is_nan() {
                selected = Some(i);
                best = ratio as f32;
            }
        }
        if selected.is_some() || count == 0 {
            return selected;
        }
        let threshold = native_integer((100 / count) as f32 * 10.24f32) as u32;
        (5..ACTOR_SLOTS).find(|&i| {
            self.actors[i].as_ref().is_some_and(|a| a.vitals.enabled)
                && self.rng.next_u15() & 1023 < threshold
        })
    }

    /// 0x4f7200 supplements the ordinary learned/MP/Qi checks. 4102 checks
    /// the full party price here, but 0x4f2910 only charges the last result.
    pub(in crate::openpal3::combat) fn party_extra_available(
        &self,
        source: usize,
        spell: &MagicDefinition,
    ) -> bool {
        if !supports_party_extra(spell) {
            return true;
        }
        if source >= 5
            || self
                .actor(source)
                .is_none_or(|a| !a.vitals.enabled || a.vitals.removed)
        {
            return false;
        }
        self.party_extra_resources(spell)
    }

    /// The menu asks 0x4f7200 directly. Removed casters are rejected by
    /// the outer submission gate, not when a row is painted.
    fn party_extra_resources(&self, spell: &MagicDefinition) -> bool {
        match spell.prerequisite {
            10 if spell.id == 4102 => {
                let count = self.actors[..5]
                    .iter()
                    .flatten()
                    .filter(|a| a.vitals.enabled && !a.vitals.removed)
                    .count() as i32;
                self.money >= spell.prerequisite_value
                    && self.money >= self.party_gold_heal().wrapping_mul(count)
            }
            10 => self.money >= spell.prerequisite_value.max(1000),
            16 => self.item_bag.ingredient_present(GU),
            _ => true,
        }
    }

    fn party_gold_heal(&self) -> i32 {
        self.actor(0)
            .map_or(0, |a| a.level)
            .wrapping_mul(2)
            .wrapping_add(40)
    }

    pub(super) fn party_extra_targets(
        &self,
        spell: &MagicDefinition,
    ) -> Option<[bool; ACTOR_SLOTS]> {
        if !supports_party_extra(spell) {
            return None;
        }
        let allies = spell.target_mode <= 2;
        let group = matches!(spell.target_mode, 2 | 4);
        Some(std::array::from_fn(|slot| {
            (slot < 5) == allies
                && self.actor(slot).is_some_and(|a| {
                    let v = &a.vitals;
                    // 0x4f0830 captures presence, including disabled and full slots.
                    !v.removed
                        && (group
                            || if spell.conditions[24] == 2 {
                                !v.enabled && v.current.hp == 0
                            } else {
                                v.enabled && v.current.hp > 0
                            })
                })
        }))
    }

    /// 0x4ee990 -> 0x4f98b0 case 1. Only nine standard skills have the
    /// accuracy byte 1. Others have 100 and bypass both accuracy draws.
    fn party_skill_hits(&mut self, source: usize, target: usize, id: u32) -> bool {
        if !matches!(
            id,
            4101 | 4103 | 4104 | 4301 | 4302 | 4402 | 4403 | 4501 | 4502
        ) {
            return true;
        }
        let chance = self.party_skill_chance(source, target, true);
        self.roll_percent(chance)
    }

    pub(super) fn party_skill_chance(&mut self, source: usize, target: usize, vary: bool) -> i32 {
        let caster = self.actor(source).unwrap();
        let luck = caster.effective_attributes().luck;
        let other = self.actor(target).unwrap().effective_attributes().luck;
        let base = luck.wrapping_sub(other).wrapping_add(8).wrapping_mul(10);
        let bonus = native_integer(
            (f64::from(base) * f64::from(caster.skill_hit_bonus_percent) * f64::from(0.01f32))
                as f32,
        );
        let mut chance = base.wrapping_add(bonus);
        let span = native_integer((f64::from(chance) * f64::from(0.20f32)) as f32).unsigned_abs();
        if vary && span != 0 {
            let offset = (self.rng.next_u15() % span) as i32;
            chance = if self.rng.next_u15() % 1024 >= 512 {
                chance.wrapping_add(offset)
            } else {
                chance.wrapping_sub(offset)
            };
        }
        chance
    }

    /// 0x4f3e20 clear condition 25. Death cleanup and reenabling the slot
    /// are distinct. A delayed revive on an already living target still heals.
    fn party_revive(&mut self, target: usize) {
        let actor = self.actors[target].as_mut().unwrap();
        // 0x4f44b2 tests +242, not +598. A removed slot is still enabled
        // here. Its subsequent HP adjustment independently refuses +598.
        if actor.vitals.enabled || actor.vitals.invulnerable {
            return;
        }
        actor.vitals.enabled = true;
        actor.vitals.current.hp = 0;
        actor.vitals.defending = false;
        actor.turn_effects = TurnEffects::default();
        actor.poison.clear_on_death();
        actor.poison_immune = false;
        actor.low_hp_latched = false;
        actor.death_condition = false;
        actor.death_credit = None;
        self.pending_deaths[target] = false;
        self.timeline.hold_actor(target, false);
        self.timeline.set_progress(target, 7666, 0, false);
        // 0x4f4578 checks the revived model's position after clearing hold.
        // The host reads its live transform in the same callback pass.
        self.feedback.set_model(target, true);
        self.revival_requests[target] = true;
    }

    /// 0x4f3e20 edits one condition at a time. Numbering is one-based, unlike
    /// the selector in the combined-action table. Return true on an accepted
    /// grant (including a refresh), or when an existing effect was cleared.
    pub(in crate::openpal3::combat) fn apply_party_condition(
        &mut self,
        target: usize,
        number: usize,
        set: bool,
    ) -> bool {
        let Some(actor) = self.actors.get_mut(target).and_then(Option::as_mut) else {
            return false;
        };
        if actor.vitals.invulnerable && number != 23 {
            return false;
        }
        if set && (20..=23).contains(&number) {
            self.feedback
                .clear_exclusive(target, number, actor.vitals.enabled);
        } else if number == 23 && !set {
            self.feedback.opacity(target, false, actor.vitals.enabled);
        }
        match number {
            1..=5 => return self.set_poison(target, number - 1, set).unwrap_or(false),
            6..=13 => {
                if set {
                    self.feedback
                        .condition(target, number, actor.vitals.current.hp);
                }
                let value = &mut actor.turn_effects.attributes[(number - 6) / 2];
                let sign = if number % 2 == 0 { 1 } else { -1 };
                let was_active = value.signum() == sign;
                if set {
                    *value = sign * 5;
                } else if was_active {
                    *value = 0;
                }
                // Clearing either speed flag also resets both cached rates.
                if number >= 12 {
                    self.timeline
                        .set_speed(target, actor.effective_attributes().speed);
                }
                return set || was_active;
            }
            14..=23 if !set => {
                if !actor.status().is_some_and(|old| old as usize == number) {
                    return false;
                }
                actor.turn_effects.status = None;
                if number == 23 {
                    actor.vitals.invulnerable = false;
                }
            }
            14..=19 => {
                let effect = match number {
                    14 => TimedStatus::Immobilized,
                    15 => TimedStatus::Silenced,
                    16 => TimedStatus::ItemSealed,
                    17 => TimedStatus::Asleep,
                    18 => TimedStatus::Confused,
                    19 => TimedStatus::Berserk,
                    _ => unreachable!(),
                };
                self.apply_control(target, effect);
            }
            20..=23 => {
                actor.turn_effects.status = Some(match number {
                    20 => (TimedStatus::Mirror, if target < 5 { 3 } else { 5 }),
                    21 => (TimedStatus::PhysicalBarrier, 4),
                    22 => (TimedStatus::MagicBarrier, 4),
                    23 => {
                        actor.vitals.invulnerable = true;
                        (TimedStatus::Hidden, 5)
                    }
                    _ => unreachable!(),
                });
            }
            24 => {
                let was_active = actor.low_hp_latched;
                actor.low_hp_latched = set;
                if set {
                    actor.vitals.current.hp =
                        actor.vitals.current.hp.min(actor.vitals.maximum.hp / 10);
                }
                return set || was_active;
            }
            25 if set => {
                // The direct condition does not dispatch a death task.
                actor.death_condition = true;
                actor.vitals.current.hp = 0;
            }
            25 => {
                let disabled = !actor.vitals.enabled;
                let was_active = actor.death_condition;
                actor.death_condition = false;
                self.party_revive(target);
                return disabled || was_active;
            }
            26 => {
                let was_active = actor.poison_immune;
                actor.poison_immune = set;
                return set || was_active;
            }
            _ => return false,
        }
        true
    }

    /// 0x4ef4a0 walks the requests in ascending native order. The presentation
    /// report has room for one label, even for composite effects.
    fn party_conditions(
        &mut self,
        target: usize,
        spell: &MagicDefinition,
        hit: &mut SpellTargetReport,
    ) {
        for (index, request) in spell.conditions.iter().copied().enumerate() {
            let number = index + 1;
            if request == 0 || !self.apply_party_condition(target, number, request == 1) {
                continue;
            }
            if number <= 5 {
                hit.poison_changed = true;
            }
            let label = match (number, request) {
                (6..=13, 1) => match spell.id {
                    303 => Some(SpellStatus::SpeedUp),
                    313 => Some(SpellStatus::AttackUp),
                    323 => Some(SpellStatus::DefenseUp),
                    330 | 2210 => Some(SpellStatus::AllAttributesUp),
                    _ => None,
                },
                (15, 1) => Some(SpellStatus::Silenced),
                (16, 1) => Some(SpellStatus::ItemSealed),
                (17, 1) => Some(SpellStatus::Asleep),
                (18, 1) => Some(SpellStatus::Confused),
                (19, 1) => Some(SpellStatus::Berserk),
                (23, 1) => Some(SpellStatus::Hidden),
                (14..=23, 2) => match spell.id {
                    307 => Some(SpellStatus::Cleanse),
                    317 => Some(SpellStatus::ClearMind),
                    327 | 4105 | 2207 | 2221 => Some(SpellStatus::ClearControl),
                    _ => None,
                },
                _ => None,
            };
            hit.status_applied = label.or(hit.status_applied);
        }
    }

    pub(super) fn resolve_party_extra(
        &mut self,
        source: usize,
        spell: &MagicDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        automatic: bool,
        theft_notice_available: bool,
    ) -> Option<Result<SpellReport, SpellError>> {
        if !supports_party_extra(spell) {
            return None;
        }
        Some(self.apply_party_extra(
            source,
            spell,
            targets,
            at_rest,
            automatic,
            theft_notice_available,
        ))
    }

    fn apply_party_extra(
        &mut self,
        source: usize,
        spell: &MagicDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        automatic: bool,
        theft_notice_available: bool,
    ) -> Result<SpellReport, SpellError> {
        if source >= 5 || self.actor(source).is_none() {
            return Err(SpellError::InvalidActor);
        }
        let selected = match (spell.target_mode, targets) {
            (1 | 3, SpellTargets::Single(t)) if t < ACTOR_SLOTS => std::array::from_fn(|i| i == t),
            // 0x4d9130 can capture -1 and eleven zero bits. Both
            // 0x4f1070 and 0x4f1420 skip recipients but still call
            // 0x4f2910. Manual admission continues to require a target.
            (scope, SpellTargets::Group(mask))
                if matches!(scope, 2 | 4) || !mask.contains(&true) =>
            {
                mask
            }
            _ => return Err(SpellError::InvalidTarget),
        };
        let skill = spell.kind == 0;
        let group = matches!(spell.target_mode, 2 | 4);
        // Confusion can target either side in both directions. 0x4d8760
        // can select 317/328/4202 on an enemy; the saved slot survives
        // curing the caster before the effect. Group masks keep their side.
        let cross_side = automatic && matches!(spell.target_mode, 1 | 3);
        if selected.iter().enumerate().any(|(i, &on)| {
            on && (self.actor(i).is_none() || (!cross_side && (i < 5) != (spell.target_mode <= 2)))
        }) {
            return Err(SpellError::InvalidTarget);
        }
        let mut report = SpellReport::default();
        let mut last_heal = 0;
        for (target, chosen) in selected.into_iter().enumerate() {
            if !chosen {
                continue;
            }
            // 0x4f1420 checks accuracy before motion. Group skills ignore it.
            // 0x4f1070 checks motion even for group magic, then barrier 22.
            let missed = (skill && !self.party_skill_hits(source, target, spell.id))
                || (!(skill && group) && !at_rest[target] && !spell.allow_moving_target);
            if !skill && !missed && self.actor(target).unwrap().has_magic_barrier() {
                continue;
            }
            let mut hit = SpellTargetReport {
                target,
                missed,
                hp_change: 0,
                hp_delta: 0,
                poison_changed: false,
                status_applied: None,
                charge_restarted: false,
            };
            if missed {
                self.feedback.miss(target);
                report.targets.push(hit);
                continue;
            }
            self.party_conditions(target, spell, &mut hit);
            let raw = i32::from(spell.resource_amounts[0]);
            if raw != 0 {
                let recipient = &self.actor(target).unwrap().vitals;
                let before_hp = recipient.current.hp;
                let max = recipient.maximum.hp;
                let delta = if spell.id == 4102 {
                    self.party_gold_heal()
                } else if !skill {
                    // Same level, formation and magnitude variance as offensive
                    // magic. 326 multiplies by maximum HP after the roll.
                    let scaled = -party_spell_delta(
                        self.actor(source).unwrap().level,
                        raw,
                        spell.elements,
                        self.position_element(source),
                        &mut self.rng,
                    );
                    if spell.resource_modes[0] == 1 {
                        max.wrapping_mul(scaled) / 100
                    } else {
                        scaled
                    }
                } else if target >= 5 {
                    vary_spell_value(raw, &mut self.rng)
                } else if !group {
                    max.wrapping_mul(raw) / 100
                } else {
                    raw
                };
                // 0x4f2c70 only trims its positive return to missing HP inside
                // the successful group-6 branch. Check before this very heal
                // can take the last free group. Invisible/overflow still heal.
                let clamp_payment = spell.id == 4102 && self.feedback.hp_will_display(target);
                (hit.hp_change, hit.hp_delta) = self.apply_hp_packet(target, delta, source as i32);
                if spell.id == 4201 {
                    // 0x4f26aa / 0x4f271c reread the slot across 0x4eef20.
                    // A 738 -> 739 transition returns -old_hp to the caller,
                    // but the drain sees the replacement's current HP.
                    let after_hp = self.actor(target).unwrap().vitals.current.hp;
                    let drain = (before_hp.wrapping_sub(after_hp) / 2).wrapping_abs();
                    self.apply_hp(source, drain, -1);
                }
                if spell.id == 4102 {
                    // Suppressed mutations return zero on both paths.
                    let charged = if clamp_payment {
                        hit.hp_change
                    } else {
                        hit.hp_delta
                    };
                    last_heal = charged.max(0);
                }
            }
            let mut negative = hit.hp_return_negative();
            if spell.id == 4304 {
                let raw = i32::from(spell.resource_amounts[2]);
                let delta = if target >= 5 {
                    vary_spell_value(raw, &mut self.rng)
                } else {
                    self.actor(target)
                        .unwrap()
                        .vitals
                        .maximum
                        .mp
                        .wrapping_mul(raw)
                        / 100
                };
                // 0x4f31c0 returns the discounted request even if the victim
                // has fewer MP. The source receives that request's magnitude.
                let applied = self.actors[target]
                    .as_mut()
                    .unwrap()
                    .vitals
                    .change_mp(delta);
                self.actors[source]
                    .as_mut()
                    .unwrap()
                    .vitals
                    .change_mp(applied.wrapping_abs());
                negative = applied < 0;
            }
            if spell.id == 4402 {
                self.actors[target].as_mut().unwrap().leech_turns = Some(0);
            }
            hit.charge_restarted = negative && self.recoil_charge(target, true);
            if spell.id == 4101 {
                let stolen = self.actors[target]
                    .as_mut()
                    .unwrap()
                    .steal_pool
                    .take(&mut self.rng, || theft_notice_available);
                self.money = self.money.wrapping_add(stolen.money);
                report.stolen_item = stolen.item;
                report.theft = Some(stolen);
            }
            self.roll_corpse_drop(target, spell.id);
            report.targets.push(hit);
        }
        // 0x4f2910 follows the last target, even on a miss. Prerequisites
        // were checked at admission, not recomputed from the remaining slots.
        let v = &mut self.actors[source].as_mut().unwrap().vitals;
        let before = v.current;
        v.change_qi(-spell.qi_cost);
        v.change_mp(-spell.mp_cost);
        report.qi_change = v.current.qi - before.qi;
        report.mp_change = v.current.mp - before.mp;
        let before_money = self.money;
        match spell.id {
            4102 => self.money = self.money.wrapping_sub(last_heal),
            4305 => self.money = self.money.wrapping_sub(spell.prerequisite_value),
            4401..=4405 if self.item_bag.consume_ingredient(GU) => {
                self.feedback.gu(source);
                report.consumed_item = Some(GU);
            }
            _ => {}
        }
        self.feedback
            .money(source, self.money.wrapping_sub(before_money));
        Ok(report)
    }

    /// 0x4ecb9b..0x4ecc3f executes after poison and expiry, before gear
    /// regeneration. Beneficiary is fixed slot 3 even if the source changes.
    pub(super) fn apply_party_leech(&mut self, slot: usize) {
        let Some(actor) = self.actors[slot].as_mut() else {
            return;
        };
        let Some(turns) = actor.leech_turns else {
            return;
        };
        let fraction = match turns {
            0 => 0.05f32,
            1 => 0.10f32,
            2 => 0.15f32,
            _ => 0.,
        };
        actor.leech_turns = (turns < 3).then(|| turns + 1);
        let requested = (f64::from(actor.vitals.maximum.hp) * f64::from(fraction)).trunc() as i32;
        self.apply_hp(slot, -requested, 3);
        if self.actor(3).is_some() {
            self.apply_hp(3, requested, -1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{loaders::stats, states::inventory::InventoryState};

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

    fn setup(actors: [Option<PhysicalActor>; ACTOR_SLOTS], seed: u32, gold: i32) -> BattleState {
        let mut state = BattleState::new(actors, Opening::PartyReady, seed, gold);
        let mut inventory = InventoryState::default();
        inventory.add_stack(GU, 3);
        state.item_bag.load(&inventory, &stats::test_data());
        state
    }

    fn battle() -> BattleState {
        setup(
            std::array::from_fn(|i| (i < 5 || i >= 9).then(actor)),
            1,
            5000,
        )
    }

    fn skill(id: u32, target_mode: u8, qi_cost: i32) -> MagicDefinition {
        MagicDefinition {
            id,
            kind: 0,
            target_mode,
            qi_cost,
            prerequisite: if (4401..=4405).contains(&id) { 16 } else { -1 },
            ..Default::default()
        }
    }

    fn cast(
        state: &mut BattleState,
        source: usize,
        spell: &MagicDefinition,
        targets: SpellTargets,
    ) -> SpellReport {
        state
            .resolve_party_spell_packet(source, spell, targets, [true; ACTOR_SLOTS], false)
            .unwrap()
    }

    #[test]
    fn party_heal_scales_rolls_then_applies_element_even_at_full_hp() {
        let mut heal = MagicDefinition {
            id: 302,
            kind: 3,
            target_mode: 1,
            mp_cost: 6,
            prerequisite: -1,
            ..Default::default()
        };
        heal.elements[2] = true;
        heal.resource_amounts[0] = 40;
        for (position, amount) in [(3, 118), (4, 40), (6, 79)] {
            let mut b = battle();
            b.formation_slots[0] = Some(position);
            let report = cast(&mut b, 0, &heal, SpellTargets::Single(4));
            assert_eq!(
                (report.mp_change, report.targets[0].hp_change),
                (-6, amount)
            );
            assert_eq!((b.rng.draws(), b.rng.state()), (2, 3357800067));
        }
        let mut b = battle();
        b.actors[4].as_mut().unwrap().vitals.current.hp = 10000;
        assert_eq!(
            cast(&mut b, 0, &heal, SpellTargets::Single(4)).targets[0].hp_change,
            0
        );
        assert_eq!(b.rng.draws(), 2);
        b.apply_control(4, TimedStatus::Silenced);
        b.actors[4].as_mut().unwrap().turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
        let blocked = cast(&mut b, 0, &heal, SpellTargets::Single(4));
        assert_eq!(
            (blocked.mp_change, blocked.targets.len(), b.rng.draws()),
            (-6, 0, 2)
        );
    }

    #[test]
    fn party_revive_resets_meter_before_healing_and_keeps_an_already_live_target() {
        let mut spell = MagicDefinition {
            id: 318,
            kind: 3,
            target_mode: 1,
            mp_cost: 36,
            prerequisite: -1,
            allow_moving_target: true,
            ..Default::default()
        };
        spell.resource_amounts[0] = 100;
        spell.conditions[24] = 2;
        let mut b = battle();
        b.apply_hp(4, -3100, 10);
        b.normalize_resources();
        assert!(b.party_spell_target_mask(&spell)[4]);
        b.timeline.hold_actor(4, true);
        let report = b
            .resolve_party_spell_packet(
                0,
                &spell,
                SpellTargets::Single(4),
                [false; ACTOR_SLOTS],
                false,
            )
            .unwrap();
        assert_eq!(report.targets[0].hp_change, 199);
        let meter = b.timeline.meter(4).unwrap();
        assert_eq!((meter.ready, meter.action, meter.held()), (7666, 0, false));
        assert!(!b.pending_deaths[4] && b.actor(4).unwrap().death_credit.is_none());
        assert!(!b.party_spell_target_mask(&spell)[4]);
        let mut revive = skill(4202, 1, 12);
        revive.resource_amounts[0] = 50;
        revive.resource_modes[0] = 1;
        revive.conditions[24] = 2;
        assert_eq!(
            cast(&mut b, 1, &revive, SpellTargets::Single(4)).targets[0].hp_change,
            5000
        );
        assert_eq!(b.rng.draws(), 2);
    }

    #[test]
    fn party_drain_distinguishes_actual_hp_from_requested_mp() {
        let mut b = battle();
        let mut hp = skill(4201, 3, 5);
        hp.special_effect = 17;
        hp.resource_amounts[0] = -100;
        b.actors[10].as_mut().unwrap().vitals.current.hp = 15;
        let hit = cast(&mut b, 1, &hp, SpellTargets::Single(10));
        assert_eq!((hit.qi_change, hit.targets[0].hp_change), (-5, -15));
        assert_eq!(b.actor(1).unwrap().vitals.current.hp, 3007);
        let mut b = battle();
        let mut mp = skill(4304, 3, 18);
        mp.special_effect = 18;
        mp.resource_amounts[2] = -40;
        b.actors[10].as_mut().unwrap().vitals.current.mp = 3;
        b.timeline.set_progress(10, 7000, 900, true);
        let hit = cast(&mut b, 2, &mp, SpellTargets::Single(10));
        assert_eq!((hit.qi_change, hit.targets[0].hp_change), (-18, 0));
        assert_eq!(b.actor(2).unwrap().vitals.current.mp, 541);
        assert_eq!(b.actor(10).unwrap().vitals.current.mp, 0);
        assert!(hit.targets[0].charge_restarted);
    }

    #[test]
    fn party_gold_heal_checks_all_enabled_slots_but_charges_last_visible_result() {
        let mut b = battle();
        let mut heal = skill(4102, 2, 4);
        heal.prerequisite = 10;
        heal.prerequisite_value = 80;
        heal.resource_amounts[0] = 80;
        b.money = 399;
        assert!(!b.party_extra_available(0, &heal));
        b.money = 400;
        assert!(b.party_extra_available(0, &heal));
        b.actors[4].as_mut().unwrap().vitals.current.hp = 9997;
        let targets = SpellTargets::Group(b.party_spell_target_mask(&heal));
        let report = cast(&mut b, 0, &heal, targets);
        assert_eq!(report.targets.len(), 5);
        assert_eq!(report.targets[0].hp_change, 80);
        assert_eq!(report.targets[4].hp_change, 3);
        assert_eq!((b.money(), report.qi_change), (397, -4));
        let mut throw = skill(4305, 4, 25);
        throw.prerequisite = 10;
        throw.prerequisite_value = 3000;
        throw.resource_amounts[0] = -1000;
        b.money = 2999;
        assert!(!b.party_extra_available(2, &throw));
        b.money = 3000;
        assert!(b.party_extra_available(2, &throw));
        let targets = SpellTargets::Group(b.party_spell_target_mask(&throw));
        let report = cast(&mut b, 2, &throw, targets);
        assert_eq!(
            (b.money(), report.qi_change, report.targets.len()),
            (0, -25, 2)
        );
    }

    #[test]
    fn party_skill_checks_accuracy_before_motion_and_theft_uses_the_victim_pool() {
        let mut thieve = skill(4101, 3, 2);
        thieve.special_effect = 16;
        for moving in [true, false] {
            let mut b = battle();
            b.actors[10].as_mut().unwrap().steal_pool = StealPool {
                money: 87,
                item_id: GU,
                item_count: 5,
            };
            let r = b
                .resolve_party_spell_packet(
                    0,
                    &thieve,
                    SpellTargets::Single(10),
                    [!moving; ACTOR_SLOTS],
                    false,
                )
                .unwrap();
            assert_eq!((r.qi_change, r.targets[0].missed), (-2, moving));
            if moving {
                assert_eq!(r.theft, None);
                assert_eq!((b.money(), r.stolen_item, b.rng.draws()), (5000, None, 3));
            } else {
                assert_eq!(
                    r.theft,
                    Some(TheftReport {
                        money: 53,
                        item: Some((GU, 5)),
                        presented: true,
                    })
                );
                assert_eq!(
                    (b.money(), r.stolen_item, b.rng.draws()),
                    (5053, Some((GU, 5)), 5)
                );
                assert_eq!(b.actor(10).unwrap().steal_pool.money, 34);
            }
        }
    }

    #[test]
    fn party_skill_full_notice_pool_depletes_the_victim_without_giving_rewards() {
        let mut b = battle();
        let mut thieve = skill(4101, 3, 2);
        thieve.special_effect = 16;
        b.actor_mut_for_test(10).steal_pool = StealPool {
            money: 87,
            item_id: GU,
            item_count: 5,
        };
        let report = b
            .resolve_party_spell_with_notice(
                0,
                &thieve,
                SpellTargets::Single(10),
                [true; ACTOR_SLOTS],
                false,
                false,
            )
            .unwrap();
        assert_eq!(report.theft, Some(TheftReport::default()));
        assert_eq!(
            (b.money(), report.stolen_item, b.rng.draws()),
            (5000, None, 5)
        );
        assert_eq!(
            b.actor(10).unwrap().steal_pool,
            StealPool {
                money: 34,
                item_id: GU,
                item_count: 0,
            }
        );
    }

    #[test]
    fn party_gu_row_qualifies_even_if_the_stack_cannot_be_thrown() {
        let mut b = battle();
        let spell = skill(4401, 3, 9);
        for count in [0, -1, i32::MIN] {
            let mut inventory = InventoryState::default();
            inventory.add_stack(GU, count);
            b.item_bag.load(&inventory, &stats::test_data());
            assert!(!b.item_bag.usable_item(GU));
            assert!(b.party_extra_available(3, &spell));
            let report = cast(&mut b, 3, &spell, SpellTargets::Single(10));
            assert_eq!(report.consumed_item, Some(GU));
            assert_eq!(b.party_extra_available(3, &spell), count == i32::MIN);
            assert_eq!(b.item_bag.usable_item(GU), count == i32::MIN);
        }
    }

    #[test]
    fn party_empty_repeat_still_pays_without_target_or_accuracy_draw() {
        let mut b = battle();
        let empty = SpellTargets::Group([false; ACTOR_SLOTS]);
        let mut throw = skill(4305, 4, 25);
        throw.prerequisite = 10;
        throw.prerequisite_value = 3000;
        let gu = skill(4401, 3, 5);
        let speed = MagicDefinition {
            id: 303,
            kind: 1,
            target_mode: 1,
            mp_cost: 3,
            prerequisite: -1,
            ..Default::default()
        };
        let before = *b.rng();
        for (slot, spell) in [(2, &throw), (3, &gu), (0, &speed)] {
            let report = cast(&mut b, slot, spell, empty);
            assert!(report.targets.is_empty());
            assert_eq!(report.consumed_item, (slot == 3).then_some(GU));
        }
        assert_eq!(b.actor(2).unwrap().vitals.current.qi, 75);
        assert_eq!(b.actor(3).unwrap().vitals.current.qi, 95);
        assert_eq!(b.actor(0).unwrap().vitals.current.mp, 497);
        assert_eq!(b.money(), 2000);
        assert_eq!(*b.rng(), before);
    }

    #[test]
    fn party_gu_group_charges_once_including_when_accuracy_fails() {
        let mut b = battle();
        let mut sleep = skill(4403, 4, 12);
        sleep.conditions[16] = 1;
        for slot in [9, 10] {
            b.actors[slot].as_mut().unwrap().attributes.luck = 10;
        }
        let group = SpellTargets::Group(b.party_spell_target_mask(&sleep));
        for _ in 0..3 {
            assert!(b.party_extra_available(3, &sleep));
            let r = cast(&mut b, 3, &sleep, group);
            assert_eq!(
                (r.qi_change, r.consumed_item, r.targets.len()),
                (-12, Some(GU), 2)
            );
            assert!(r.targets.iter().all(|t| t.missed));
        }
        assert!(!b.party_extra_available(3, &sleep));
        assert_eq!(b.rng.draws(), 12);
    }

    #[test]
    fn party_leech_runs_after_poison_and_heals_slot_three_for_the_unreduced_request() {
        let mut b = battle();
        let mut spell = skill(4402, 3, 9);
        spell.special_effect = 19;
        let target = b.actors[10].as_mut().unwrap();
        target.vitals.maximum.hp = 1001;
        target.vitals.current.hp = 999;
        target.vitals.defending = true;
        assert_eq!(
            cast(&mut b, 3, &spell, SpellTargets::Single(10)).consumed_item,
            Some(GU)
        );
        for (victim, host, turns) in [
            (974, 3050, Some(1)),
            (924, 3150, Some(2)),
            (849, 3300, Some(3)),
            (849, 3300, None),
            (849, 3300, None),
        ] {
            b.process_turn_effects(10).unwrap();
            assert_eq!(b.actor(10).unwrap().vitals.current.hp, victim);
            assert_eq!(b.actor(3).unwrap().vitals.current.hp, host);
            assert_eq!(b.actor(10).unwrap().leech_turns, turns);
        }
        let a = b.actors[10].as_mut().unwrap();
        a.leech_turns = Some(0);
        a.vitals.defending = false;
        a.poison.set(3, true, false, false);
        b.process_turn_effects(10).unwrap();
        assert_eq!(b.actor(10).unwrap().vitals.current.hp, 749);
        assert_eq!(b.actor(3).unwrap().vitals.current.hp, 3350);
        let a = b.actors[10].as_mut().unwrap();
        a.vitals.current.hp = 3;
        b.process_turn_effects(10).unwrap();
        assert_eq!(b.actor(3).unwrap().vitals.current.hp, 3450);
    }

    fn sword(b: &mut BattleState, id: u32, mode: u8, hp: i16) -> MagicDefinition {
        let caster = b.actors[0].as_mut().unwrap();
        caster.magic_sword = true;
        caster.magic_sword_charge = Some(MagicSwordCharge {
            spell_id: id,
            gain_per_marker: 7,
            charge: 200.,
        });
        let mut def = MagicDefinition {
            id,
            kind: 4,
            target_mode: mode,
            prerequisite: -1,
            ..Default::default()
        };
        def.resource_amounts[0] = hp;
        def
    }

    #[test]
    fn sword_threshold_releases_once_even_with_removed_and_hidden_targets() {
        let mut b = battle();
        let def = sword(&mut b, 2224, 4, -100);
        b.actors[9].as_mut().unwrap().vitals.removed = true;
        b.actors[10].as_mut().unwrap().vitals.invulnerable = true;
        b.actors[0]
            .as_mut()
            .unwrap()
            .magic_sword_charge
            .as_mut()
            .unwrap()
            .charge = 199.9;
        assert_eq!(
            b.party_sword_targets(0, &def),
            Err(SpellError::InsufficientMp)
        );
        b.advance_magic_sword_charge(0);
        let mask = b.party_sword_targets(0, &def).unwrap();
        assert_eq!(mask, SpellTargets::Group(std::array::from_fn(|i| i == 10)));
        let hit = b.resolve_party_sword(0, &def, mask, 10).unwrap();
        assert_eq!((hit.targets.len(), hit.targets[0].hp_change), (1, 0));
        assert_eq!(b.actor(0).unwrap().magic_sword_charge.unwrap().charge, 0.);
        b.advance_magic_sword_charge(0);
        assert_eq!(b.actor(0).unwrap().magic_sword_charge.unwrap().charge, 7.);
        assert_eq!(b.rng.draws(), 0);
    }

    #[test]
    fn sword_snapshot_uses_fixed_cultivation_damage_through_both_barriers() {
        let mut b = battle();
        let def = sword(&mut b, 2224, 4, -100);
        b.actors[9].as_mut().unwrap().turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
        b.actors[10].as_mut().unwrap().turn_effects.status =
            Some((TimedStatus::PhysicalBarrier, 4));
        b.timeline.set_progress(10, 7000, 900, true);
        let mask = b.party_sword_targets(0, &def).unwrap();
        let report = b.resolve_party_sword(0, &def, mask, 7).unwrap();
        assert_eq!(
            report
                .targets
                .iter()
                .map(|t| t.hp_change)
                .collect::<Vec<_>>(),
            [-450, -450]
        );
        let m = b.timeline.meter(10).unwrap();
        assert_eq!((m.ready, m.action, m.preparing), (0, 0, true));
        assert_eq!(b.rng.draws(), 0);
    }

    #[test]
    fn sword_revival_restores_resources_before_clearing_the_death_flag() {
        let mut b = battle();
        let mut def = sword(&mut b, 2221, 2, 100);
        def.resource_amounts[2] = 100;
        def.conditions[23..].fill(2);
        b.actors[1].as_mut().unwrap().vitals.current.hp = 0;
        b.actors[2].as_mut().unwrap().vitals.current.hp = 999;
        b.normalize_resources();
        assert!(b.actor(2).unwrap().low_hp_latched);
        let mask = b.party_sword_targets(0, &def).unwrap();
        b.resolve_party_sword(0, &def, mask, 0).unwrap();
        let ally = &b.actor(1).unwrap().vitals;
        assert_eq!(
            (ally.enabled, ally.current.hp, ally.current.mp),
            (true, 0, 500)
        );
        assert_eq!(b.timeline.meter(1).unwrap().ready, 7666);
        assert!(!b.actor(2).unwrap().low_hp_latched);
        assert_eq!(b.actor(2).unwrap().vitals.current.hp, 10000);
        assert!(b.normalize_resources()[1]);
    }

    fn combination() -> fileformats::pal3::gdb::CombinedActionDefinition {
        fileformats::pal3::gdb::CombinedActionDefinition {
            roles: [101, 104, 0, 0],
            conditions: [0, 23, -1, -1],
            target_mode: 2,
            amounts: [-1000, 0, 0],
            ..Default::default()
        }
    }

    #[test]
    fn low_hp_qualification_is_latched_only_by_normalization_and_clears_at_death() {
        let mut b = battle();
        let rule = combination();
        b.apply_hp(1, -2000, 10);
        b.normalize_resources();
        assert!(!b.party_combined_trigger(0, 0, &rule));
        b.apply_hp(1, -1, 10);
        assert!(!b.party_combined_trigger(0, 0, &rule));
        b.normalize_resources();
        assert!(b.party_combined_trigger(0, 0, &rule));
        b.apply_hp(1, 8000, -1);
        b.normalize_resources();
        assert!(b.party_combined_trigger(0, 0, &rule));
        b.apply_hp(1, -9000, 10);
        assert!(!b.party_combined_trigger(0, 0, &rule));
        assert!(b.actor(1).unwrap().vitals.enabled);
    }

    #[test]
    fn combined_targets_keep_single_opponents_and_first_mask_bit_but_redirect_allies() {
        let mut b = battle();
        let mut rule = combination();
        let single = SpellTargets::Single;
        b.actors[10].as_mut().unwrap().vitals.current.hp = 100;
        assert_eq!(b.party_combined_targets(&rule, single(2)), Some(single(9)));
        b.actors[10].as_mut().unwrap().boss_model = true;
        assert_eq!(b.party_combined_targets(&rule, single(2)), Some(single(10)));
        assert_eq!(b.party_combined_targets(&rule, single(9)), Some(single(9)));
        let group = SpellTargets::Group(std::array::from_fn(|i| matches!(i, 2 | 9)));
        assert_eq!(b.party_combined_targets(&rule, group), Some(single(2)));
        // 510's original ally is redirected to slot zero if both
        // enemies become ineligible between selection and group creation.
        b.actors[9].as_mut().unwrap().vitals.removed = true;
        b.actors[10].as_mut().unwrap().vitals.enabled = false;
        assert_eq!(b.party_combined_targets(&rule, single(2)), Some(single(0)));
        let report = b.resolve_party_combined(0, &rule, single(0)).unwrap();
        assert!(report.targets[0].hp_change < 0);
        b.actors[1].as_mut().unwrap().vitals.enabled = false;
        b.actors[3].as_mut().unwrap().vitals.removed = true;
        rule.target_mode = 1;
        let allies = SpellTargets::Group(std::array::from_fn(|i| i < 5 && i != 3));
        assert_eq!(b.party_combined_targets(&rule, group), Some(allies));
    }

    #[test]
    fn combined_action_reuses_the_original_sign_but_rolls_every_contributor() {
        for (nominal, expected) in [(-1, -229), (-1200, -229), (500, 229)] {
            let mut b = battle();
            let mut rule = combination();
            rule.amounts[0] = nominal;
            let report = b
                .resolve_party_combined(0, &rule, SpellTargets::Single(10))
                .unwrap();
            assert_eq!(report.targets[0].hp_change, expected);
            assert_eq!((b.rng.draws(), b.rng.state()), (6, 1030492215));
            b.actors[10].as_mut().unwrap().turn_effects.status =
                Some((TimedStatus::PhysicalBarrier, 4));
            let report = b
                .resolve_party_combined(0, &rule, SpellTargets::Single(10))
                .unwrap();
            assert_eq!(report.targets[0].hp_change, 0);
            assert_eq!(b.rng.draws(), 6);
        }
    }

    #[test]
    fn conditions_clear_in_number_order_and_only_actual_damage_wakes_sleep() {
        let mut b = battle();
        b.timeline.set_progress(1, 5000, 11500, true);
        assert!(b.apply_party_condition(1, 17, true));
        assert_eq!(
            b.actor(1).unwrap().turn_effects.status,
            Some((TimedStatus::Asleep, 8))
        );
        assert!(!b.timeline.meter(1).unwrap().preparing);
        b.actors[1].as_mut().unwrap().vitals.money_shield = true;
        assert_eq!(b.apply_hp(1, -20, 9), 0);
        assert!(b.actor(1).unwrap().cannot_act());
        b.actors[1].as_mut().unwrap().vitals.money_shield = false;
        assert_eq!(b.apply_hp(1, -20, 9), -20);
        assert!(!b.actor(1).unwrap().cannot_act());
        for status in [12, 23] {
            assert!(b.apply_party_condition(1, status, true));
        }
        assert!(!b.apply_party_condition(1, 15, true));
        assert!(!b.apply_party_condition(1, 12, false));
        for _ in 0..5 {
            b.process_turn_effects(1).unwrap();
        }
        assert!(!b.actor(1).unwrap().fire_hidden());
        assert_eq!(b.timeline.meter(1).unwrap().ready_rate, 70);
        b.process_turn_effects(1).unwrap();
        assert_eq!(b.timeline.meter(1).unwrap().ready_rate, 60);
    }

    #[test]
    fn direct_death_is_visible_to_a_combination_before_resource_normalization() {
        let mut b = battle();
        let mut rule = combination();
        rule.conditions[1] = 24;
        b.apply_hp(1, -3000, 9);
        assert!(!b.party_combined_trigger(0, 0, &rule));
        b.actors[1].as_mut().unwrap().vitals.enabled = false;
        assert!(!b.party_combined_trigger(0, 0, &rule));
        b.actors[1].as_mut().unwrap().vitals.enabled = true;
        assert!(b.normalize_resources()[1]);
        assert!(b.party_combined_trigger(0, 0, &rule));
        assert!(b.apply_party_condition(1, 25, false));
        assert!(!b.party_combined_trigger(0, 0, &rule));
        b.apply_hp(1, 1000, -1);
        assert!(b.apply_party_condition(1, 25, true));
        assert!(b.actor(1).unwrap().vitals.enabled);
        assert!(b.party_combined_trigger(0, 0, &rule));
        assert!(!b.pending_death(1));
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_PARTY_ORACLE with adjacent bounds.json"]
    fn pc_party_combined_qualification_matches_x86() {
        use common::store_ext::StoreExt2;
        use std::collections::BTreeMap;

        let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let database = fs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let rules = fileformats::pal3::gdb::read_combined_actions(&database).unwrap();
        let path = std::path::PathBuf::from(std::env::var("PAL3_PARTY_ORACLE").unwrap())
            .with_file_name("bounds.json");
        let bounds: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let recorded: BTreeMap<u32, BTreeMap<String, Vec<u8>>> =
            serde_json::from_value(bounds["combo"].clone()).unwrap();
        assert_eq!((recorded.len(), rules.len()), (10, 10));
        let slots = [101u32, 104, 106, 107, 102];
        for rule in rules {
            let eligible = &recorded[&rule.id];
            let mut b = battle();
            let source = slots
                .iter()
                .position(|&role| role == rule.roles[0])
                .unwrap();
            let trigger = |b: &BattleState| b.party_combined_trigger(source, rule.action, &rule);
            for (i, &role) in rule
                .roles
                .iter()
                .enumerate()
                .filter(|(_, role)| **role != 0)
            {
                let slot = slots.iter().position(|&id| id == role).unwrap();
                b.formation_slots[slot] = Some(eligible[&format!("{i}.formation")][0]);
                b.actors[slot].as_mut().unwrap().weapon_subtype = rule.weapons[i];
                if i > 0 {
                    let selector = rule.conditions[i];
                    let number = if selector == 26 {
                        1
                    } else {
                        selector as usize + 1
                    };
                    assert!(b.apply_party_condition(slot, number, true));
                }
            }
            assert!(trigger(&b), "combination {}", rule.id);
            assert!(!b.party_combined_trigger(9, rule.action, &rule));
            assert!(!b.party_combined_trigger(source, rule.action + 100, &rule));
            for (i, &role) in rule
                .roles
                .iter()
                .enumerate()
                .filter(|(_, role)| **role != 0)
            {
                let slot = slots.iter().position(|&id| id == role).unwrap();
                let original = b.actors[slot].clone();
                let pos = b.formation_slots[slot];
                let mut allowed = Vec::new();
                for p in 1..=6 {
                    b.formation_slots[slot] = Some(p);
                    if trigger(&b) {
                        allowed.push(p);
                    }
                }
                assert_eq!(allowed, eligible[&format!("{i}.formation")]);
                b.formation_slots[slot] = pos;
                allowed.clear();
                for w in 0..=8 {
                    b.actors[slot].as_mut().unwrap().weapon_subtype = w;
                    if trigger(&b) {
                        allowed.push(w);
                    }
                }
                assert_eq!(allowed, eligible[&format!("{i}.weapon")]);
                b.actors[slot] = None;
                assert!(!trigger(&b));
                b.actors[slot] = original.clone();
                b.actors[slot].as_mut().unwrap().vitals.enabled = false;
                assert!(trigger(&b));
                b.actors[slot].as_mut().unwrap().vitals.removed = true;
                assert!(trigger(&b));
                b.actors[slot] = original.clone();
                if i > 0 {
                    b.actors[slot] = Some(actor());
                    b.actors[slot].as_mut().unwrap().weapon_subtype = rule.weapons[i];
                    assert!(
                        !trigger(&b),
                        "combination {} missing condition {}",
                        rule.id,
                        i
                    );
                }
                b.actors[slot] = original;
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_PARTY_ORACLE and adjacent conditions.json from tools/pal3_party_probe.py"]
    fn pc_party_condition_matrix_matches_x86() {
        use serde::Deserialize;
        use std::collections::BTreeMap;

        #[derive(Deserialize)]
        struct Snapshot {
            hp: i32,
            enabled: u8,
            flags: BTreeMap<usize, u16>,
            delay: [i16; 5],
            meter: [i32; 6],
            draws: u32,
            rng: u32,
        }

        fn check(b: &BattleState, expected: Snapshot, case: (usize, usize, usize)) {
            let actor = b.actor(1).unwrap();
            assert_eq!(
                (actor.vitals.current.hp, actor.vitals.enabled as u8),
                (expected.hp, expected.enabled),
                "{case:?}"
            );
            let mut flags = BTreeMap::new();
            for (i, &active) in actor.poison.active.iter().enumerate() {
                if active {
                    flags.insert(i + 1, actor.poison.remaining[i] as u16);
                }
            }
            for (i, &turns) in actor.turn_effects.attributes.iter().enumerate() {
                if turns != 0 {
                    flags.insert(
                        6 + i * 2 + usize::from(turns < 0),
                        u16::from(turns.unsigned_abs()),
                    );
                }
            }
            if let Some((status, turns)) = actor.turn_effects.status {
                flags.insert(status as usize, turns);
            }
            if actor.low_hp_latched {
                flags.insert(24, 0);
            }
            if actor.death_condition {
                flags.insert(25, 0);
            }
            if actor.poison_immune {
                flags.insert(26, 32767);
            }
            assert_eq!(flags, expected.flags, "{case:?}");
            assert_eq!(actor.poison.delay, expected.delay, "{case:?}");
            assert_eq!(
                (b.rng.draws(), b.rng.state()),
                (expected.draws, expected.rng),
                "{case:?}"
            );
            let m = b.timeline.meter(1).unwrap();
            assert_eq!(
                [
                    m.ready,
                    m.action,
                    m.ready_crossings,
                    i32::from(m.ready_rate),
                    i32::from(m.action_rate),
                    m.preparing as i32
                ],
                expected.meter,
                "{case:?}"
            );
        }

        let path = std::path::PathBuf::from(std::env::var("PAL3_PARTY_ORACLE").unwrap())
            .with_file_name("conditions.json");
        let rows: Vec<(usize, usize, Snapshot, Snapshot, Snapshot)> =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(rows.len(), 26 * 26);
        for (index, (a, b, pair, tick, clear)) in rows.into_iter().enumerate() {
            assert_eq!((a, b), (index / 26 + 1, index % 26 + 1));
            let mut state = battle();
            state.timeline.set_progress(1, 5000, 300, true);
            state.apply_party_condition(1, a, true);
            state.apply_party_condition(1, b, true);
            check(&state, pair, (a, b, 0));
            state.process_turn_effects(1).unwrap();
            check(&state, tick, (a, b, 1));
            state.apply_party_condition(1, a, false);
            check(&state, clear, (a, b, 2));
        }
        eprintln!("Compared 676 PC condition pairs at 2028 checkpoints");
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_PARTY_ORACLE from tools/pal3_party_probe.py"]
    fn pc_party_packet_sweep_matches_x86() {
        use common::store_ext::StoreExt2;
        use serde::Deserialize;
        use std::collections::{BTreeMap, BTreeSet};

        #[derive(Deserialize)]
        struct Slot {
            hp: i32,
            qi: i32,
            mp: i32,
            active: u8,
            conditions: BTreeMap<usize, u16>,
            flag: u8,
            meter: [i32; 6],
        }

        #[derive(Deserialize)]
        struct Observation {
            id: u32,
            mode: String,
            kind: String,
            src: usize,
            dst: usize,
            seed: u32,
            targets: Vec<usize>,
            before: BTreeMap<usize, Slot>,
            after: BTreeMap<usize, Slot>,
            bag: i32,
            gold: i32,
            charge: f32,
            draws: u32,
            rng: u32,
        }

        fn actor_from_snapshot(slot: &Slot) -> PhysicalActor {
            let mut actor = actor();
            actor.vitals.current = Resources {
                hp: slot.hp,
                qi: slot.qi,
                mp: slot.mp,
            };
            actor.vitals.enabled = slot.active != 0;
            for (&n, &turns) in &slot.conditions {
                match n {
                    1..=5 => {
                        actor.poison.set(n - 1, true, false, false);
                    }
                    6..=13 => {
                        let sign = if n % 2 == 0 { 1 } else { -1 };
                        actor.turn_effects.attributes[(n - 6) / 2] = turns as i8 * sign;
                    }
                    15 | 17 | 21..=23 => {
                        let effect = match n {
                            15 => TimedStatus::Silenced,
                            17 => TimedStatus::Asleep,
                            21 => TimedStatus::PhysicalBarrier,
                            22 => TimedStatus::MagicBarrier,
                            23 => TimedStatus::Hidden,
                            _ => unreachable!(),
                        };
                        actor.turn_effects.status = Some((effect, turns));
                        actor.vitals.invulnerable = n == 23;
                    }
                    25 => actor.death_condition = true,
                    26 => actor.poison_immune = true,
                    _ => panic!("unexpected initial condition {n}"),
                }
            }
            actor
        }

        fn check_slot(state: &BattleState, index: usize, expected: &Slot, case: &str) {
            let actor = state.actor(index).unwrap();
            let current = actor.vitals.current;
            assert_eq!(
                (
                    current.hp,
                    current.qi,
                    current.mp,
                    actor.vitals.enabled,
                    actor.leech_turns.is_some()
                ),
                (
                    expected.hp,
                    expected.qi,
                    expected.mp,
                    expected.active != 0,
                    expected.flag != 0
                ),
                "{case} actor {index}",
            );
            let m = state.timeline.meter(index).unwrap();
            assert_eq!(
                [
                    m.ready,
                    m.action,
                    m.ready_crossings,
                    i32::from(m.ready_rate),
                    i32::from(m.action_rate),
                    m.preparing as i32
                ],
                expected.meter,
                "{case} meter {index}",
            );
            let mut effects = BTreeMap::new();
            for (i, &active) in actor.poison.active.iter().enumerate() {
                if active {
                    effects.insert(i + 1, actor.poison.remaining[i] as u16);
                }
            }
            for (i, &turns) in actor.turn_effects.attributes.iter().enumerate() {
                if turns != 0 {
                    effects.insert(
                        6 + i * 2 + (turns < 0) as usize,
                        u16::from(turns.unsigned_abs()),
                    );
                }
            }
            if let Some((status, turns)) = actor.turn_effects.status {
                effects.insert(status as usize, turns);
            }
            if actor.death_condition {
                effects.insert(25, 0);
            }
            if actor.poison_immune {
                effects.insert(26, 32767);
            }
            assert_eq!(effects, expected.conditions, "{case} conditions {index}");
        }

        let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let database = fs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let spells = fileformats::pal3::gdb::read_magic(&database).unwrap();
        let combinations = fileformats::pal3::gdb::read_combined_actions(&database).unwrap();
        let observations =
            std::fs::read_to_string(std::env::var("PAL3_PARTY_ORACLE").unwrap()).unwrap();
        let mut ids = BTreeSet::new();
        let mut cases = 0;
        for line in observations.lines() {
            let o: Observation = serde_json::from_str(line).unwrap();
            let case = format!("spell {} {} seed {}", o.id, o.mode, o.seed);
            let actors = std::array::from_fn(|i| {
                o.before
                    .get(&i)
                    .map(actor_from_snapshot)
                    .or_else(|| (i < 5 && o.kind == "0x10e").then(actor))
            });
            let mut b = setup(actors, o.seed, 5000);
            for (&index, slot) in &o.before {
                let [ready, action, _, _, _, preparing] = slot.meter;
                b.timeline
                    .set_progress(index, ready, action, preparing != 0);
            }
            b.formation_slots[o.src] =
                Some(o.mode.strip_prefix("pos").map_or(6, |n| n.parse().unwrap()));
            let caster = b.actors[o.src].as_mut().unwrap();
            if let Some(level) = o.mode.strip_prefix("lvl") {
                caster.level = level.parse().unwrap();
            }
            if let Some(bonus) = o.mode.strip_prefix("bonus") {
                caster.skill_hit_bonus_percent = bonus.parse().unwrap();
            }
            if o.mode == "luck" {
                b.actors[o.dst].as_mut().unwrap().attributes.luck = 10;
            }
            if o.mode == "theft" {
                b.actors[o.dst].as_mut().unwrap().steal_pool = StealPool {
                    money: 87,
                    item_id: GU,
                    item_count: 5,
                };
            }
            let group = SpellTargets::Group(std::array::from_fn(|i| o.targets.contains(&i)));
            let rest = std::array::from_fn(|i| i != o.dst || o.mode != "moving");
            let result = match o.kind.as_str() {
                "0x10e" => {
                    let rule = combinations.iter().find(|c| c.id == o.id).unwrap();
                    let targets = if rule.target_mode == 2 {
                        SpellTargets::Single(o.dst)
                    } else {
                        group
                    };
                    b.resolve_party_combined(o.src, rule, targets)
                }
                "0x10d" => {
                    let def = spells.iter().find(|s| s.id == o.id).unwrap();
                    let caster = b.actors[o.src].as_mut().unwrap();
                    caster.magic_sword = true;
                    caster.magic_sword_charge = Some(MagicSwordCharge {
                        spell_id: o.id,
                        gain_per_marker: 1,
                        charge: 200.,
                    });
                    assert!(
                        b.party_sword_targets(o.src, def).is_ok(),
                        "{case} admission"
                    );
                    let cultivation = o
                        .mode
                        .strip_prefix("cult")
                        .map_or(0, |n| n.parse().unwrap());
                    let result = b.resolve_party_sword(o.src, def, group, cultivation);
                    assert_eq!(
                        b.actor(o.src).unwrap().magic_sword_charge.unwrap().charge,
                        o.charge
                    );
                    result
                }
                "0x104" | "0x105" => {
                    let def = spells.iter().find(|s| s.id == o.id).unwrap();
                    assert!(
                        supports_party_extra(def) || party_hp_effect(def).is_some(),
                        "{case} admission"
                    );
                    let targets = if matches!(def.target_mode, 2 | 4) {
                        group
                    } else {
                        SpellTargets::Single(o.dst)
                    };
                    b.resolve_party_spell_packet(o.src, def, targets, rest, o.mode == "auto")
                }
                other => panic!("{case}: unexpected packet kind {other}"),
            }
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_eq!(
                (b.rng.draws(), b.rng.state()),
                (o.draws, o.rng),
                "{case} RNG"
            );
            assert_eq!(b.money() - 5000, o.gold, "{case} gold");
            let gain = result.stolen_item.map_or(0, |(id, count)| {
                assert_eq!(id, GU);
                count
            });
            let debit = result.consumed_item.map_or(0, |id| {
                assert_eq!(id, GU);
                1
            });
            assert_eq!(3 + gain - debit, o.bag, "{case} inventory");
            for (&index, observed) in &o.after {
                check_slot(&b, index, observed, &case);
            }
            ids.insert(o.id);
            cases += 1;
        }
        assert_eq!((ids.len(), cases), (93, 4674));
        eprintln!("Compared {cases} PC party packets across {} IDs", ids.len());
    }
}
