//! PAL3 1.04 party packets not covered by the ordinary elemental attack path.
//! Admission reads the live bag and wallet. Resolution uses the captured slots,
//! then pays once, even if no individual recipient passed the hit checks.
use super::*;
use crate::openpal3::combat::magic::vary_spell_value;
use fileformats::pal3::gdb::MagicDefinition;

#[path = "party_menu.rs"]
pub(in crate::openpal3::combat) mod party_menu;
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
