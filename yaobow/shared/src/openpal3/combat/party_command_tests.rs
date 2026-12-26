use super::*;
use crate::openpal3::{
    combat::{
        battle::{BattleState, PhysicalActor},
        commands::{CommandEvent, CommandKind},
        tactics::{TacticOption, Tactics},
        timeline::{Opening, READY_THRESHOLD},
        ui::BattleUi,
    },
    loaders::stats::test_data_with_combat_items,
    states::stats::{Attributes, Resources},
};
use fileformats::pal3::gdb::MagicDefinition;
use serde::Deserialize;

fn state(slots: &[usize], seed: u32) -> BattleState {
    let actors = std::array::from_fn(|i| {
        slots.contains(&i).then(|| {
            PhysicalActor::new(
                20,
                Attributes {
                    hp: 900,
                    qi: 100,
                    mp: 1000,
                    speed: 8,
                    ..Default::default()
                },
                Resources {
                    hp: 900,
                    qi: 100,
                    mp: 500,
                },
            )
        })
    });
    BattleState::new(actors, Opening::PartyReady, seed, 5000)
}

fn candidates() -> (StatsData, MagicState) {
    let spell = MagicDefinition {
        id: 317,
        kind: 3,
        target_mode: 1,
        usable_by: [true; 5],
        prerequisite: -1,
        ..Default::default()
    };
    let data = test_data_with_combat_items(&[], &[spell], &[]);
    let mut magic: MagicState = serde_json::from_str(r#"{"learned":[{},{},{},{},{}]}"#).unwrap();
    for i in 0..5 {
        assert!(magic.learn(i, 317, &data));
    }
    (data, magic)
}

#[test]
fn strategy_confirmation_consumes_one_turn_then_automatic_attack_runs_without_a_prompt() {
    let (data, magic) = candidates();
    let mut c = BattleCommands::new(state(&[0, 5], 1));
    let mut menu = TacticsMenu::new(c.battle.tactics[0]);
    assert_eq!(c.confirm_tactics(0, menu), Ok(None));
    assert!(c.is_ready(0));
    assert!(menu.toggle(TacticOption::Automatic));
    assert!(c.confirm_tactics(0, menu).unwrap().is_some());
    assert!(!c.is_ready(0));
    assert_eq!(c.battle.timeline().meter(0).unwrap().ready, READY_THRESHOLD);
    assert!(c.advance_to(0.).unwrap().is_empty());
    assert_eq!(c.battle.timeline().meter(0).unwrap().ready, 0);
    c.battle
        .timeline_mut()
        .set_progress(0, READY_THRESHOLD, 0, false);
    assert!(c.is_ready(0));
    assert!(!c.ready_actors().any(|i| i == 0));
    let id = c
        .queue_automatic_party_order(0, [true; 11], &magic, &data, |_| true)
        .unwrap()
        .unwrap();
    assert_eq!(c.battle.rng().draws(), 1);
    assert!(c.manual.previous[0].is_none());
    assert!(matches!(c.advance_to(0.).unwrap().as_slice(),
        [CommandEvent::Started{id:actual,source:0,target:5}] if *actual==id));
    c.shortcuts(TacticShortcuts {
        clear: true,
        ..Default::default()
    });
    assert!(!c.battle.tactics[0].automatic);
    assert_eq!(c.melee_presentation_slots(id), Ok((0, 5)));
}

#[test]
fn backup_survives_a_battle_and_a_summon_forces_retargeting_without_overwriting_other_roles() {
    let (data, magic) = candidates();
    let mut c = BattleCommands::new(state(&[0, 1, 5, 6], 1));
    c.queue_attack_with_markers(0, 5, AttackMarkers::NATIVE)
        .unwrap();
    c.queue_defend(1).unwrap();
    assert_eq!(c.manual.force, [false, false, true, true, true]);
    let session = c.party_session();
    let mut c = BattleCommands::new(state(&[0, 1, 5, 6], 2));
    c.restore_session(session);
    assert_eq!(c.manual.force, [true; 5]);
    c.battle.actor_mut_for_test(6).vitals.current.hp = 1;
    c.shortcuts(TacticShortcuts {
        repeat: true,
        ..Default::default()
    });
    let ManualStep::Continue(Some(id)) = c.manual_step(0, [true; 11], &magic, &data).unwrap()
    else {
        panic!("expected repeat")
    };
    assert_eq!(c.manual.previous[0].unwrap().anchor, Some(6));
    assert_eq!(c.manual.previous[1].unwrap().choice, Choice::Defend);
    assert_eq!(c.manual.repeat, [false; 5]);
    assert!(c.manual.force[0]);
    c.cancel(id).unwrap();
    c.remember_melee(0, 5);
    assert!(!c.manual.force[0]);
    c.discard_slot_orders(6);
    assert!(c.manual.force[0]);
    c.sword_chosen(0);
    assert!(!c.manual.force[0]);
    assert_eq!(c.manual.previous[0].unwrap().anchor, Some(5));
}

#[test]
fn repeat_uses_the_current_spell_rank_and_does_not_overwrite_history_on_fallback() {
    let (data, magic) = candidates();
    let mut c = BattleCommands::new(state(&[0, 1, 5], 1));
    let id = c
        .queue_party_spell(0, data.magic(317).unwrap(), 1, SpellTargets::Single(1))
        .unwrap();
    c.cancel(id).unwrap();
    let original = c.manual.previous[0].unwrap();
    let mut save = serde_json::to_value(&magic).unwrap();
    save["learned"][0]["317"]["level"] = serde_json::json!(2);
    let raised = serde_json::from_value(save).unwrap();
    let id = c
        .repeat_selection(0, original, [true; 11], &raised, &data)
        .unwrap()
        .unwrap();
    assert_eq!(c.queue[c.find(id).unwrap()].unwrap().spell.unwrap().rank, 3);
    c.cancel(id).unwrap();
    c.battle.apply_party_condition(0, 15, true);
    let id = c
        .repeat_selection(0, original, [true; 11], &raised, &data)
        .unwrap()
        .unwrap();
    let cmd = c.queue[c.find(id).unwrap()].unwrap();
    assert!(cmd.kind == CommandKind::Attack && cmd.target == 5);
    assert_eq!(c.manual.previous[0], Some(original));
}

type Pulse = (usize, String, u32, u32, u32, usize, [[u8; 2]; 5], Vec<u32>);
type Quick = (
    usize,
    String,
    u32,
    u8,
    [(i32, i32, bool, bool); 2],
    bool,
    Option<usize>,
    Option<usize>,
    u32,
    u32,
);
#[derive(Deserialize)]
struct Commands {
    heartbeat: Vec<Pulse>,
    quick: Vec<Quick>,
}

#[test]
#[ignore = "requires PAL3_REPEAT_ORACLE from pal3_party_repeat.py"]
fn pc_party_command_heartbeat_and_quick_attack_queue() {
    let trace: Commands = serde_json::from_slice(
        &std::fs::read(std::env::var("PAL3_REPEAT_ORACLE").unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!((trace.heartbeat.len(), trace.quick.len()), (40, 570));
    let (data, magic) = candidates();
    for (source, mode, exit, callback, kind, anchor, pending, _) in trace.heartbeat {
        let mut c = BattleCommands::new(state(&[0, 1, 2, 3, 4, 9, 10], 1));
        let empty = matches!(mode.as_str(), "repeat_empty" | "repeat_without_foes");
        if !empty {
            c.remember_cast(source, 317, SpellTargets::Single(1), false);
        }
        c.manual.quick = [mode.starts_with("quick"); 5];
        c.manual.repeat = [mode != "quick_only"; 5];
        if matches!(mode.as_str(), "quick_miss" | "quick_then_repeat") {
            c.battle.apply_party_condition(9, 23, true);
            if mode == "quick_miss" {
                c.manual.repeat[source] = false;
            }
        } else if mode == "repeat_fail" {
            c.battle.apply_party_condition(source, 15, true);
        } else if mode == "repeat_without_foes" {
            for i in 9..=10 {
                let v = &mut c.battle.actor_mut_for_test(i).vitals;
                v.enabled = false;
                v.current.hp = 0;
            }
        }
        assert!(c.stop_for_manual_prompt(source));
        let step = c.manual_step(source, [true; 11], &magic, &data).unwrap();
        assert_eq!(
            matches!(step, ManualStep::Prompt),
            exit == 0x513b17,
            "{source} {mode}"
        );
        let command = c.queue.iter().flatten().next();
        let op = match command.map(|v| v.kind) {
            None => 0,
            Some(CommandKind::Spell) => 0x514870,
            Some(CommandKind::Attack) => 0x513fd0,
            _ => unreachable!(),
        };
        assert_eq!(op, callback, "{source} {mode}");
        if let Some(saved) = c.manual.previous[source] {
            assert_eq!(saved.anchor, Some(anchor), "{source} {mode}");
            assert_eq!(saved.choice == Choice::Attack, kind == 0x103);
        } else {
            assert!(empty);
        }
        assert_eq!(
            std::array::from_fn(|i| [u8::from(c.manual.repeat[i]), u8::from(c.manual.quick[i])]),
            pending
        );
        assert_eq!(c.battle.rng().draws(), 1);
    }
    for (source, mode, seed, save, actors, attempt, target, saved, draws, end) in trace.quick {
        let mut c = BattleCommands::new(state(&[source, 9, 10], seed));
        c.battle.tactics[source].attack = true;
        let original = Selection::new(Choice::Cast(317), Some(1));
        c.manual.previous[source] = Some(original);
        for (i, (hp, max, enabled, removed)) in actors.into_iter().enumerate() {
            let a = c.battle.actor_mut_for_test(i + 9);
            a.vitals.current.hp = hp;
            a.vitals.maximum.hp = max;
            a.vitals.enabled = enabled;
            a.vitals.removed = removed;
        }
        let mut rest = [true; 11];
        if mode == "cond23" {
            c.battle.apply_party_condition(10, 23, true);
        }
        if mode == "escaping" {
            c.battle.actor_mut_for_test(10).escaping = true;
        }
        if mode == "moving" {
            rest[10] = false;
        }
        let id = c.fallback(source, save != 0, rest).unwrap();
        assert_eq!(
            id.map(|v| c.queue[c.find(v).unwrap()].unwrap().target),
            target,
            "{mode} {source} {seed}"
        );
        assert_eq!(c.battle.tactics[source].attack, !attempt);
        assert_eq!(c.manual.force[source], saved.is_none());
        assert_eq!(
            c.manual.previous[source],
            Some(saved.map_or(original, |slot| Selection::new(Choice::Attack, Some(slot))))
        );
        assert_eq!(
            (c.battle.rng().draws(), c.battle.rng().state()),
            (draws, end)
        );
        if let Some(id) = id {
            assert!(
                matches!(c.advance_to(0.).unwrap().as_slice(),
                [CommandEvent::Started{id:actual,..}] if *actual==id),
                "{mode} {source} {seed}"
            );
        }
    }
}

#[derive(Deserialize)]
struct Interrupt {
    kind: u32,
    hotkey: u8,
    previous: u32,
    blocked: bool,
    frames: Vec<MenuFrame>,
}
#[derive(Deserialize)]
struct MenuFrame {
    scan: Scan,
}
#[derive(Deserialize)]
struct Scan {
    open: u8,
    queued: usize,
    flags: [u8; 6],
    history: [i32; 4],
    command: [i32; 4],
    pending: [u8; 2],
    meter: [i32; 4],
    draws: u32,
}

#[test]
#[ignore = "requires PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
fn pc_party_command_shortcuts_interrupt_open_menus_before_confirmed_orders() {
    #[derive(Deserialize)]
    struct Trace {
        interrupts: Vec<Interrupt>,
    }
    let trace: Trace = serde_json::from_slice(
        &std::fs::read(std::env::var("PAL3_TACTICS_TRACE").unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(trace.interrupts.len(), 44);
    let mut checked = 0;
    let (data, magic) = candidates();
    for row in trace.interrupts {
        let mut c = BattleCommands::new(state(&[0, 5], 1));
        c.battle.tactics[0] = Tactics::from_battle([1, 1, 1, 1, 1, 0]);
        if row.previous == 0x109 {
            c.remember_defense(0);
        }
        let mut ui = BattleUi::default();
        assert!(ui.select_source(&c, 0));
        match row.kind {
            0 => {}
            0x103 => assert!(ui.begin_attack(&c)),
            0x109 => assert!(ui.choose_defend()),
            0x10a => assert!(ui.begin_tactics(&c)),
            _ => unreachable!(),
        }
        ui.poll_shortcuts(&mut c, [1, 2, 4].map(|bit| row.hotkey & bit != 0), false);
        for (frame, expected) in row.frames.iter().map(|v| &v.scan).enumerate() {
            let label = format!(
                "menu {} hotkey {} blocked {} @ {frame}",
                row.kind, row.hotkey, row.blocked
            );
            ui.poll_shortcuts(&mut c, [false; 3], frame == 0 && row.blocked);
            let submitted = ui.apply_pending(&mut c).unwrap();
            if submitted.is_none() && !ui.is_open() && c.stop_for_manual_prompt(0) {
                assert!(matches!(
                    c.manual_step(0, [true; 11], &magic, &data).unwrap(),
                    ManualStep::Continue(_)
                ));
            }
            let command = match c.queue.iter().flatten().next() {
                Some(cmd) if cmd.kind == CommandKind::Attack => [0x103, 0, 0, cmd.target as i32],
                Some(cmd) if cmd.kind == CommandKind::Defend => [0x109, 0, 0, -1],
                None => [0; 4],
                _ => unreachable!(),
            };
            let history = match c.manual.previous[0] {
                Some(Selection {
                    choice: Choice::Defend,
                    ..
                }) => [0x109, 0, 0, -1],
                Some(Selection {
                    choice: Choice::Attack,
                    anchor: Some(slot),
                    ..
                }) => [0x103, 0, 0, slot as i32],
                None => [0; 4],
                _ => unreachable!(),
            };
            assert_eq!(u8::from(ui.is_open()), expected.open, "{label}");
            assert_eq!(command, expected.command, "{label}");
            assert_eq!(history, expected.history, "{label}");
            assert_eq!(c.queue.iter().flatten().count(), expected.queued, "{label}");
            assert_eq!(c.battle.rng().draws(), expected.draws, "{label}");
            assert_eq!(
                [c.manual.repeat[0], c.manual.quick[0]].map(u8::from),
                expected.pending,
                "{label}"
            );
            assert_eq!(c.battle.tactics[0].to_battle(), expected.flags, "{label}");
            assert_eq!(
                c.battle.timeline().meter(0).unwrap().ready,
                expected.meter[0],
                "{label}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 92);
}
