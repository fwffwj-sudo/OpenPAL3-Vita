//! PAL3-only spell effects with actor or roster changes outside the target packet.

use super::{
    ACTOR_SLOTS, BattleState, PhysicalActor, SpellError, SpellReport, SpellTargetReport,
    SpellTargets,
};
use crate::openpal3::{combat::setup::BattleSetup, loaders::stats::StatsData};
use fileformats::pal3::gdb::MagicDefinition;

pub(in crate::openpal3::combat) const CALL_ALLIES: u32 = 7710;
const DESTINATIONS: [usize; 2] = [5, 7];

impl PhysicalActor {
    /// 0x4f8bb0 clears 0x37c bytes before copying this subset of the role
    /// record. In particular +284 (qi granted on a hit) is left at zero,
    /// and opening buffs are not applied to a replacement.
    pub(in crate::openpal3::combat) fn replacement(&self) -> Self {
        let mut actor = Self::new(self.level, self.attributes, self.vitals.maximum);
        actor.role_id = self.role_id;
        actor.normal_attack = self.normal_attack;
        actor.normal_attack_poison = self.normal_attack_poison;
        actor.enemy_cues = self.enemy_cues;
        actor.reduced_pattern = self.reduced_pattern;
        actor.poison_immune = self.poison_immune;
        actor.boss_model = self.boss_model;
        actor.turn_escape_chance = self.turn_escape_chance;
        actor.unsupported_turn_effects = self.unsupported_turn_effects;
        actor.steal_pool = self.steal_pool;
        actor.corpse_drop = self.corpse_drop;
        actor.element_table = self.element_table;
        actor
    }
}

pub(in crate::openpal3::combat) fn is_call(spell: &MagicDefinition) -> bool {
    spell.id == CALL_ALLIES
        && spell.kind == 1
        && spell.target_mode == 1
        && spell.special_effect == 29
        && spell.mp_cost == 20
        && spell.qi_cost == 0
        && spell.prerequisite == -1
        && spell.conditions == [0; 25]
        && spell.resource_amounts == [0; 12]
}

/// 0x4f7500 and 0x4f8fd0 both check 0x4ee890 and the two destination slots.
/// A lethal hit leaves an actor enabled until the next resource update.
pub(in crate::openpal3::combat) fn can_call(actors: &[Option<PhysicalActor>; ACTOR_SLOTS]) -> bool {
    let active = |a: &PhysicalActor| a.vitals.enabled && !a.vitals.removed;
    actors[5..].iter().flatten().filter(|a| active(a)).count() == 1
        && DESTINATIONS
            .iter()
            .all(|&slot| !actors[slot].as_ref().is_some_and(active))
}

impl BattleState {
    /// 0x4f1070 calls 0x4f90f0 after charging MP, even on a complete miss.
    /// Submit ordinary damage so defense, hiding and must-fail still apply.
    pub(super) fn finish_enemy_spell(&mut self, source: usize, spell_id: u32) -> bool {
        if spell_id == 210
            && let Some(caster) = self.actor(source)
            && caster.role_id == Some(7312)
            && !caster.escaping
            && !caster.vitals.removed
        {
            // 0x4f90f0 requests particles 324 and 325, then passes
            // animation=0. The number still consumes a group 6 draw.
            self.apply_hp_packet_with_reaction(
                source,
                caster.vitals.current.hp.wrapping_neg(),
                -1,
                false,
            );
            return true;
        }
        false
    }

    pub(super) fn resolve_call(
        &mut self,
        source: usize,
        spell: &MagicDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        data: &StatsData,
    ) -> Result<SpellReport, SpellError> {
        let SpellTargets::Single(target) = targets else {
            return Err(SpellError::InvalidTarget);
        };
        let recipient = self.actor(target).ok_or(SpellError::InvalidTarget)?;
        let missed = !at_rest[target] && !spell.allow_moving_target;
        let blocked = !missed && recipient.has_magic_barrier();
        if missed {
            self.feedback.miss(target);
        }
        let mut report = SpellReport::default();
        if !missed && !blocked && can_call(&self.actors) {
            // 0x4f8fd0 shuffles *three* entries with 16 pairs, including ties.
            // Stage both replacements so missing data cannot commit half a pair.
            let mut rng = self.rng;
            let mut roles = [7369, 7368, 7370];
            for _ in 0..16 {
                let a = rng.next_u15() as usize % roles.len();
                let b = rng.next_u15() as usize % roles.len();
                roles.swap(a, b);
            }
            let build = |role| {
                BattleSetup::build_replacement(data, role).map_err(|_| SpellError::UnknownRole)
            };
            let pair = [build(roles[0])?, build(roles[1])?];
            self.rng = rng;
            for (slot, (actor, pattern)) in DESTINATIONS.into_iter().zip(pair) {
                self.timeline.replace_actor(slot, actor.attributes.speed);
                self.formation_slots[slot] = Some((slot - 4) as u8);
                self.attack_patterns[slot] = pattern;
                self.pending_deaths[slot] = false;
                self.enemy_ai_skip[slot] = false;
                report.summons.push((slot, actor.role_id.unwrap()));
                self.actors[slot] = Some(actor);
            }
        }
        if !blocked {
            report.targets.push(SpellTargetReport {
                target,
                missed,
                hp_change: 0,
                hp_delta: 0,
                poison_changed: false,
                status_applied: None,
                charge_restarted: false,
            });
        }
        let vitals = &mut self.actors[source].as_mut().unwrap().vitals;
        let before = vitals.current.mp;
        vitals.change_mp(-spell.mp_cost);
        report.mp_change = vitals.current.mp - before;
        Ok(report)
    }
}
