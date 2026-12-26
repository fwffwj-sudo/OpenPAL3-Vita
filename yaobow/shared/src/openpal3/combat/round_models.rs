//! Compare the real combat host and MV3 event stream against 0x513060.
//! The PC fixture controls only the initial actors, clock and environment.
//! No attack markers, clip completions or effect frames are injected here.
#[path = "enemy_live_tests.rs"]
mod enemy_live_tests;

use super::*;
use crate::openpal3::{
    combat::{
        lifecycle::{BattleOutcome, BattleSettings},
        settlement::BattleSettlement,
        setup::BattleSetup,
    },
    states::persistent_state::PersistentState,
};
use radiance::math::Vec3;
use serde_json::Value;
use std::path::PathBuf;

fn at(v: &Value) -> Vec3 {
    let f = |i: usize| v[i].as_f64().unwrap() as f32;
    Vec3::new(-f(0), f(1), -f(2))
}

fn distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x)
        .abs()
        .max((a.y - b.y).abs())
        .max((a.z - b.z).abs())
}

fn setup(assets: &Rc<AssetManager>, row: &Value) -> Box<BattlePresentationHost> {
    let data = assets.stats_data();
    let mut formation = [None; ACTOR_SLOTS];
    formation[0] = Some(3);
    formation[5] = Some(1);
    formation[10] = Some(6);
    let mut host = party_host(assets, formation, |actors| {
        actors[5] = Some(BattleSetup::build_enemy(&data, 706).unwrap().0);
        actors[10] = Some(BattleSetup::build_enemy(&data, 7301).unwrap().0);
        let a = actors[0].as_mut().unwrap();
        *a = PhysicalActor::new(
            20,
            Attributes {
                hp: 300,
                qi: 100,
                mp: 500,
                attack: 500,
                defense: row["defense"].as_i64().unwrap() as i32,
                speed: 8,
                luck: 1,
                ..Default::default()
            },
            Resources {
                hp: 300,
                qi: 100,
                mp: 500,
            },
        );
        a.role_id = Some(101);
    });
    let actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
    let mut b = BattleState::new(actors, Opening::EnemiesReady, 61, 0);
    b.set_formation(formation, [AttackPattern::Single; ACTOR_SLOTS]);
    b.set_arena_element(0);
    let line = b.timeline_mut();
    line.enable_patch_precision();
    line.set_progress(0, 5145, 0, false);
    line.hold_actor(0, true);
    line.set_progress(10, 11499, 0, false);
    host.commands = BattleCommands::new(b);
    host.commands.set_running(true);
    host.set_max_rounds(1);
    host.time = 0.;
    host.elapsed = 0.;
    host.cast_effects = crate::openpal3::combat::cast_effects::CastEffects::new(0.);
    // The input changes +6c directly without using 0x513600. +10c on
    // both models therefore remains 1 even at triple movement speed.
    host.cast_effects
        .set_world_scale_for_test(row["scale"].as_f64().unwrap() as f32);
    host.actor_clock.injected_scale = Some(1.);
    let starts = ArenaConfig::load(assets)
        .unwrap()
        .rest_positions(&formation)
        .unwrap();
    for (index, slot) in [0, 5, 10].into_iter().enumerate() {
        let entity = host.arena.actor(slot).unwrap();
        let start = if row["layout"] == "zero" {
            let ctl = RoleController::get_role_controller(entity.clone()).unwrap();
            let anim = ctl.inner::<RoleController>().active_animation();
            let zero = Vec3::new(0., 0., 0.);
            anim.inner::<AnimatedMeshComponent>()
                .set_model_bounds((zero, zero));
            zero
        } else {
            starts[slot].unwrap()
        };
        let expected = at(&row["initial"][index]["pos"]);
        assert!(
            distance(start, expected) < 0.001,
            "start {slot}: {start:?} vs {expected:?}"
        );
        let radius = host.arena.actor_contact_radius(slot).unwrap();
        assert!(
            (radius * 2. - row["widths"][index].as_f64().unwrap() as f32).abs() < 0.001,
            "{slot}: {radius}"
        );
        host.actor_clock.reset(slot);
        host.arena.rest_positions[slot] = Some(start);
        entity.transform().borrow_mut().set_position(&start);
    }
    host
}

