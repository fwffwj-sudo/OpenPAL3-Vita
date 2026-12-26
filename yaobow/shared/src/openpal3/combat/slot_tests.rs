//! Compare the state consumed by a marker with the slots captured at dispatch.
//! Replaying an already computed damage value would miss both identity and RNG bugs.
use super::*;
use crate::openpal3::{
    combat::{
        casting::{SpellAnimationSignals, SpellTiming},
        commands::{AttackMarkers, BattleCommands, CommandError, TurnGates},
        setup::BattleSetup,
    },
    loaders::stats::{StatsData, test_data_with_combat},
};
use common::store_ext::StoreExt2;
use fileformats::pal3::gdb;
use serde::Deserialize;
use std::collections::BTreeMap;

const REST: [bool; ACTOR_SLOTS] = [true; ACTOR_SLOTS];

fn hero(id: u32, attack: i32) -> PhysicalActor {
    let mut actor = PhysicalActor::new(
        20,
        Attributes {
            hp: 10000,
            qi: 100,
            mp: 500,
            attack,
            defense: 100,
            speed: 8,
            luck: 1,
            ..Default::default()
        },
        Resources {
            hp: 10000,
            qi: 100,
            mp: 500,
        },
    );
    actor.role_id = Some(id);
    actor
}

fn cross(commands: &mut BattleCommands, slot: usize) {
    let clock = &mut commands.battle_mut_for_test().timeline;
    let count = clock.meter(slot).unwrap().ready_crossings;
    clock.set_progress(slot, READY_THRESHOLD - 1, 0, false);
    assert!(clock.advance_to(clock.time() + 0.1, std::array::from_fn(|i| i == slot)));
    assert_eq!(clock.meter(slot).unwrap().ready_crossings, count + 1);
}

fn turn(commands: &mut BattleCommands, slot: usize) -> Option<usize> {
    let report = commands
        .accept_turns(TurnGates {
            actor_idle: std::array::from_fn(|i| i == slot),
            ui_open: false,
            external_mode_allows_turns: true,
        })
        .unwrap();
    assert_eq!(report.turns.len(), 1);
    assert_eq!(report.turns[0].source, slot);
    report.turns[0].summoned
}

fn dispatch(commands: &mut BattleCommands) {
    commands
        .advance_to(commands.battle().timeline.time())
        .unwrap();
}

fn fire_turn(commands: &mut BattleCommands, already_crossed: bool) {
    let b = commands.battle_mut_for_test();
    b.actors[5].as_mut().unwrap().vitals.current.hp = 1;
    assert_eq!(b.set_poison(5, 3, true), Ok(true));
    if !already_crossed {
        cross(commands, 5);
    }
    assert_eq!(turn(commands, 5), None);
    assert!(commands.battle().pending_death(5));
    let vitals = &commands.battle().actor(5).unwrap().vitals;
    assert!(vitals.enabled && vitals.current.hp == 0);
}

#[test]
fn low_hp_latches_at_normalization_and_survives_ordinary_healing() {
    let actors = std::array::from_fn(|i| (i == 0).then(|| hero(101, 90)));
    let mut b = BattleState::new(actors, Opening::PartyReady, 1, 0);
    b.apply_hp(0, -9000, 5);
    b.normalize_resources();
    assert!(!b.actor(0).unwrap().low_hp_latched);
    b.apply_hp(0, -1, 5);
    assert!(!b.actor(0).unwrap().low_hp_latched);
    b.normalize_resources();
    assert!(b.actor(0).unwrap().low_hp_latched);
    b.apply_hp(0, 8000, 0);
    b.normalize_resources();
    assert!(b.actor(0).unwrap().low_hp_latched);
    b.apply_hp(0, -8999, 5);
    assert!(!b.actor(0).unwrap().low_hp_latched);
    assert!(b.normalize_resources()[0]);
}

