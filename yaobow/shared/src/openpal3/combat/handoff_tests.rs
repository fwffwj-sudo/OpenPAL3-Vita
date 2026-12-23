//! PC 1.04 callback order, including splits inside 0x513060. Match
//! the outputs, never use the captured recipient's HP to drive a hit.
use super::*;
use crate::openpal3::{
    combat::{
        battle::{AttackPattern, PhysicalActor},
        setup::BattleSetup,
        timeline::Opening,
    },
    loaders::stats::{StatsData, test_data_with_combat},
    states::stats::{Attributes, Resources},
};
use common::store_ext::StoreExt2;
use fileformats::pal3::gdb;
use serde_json::Value;
use std::path::PathBuf;

const REST: [bool; ACTOR_SLOTS] = [true; ACTOR_SLOTS];

impl BattleCommands {
    pub(in crate::openpal3::combat) fn earlier_confirm_for_test(&mut self) {
        self.insert_command(0, 0, CommandKind::Confirm).unwrap();
    }
}

fn hero() -> PhysicalActor {
    let mut a = PhysicalActor::new(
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
            qi: 100,
            mp: 500,
        },
    );
    a.role_id = Some(101);
    a
}

fn cross(cmd: &mut BattleCommands, slot: usize) {
    let line = cmd.battle.timeline_mut();
    line.set_progress(slot, READY_THRESHOLD - 1, 0, false);
    assert!(line.advance_to(line.time() + 0.1, std::array::from_fn(|i| i == slot)));
}

fn accept(cmd: &mut BattleCommands, slot: usize) -> Option<usize> {
    let turns = cmd
        .accept_turns(TurnGates {
            actor_idle: std::array::from_fn(|i| i == slot),
            ui_open: false,
            external_mode_allows_turns: true,
        })
        .unwrap()
        .turns;
    assert_eq!(turns.len(), 1);
    turns[0].summoned
}

fn setup(case: &Value, data: &StatsData) -> (BattleCommands, ActionId, usize, u32) {
    let seed = case["seed"].as_u64().unwrap() as u32;
    let spell = case["spell"].as_u64().unwrap() as u32;
    let src = case["source"].as_u64().unwrap() as usize;
    let mut slots = std::array::from_fn(|_| None);
    slots[0] = Some(hero());
    let mut patterns = [AttackPattern::Single; ACTOR_SLOTS];
    for (i, role) in [(5, 7302), (10, if src == 5 { 7378 } else { 738 })] {
        if i >= src {
            let (a, pattern, _) = BattleSetup::build_enemy(data, role).unwrap();
            slots[i] = Some(a);
            patterns[i] = pattern;
        }
    }
    let positions = std::array::from_fn(|i| {
        slots[i]
            .as_ref()
            .map(|_| if i == 0 { 3 } else { (i - 4) as u8 })
    });
    let mut b = BattleState::new(slots, Opening::EnemiesReady, seed, 0);
    b.set_formation(positions, patterns);
    b.set_arena_element(0);
    b.timeline_mut().enable_patch_precision();
    if src == 10 {
        let (a, pattern, _) = BattleSetup::build_enemy(data, 739).unwrap();
        b.zhonglou_second_form = Some(Box::new((a, pattern)));
    }
    let mut cmd = BattleCommands::new(b);
    cmd.set_running(true);
    if src == 5 {
        for _ in 0..2 {
            cross(&mut cmd, 10);
            assert_eq!(accept(&mut cmd, 10), None);
        }
        // The forced edge crosses while held. Stage it before the hold,
        // accept it only after the cast reaches the selected callback.
        cross(&mut cmd, 5);
        cross(&mut cmd, 10);
        cmd.battle.seed_decision_for_test(seed);
    }
    let earlier = case["hole"]
        .as_bool()
        .unwrap_or(src == 5)
        .then(|| cmd.insert_command(0, 0, CommandKind::Confirm).unwrap());
    let role = cmd.battle.actor(src).unwrap().role_id.unwrap();
    let profile = EnemyAiProfile::from_role(data.combat_role(role).unwrap());
    let id = match spell {
        0 | 245 => cmd
            .queue_enemy_offensive_with_markers(
                src,
                &profile,
                REST,
                data,
                Some(AttackMarkers::NATIVE),
            )
            .unwrap()
            .unwrap(),
        201 => cmd
            .queue_enemy_spell(src, &profile, spell, SpellTargets::Single(0), data)
            .unwrap(),
        256 => cmd
            .queue_enemy_spell(
                src,
                &profile,
                spell,
                SpellTargets::Group(std::array::from_fn(|i| i == 0)),
                data,
            )
            .unwrap(),
        _ => unreachable!(),
    };
    if spell != 0 {
        assert_eq!(cmd.spell_action(id), Ok((src, spell)));
    }
    if let Some(hole) = earlier
        && case.get("after").is_none()
    {
        cmd.cancel(hole).unwrap();
    }
    (cmd, id, src, spell)
}