fn run(assets: &Rc<AssetManager>, row: &Value) -> usize {
    let data = assets.stats_data();
    let mut host = setup(assets, row);
    let mut terminal = BattleTerminal::new(BattleSettings {
        max_rounds: 1,
        ..Default::default()
    });
    let mut world = PersistentState::new("OpenPAL3".into());
    world.party_mut().set_in_team(0, true);
    world
        .stats_mut()
        .apply_battle_progress(0, data.experience_threshold(20), 20)
        .unwrap();
    let magic = MagicState::default();
    let delta = 1. / row["hz"].as_f64().unwrap();
    let label = format!(
        "{}Hz x{} {} def={}",
        row["hz"], row["scale"], row["layout"], row["defense"]
    );
    let mut plan = None;
    let mut hits = 0;
    let mut form = Vec::new();
    let frames = row["frames"].as_array().unwrap();
    for (idx, f) in frames.iter().enumerate() {
        let frame = idx + 1;
        let step = if terminal.phase() == TerminalPhase::Fighting {
            let step = host.advance_trial(delta, &mut terminal, &magic).unwrap();
            if step.selected_ending {
                assert_eq!(frame, 2);
                let settlement = BattleSettlement::prepare(
                    host.commands.battle(),
                    &world,
                    &data,
                    BattleOutcome::Victory,
                    host.victory_reward_available(),
                )
                .unwrap();
                host.install_staged_inventory(&settlement, &data);
                host.begin_ending(
                    assets,
                    &terminal,
                    Some(settlement.report()),
                    EndingMusicState::default(),
                )
                .unwrap();
                plan = Some(settlement);
                host.advance_trial_ending_precise(true, delta, EndingUiInput::default(), false)
                    .unwrap()
            } else {
                step
            }
        } else {
            host.advance_trial_ending_precise(false, delta, EndingUiInput::default(), false)
                .unwrap_or_else(|e| panic!("{label} frame {frame}: {e:#}"))
        };
        if let Some(settlement) = &mut plan {
            settlement.apply_late_inventory(&step).unwrap();
            let card = settlement.report().result_cards[0].as_ref().unwrap();
            assert_eq!(f["field_hp"], card.current.hp);
            assert_eq!(card.conditions, [false; 5]);
        }
        hits += step.melees.iter().map(|(_, m)| m.hits.len()).sum::<usize>();
        hits += step
            .casts
            .iter()
            .filter(|(_, cast)| cast.callback.as_ref().is_some_and(|cb| cb.effect.is_some()))
            .count();
        host.update_models(delta as f32);
        let b = host.commands.battle();
        let a = b.actor(0).unwrap();
        let flags = a.poison.active.map(u8::from);
        let meter = b.timeline().meter(5).unwrap();
        let state = serde_json::json!([
            host.commands.rounds(),
            meter.action,
            a.vitals.current.hp,
            b.actor(5).unwrap().vitals.current.mp,
            flags,
            hits,
            b.rng().draws(),
            b.rng().state()
        ]);
        let pc = serde_json::json!([
            f["rounds"],
            f["meter"][1],
            f["party_hp"],
            f["mp"],
            f["poisons"],
            f["effects"],
            f["draws"],
            f["state"]
        ]);
        assert_eq!(state, pc, "{label} frame {frame}");
        for (j, slot) in [0, 5, 10].into_iter().enumerate() {
            let entity = host.arena.actor(slot).unwrap();
            let p = entity.transform().borrow().position();
            let expected = at(&f["actors"][j]["pos"]);
            assert!(
                distance(p, expected) < 0.002,
                "{label} F{frame} {slot} pos {p:?} vs {expected:?}"
            );
            let key = slot.to_string();
            if let Some(clock) = f["clips"].get(&key) {
                let role = RoleController::get_role_controller(entity.clone()).unwrap();
                let name = role.inner::<RoleController>().active_animation_name();
                assert_eq!(
                    name,
                    if slot == 5 { "x1" } else { "g" },
                    "{label} {slot} F{frame}"
                );
                assert_eq!(
                    clock[1],
                    host.actor_clock.ticks(slot),
                    "{label} F{frame} {slot} ticks"
                );
            }
            if slot >= 5 {
                let ordered = host.queued[slot].is_some()
                    || host.casts[slot].is_some()
                    || host.melees[slot].is_some()
                    || host.melee_tails[slot].is_some();
                let pc_order = f["orders"].as_array().unwrap().iter().any(|o| o[3] == slot);
                if ordered != pc_order {
                    form.push((slot, frame, ordered));
                }
            }
        }
    }
    assert_eq!(hits, 2);
    assert!(form.is_empty(), "{label} order differences {form:?}");
    plan.unwrap().commit(&mut world).unwrap();
    assert_eq!(world.stats().character(0).unwrap().current().hp, 300);
    frames.len()
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_models.py"]
fn native_round_models_track_full_action_while_award_is_staged() {
    let path = PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap()).join("round_models.json");
    let all: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let rows = all["cases"].as_array().unwrap();
    assert_eq!(rows.len(), 16);
    let assets = assets();
    let frames: usize = rows.iter().map(|row| run(&assets, row)).sum();
    assert_eq!(frames, 2444);
}

