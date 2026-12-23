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

#[cfg(test)]
#[path = "enemy_oracle.rs"]
mod enemy_oracle;

#[cfg(test)]
mod tests {
    use super::super::{
        AttackPattern, CombatRng, EnemyAiProfile, Opening, TimedStatus, TurnEffects,
    };
    use super::*;
    use crate::openpal3::loaders::stats::test_data_with_combat;
    use fileformats::pal3::gdb::RoleDefinition;

    fn role(id: u32) -> RoleDefinition {
        let (hp, mp, speed, attack, spells) = match id {
            720 => (8000, 300, 5, 924, [252, CALL_ALLIES, 0, 0]),
            7368 => (380, 64, 5, 922, [227, 231, 0, 0]),
            7369 => (380, 43, 7, 924, [7711, 235, 0, 0]),
            7370 => (450, 38, 4, 924, [252, 238, 0, 0]),
            _ => (76, 21, 4, 906, [208, 210, 0, 0]),
        };
        RoleDefinition {
            id,
            level: 3,
            spells,
            normal_attack: attack,
            attributes: [hp, 0, mp, 10, 10, speed, 1, 0, 0, 0, 0, 0],
            qi_gain: 9,
            stealable_money: 77,
            ..Default::default()
        }
    }

    fn scenario(id: u32, seed: u32) -> (BattleState, StatsData, EnemyAiProfile) {
        let mut fire = MagicDefinition {
            id: 210,
            kind: 2,
            target_mode: 4,
            mp_cost: 16,
            prerequisite: -1,
            ..Default::default()
        };
        fire.resource_amounts[0] = -60;
        let data = test_data_with_combat(
            &[role(id), role(7368), role(7369), role(7370)],
            &[
                fire,
                MagicDefinition {
                    id: CALL_ALLIES,
                    kind: 1,
                    target_mode: 1,
                    special_effect: 29,
                    mp_cost: 20,
                    prerequisite: -1,
                    ..Default::default()
                },
                MagicDefinition {
                    id: 922,
                    target_mode: 5,
                    ..Default::default()
                },
            ],
        );
        let (caster, _, profile) = BattleSetup::build_enemy(&data, id).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(caster.clone());
        actors[10] = Some(caster);
        (
            BattleState::new(actors, Opening::EnemiesReady, seed, 0),
            data,
            profile,
        )
    }

    #[test]
    fn fireball_drains_its_own_current_hp_after_the_last_hit_even_if_every_target_missed() {
        for (role_id, moved, barrier, defending, hidden, must_fail, hp) in [
            (7312, false, false, false, false, false, 0),
            (7312, true, false, false, false, false, 0),
            (7312, false, true, false, false, false, 0),
            (7312, false, false, true, false, false, 38),
            (7312, false, false, false, true, false, 76),
            (7312, false, false, false, false, true, 76),
            (7311, false, false, false, false, false, 76),
        ] {
            let (mut b, data, profile) = scenario(role_id, 1);
            b.set_must_fail(must_fail);
            b.set_defending(10, defending);
            if hidden {
                let actor = b.actors[10].as_mut().unwrap();
                actor.turn_effects.status = Some((TimedStatus::Hidden, 5));
                actor.vitals.invulnerable = true;
            }
            if barrier {
                b.actors[0].as_mut().unwrap().turn_effects.status =
                    Some((TimedStatus::MagicBarrier, 4));
            }
            let targets = SpellTargets::Group(std::array::from_fn(|s| s == 0));
            let result = b
                .resolve_enemy_spell(10, &profile, 210, targets, [!moved; 11], &data)
                .unwrap();
            assert_eq!(result.mp_change, -16);
            assert_eq!(
                b.actor(0).unwrap().vitals.current.hp,
                if moved || barrier { 76 } else { 62 }
            );
            assert_eq!(b.rng.draws(), if moved || barrier { 0 } else { 2 });
            let caster = b.actor(10).unwrap();
            assert!(caster.vitals.enabled);
            assert_eq!(
                (caster.vitals.current.hp, caster.vitals.current.mp),
                (hp, 5)
            );
            assert_eq!(
                caster.death_credit.as_ref().map(|credit| credit.source),
                (hp == 0).then_some(-1)
            );
            assert_eq!(b.pending_death(10), hp == 0);
            assert_eq!(b.normalize_resources()[10], hp == 0);
        }
    }