fn check(cmd: &BattleCommands, src: usize, f: &Value, phase: &str) {
    let a = cmd.battle.actor(src).unwrap();
    let rng = cmd.battle.rng();
    let snapshot = serde_json::json!([
        a.role_id,
        a.vitals.current.hp,
        a.vitals.current.mp,
        a.vitals.enabled,
        cmd.battle.actor(0).unwrap().vitals.current.hp,
        rng.draws(),
        rng.state()
    ]);
    assert_eq!(
        snapshot,
        serde_json::json!([
            f["role"],
            f["hp"],
            f["mp"],
            f["enabled"],
            f["party_hp"],
            f["draws"],
            f["state"]
        ]),
        "{phase}"
    );
}

fn replace(cmd: &mut BattleCommands, case: &Value, src: usize) {
    check(cmd, src, &case["before"], "before replacement");
    if src == 10 {
        cmd.battle.knockout_for_test(src, 0);
        cmd.discard_replaced_actor_orders();
    } else {
        cmd.battle.actor_mut_for_test(src).vitals.current.hp = 1;
        assert!(cmd.battle.set_poison(src, 3, true).unwrap());
        assert_eq!(accept(cmd, 5), None);
        check(cmd, src, &case["poison"], "lethal fire");
        cmd.normalize_resources();
        check(cmd, src, &case["disabled"], "normalization");
        assert_eq!(accept(cmd, 10), Some(5));
    }
    check(cmd, src, &case["swap"], "new occupant");
    assert_eq!(cmd.processed_turns[src], 0);
}

fn scan(cmd: &mut BattleCommands) {
    cmd.advance_to(cmd.battle.timeline().time()).unwrap();
}

fn spell_step(
    cmd: &mut BattleCommands,
    id: ActionId,
    elapsed: f32,
    idle: bool,
    data: &StatsData,
) -> CastingReport {
    cmd.advance_spell_presentation(
        id,
        elapsed,
        SpellAnimationSignals {
            actor_idle: idle,
            group_valid: true,
            aborted: false,
        },
        REST,
        data,
    )
    .unwrap()
}

fn start(cmd: &mut BattleCommands, id: ActionId) {
    cmd.start_spell_presentation(
        id,
        SpellTiming {
            first_visual: 0.,
            second_visual: 0.,
            effect: 1.,
        },
    )
    .unwrap();
}