fn full_round(assets: &Rc<AssetManager>, row: &Value) -> usize {
    let mut host = setup(assets, row);
    let limit = row["limit"].as_i64().unwrap() as i32;
    host.set_max_rounds(limit);
    if !row["isolated"].as_bool().unwrap() {
        host.actor_clock.injected_scale = None;
    }
    let mut terminal = BattleTerminal::new(BattleSettings {
        max_rounds: limit,
        ..Default::default()
    });
    let magic = MagicState::default();
    let delta = row["dt"].as_f64().unwrap();
    let model_delta = row["model_dt"].as_f64().unwrap();
    let label = format!(
        "{}Hz x{} dt={delta:.15} model={model_delta:.15} isolated={}",
        row["hz"], row["scale"], row["isolated"]
    );
    let mut hits = 0;
    let frames = row["frames"].as_array().unwrap();
    for (idx, f) in frames.iter().enumerate() {
        let frame = idx + 1;
        let mut step = host
            .advance_trial(delta, &mut terminal, &magic)
            .unwrap_or_else(|e| panic!("{label} F{frame}: {e:#}"));
        assert_eq!(
            step.selected_ending,
            frame == frames.len(),
            "{label} F{frame}"
        );
        if step.selected_ending {
            assert_eq!(terminal.phase(), TerminalPhase::Defeat);
            host.begin_ending(assets, &terminal, None, EndingMusicState::default())
                .unwrap();
            step = host
                .advance_trial_ending_precise(true, delta, EndingUiInput::default(), false)
                .unwrap();
        }
        hits += step.melees.iter().map(|(_, m)| m.hits.len()).sum::<usize>();
        hits += step
            .casts
            .iter()
            .filter(|(_, cast)| cast.callback.as_ref().is_some_and(|cb| cb.effect.is_some()))
            .count();
        host.update_models_precise(model_delta);
        let battle = host.commands.battle();
        let flags = battle.actor(0).unwrap().poison.active.map(u8::from);
        let state = serde_json::json!([
            host.commands.rounds(),
            flags,
            hits,
            battle.rng().draws(),
            battle.rng().state()
        ]);
        let pc = serde_json::json!([
            f["rounds"],
            f["poisons"],
            f["effects"],
            f["draws"],
            f["state"]
        ]);
        assert_eq!(state, pc, "{label} F{frame}");
        for (j, slot) in [0, 5, 10].into_iter().enumerate() {
            let a = &f["actors"][j];
            let meter = battle.timeline().meter(slot).unwrap();
            let live = battle.actor(slot).unwrap().vitals.current;
            let got = [
                meter.ready,
                meter.action,
                i32::from(meter.preparing),
                i32::from(meter.held()),
                live.hp,
                live.mp,
            ];
            let want = [
                &a["meter"][0],
                &a["meter"][1],
                &a["meter"][5],
                &a["meter"][6],
                &a["hp"],
                &a["mp"],
            ]
            .map(|v| v.as_i64().unwrap() as i32);
            assert_eq!(got, want, "{label} F{frame} slot {slot}");
            let entity = host.arena.actor(slot).unwrap();
            let p = entity.transform().borrow().position();
            let expected = at(&a["pos"]);
            assert!(
                distance(p, expected) < 0.002,
                "{label} F{frame} {slot} pos {p:?} vs {expected:?}"
            );
            let ctl = RoleController::get_role_controller(entity.clone()).unwrap();
            let name = ctl.inner::<RoleController>().active_animation_name();
            assert_eq!(a["name"], name, "{label} F{frame} slot {slot} clip");
            let length = a["length"].as_u64().unwrap();
            let tick = a["tick"].as_u64().unwrap() % length;
            assert_eq!(
                u64::from(host.actor_clock.ticks(slot)),
                tick,
                "{label} F{frame} {slot} ticks {name}"
            );
            let row = battle.feedback.rows()[slot];
            assert!(
                (row - f["heights"][slot].as_f64().unwrap() as f32).abs() < 0.0001,
                "{label} F{frame} {slot} row {row}"
            );
            let ordered = host.queued[slot].is_some()
                || host.casts[slot].is_some()
                || host.melees[slot].is_some()
                || host.melee_tails[slot].is_some();
            let pc_order = f["orders"].as_array().unwrap().iter().any(|o| o[3] == slot);
            assert_eq!(ordered, pc_order, "{label} F{frame} {slot} order");
        }
    }
    frames.len()
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE from tools/pal3_enemy_models.py"]
fn native_round_live_until_defeat() {
    let path = PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap()).join("round_live.json");
    let all: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let assets = assets();
    for (name, expected) in [("cases", 4884), ("isolated", 1507), ("mixed", 2442)] {
        let frames: usize = all[name]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| full_round(&assets, row))
            .sum();
        assert_eq!(frames, expected, "{name}");
    }
}