    #[test]
    fn magic_cloak_skips_slot_three_only_in_the_three_ordinary_scans() {
        for (hp, confused, target, draws, state) in [
            (2400, false, 4, 5, 1_055_023_464),
            (1199, false, 4, 5, 1_055_023_464),
            (599, false, 4, 4, 452_474_313),
            (2400, true, 3, 4, 4_185_891_660),
        ] {
            let mut cloak = role(708);
            cloak.attributes[0] = 2400;
            cloak.normal_attack = 922;
            cloak.spells = [0; 4];
            let data = test_data_with_combat(&[cloak], &[]);
            let (mut caster, _, profile) = BattleSetup::build_enemy(&data, 708).unwrap();
            let mut actors = std::array::from_fn(|_| None);
            for (slot, life) in [300, 240, 150, 120, 80].into_iter().enumerate() {
                let mut player = caster.clone();
                player.role_id = None;
                player.vitals.current.hp = life;
                player.vitals.maximum.hp = life;
                actors[slot] = Some(player);
            }
            caster.vitals.current.hp = hp;
            if confused {
                caster.turn_effects.status = Some((TimedStatus::Confused, 32767));
            }
            actors[9] = Some(caster);
            let seed = if confused { 8 } else { 387_276_917 };
            let mut b = BattleState::new(actors, Opening::EnemiesReady, seed, 0);
            assert!(b.enemy_ai_skip[3]);
            assert_eq!(b.choose_enemy_physical(9, &profile), Ok(Some(target)));
            assert_eq!((b.rng.draws(), b.rng.state()), (draws, state));
        }
    }

    #[test]
    fn second_form_and_opening_role_match_damage_but_grant_different_qi() {
        use crate::openpal3::states::stats::{Attributes, Resources};
        let mut second = role(739);
        second.level = 9;
        second.normal_attack = 924;
        second.attributes = [35000, 0, 500, 720, 100, 6, 15, 0, 0, 0, 0, 0];
        second.qi_gain = 8;
        let data = test_data_with_combat(&[second], &[]);
        for (replacement, expected) in [(false, 28), (true, 20)] {
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(PhysicalActor::new(
                20,
                Attributes {
                    hp: 10000,
                    qi: 100,
                    mp: 500,
                    attack: 500,
                    defense: 100,
                    speed: 8,
                    luck: 1,
                    ..Default::default()
                },
                Resources {
                    hp: 10000,
                    qi: 20,
                    mp: 500,
                },
            ));
            actors[10] = Some(if replacement {
                BattleSetup::build_replacement(&data, 739).unwrap().0
            } else {
                BattleSetup::build_enemy(&data, 739).unwrap().0
            });
            let mut b = BattleState::new(actors, Opening::EnemiesReady, 12, 0);
            let hit = b.resolve_physical(10, 0).unwrap();
            assert_eq!(hit.hp_change, -916);
            assert_eq!(b.actor(0).unwrap().vitals.current.qi, expected);
            assert_eq!((b.rng.draws(), b.rng.state()), (6, 3_861_256_074));
        }
    }

    #[test]
    fn zhonglou_opens_with_heart_wave_before_berserk_but_after_confusion() {
        let mut boss = role(739);
        boss.attributes[0] = 35000;
        boss.attributes[2] = 500;
        boss.spells = [0, 0, 0, 7709];
        let mut wave = MagicDefinition {
            id: 7709,
            kind: 2,
            target_mode: 4,
            mp_cost: 80,
            prerequisite: -1,
            ..Default::default()
        };
        wave.resource_amounts[0] = -360;
        let data = test_data_with_combat(&[boss], &[wave]);
        let (caster, _, profile) = BattleSetup::build_enemy(&data, 739).unwrap();
        for status in [
            TimedStatus::Silenced,
            TimedStatus::Berserk,
            TimedStatus::Confused,
        ] {
            let mut actors = std::array::from_fn(|_| None);
            for slot in [0, 1, 10] {
                actors[slot] = Some(caster.clone());
            }
            actors[10].as_mut().unwrap().turn_effects.status = Some((status, 32767));
            let mut b = BattleState::new(actors, Opening::EnemiesReady, 6, 0);
            let picked = b
                .choose_enemy_offensive_action(10, &profile, [true; 11], &data)
                .unwrap();
            if status == TimedStatus::Confused {
                assert_eq!(picked, None);
                assert_eq!((b.rng.draws(), b.rng.state()), (4, 1_031_865_002));
            } else {
                assert_eq!(
                    picked,
                    Some(super::super::EnemyAction::Spell {
                        spell_id: 7709,
                        target: None,
                    })
                );
                assert_eq!(b.rng.draws(), 0);
            }
        }
    }