fn controlled(case: &Value, data: &StatsData) {
    let (mut cmd, id, src, spell) = setup(case, data);
    let edge = case["edge"].as_str().unwrap();
    let mut effects = 0;
    if edge == "queued" {
        replace(&mut cmd, case, src);
    }
    scan(&mut cmd);
    if spell == 0 {
        if matches!(edge, "built" | "owned" | "swing" | "work") {
            replace(&mut cmd, case, src);
        }
        if cmd.find(id).is_ok() {
            assert_eq!(
                cmd.hit_frame(id, AttackMarkers::NATIVE.primary)
                    .unwrap()
                    .len(),
                1
            );
            effects += 1;
            assert!(matches!(
                cmd.hit_frame(id, AttackMarkers::NATIVE.primary),
                Err(CommandError::HitAlreadyConsumed)
            ));
        }
        if matches!(edge, "past" | "return") {
            replace(&mut cmd, case, src);
        }
    } else {
        if edge != "queued" && spell != 256 {
            cmd.battle.timeline_mut().set_progress(
                src,
                0,
                if edge == "charging" {
                    1000
                } else {
                    READY_THRESHOLD
                },
                true,
            );
            if matches!(edge, "charging" | "full") {
                replace(&mut cmd, case, src);
            }
            scan(&mut cmd);
        }
        if edge == "handoff" {
            replace(&mut cmd, case, src);
        }
        if case["hole"] != false {
            scan(&mut cmd);
        }
        if cmd.find(id).is_ok() {
            start(&mut cmd, id);
            if edge == "built" {
                replace(&mut cmd, case, src);
            }
            cmd.claim_cast(id);
            if matches!(edge, "owned" | "first") {
                replace(&mut cmd, case, src);
            }
        }
        if cmd.find(id).is_ok() {
            let busy = case["reaction"] == true;
            let before = spell_step(&mut cmd, id, 0., !busy, data);
            assert!(before.effect.is_none());
            if matches!(edge, "early" | "due") {
                replace(&mut cmd, case, src);
            }
            if cmd.find(id).is_ok() && !before.presentation.ended {
                if busy {
                    let waiting = spell_step(&mut cmd, id, 1., false, data);
                    assert!(!waiting.presentation.ended && waiting.effect.is_none());
                }
                let marker = spell_step(&mut cmd, id, 1.125, true, data);
                effects += usize::from(marker.effect.is_some());
                assert!(marker.presentation.ended);
            }
            if edge == "past" {
                replace(&mut cmd, case, src);
            }
        }
    }
    if cmd.find(id).is_ok() {
        cmd.complete(id).unwrap();
    }
    assert_eq!(cmd.complete(id), Err(CommandError::UnknownAction));
    let end = case["frames"].as_array().unwrap().last().unwrap();
    assert_eq!(end["effects"], effects);
    check(&cmd, src, end, "retirement");
}

fn regular(case: &Value, data: &StatsData, links: &fileformats::pal3::effect_link::EffectLinks) {
    let (mut cmd, id, src, spell) = setup(case, data);
    let mut launched = None;
    let mut ended = false;
    let mut effects = 0;
    for (index, f) in case["frames"].as_array().unwrap().iter().enumerate() {
        let frame = index + 1;
        for event in cmd.advance_trial_clock(frame as f32 * 0.125, true).unwrap() {
            if let CommandEvent::SpellReady {
                id: actual,
                source,
                spell_id,
            } = event
            {
                assert_eq!((actual, source, spell_id), (id, src, spell));
                assert!(launched.replace(frame).is_none());
                cmd.start_authored_spell_presentation(id, links, data)
                    .unwrap();
                cmd.claim_cast(id);
            }
        }
        if let Some(built) = launched
            && frame >= built + 2
            && cmd.find(id).is_ok()
            && !ended
        {
            let elapsed = frame - built - 2;
            let step = spell_step(
                &mut cmd,
                id,
                elapsed as f32 * 0.125,
                elapsed == 0 || elapsed >= 15,
                data,
            );
            effects += usize::from(step.effect.is_some());
            ended = step.presentation.ended;
        }
        if frame <= 11 {
            let meter = cmd.battle.timeline().meter(src).unwrap();
            assert_eq!(f["meter"][1], meter.action, "frame {frame}");
        }
        assert_eq!(f["effects"], effects, "frame {frame}");
        check(&cmd, src, f, &format!("regular frame {frame}"));
        if case["after"] == frame {
            replace(&mut cmd, case, src);
        }
    }
    if cmd.find(id).is_ok() {
        assert!(ended);
        cmd.complete(id).unwrap();
    }
    assert!(!cmd.source_busy(src));
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_replacements.py"]
fn native_handoff_replays_form_change_and_fire_reinforcement() {
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let db = vfs
        .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
        .unwrap();
    let links = fileformats::pal3::effect_link::EffectLinks::read(
        &vfs.read_to_end("/basedata/basedata/cbdata/efflinker.dat")
            .unwrap(),
    )
    .unwrap();
    let data = test_data_with_combat(
        &gdb::read_roles(&db).unwrap(),
        &gdb::read_magic(&db).unwrap(),
    );
    let path = PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap()).join("replacements.json");
    let all: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    for (name, count) in [("spells", 38), ("melee", 8), ("fire", 25), ("regular", 8)] {
        let cases = all[name].as_array().unwrap();
        assert_eq!(cases.len(), count);
        for case in cases {
            eprintln!(
                "{name} {} seed {} edge {} after {} hole {} reaction {}",
                case["spell"],
                case["seed"],
                case["edge"],
                case["after"],
                case["hole"],
                case["reaction"]
            );
            if name == "regular" {
                regular(case, &data, &links);
            } else {
                controlled(case, &data);
            }
        }
    }
}