#[test]
fn row_hits_replacement_but_never_an_additional_slot() {
    for (after_fire, destination) in [(false, 7), (true, 5)] {
        let actors = std::array::from_fn(|i| match i {
            0 => Some(hero(101, 300)),
            5 | 6 => Some(hero(7303, 10)),
            10 => Some(hero(7378, 10)),
            _ => None,
        });
        let mut b = BattleState::new(actors, Opening::PartyReady, 1, 0);
        b.attack_patterns[0] = AttackPattern::Row;
        b.formation_slots[5] = Some(1);
        b.formation_slots[6] = Some(2);
        b.formation_slots[10] = Some(6);
        let mut commands = BattleCommands::new(b);
        commands.set_running(true);
        let id = commands
            .queue_attack_with_markers(0, 5, AttackMarkers::NATIVE)
            .unwrap();
        dispatch(&mut commands);
        if after_fire {
            fire_turn(&mut commands, false);
            commands.normalize_resources();
        }
        for n in 1..=3 {
            cross(&mut commands, 10);
            assert_eq!(turn(&mut commands, 10), (n == 3).then_some(destination));
        }
        let original = commands.battle().actor(destination).unwrap();
        assert_eq!(original.role_id, Some(7378));
        let hp = original.vitals.current.hp;
        commands
            .hit_frame(id, AttackMarkers::NATIVE.primary)
            .unwrap();
        let hit = commands
            .battle()
            .actor(destination)
            .unwrap()
            .vitals
            .current
            .hp
            < hp;
        assert_eq!(hit, after_fire);
        assert_eq!(
            commands
                .hit_frame(id, AttackMarkers::NATIVE.primary)
                .unwrap_err(),
            CommandError::HitAlreadyConsumed
        );
        commands.complete(id).unwrap();
        assert_eq!(commands.complete(id), Err(CommandError::UnknownAction));
    }
}

#[derive(Deserialize)]
struct Experiment {
    mode: String,
    spell: u32,
    seed: u32,
    ids: [u32; 6],
    source: usize,
    target: i32,
    mask: Vec<usize>,
    effect: Option<f32>,
    samples: Vec<Snapshot>,
}

// +228 ID, +470 position, +242 enabled, resources, meters and +2f hold.
#[derive(Deserialize)]
struct Actor(u32, u8, u8, i32, i32, i32, [i32; 6], u8);

#[derive(Deserialize)]
struct Snapshot {
    phase: String,
    actors: BTreeMap<usize, Actor>,
    draws: u32,
    rng: u32,
}

impl Experiment {
    fn check(&self, commands: &BattleCommands, phase: &str) {
        let expected = self.samples.iter().find(|s| s.phase == phase).unwrap();
        let b = commands.battle();
        let case = format!("{} {} seed={} {phase}", self.mode, self.spell, self.seed);
        for i in 0..ACTOR_SLOTS {
            let actor = b.actor(i);
            let sample = expected.actors.get(&i);
            assert_eq!(actor.is_some(), sample.is_some(), "{case} actor {i}");
            let (Some(actual), Some(pc)) = (actor, sample) else {
                continue;
            };
            let v = actual.vitals.current;
            assert_eq!(
                (
                    actual.role_id,
                    b.formation_slots[i],
                    actual.vitals.enabled,
                    v.hp,
                    v.qi,
                    v.mp
                ),
                (Some(pc.0), Some(pc.1), pc.2 != 0, pc.3, pc.4, pc.5),
                "{case} resources {i}",
            );
            let meter = b.timeline.meter(i).unwrap();
            assert_eq!(meter.held(), pc.7 != 0, "{case} hold {i}");
            if self.mode == "charge" && i == 10 && matches!(phase, "marker" | "after" | "released")
            {
                assert_eq!(
                    (meter.ready, meter.action, meter.preparing),
                    (pc.6[0], pc.6[1], pc.6[5] != 0),
                    "{case} charge"
                );
            }
        }
        assert_eq!(
            (b.rng.draws(), b.rng.state()),
            (expected.draws, expected.rng),
            "{case} RNG"
        );
    }