    #[test]
    fn confusion_can_pick_a_departing_ally_before_an_attack_mask_filters_it() {
        use crate::openpal3::combat::commands::{AttackMarkers, BattleCommands, CommandEvent};
        let mut water = MagicDefinition {
            id: 901,
            kind: 2,
            target_mode: 1,
            ..Default::default()
        };
        water.conditions[2] = 1;
        let spells = [
            water,
            MagicDefinition {
                id: 922,
                kind: 2,
                target_mode: 5,
                ..Default::default()
            },
            MagicDefinition {
                id: 923,
                kind: 2,
                target_mode: 6,
                ..Default::default()
            },
        ];
        let roles = [
            (7302, 5, 924, [28, 0, 4, 28, 6, 3, 1, 0, 0, 1, 0, 0]),
            (7303, 3, 923, [32, 0, 6, 32, 10, 3, 1, 0, 0, 1, 0, 0]),
            (7304, 7, 901, [36, 0, 6, 28, 12, 2, 2, 1, 0, 0, 0, 0]),
            (7317, 5, 922, [100, 0, 26, 76, 36, 4, 1, 1, 0, 0, 0, 0]),
        ]
        .map(|(id, level, normal_attack, attributes)| RoleDefinition {
            id,
            level,
            normal_attack,
            attributes,
            attack_elements: attributes[7..].try_into().unwrap(),
            ..Default::default()
        });
        let data = test_data_with_combat(&roles, &spells);
        for (role, removed, moved, recipient, hp, draws) in [
            (7304, false, false, Some(8), 6, 8),
            (7304, true, false, Some(8), 28, 8),
            (7304, true, true, None, 28, 3),
            (7303, false, false, None, 28, 3),
            (7303, true, false, None, 28, 3),
            (7317, false, false, Some(9), 79, 9),
            (7317, true, false, Some(9), 79, 9),
        ] {
            let (mut attacker, pattern, profile) = BattleSetup::build_enemy(&data, role).unwrap();
            let (mut ally, _, _) = BattleSetup::build_enemy(&data, 7302).unwrap();
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(ally.clone());
            actors[1] = Some(ally.clone());
            ally.escaping = true;
            ally.vitals.removed = removed;
            attacker.turn_effects.status = Some((TimedStatus::Confused, 32767));
            actors[8] = Some(ally);
            actors[9] = Some(attacker);
            let mut b = BattleState::new(actors, Opening::EnemiesReady, 0, 0);
            b.formation_slots[8] = Some(4);
            b.formation_slots[9] = Some(5);
            b.attack_patterns[9] = pattern;
            let mut commands = BattleCommands::new(b);
            let rest = std::array::from_fn(|slot| slot != 8 || !moved);
            let queued = commands
                .queue_enemy_offensive_with_markers(
                    9,
                    &profile,
                    rest,
                    &data,
                    Some(AttackMarkers::NATIVE),
                )
                .unwrap();
            assert_eq!(commands.battle().rng().state(), 3_539_360_597);
            if let Some(slot) = recipient {
                let id = queued.unwrap();
                assert_eq!(
                    commands.advance_to(0.).unwrap(),
                    [CommandEvent::Started {
                        id,
                        source: 9,
                        target: 8
                    },]
                );
                let hits = commands
                    .hit_frame(id, AttackMarkers::NATIVE.primary)
                    .unwrap();
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].target, slot);
            } else {
                assert!(queued.is_none());
                assert_eq!(commands.battle().timeline().meter(9).unwrap().ready, 11500);
            }
            assert_eq!(
                commands
                    .battle()
                    .actor(recipient.unwrap_or(8))
                    .unwrap()
                    .vitals
                    .current
                    .hp,
                hp
            );
            assert_eq!(commands.battle().rng().draws(), draws);
        }
    }

    #[test]
    fn an_escaped_ally_can_consume_warm_mist_without_regaining_hp() {
        let mut caster = role(7303);
        caster.attributes[2] = 6;
        caster.spells = [202, 0, 0, 0];
        let mut heal = MagicDefinition {
            id: 202,
            kind: 3,
            target_mode: 1,
            mp_cost: 6,
            prerequisite: -1,
            ..Default::default()
        };
        heal.resource_amounts[0] = 40;
        let data = test_data_with_combat(&[caster, role(7302)], &[heal]);
        for moved in [true, false] {
            let (caster, _, profile) = BattleSetup::build_enemy(&data, 7303).unwrap();
            let (mut departed, _, _) = BattleSetup::build_enemy(&data, 7302).unwrap();
            departed.vitals.current.hp = 10;
            departed.escaping = true;
            departed.vitals.removed = true;
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(caster.clone());
            actors[1] = Some(caster.clone());
            actors[8] = Some(departed);
            actors[9] = Some(caster);
            let mut b = BattleState::new(actors, Opening::EnemiesReady, 0, 0);
            let rest = std::array::from_fn(|slot| slot >= 2 && (slot != 8 || !moved));
            let picked = b
                .choose_enemy_offensive_action(9, &profile, rest, &data)
                .unwrap();
            assert_eq!(
                picked,
                Some(super::super::EnemyAction::Spell {
                    spell_id: 202,
                    target: Some(8),
                })
            );
            assert_eq!((b.rng.draws(), b.rng.state()), (9, 2_832_368_235));
            let report = b
                .resolve_enemy_spell(9, &profile, 202, SpellTargets::Single(8), rest, &data)
                .unwrap();
            assert_eq!(report.mp_change, -6);
            assert_eq!(b.actor(8).unwrap().vitals.current.hp, 10);
            assert_eq!(b.rng.draws(), if moved { 9 } else { 11 });
        }
    }

    #[test]
    fn inactive_anchor_still_defines_the_sector_but_is_not_an_extra_hit() {
        let (mut b, _, _) = scenario(7312, 1);
        for (slot, position) in [3, 5, 1, 2, 4].into_iter().enumerate() {
            b.actors[slot] = b.actors[0].clone();
            b.formation_slots[slot] = Some(position);
        }
        b.set_arena_element(0);
        for (enabled, escaping, removed) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let anchor = b.actors[3].as_mut().unwrap();
            anchor.vitals.enabled = enabled;
            anchor.escaping = escaping;
            anchor.vitals.removed = removed;
            for (pattern, expected) in [
                (AttackPattern::Single, 3),
                (AttackPattern::Row, 4),
                (AttackPattern::Column, 2),
            ] {
                b.attack_patterns[10] = pattern;
                assert_eq!(b.attack_targets(10, 3), [expected]);
            }
        }
    }

    #[test]
    fn physical_barrier_blocks_the_hit_but_does_not_filter_enemy_orders() {
        for status in [
            TimedStatus::PhysicalBarrier,
            TimedStatus::Mirror,
            TimedStatus::MagicBarrier,
            TimedStatus::Hidden,
        ] {
            let (mut b, data, mut profile) = scenario(7312, 6);
            profile.spells = [0, 210, 0, 0];
            b.actors[9] = b.actors[10].take();
            b.actors[1] = b.actors[0].clone();
            for slot in 0..2 {
                let p = b.actors[slot].as_mut().unwrap();
                p.vitals.maximum.hp = if slot == 0 { 300 } else { 240 };
                p.vitals.current.hp = p.vitals.maximum.hp;
                p.turn_effects.status = Some((status, 4));
                p.vitals.invulnerable = status == TimedStatus::Hidden;
            }
            let action = b
                .choose_enemy_offensive_action(9, &profile, [true; 11], &data)
                .unwrap();
            if status == TimedStatus::Hidden {
                assert_eq!(action, None);
                assert_eq!((b.rng.draws(), b.rng.state()), (4, 1_031_865_002));
            } else {
                assert_eq!(
                    action,
                    Some(super::super::EnemyAction::Physical { target: 0 })
                );
                assert_eq!((b.rng.draws(), b.rng.state()), (2, 437_386_928));
            }
        }
    }

    #[test]
    fn escaping_fireball_still_hits_and_pays_but_skips_the_self_hit() {
        let (mut b, data, profile) = scenario(7312, 1);
        b.actors[10].as_mut().unwrap().escaping = true;
        let targets = SpellTargets::Group(std::array::from_fn(|s| s == 0));
        let result = b
            .resolve_enemy_spell(10, &profile, 210, targets, [true; 11], &data)
            .unwrap();
        assert_eq!(result.mp_change, -16);
        assert_eq!(b.actor(0).unwrap().vitals.current.hp, 62);
        assert_eq!(b.actor(10).unwrap().vitals.current.hp, 76);
        assert_eq!(b.rng.draws(), 2);
    }

    #[test]
    fn call_allies_uses_both_empty_or_disabled_destinations_and_all_six_ordered_pairs() {
        for (seed, left, right, state) in [
            (0, 7369, 7368, 2_186_156_320),
            (1, 7370, 7369, 1_423_890_337),
            (2, 7370, 7368, 661_624_354),
            (3, 7368, 7369, 4_194_325_667),
            (5, 7369, 7370, 2_669_793_701),
            (11, 7368, 7370, 2_391_165_099),
        ] {
            let (mut b, data, profile) = scenario(720, seed);
            let mut fallen = b.actor(0).unwrap().clone();
            fallen.vitals.current.hp = 0;
            fallen.vitals.enabled = false;
            fallen.steal_pool.money = 0;
            fallen.turn_effects.status = Some((TimedStatus::PhysicalBarrier, 4));
            b.actors[5] = Some(fallen);
            b.pending_deaths[5] = true;
            let target = SpellTargets::Single(10);
            let result = b
                .resolve_enemy_spell(10, &profile, CALL_ALLIES, target, [true; 11], &data)
                .unwrap();
            assert_eq!(result.summons, [(5, left), (7, right)]);
            assert_eq!(result.mp_change, -20);
            for (slot, id) in result.summons {
                let actor = b.actor(slot).unwrap();
                assert_eq!(actor.role_id, Some(id));
                assert_eq!(actor.vitals.current, actor.vitals.maximum);
                assert_eq!((actor.qi_gain, actor.steal_pool.money), (0, 77));
                assert_eq!(actor.turn_effects, TurnEffects::default());
                assert_eq!(b.formation_slots[slot], Some((slot - 4) as u8));
                assert!(!b.pending_deaths[slot]);
                assert_eq!(
                    b.attack_patterns[slot],
                    if id == 7368 {
                        AttackPattern::Row
                    } else {
                        AttackPattern::Single
                    }
                );
                let meter = b.timeline.meter(slot).unwrap();
                assert_eq!(
                    (meter.ready, meter.action, meter.ready_crossings),
                    (0, 0, 0)
                );
                assert_eq!(meter.ready_rate, ((role(id).attributes[5] + 4) * 5) as u8);
            }
            assert_eq!(
                b.resolve_enemy_spell(10, &profile, CALL_ALLIES, target, [true; 11], &data),
                Err(SpellError::InvalidTarget)
            );
            assert_eq!((b.rng.draws(), b.rng.state()), (32, state));
            assert_eq!(b.actor(10).unwrap().vitals.current.mp, 280);
        }
    }

    #[test]
    fn repeated_call_waits_for_both_deaths_and_replaces_their_loot_and_credits() {
        let (mut battle, data, profile) = scenario(720, 0);
        let target = SpellTargets::Single(10);
        let first = battle
            .resolve_enemy_spell(10, &profile, 7710, target, [true; 11], &data)
            .unwrap();
        assert_eq!(first.summons, [(5, 7369), (7, 7368)]);
        for index in [5, 7] {
            let ally = battle.actors[index].as_mut().unwrap();
            ally.extra_drop = 6201;
            ally.steal_pool.money = 55;
            battle.enemy_ai_skip[index] = true;
            battle.apply_hp(index, -99999, 0);
            assert!(battle.actor(index).unwrap().death_credit.is_some());
            assert!(!can_call(&battle.actors));
            assert!(battle.normalize_resources()[index]);
            assert_eq!(can_call(&battle.actors), index == 7);
        }
        battle.rng = CombatRng::new(1);
        let second = battle
            .resolve_enemy_spell(10, &profile, 7710, target, [true; 11], &data)
            .unwrap();
        assert_eq!(second.summons, [(5, 7370), (7, 7369)]);
        assert_eq!(battle.actor(10).unwrap().vitals.current.mp, 260);
        for index in [5, 7] {
            let new = battle.actor(index).unwrap();
            assert!(new.death_credit.is_none() && !new.death_condition);
            assert_eq!((new.extra_drop, new.steal_pool.money), (0, 77));
            assert!(!battle.enemy_ai_skip[index] && !battle.pending_deaths[index]);
            assert_eq!(new.vitals.current, new.vitals.maximum);
        }
    }

    #[test]
    fn call_allies_rechecks_occupied_slots_at_effect_time_without_rolling_on_failure() {
        for (pending, barrier, moved) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let (mut b, data, profile) = scenario(720, 1);
            let target = SpellTargets::Single(10);
            b.validate_enemy_spell(10, &profile, CALL_ALLIES, target, &data, true, false)
                .unwrap();
            if pending {
                let mut ally = b.actor(0).unwrap().clone();
                ally.vitals.current.hp = 0;
                b.actors[7] = Some(ally);
                assert!(!can_call(&b.actors));
            }
            if barrier {
                b.actors[10].as_mut().unwrap().turn_effects.status =
                    Some((TimedStatus::MagicBarrier, 4));
            }
            let result = b
                .resolve_enemy_spell_packet(
                    10,
                    &profile,
                    CALL_ALLIES,
                    target,
                    [!moved; 11],
                    &data,
                    false,
                )
                .unwrap();
            assert!(result.summons.is_empty());
            assert_eq!(result.mp_change, -20);
            assert_eq!(b.rng, CombatRng::new(1));
            assert!(b.actor(5).is_none());
        }
    }

    #[test]
    fn incomplete_call_data_cannot_commit_one_ally_or_consume_rng() {
        let (mut b, data, profile) = scenario(720, 1);
        let partial = test_data_with_combat(
            &[role(720), role(7370)],
            &[data.magic(CALL_ALLIES).unwrap().clone()],
        );
        let target = SpellTargets::Single(10);
        assert_eq!(
            b.resolve_enemy_spell(10, &profile, CALL_ALLIES, target, [true; 11], &partial),
            Err(SpellError::UnknownRole)
        );
        assert!(b.actor(5).is_none() && b.actor(7).is_none());
        assert_eq!(b.rng, CombatRng::new(1));
        assert_eq!(b.actor(10).unwrap().vitals.current.mp, 300);
    }

    fn healer(seed: u32) -> (BattleState, StatsData, EnemyAiProfile) {
        let mut caster = role(733);
        caster.level = 7;
        caster.attributes[0] = 10000;
        caster.attributes[2] = 280;
        caster.spells = [241, 236, 0, 0];
        caster.spell_levels = [2, 2, 0, 0];
        let magic = [(241, 1, 28, 100, 1), (236, 2, 20, 150, 0)].map(
            |(id, target_mode, mp_cost, amount, mode)| {
                let mut spell = MagicDefinition {
                    id,
                    kind: 3,
                    target_mode,
                    mp_cost,
                    prerequisite: -1,
                    ..Default::default()
                };
                spell.resource_amounts[0] = amount;
                spell.resource_modes[0] = mode;
                spell
            },
        );
        let data = test_data_with_combat(&[caster], &magic);
        let (actor, _, profile) = BattleSetup::build_enemy(&data, 733).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor.clone());
        actors[10] = Some(actor);
        (
            BattleState::new(actors, Opening::EnemiesReady, seed, 0),
            data,
            profile,
        )
    }

    #[test]
    fn feng_lu_yin_uses_the_rolled_percentage_before_integer_hp_scaling() {
        for (seed, maximum, expected) in [
            (0, 37, 17),
            (0, 9999, 4699),
            (1, 37, 16),
            (1, 10000, 4400),
            (2, 101, 46),
            (u32::MAX, 9999, 4199),
        ] {
            let (mut b, data, profile) = healer(seed);
            let caster = b.actors[10].as_mut().unwrap();
            caster.vitals.maximum.hp = maximum;
            caster.vitals.current.hp = 1;
            let report = b
                .resolve_enemy_spell(
                    10,
                    &profile,
                    241,
                    SpellTargets::Single(10),
                    [true; 11],
                    &data,
                )
                .unwrap();
            assert_eq!(report.targets[0].hp_change, expected);
            assert_eq!(report.mp_change, -28);
            assert_eq!(b.rng.draws(), 2);
        }
    }

    #[test]
    fn enemy_group_cure_keeps_full_and_disabled_allies_in_order_and_skips_moving_ones() {
        use crate::openpal3::combat::commands::BattleCommands;
        let (mut b, data, profile) = healer(1);
        for slot in 6..=9 {
            b.actors[slot] = b.actors[10].clone();
        }
        b.actors[6].as_mut().unwrap().vitals.removed = true;
        b.apply_hp(8, -10000, 3);
        b.normalize_resources();
        b.apply_hp(9, -9999, 3);
        b.apply_hp(10, -9999, 3);
        let mut commands = BattleCommands::new(b);
        commands.set_running(true);
        let action = commands
            .queue_enemy_offensive_with_rest(10, &profile, [true; 11], &data)
            .unwrap()
            .unwrap();
        let targets = SpellTargets::Group(std::array::from_fn(|slot| slot >= 7));
        assert_eq!(commands.spell_action(action), Ok((10, 236)));
        assert_eq!(commands.spell_targets(action), Some(targets));

        let b = commands.battle_mut_for_test();
        b.rng = CombatRng::new(1);
        let report = b
            .resolve_enemy_spell_packet(10, &profile, 236, targets, [true; 11], &data, false)
            .unwrap();
        assert_eq!(
            report
                .targets
                .iter()
                .map(|t| t.hp_change)
                .collect::<Vec<_>>(),
            [0, 0, 64, 72]
        );
        assert_eq!(
            (report.mp_change, b.rng.draws(), b.rng.state()),
            (-20, 8, 1_924_036_713)
        );
        let rest = std::array::from_fn(|s| s != 8);
        b.rng = CombatRng::new(1);
        let report = b
            .resolve_enemy_spell_packet(10, &profile, 236, targets, rest, &data, false)
            .unwrap();
        assert_eq!(
            report
                .targets
                .iter()
                .map(|t| t.hp_change)
                .collect::<Vec<_>>(),
            [0, 0, 73, 64]
        );
        assert_eq!(
            (report.mp_change, b.rng.draws(), b.rng.state()),
            (-20, 6, 1_030_492_215)
        );
    }

    #[test]
    fn recovery_can_raise_zero_hp_only_before_the_resource_update() {
        for normalized in [false, true] {
            let (mut b, data, profile) = healer(1);
            b.actors[8] = b.actors[10].clone();
            b.apply_hp(8, -10000, 3);
            if normalized {
                b.normalize_resources();
            }
            let result = b
                .resolve_enemy_spell_packet(
                    10,
                    &profile,
                    241,
                    SpellTargets::Single(8),
                    [true; 11],
                    &data,
                    false,
                )
                .unwrap();
            b.normalize_resources();
            let ally = b.actor(8).unwrap();
            assert_eq!(ally.vitals.current.hp, if normalized { 0 } else { 4400 });
            assert_eq!(ally.vitals.enabled, !normalized);
            assert_eq!(ally.death_credit.as_ref().unwrap().source, 3);
            assert_eq!((result.mp_change, b.rng.draws()), (-28, 2));
        }
    }
}