    fn replay(&self, data: &StatsData) {
        let mode = self.mode.as_str();
        let physical = self.spell == 0;
        let source = self.source;
        let mut patterns = [AttackPattern::Single; ACTOR_SLOTS];
        let actors = std::array::from_fn(|i| match i {
            0 | 1 => {
                let mut a = hero(101 + i as u32, if physical && i == 0 { 90 } else { 500 });
                if i == 0 && physical && mode.starts_with("area_") {
                    patterns[0] = AttackPattern::Row;
                    a.reduced_pattern = true;
                }
                Some(a)
            }
            5.. if self.ids[i - 5] != 0 => {
                let (a, pattern, _) = BattleSetup::build_enemy(data, self.ids[i - 5]).unwrap();
                patterns[i] = pattern;
                Some(a)
            }
            _ => None,
        });
        let mut b = BattleState::new(actors, Opening::PartyReady, self.seed, 0);
        let slots =
            std::array::from_fn(|i| b.actor(i).map(|_| if i < 5 { i + 1 } else { i - 4 } as u8));
        b.set_formation(slots, patterns);
        if mode.starts_with("boss") {
            let (next, pattern, _) = BattleSetup::build_enemy(data, 739).unwrap();
            b.zhonglou_second_form = Some(Box::new((next, pattern)));
        }
        let mut cmd = BattleCommands::new(b);
        cmd.set_running(true);
        let summon = matches!(
            mode,
            "replace" | "flee_roll" | "caster" | "area_replace" | "area_new"
        );
        if summon {
            for _ in 0..2 {
                cross(&mut cmd, 10);
                assert_eq!(turn(&mut cmd, 10), None);
            }
        }
        // The native fixture supplies crossing +0x590 even for a held source.
        // Stage that crossing before the hold, accept it only at the fire step.
        if mode == "caster" {
            cross(&mut cmd, 5);
        }
        cmd.battle_mut_for_test()
            .timeline
            .set_progress(source, READY_THRESHOLD, 0, false);
        let id = if physical {
            let target = self.target as usize;
            assert_eq!(
                cmd.battle().attack_mask(source, target),
                self.mask.iter().fold(0u16, |bits, i| bits | (1 << i))
            );
            cmd.queue_attack_with_markers(source, target, AttackMarkers::NATIVE)
                .unwrap()
        } else {
            let spell = data.magic(self.spell).unwrap();
            let targets = if self.target < 0 {
                let mask = std::array::from_fn(|i| self.mask.contains(&i));
                if source < 5 {
                    assert_eq!(cmd.battle().party_spell_target_mask(spell), mask);
                }
                SpellTargets::Group(mask)
            } else {
                SpellTargets::Single(self.target as usize)
            };
            if source < 5 {
                cmd.queue_party_spell(source, spell, 4, targets).unwrap()
            } else {
                let profile =
                    EnemyAiProfile::from_role(data.combat_role(self.ids[source - 5]).unwrap());
                cmd.queue_enemy_spell(source, &profile, self.spell, targets, data)
                    .unwrap()
            }
        };
        self.check(&cmd, "queued");
        dispatch(&mut cmd);
        let signals = |actor_idle| SpellAnimationSignals {
            actor_idle,
            group_valid: true,
            aborted: false,
        };
        let mut rest = REST;
        if let Some(effect) = self.effect {
            if source >= 5 {
                cmd.battle_mut_for_test()
                    .timeline
                    .set_progress(source, 0, READY_THRESHOLD, true);
                dispatch(&mut cmd);
            }
            cmd.start_spell_presentation(
                id,
                SpellTiming {
                    first_visual: 0.,
                    second_visual: 0.,
                    effect,
                },
            )
            .unwrap();
            self.check(&cmd, "group");
            let before = cmd
                .advance_spell_presentation(id, effect - 0.001, signals(true), rest, data)
                .unwrap();
            assert!(before.presentation.start_animation && before.effect.is_none());
            self.check(&cmd, "before");
        } else {
            self.check(&cmd, "group");
        }
        if matches!(
            mode,
            "pending" | "dead" | "replace" | "flee_roll" | "caster" | "area_replace"
        ) {
            fire_turn(&mut cmd, mode == "caster");
            self.check(&cmd, "fire");
            if mode != "pending" {
                cmd.normalize_resources();
                self.check(&cmd, "disabled");
            }
        }
        if summon {
            cross(&mut cmd, 10);
            assert_eq!(
                turn(&mut cmd, 10),
                Some(if mode == "area_new" { 7 } else { 5 })
            );
            self.check(&cmd, "summoned");
        }
        if mode.starts_with("boss") {
            let b = cmd.battle_mut_for_test();
            assert_eq!(b.set_poison(10, 3, true), Ok(false));
            b.apply_hp(10, -20000, 1);
            cmd.normalize_resources();
            self.check(&cmd, "form");
        }
        match mode {
            "shift" => {
                cmd.battle_mut_for_test().shuffle_party(&REST).unwrap();
                self.check(&cmd, "positions");
            }
            "area_move" | "move" => rest[5] = false,
            "barrier" => {
                cmd.battle_mut_for_test().actors[5]
                    .as_mut()
                    .unwrap()
                    .turn_effects
                    .status = Some((TimedStatus::MagicBarrier, 4))
            }
            "charge" => {
                cmd.battle_mut_for_test()
                    .timeline
                    .set_progress(10, 7000, 900, true);
            }
            _ => {}
        }
        let expired = matches!(mode, "caster" | "boss_caster");
        if let Some(effect) = self.effect {
            for (step, now) in [("marker", effect), ("after", effect + 0.001)] {
                let hit =
                    cmd.advance_spell_presentation(id, now, signals(step == "after"), rest, data);
                if expired {
                    assert_eq!(hit.unwrap_err(), CommandError::UnknownAction);
                } else {
                    let report = hit.unwrap();
                    assert_eq!(report.effect.is_some(), step == "marker");
                    assert_eq!(report.presentation.ended, step == "after");
                }
                self.check(&cmd, step);
            }
        } else {
            cmd.set_target_positions(rest);
            cmd.hit_frame(id, AttackMarkers::NATIVE.primary).unwrap();
            self.check(&cmd, "marker");
            assert_eq!(
                cmd.hit_frame(id, AttackMarkers::NATIVE.primary)
                    .unwrap_err(),
                CommandError::HitAlreadyConsumed
            );
        }
        if !expired {
            cmd.complete(id).unwrap();
        }
        assert_eq!(cmd.complete(id), Err(CommandError::UnknownAction));
        self.check(&cmd, "released");
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_SLOT_ORACLE from tools/pal3_slot_probe.py"]
fn native_slot_reuse_matches_command_queue_at_each_marker() {
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let db = vfs
        .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
        .unwrap();
    let data = test_data_with_combat(
        &gdb::read_roles(&db).unwrap(),
        &gdb::read_magic(&db).unwrap(),
    );
    let bytes = std::fs::read(std::env::var("PAL3_SLOT_ORACLE").unwrap()).unwrap();
    let cases: Vec<Experiment> = serde_json::from_slice(&bytes).unwrap();
    let mut covered = BTreeMap::new();
    for case in &cases {
        let seeds = covered
            .entry((case.spell, &case.mode))
            .or_insert_with(std::collections::BTreeSet::new);
        assert!(seeds.insert(case.seed));
        case.replay(&data);
    }
    assert_eq!(covered.len(), 24);
    assert!(covered.values().all(|seeds| seeds.len() == 16));
}

// The PC fixture calls 0x4f3e20 before it seeds the combat RNG. Inject
// the existing status without spending the next turn's first draw.
impl BattleState {
    pub(in crate::openpal3::combat) fn knockout_for_test(&mut self, slot: usize, source: i32) {
        let hp = self.actor(slot).unwrap().vitals.current.hp;
        self.apply_hp_packet(slot, -hp, source);
    }

    pub(in crate::openpal3::combat) fn silent_knockout_for_test(&mut self, slot: usize) {
        let hp = self.actor(slot).unwrap().vitals.current.hp;
        self.apply_hp_packet_with_reaction(slot, -hp, 0, false);
    }

    pub(in crate::openpal3::combat) fn prior_condition(&mut self, slot: usize, flag: u64) {
        use TimedStatus::*;
        let actor = self.actors[slot].as_mut().unwrap();
        let effect = match flag {
            0 => return,
            4 => {
                assert!(self.set_poison(slot, 3, true).unwrap());
                return;
            }
            14 => (Immobilized, 4),
            15 => (Silenced, 32767),
            16 => (ItemSealed, 32767),
            17 => (Asleep, 7),
            18 => (Confused, 32767),
            19 => (Berserk, 32767),
            20 => {
                actor.reflect = true;
                (Mirror, 5)
            }
            21 => (PhysicalBarrier, 4),
            22 => (MagicBarrier, 4),
            23 => {
                actor.vitals.invulnerable = true;
                (Hidden, 5)
            }
            _ => panic!("unexpected status {flag}"),
        };
        actor.turn_effects.status = Some(effect);
    }

    pub(in crate::openpal3::combat) fn departure_hit(&mut self, kind: &str) {
        match kind {
            "fire" | "lethal_fire" => {
                if kind == "lethal_fire" {
                    self.actors[10].as_mut().unwrap().vitals.current.hp = 1;
                }
                self.set_poison(10, 3, true).unwrap();
                self.process_poison_turn(10).unwrap();
            }
            "damage" => {
                self.apply_hp(10, -3, 0);
            }
            "lethal" => {
                self.apply_hp(10, -99999, 0);
            }
            _ => panic!("unexpected edit {kind}"),
        }
    }
}
