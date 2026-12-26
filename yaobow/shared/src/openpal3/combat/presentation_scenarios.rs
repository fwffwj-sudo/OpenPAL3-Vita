//! Real model/animation driver with controlled scalar combat fixtures.
use super::*;
use crate::openpal3::{
    asset_manager::AssetManager,
    combat::{
        arena::{ArenaConfig, party_battle_model},
        battle::{AttackPattern, BattleState, PhysicalActor},
        timeline::{Opening, READY_THRESHOLD},
    },
    scene::{alpha_test_factory, create_mv3_entity},
    states::stats::{Attributes, Resources},
};
use std::rc::Rc;

fn assets() -> Rc<AssetManager> {
    Rc::new(AssetManager::new(
        alpha_test_factory(),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    ))
}

fn party_host(
    assets: &Rc<AssetManager>,
    formation: [Option<u8>; ACTOR_SLOTS],
    configure: impl FnOnce(&mut [Option<PhysicalActor>; ACTOR_SLOTS]),
) -> Box<BattlePresentationHost> {
    let mut host = entry_host(assets, formation, Opening::PartyReady, configure);
    for _ in 0..180 {
        tick(&mut host, 60.);
        if host.entry_finished() {
            break;
        }
    }
    assert!(host.entry_finished());
    host
}

fn entry_host(
    assets: &Rc<AssetManager>,
    formation: [Option<u8>; ACTOR_SLOTS],
    opening: Opening,
    configure: impl FnOnce(&mut [Option<PhysicalActor>; ACTOR_SLOTS]),
) -> Box<BattlePresentationHost> {
    let mut actors = std::array::from_fn(|slot| {
        formation[slot]?;
        let mut actor = PhysicalActor::new(
            20,
            Attributes {
                hp: 10000,
                qi: 200,
                mp: 10000,
                attack: 350,
                defense: 30,
                speed: 15,
                luck: 50,
                ..Default::default()
            },
            Resources {
                hp: 10000,
                qi: 200,
                mp: 10000,
            },
        );
        actor.role_id = (slot >= 5).then_some(706);
        actor.normal_attack = 924;
        Some(actor)
    });
    configure(&mut actors);
    let mut battle = BattleState::new(actors, opening, 1, 5000);
    battle.timeline_mut().enable_patch_precision();
    battle.set_formation(formation, [AttackPattern::Single; ACTOR_SLOTS]);
    battle.combinations = assets.stats_data().combined_actions().to_vec();
    let data = assets.stats_data();
    let config = ArenaConfig::load(assets).unwrap();
    let (mut arena, entry) = BattleArena::load_ordinary_entry(
        assets,
        &config,
        config.select("q01", "x", 0).unwrap(),
        &formation,
        4. / 3.,
    )
    .unwrap();
    for slot in 0..ACTOR_SLOTS {
        let Some(actor) = battle.actor(slot) else {
            continue;
        };
        let (model, idle) = if slot < 5 {
            (
                party_battle_model(slot).unwrap(),
                // ActiveTrial installs z04 even for low HP or HP=0.
                "z04",
            )
        } else {
            (
                data.combat_role(actor.role_id.unwrap())
                    .unwrap()
                    .model
                    .as_str(),
                "z1",
            )
        };
        arena
            .add_actor(
                slot,
                create_mv3_entity(assets.clone(), model, idle, format!("test-{slot}"), true)
                    .unwrap(),
            )
            .unwrap();
    }
    let mut host =
        Box::new(BattlePresentationHost::new(arena, BattleCommands::new(battle), entry).unwrap());
    host.enable_trial_casting(assets).unwrap();
    host.arena.scene.set_active(true);
    host.arena.scene.load();
    host
}

fn tick(host: &mut BattlePresentationHost, hz: f64) -> PresentationHostStep {
    let step = host.advance(1. / hz).unwrap();
    host.update_models((1. / hz) as f32);
    assert!(host.blocked().is_none(), "{:?}", host.blocked());
    step
}

#[path = "entry_models.rs"]
mod entry_models;

#[path = "party_live_tests.rs"]
mod party_live_tests;

#[path = "round_models.rs"]
mod round_models;

#[path = "source_scenarios.rs"]
mod source_scenarios;

fn pair() -> [Option<u8>; ACTOR_SLOTS] {
    let mut formation = [None; ACTOR_SLOTS];
    formation[0] = Some(6);
    formation[1] = Some(3);
    formation[5] = Some(1);
    formation
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the CPU animated-mesh backend"]
fn shipped_protection_intercepts_the_enemy_marker_and_releases_the_actual_hero() {
    let assets = assets();
    for hz in [30., 60.] {
        let mut host = party_host(&assets, pair(), |actors| {
            actors[1].as_mut().unwrap().vitals.current.hp = 800;
            actors[5].as_mut().unwrap().qi_gain = 10;
        });
        host.commands.queue_protect(0, Some(1)).unwrap();
        host.commands
            .battle_mut_for_test()
            .timeline_mut()
            .set_progress(5, READY_THRESHOLD, 0, false);
        host.queue_attack(5, 1).unwrap();
        let mut intercepted = 0;
        let mut acquired = false;
        let mut guard = false;
        let mut returned = false;
        for _ in 0..600 {
            let step = tick(&mut host, hz);
            let state = host.commands.battle();
            acquired |= state.protection_owns_actor();
            guard |= host.protection_pose.is_some();
            returned |= step.protection_travel.is_some();
            for (_, action) in &step.melees {
                for hit in &action.hits {
                    assert_eq!(hit.target, 1);
                    assert_eq!(
                        hit.recipient,
                        Some(0),
                        "{hit:?} at {hz}Hz, acquired={acquired}, guard={guard}"
                    );
                    assert!(hit.hp_change < 0);
                    intercepted += 1;
                }
            }
            if !host.has_pending_presentations() {
                break;
            }
        }
        assert!(acquired && guard && returned);
        assert!(!host.has_pending_presentations());
        assert!(host.arena.actor_at_rest(0).unwrap());
        assert!(host.actor_idle()[0]);
        let state = host.commands.battle();
        assert!(intercepted > 0);
        assert_eq!(state.protection_favor[1], intercepted);
        assert_eq!(state.actor(1).unwrap().vitals.current.hp, 800);
        assert!(state.actor(0).unwrap().vitals.current.hp < 10000);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; runs the 59 authored links and model tasks, no movie decoder"]
fn shipped_manual_items_use_group_17_once_and_spend_before_the_effect() {
    use crate::openpal3::states::inventory::InventoryState;
    let assets = assets();
    let data = assets.stats_data();
    let mut host = party_host(&assets, pair(), |actors| {
        actors[1].as_mut().unwrap().vitals.current.hp = 6000;
    });
    let actors: [Option<PhysicalActor>; ACTOR_SLOTS] =
        std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
    let mut count = 0;
    let mut movies = Vec::new();
    for item_id in (6101..=6125).chain(6201..=6234) {
        let item = data.item(item_id).unwrap();
        assert!(
            host.has_party_spell_timing(item_id),
            "missing item {item_id}"
        );
        let mut bag = InventoryState::default();
        bag.add_stack(item_id, 1);
        let mut roster = actors.clone();
        let revive = matches!(item_id, 6211..=6213);
        if revive {
            let downed = roster[1].as_mut().unwrap();
            downed.vitals.enabled = false;
            downed.vitals.current.hp = 0;
            downed.death_condition = true;
        }
        let mut battle = BattleState::new(roster, Opening::PartyReady, 1, 0);
        battle
            .timeline_mut()
            .advance_to(host.time, [false; ACTOR_SLOTS]);
        battle.item_bag.load(&bag, &data);
        if item_id == 6230 {
            battle.set_poison(1, 0, true).unwrap();
        }
        host.commands = BattleCommands::new(battle);
        host.commands.set_running(true);
        host.commands.set_escape_blocked(true);
        let anchor = match item.use_scope {
            1 => Some(1),
            3 => Some(5),
            4 => None,
            _ => panic!("item {item_id}"),
        };
        let id = host.commands.queue_party_item(0, item, anchor).unwrap();
        assert!(host.commands.battle().item_bag.usable_item(item_id));
        host.queued[0] = Some(id);
        let mut effects = 0;
        let mut spent = Vec::new();
        let mut poses = Vec::new();
        let pearl = (6119..=6125).contains(&item_id);
        let previous_movies = movies.len();
        for frame in 0..600 {
            movies.extend(host.prepare_pearl_movies(1. / 30.).unwrap());
            let step = tick(&mut host, 30.);
            spent.extend(step.spent_items);
            if frame == 0 {
                assert_eq!(spent, [item_id]);
                assert_eq!(
                    host.commands.battle().item_bag.has_party_item(item_id),
                    pearl
                );
            }
            for (_, cast) in step.casts {
                assert_eq!(cast.spell_id, item_id);
                if cast.animation_started {
                    let controller =
                        RoleController::get_role_controller(host.arena.actor(0).unwrap()).unwrap();
                    poses.push(
                        controller
                            .inner::<RoleController>()
                            .active_animation_name()
                            .to_string(),
                    );
                }
                if let Some(effect) = cast.callback.and_then(|c| c.effect) {
                    assert!(frame > 0);
                    assert_eq!(
                        movies.len() - previous_movies,
                        usize::from(pearl),
                        "{item_id}"
                    );
                    assert_eq!(effect.targets.len(), 1, "{item_id}");
                    assert_eq!(effect.targets[0].target, anchor.unwrap_or(5));
                    assert!(!effect.targets[0].missed);
                    effects += 1;
                    if revive {
                        let a = host.commands.battle().actor(1).unwrap();
                        assert!(a.vitals.enabled && a.vitals.current.hp > 0);
                        assert_eq!(
                            host.commands.battle().timeline().meter(1).unwrap().ready,
                            7666
                        );
                    }
                }
            }
            if !host.has_pending_presentations() {
                break;
            }
        }
        assert_eq!(effects, 1, "{item_id}");
        assert_eq!(spent, [item_id]);
        if pearl {
            assert!(poses.is_empty());
        } else {
            let expected = if matches!(item_id,6201..=6204|6209..=6213) {
                "z11"
            } else {
                "z12"
            };
            assert_eq!(poses, [expected], "{item_id}");
        }
        assert!(!host.has_pending_presentations(), "{item_id}");
        assert!(!host.commands.battle().timeline().meter(0).unwrap().held());
        count += 1;
    }
    movies.sort_unstable();
    assert_eq!(movies, (102..=108).collect::<Vec<_>>());
    assert_eq!(count, 59);
}

#[test]
#[ignore = "PAL3_ASSET_PATH, original models and timings with controlled party and a CPU scene"]
fn all_93_party_actions_hit_once_and_release_their_group() {
    use crate::openpal3::{
        combat::{
            battle::technique_tests::{arm_sword, join},
            magic::SpellTargets,
        },
        states::inventory::InventoryState,
    };
    let assets = assets();
    let data = assets.stats_data();
    let formation = [
        Some(1),
        Some(2),
        Some(3),
        Some(4),
        Some(5),
        Some(1),
        None,
        None,
        None,
        None,
        Some(6),
    ];
    let mut host = party_host(&assets, formation, |roster| {
        for (slot, subtype) in [2, 6, 5, 4, 2].into_iter().enumerate() {
            roster[slot].as_mut().unwrap().weapon_subtype = subtype;
        }
    });
    let roster: [Option<PhysicalActor>; ACTOR_SLOTS] =
        std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
    let mut bag = InventoryState::default();
    bag.add_stack(6113, 10);
    let mut completed = 0;
    for id in (301..=333)
        .chain(4101..=4106)
        .chain(4201..=4205)
        .chain(4301..=4305)
        .chain(4401..=4405)
        .chain(4501..=4505)
        .chain(2201..=2224)
        .chain(501..=510)
    {
        let mut actors = roster.clone();
        if matches!(id, 318 | 328 | 4202) {
            let ally = actors[2].as_mut().unwrap();
            ally.vitals.enabled = false;
            ally.vitals.current.hp = 0;
            ally.death_condition = true;
        }
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 100000);
        battle.timeline_mut().enable_patch_precision();
        battle
            .timeline_mut()
            .advance_to(host.time, [false; ACTOR_SLOTS]);
        battle.set_formation(formation, [AttackPattern::Single; ACTOR_SLOTS]);
        battle.item_bag.load(&bag, &data);
        let combined = (501..=510).contains(&id);
        let sword = (2201..=2224).contains(&id);
        let (source, trigger) = if combined {
            battle.combinations = data.combined_actions().to_vec();
            let rule = data.combined_actions().iter().find(|r| r.id == id).unwrap();
            (join(&mut battle, rule), rule.action)
        } else if sword {
            arm_sword(&mut battle, id);
            (0, id)
        } else if id >= 4101 {
            ((id / 100 - 41) as usize, id)
        } else {
            (if matches!(id, 311..=315 | 331) { 1 } else { 0 }, id)
        };
        host.commands = BattleCommands::new(battle);
        host.commands.set_running(true);
        if sword {
            host.queue_sword_command(0).unwrap();
        } else if trigger == 0 {
            host.queue_attack(source, 5).unwrap();
        } else {
            let spell = data.magic(trigger).unwrap();
            assert!(
                host.has_party_spell_timing(trigger),
                "no effect timing for {trigger}"
            );
            let mask = host.commands.battle().party_spell_target_mask(spell);
            let targets = match spell.target_mode {
                1 | 3 => SpellTargets::Single(
                    mask.iter()
                        .position(|&v| v)
                        .unwrap_or_else(|| panic!("target {id}")),
                ),
                2 | 4 => SpellTargets::Group(mask),
                _ => panic!("mode {id}"),
            };
            host.queued[source] = Some(
                host.commands
                    .queue_party_spell(source, spell, 1, targets)
                    .unwrap_or_else(|e| panic!("rejected {id} {e:?}")),
            );
        }
        let mut hits = Vec::new();
        let mut starts = Vec::new();
        let mut pose = Vec::new();
        let mut travelled = false;
        let mut frozen = false;
        let mut blocked_by_combo = false;
        let mut slowed = false;
        let mut effects = 0;
        let mut last_frame = 0;
        for frame in 0..2400 {
            let previous = host.time;
            let scale = host.cast_effects.scale();
            let step = host
                .advance(1. / 30.)
                .unwrap_or_else(|err| panic!("action {id} frame {frame}: {err:#}"));
            host.update_models(1. / 30.);
            assert!(
                host.blocked().is_none(),
                "action {id} frame {frame}: {:?}",
                host.blocked()
            );
            blocked_by_combo |= host.trial_terminal_blocked();
            if scale == 0. {
                frozen = true;
                assert_eq!(host.time, previous)
            }
            if scale == 0.2 {
                slowed = true
            }
            for (caster, cast) in step.casts {
                assert_eq!((caster, cast.spell_id), (source, id));
                if cast.animation_started {
                    pose.push(frame)
                }
                travelled |= cast.travel.is_some();
                effects += cast.visuals.len();
                if let Some(cb) = cast.callback {
                    if cb.presentation.start_animation {
                        starts.push(frame)
                    }
                    if cb.effect.is_some() {
                        hits.push(frame)
                    }
                }
            }
            last_frame = frame;
            if !host.has_pending_presentations() {
                break;
            }
        }
        assert!(!host.has_pending_presentations(), "stalled {id}");
        assert_eq!(blocked_by_combo, combined, "group 12 only: {id}");
        assert!(!host.trial_terminal_blocked());
        assert_eq!(hits.len(), 1, "{id}: {hits:?} {pose:?}");
        assert_eq!(starts.len(), 1, "{id}");
        assert_eq!(host.cast_effects.scale(), 1., "{id}");
        assert_eq!(sword, frozen, "{id}");
        assert_eq!(id == 508, slowed, "{id}");
        assert_eq!(id >= 4101, travelled, "{id}");
        assert!(
            host.arena.actor_at_rest(source).unwrap(),
            "did not return {id}"
        );
        assert!(
            !host
                .commands
                .battle()
                .timeline()
                .meter(source)
                .unwrap()
                .held(),
            "held {id}"
        );
        assert!(last_frame > hits[0], "{id}");
        if id == 4101 {
            assert!(hits[0] > pose[0])
        }
        if combined {
            assert!(pose.is_empty())
        }
        eprintln!(
            "group {id} start {} pose {pose:?} hit {} release {last_frame} visuals {effects}",
            starts[0], hits[0]
        );
        completed += 1;
    }
    assert_eq!(completed, 93);
    host.arena.scene.unload();
}

#[test]
#[ignore = "PAL3_ENEMY_ORACLE/escape_actors.json and PAL3_ASSET_PATH. PC group 20 and actor tasks."]
fn native_escape_group_replays_both_tasks_and_departure_coordinates() {
    use radiance::math::Vec3;
    use serde_json::Value;
    let assets = assets();
    let mut formation = pair();
    formation.swap(5, 10);
    let mut host = party_host(&assets, formation, |_| {});
    let path = std::path::PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap())
        .join("escape_actors.json");
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut frames = 0;
    let mut sides = [0; 2];
    for (index, case) in rows.iter().enumerate() {
        let initial = &case["initial"];
        let start = &case["start"];
        let hz = case["hz"].as_f64().unwrap();
        let dt = 1. / hz;
        let mut roster = std::array::from_fn(|slot| {
            formation[slot].map(|_| {
                PhysicalActor::new(
                    10,
                    Attributes {
                        hp: 300,
                        speed: if slot == 10 { 3 } else { 8 },
                        luck: 6,
                        ..Default::default()
                    },
                    Resources {
                        hp: 300,
                        ..Default::default()
                    },
                )
            })
        });
        roster[10].as_mut().unwrap().role_id = Some(7303);
        let mut battle = BattleState::new(roster, Opening::PartyReady, 1, 0);
        battle.set_formation(formation, [AttackPattern::Single; ACTOR_SLOTS]);
        battle.timeline_mut().enable_patch_precision();
        for (i, slot) in [0, 1, 10].into_iter().enumerate() {
            let m = &initial["meters"][i];
            battle.timeline_mut().set_progress(
                slot,
                m[0].as_i64().unwrap() as i32,
                m[1].as_i64().unwrap() as i32,
                false,
            );
        }
        battle.escape_forced = start["forced"] == true;
        host.commands = BattleCommands::new(battle);
        host.commands.set_running(true);
        host.escape = Default::default();
        host.block_escape(start["blocked"] == true);
        for i in 0..2 {
            host.clear_actor_presentations(i).unwrap();
            let entity = host.arena.actor(i).unwrap();
            let role = RoleController::get_role_controller(entity.clone()).unwrap();
            assert!(
                role.inner::<RoleController>()
                    .try_play_anim("z04", crate::openpal3::scene::RoleAnimationRepeatMode::Loop)
            );
            let value = |n: usize| case["starts"][i][n].as_f64().unwrap() as f32;
            entity.transform().borrow_mut().set_position(&Vec3::new(
                -value(0),
                value(1),
                -value(2),
            ));
        }
        if let Some(water) = start["water"].as_array() {
            for target in water {
                host.commands
                    .queue_ghost_escape(0, target.as_u64().unwrap() as usize)
                    .unwrap();
            }
        } else {
            host.commands.queue_escape(0).unwrap();
        }
        let mut elapsed = 0.;
        for (n, row) in case["frames"].as_array().unwrap().iter().enumerate() {
            let label = format!(
                "case {index} {} {} {} F{}",
                case["name"],
                hz,
                case["change"]["name"],
                n + 1
            );
            let mut report = PresentationHostStep::default();
            host.scan_escape_orders(&mut report).unwrap();
            elapsed += dt;
            host.time = elapsed as f32;
            host.commands.advance_trial_clock(host.time, true).unwrap();
            host.commands.normalize_resources();
            host.scan_escape_groups(dt, &mut report)
                .unwrap_or_else(|e| panic!("{label} {e:#}"));
            host.arena.scene.update(dt as f32);
            let b = host.commands.battle();
            let m = b.timeline().meter(0).unwrap();
            let actual = [
                m.ready,
                m.action,
                m.ready_crossings,
                i32::from(m.ready_rate),
                i32::from(m.action_rate),
                m.preparing as i32,
                m.held() as i32,
            ];
            let expected: [i32; 7] =
                std::array::from_fn(|i| row["meters"][0][i].as_i64().unwrap() as i32);
            assert_eq!(actual, expected, "{label}");
            assert_eq!(b.timeline().paused() as u8, row["paused"], "{label}");
            assert_eq!(b.rng().state(), row["state"], "{label}");
            assert_eq!(b.rng().draws() as u64, row["draws"], "{label}");
            assert_eq!(
                host.commands.escape_busy(0),
                !row["orders"].as_array().unwrap().is_empty(),
                "{label}"
            );
            assert_eq!(host.escape.published, row["phase"] == 4, "{label}");
            let tasks: Vec<_> = row["requests"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v[1] == "0x50f4c0")
                .map(|v| v[0].as_u64().unwrap() as usize)
                .collect();
            assert_eq!(report.escape_preparations, tasks, "{label}");
            for i in 0..2 {
                let entity = host.arena.actor(i).unwrap();
                let pos = entity.transform().borrow().position();
                let pc = &row["models"][i];
                for (axis, value) in [-pos.x, pos.y, -pos.z].into_iter().enumerate() {
                    let expected = pc["pos"][axis].as_f64().unwrap() as f32;
                    assert!(
                        (value - expected).abs() < 0.0001,
                        "{label} slot {i} axis {axis} {value} vs {expected}"
                    );
                }
                assert_eq!(
                    host.escape.moving(i),
                    pc["task"] == "0x50bcd0",
                    "{label} slot {i}"
                );
                if pc["task"] == "0x50f4c0" || pc["task"] == "0x50bcd0" {
                    let controller = RoleController::get_role_controller(entity).unwrap();
                    let clip = controller
                        .inner::<RoleController>()
                        .active_animation_name()
                        .to_string();
                    assert_eq!(
                        clip,
                        if pc["task"] == "0x50f4c0" {
                            "z19"
                        } else {
                            "z03"
                        },
                        "{label} slot {i}"
                    );
                }
            }
            if case["when"] == (n + 1) as u64 && !case["change"].is_null() {
                host.commands
                    .battle_mut_for_test()
                    .inject_escape_edit(&case["change"]);
            }
            frames += 1;
        }
        sides[usize::from(host.escape.published)] += 1;
    }
    assert_eq!((rows.len(), frames), (60, 6124));
    eprintln!(
        "Checked {} native escape groups, {frames} frames, {sides:?} outcomes",
        rows.len()
    );
    host.arena.scene.unload();
}

#[test]
#[ignore = "requires original role animations and PAL3_ENEMY_ORACLE/departure_actors.json"]
fn native_enemy_departure_replays_owners_motion_hits_and_terminal() {
    use crate::openpal3::combat::{cast_effects::CastEffects, setup::BattleSetup};
    use radiance::math::Vec3;
    use serde_json::Value;
    let assets = assets();
    let data = assets.stats_data();
    let mut formation = pair();
    formation.swap(5, 10);
    formation[8] = Some(2);
    let mut host = party_host(&assets, formation, |_| {});
    let path = std::path::PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap())
        .join("departure_actors.json");
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut total = 0;
    for (index, case) in rows.iter().enumerate() {
        let start = &case["start"];
        let hz = case["hz"].as_f64().unwrap();
        let dt = 1. / hz;
        let id = start["role"].as_u64().unwrap_or(7302) as u32;
        let mut layout = formation;
        if start["ally"] == 0 {
            layout[8] = None;
        }
        let mut roster = std::array::from_fn(|slot| {
            layout[slot].map(|_| {
                PhysicalActor::new(
                    10,
                    Attributes {
                        hp: 300,
                        speed: 8,
                        luck: 6,
                        ..Default::default()
                    },
                    Resources {
                        hp: 300,
                        ..Default::default()
                    },
                )
            })
        });
        let (mut enemy, _, profile) = BattleSetup::build_enemy(&data, id).unwrap();
        if start["low"] == true {
            enemy.vitals.current.hp = 1;
        }
        roster[10] = Some(enemy);
        if layout[8].is_some() {
            roster[8] = Some(BattleSetup::build_enemy(&data, 7303).unwrap().0);
        }
        let mut battle = BattleState::new(roster, Opening::PartyReady, 1, 500);
        battle.set_formation(layout, [AttackPattern::Single; ACTOR_SLOTS]);
        battle.timeline_mut().enable_patch_precision();
        battle.prior_condition(10, start["status"].as_u64().unwrap_or(0));
        for slot in [0, 1, 8] {
            battle.timeline_mut().hold_actor(slot, true);
        }
        battle.timeline_mut().set_progress(10, 11490, 0, false);
        host.commands = BattleCommands::new(battle);
        host.commands.set_running(true);
        host.ui.cancel();
        host.turns_allowed = true;
        host.block_escape(start["blocked"] == true);
        host.clear_actor_presentations(10).unwrap();
        host.status_opacity[10] = None;
        host.victory_opacity = None;
        host.time = 0.;
        host.elapsed = 0.;
        host.cast_effects = CastEffects::new(0.);
        host.trial_enemy_profiles[10] = Some(profile);
        let entity = create_mv3_entity(
            assets.clone(),
            &data.combat_role(id).unwrap().model,
            "z1",
            format!("test-departure-{index}"),
            true,
        )
        .unwrap();
        host.arena.replace_actor(10, entity.clone()).unwrap();
        let role = RoleController::get_role_controller(entity.clone()).unwrap();
        let value = |n: usize| start["start"][n].as_f64().unwrap_or(0.) as f32;
        entity
            .transform()
            .borrow_mut()
            .set_position(&Vec3::new(-value(0), value(1), -value(2)));
        if let Some(lock) = start["lock"].as_str() {
            assert!(host.actor_tasks[10].acquire(999, lock == "hard"));
        }
        let magic = MagicState::default();
        let mut terminal = BattleTerminal::new(Default::default());
        for (n, row) in case["frames"].as_array().unwrap().iter().enumerate() {
            let label = format!("case {index} {} {id} {hz} F{}", case["name"], n + 1);
            host.advance_trial(dt, &mut terminal, &magic)
                .unwrap_or_else(|e| panic!("{label} {e:#}"));
            host.arena.scene.update(dt as f32);
            let b = host.commands.battle();
            let a = b.actor(10).unwrap();
            let m = b.timeline().meter(10).unwrap();
            let actual = [
                m.ready,
                m.action,
                m.ready_crossings,
                i32::from(m.ready_rate),
                i32::from(m.action_rate),
                m.preparing as i32,
                m.held() as i32,
            ];
            let expected: [i32; 7] =
                std::array::from_fn(|i| row["meter"][i].as_i64().unwrap() as i32);
            assert_eq!(actual, expected, "{label}");
            assert_eq!(b.timeline().paused() as u8, row["paused"], "{label}");
            assert_eq!(b.rng().state(), row["state"], "{label}");
            assert_eq!(b.rng().draws() as u64, row["draws"], "{label}");
            assert_eq!(host.commands.rounds(), row["rounds"], "{label}");
            assert_eq!(a.vitals.current.hp, row["hp"], "{label}");
            assert_eq!(a.vitals.enabled as u8, row["enabled"], "{label}");
            assert_eq!(a.escaping as u8, row["escaping"], "{label}");
            assert_eq!(a.vitals.removed as u8, row["removed"], "{label}");
            assert_eq!(
                terminal.phase() == TerminalPhase::Victory,
                row["phase"] == 5,
                "{label}"
            );
            let group = host.departures[10].as_ref();
            assert_eq!(
                group.is_some(),
                row["groups"].as_array().unwrap().contains(&Value::from(21)),
                "{label}"
            );
            let walking = group.is_some_and(departure_host::Departure::walking);
            assert_eq!(walking, row["count"] == 1, "{label}");
            let locked = matches!(
                group,
                Some(
                    departure_host::Departure::Acquired
                        | departure_host::Departure::Walking { .. }
                        | departure_host::Departure::Stranded
                        | departure_host::Departure::Dormant
                        | departure_host::Departure::Arrived
                )
            );
            let owner = host.actor_tasks[10]
                .owner()
                .map_or(if locked { 2 } else { 0 }, |(owner, _)| owner);
            assert_eq!(owner, row["owner"], "{label}");
            let pos = entity.transform().borrow().position();
            for (axis, value) in [-pos.x, pos.y, -pos.z].into_iter().enumerate() {
                let expected = row["pos"][axis].as_f64().unwrap() as f32;
                assert!(
                    (value - expected).abs() < 0.0001,
                    "{label} axis {axis} {value} vs {expected}"
                );
            }
            let clip = role
                .inner::<RoleController>()
                .active_animation_name()
                .to_string();
            assert_eq!(clip, if row["clip"] == 52 { "z3" } else { "z1" }, "{label}");
            if case["when"] == n + 1 {
                match case["edit"].as_str() {
                    None => {}
                    Some("pause") => {
                        host.commands
                            .battle_mut_for_test()
                            .timeline_mut()
                            .hold_actor(0, false);
                        assert!(host.ui.select_source(&host.commands, 0));
                    }
                    Some("release") => host.actor_tasks[10].release(999).unwrap(),
                    Some(kind) => host.commands.battle_mut_for_test().departure_hit(kind),
                }
            }
            total += 1;
        }
    }
    host.arena.scene.unload();
    assert_eq!((rows.len(), total), (82, 10379));
    eprintln!("PC enemy departure {} cases {total} frames", rows.len());
}

#[test]
#[ignore = "PAL3_ASSET_PATH and CPU animated mesh backend"]
fn shipped_steal_and_914_share_one_ordered_inventory() {
    use crate::openpal3::{
        combat::{loot::StealPool, magic::SpellTargets},
        states::persistent_state::PersistentState,
    };
    let assets = assets();
    let data = assets.stats_data();
    let mut world = PersistentState::new("OpenPAL3".into());
    let mut formation = [None; ACTOR_SLOTS];
    formation[0] = Some(2);
    formation[1] = Some(3);
    formation[9] = Some(5);
    formation[10] = Some(6);
    let mut host = party_host(&assets, formation, |roster| {
        let thief = roster[9].as_mut().unwrap();
        thief.role_id = Some(7394);
        thief.normal_attack = 914;
        thief.attributes.luck = 999;
        let carrier = roster[10].as_mut().unwrap();
        carrier.role_id = Some(7348);
        carrier.steal_pool = StealPool {
            money: 0,
            item_id: 6206,
            item_count: 1,
        };
        carrier.attributes.luck = 1;
    });
    host.commands
        .battle_mut_for_test()
        .item_bag
        .load(world.inventory(), &data);
    let mut granted = None;
    let mut removed = None;
    for frame in 0..240 {
        if frame == 0 {
            host.queued[0] = Some(
                host.commands
                    .queue_party_spell(0, data.magic(4101).unwrap(), 1, SpellTargets::Single(10))
                    .unwrap(),
            );
        }
        // In this 30 Hz fixture the weapon's work marker follows admission
        // by 38 frames. Strike the idle ally while Jingtian is away from home.
        if frame == 30 {
            host.commands
                .battle_mut_for_test()
                .timeline_mut()
                .set_progress(9, READY_THRESHOLD, 0, false);
            host.queue_attack(9, 1).unwrap();
        }
        let step = tick(&mut host, 30.);
        step.publish_live_inventory(&mut world).unwrap();
        let mirror: Vec<_> = host
            .commands
            .battle()
            .item_bag
            .menu_entries()
            .map(|(id, n, _)| (id, n))
            .collect();
        let actual: Vec<_> = world
            .inventory()
            .stacks()
            .iter()
            .map(|s| (s.id, s.count))
            .collect();
        assert_eq!(actual, mirror, "F{frame}");
        for (_, cast) in step.casts {
            if let Some(effect) = cast.callback.and_then(|cb| cb.effect) {
                assert_eq!(effect.stolen_item, Some((6206, 1)));
                assert!(granted.replace(frame).is_none());
            }
        }
        for (_, melee) in step.melees {
            for hit in melee.hits {
                if let Some(loss) = hit.stack_loss {
                    assert_eq!((loss.id, loss.count), (6206, 1));
                    assert!(removed.replace(frame).is_none());
                }
            }
        }
        if granted.is_some() && removed.is_some() {
            break;
        }
    }
    assert!(granted.is_some());
    assert_eq!(removed, granted);
    assert_eq!(world.inventory().quantity(6206), 0);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_LIVE_ORACLE from pal3_party_guard.py"]
fn poisoned_party_guards_follow_the_current_reaction_and_expire_at_ready() -> Result<()> {
    use crate::openpal3::combat::{cast_effects::CastEffects, lifecycle::BattleSettings};
    #[derive(serde::Deserialize)]
    struct Case {
        source: usize,
        poison: usize,
        changes: Vec<(usize, u8, String, usize, i32, bool)>,
    }
    let root = std::path::PathBuf::from(std::env::var("PAL3_PARTY_LIVE_ORACLE")?);
    let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(root.join("party_guard.json"))?)?;
    assert_eq!(cases.len(), 5);
    let assets = assets();
    let dt = f64::from(1.0f32 / 30.);
    for case in cases {
        let source = case.source;
        let mut formation = [None; ACTOR_SLOTS];
        formation[source] = Some([3, 5, 1, 2, 4][source]);
        formation[10] = Some(6);
        let mut host = party_host(&assets, formation, |actors| {
            let actor = actors[source].as_mut().unwrap();
            actor.weapon_subtype = [0, 1, 5, 3, 2][source];
            actor.attributes.speed = 8;
            actor.vitals.current.hp = 3000;
        });
        host.time = 0.;
        host.elapsed = 0.;
        host.actor_clock.reset(source);
        host.cast_effects = CastEffects::new(0.);
        host.cast_effects.set_world_scale_for_test(3.);
        let actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 5000);
        battle.timeline_mut().enable_patch_precision();
        battle.timeline_mut().hold_actor(10, true);
        host.commands = BattleCommands::new(battle);
        host.commands.set_running(true);
        host.commands
            .begin_feedback(0., formation.map(|x| x.is_some()));
        assert!(
            host.commands
                .battle_mut_for_test()
                .set_poison(source, case.poison - 1, true)
                .unwrap()
        );
        host.queue_defend_command(source)
            .map_err(|e| anyhow::anyhow!("slot {source}: {e:?}"))?;
        let actor = RoleController::get_role_controller(host.arena.actor(source).unwrap()).unwrap();
        let role = actor.inner::<RoleController>();
        // Only the trial path runs 0x513840 before guard expiry.
        let mut terminal = BattleTerminal::new(BattleSettings {
            max_rounds: 99,
            ..Default::default()
        });
        let magic = MagicState::default();
        let mut before_hit = true;
        let mut observed = Vec::new();
        for n in 1..=80 {
            if before_hit && role.active_animation_name() == "z141" {
                host.commands
                    .battle_mut_for_test()
                    .apply_hp_packet(source, -100, 10);
                before_hit = false;
            }
            host.advance_trial(dt, &mut terminal, &magic)
                .with_context(|| format!("guard slot {source} F{n}"))?;
            host.update_models_precise(dt);
            let battle = host.commands.battle();
            let v = &battle.actor(source).unwrap().vitals;
            let clip = role.active_animation_name();
            let state = (u8::from(v.defending), clip.clone(), v.current.hp);
            if observed.last() != Some(&state) {
                observed.push(state);
            }
            if !before_hit && !v.defending {
                assert_eq!(
                    battle.timeline().meter(source).unwrap().ready,
                    READY_THRESHOLD
                );
                break;
            }
        }
        let mut expected: Vec<_> = case
            .changes
            .into_iter()
            .map(|(_, d, s, _, hp, _)| (d, s, hp))
            .collect();
        expected.dedup();
        assert_eq!(observed, expected, "slot {source}");
        host.arena.scene.unload();
    }
    Ok(())
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH; confused rescue packets from pal3_cross_revival.py"]
fn confused_rescue_restores_hidden_enemy_and_returns_it_to_its_own_place() -> Result<()> {
    use crate::openpal3::combat::magic::SpellTargets;
    use radiance::math::Vec3;
    let assets = assets();
    let data = assets.stats_data();
    let mut formation = pair();
    formation[0] = Some(2);
    formation[1] = Some(3);
    formation[10] = Some(6);
    let mut host = party_host(&assets, formation, |actors| {
        actors[10].as_mut().unwrap().role_id = Some(701);
    });
    let entity = host.arena.actor(10).unwrap();
    let controller = RoleController::get_role_controller(entity.clone()).unwrap();
    let role = controller.inner::<RoleController>();
    let rest = host.arena.rest_positions[10].unwrap();
    // Use the RNG state at the end of each native 0x4d8760 selection.
    for (source, id, seed, hp, away) in [
        (1, 4202, 3867173171, 49, true),
        (0, 328, 3300992112, 344, false),
        (0, 6213, 2629964613, 900, true),
    ] {
        let b = host.commands.battle_mut_for_test();
        let target = b.actor_mut_for_test(10);
        target.vitals.enabled = false;
        target.vitals.current.hp = 0;
        target.vitals.maximum.hp = 900;
        b.timeline_mut().hold_actor(10, true);
        b.seed_decision_for_test(seed);
        host.scan_idle_models()?;
        assert!(!entity.visible());
        if away {
            entity.transform().borrow_mut().set_position(&Vec3::new(
                rest.x + 120.,
                rest.y,
                rest.z - 160.,
            ));
        }
        let positions = host.at_rest()?;
        assert_eq!(positions[10], !away);
        let b = host.commands.battle_mut_for_test();
        let targets = SpellTargets::Single(10);
        let report = if id == 6213 {
            b.resolve_attack_item(source, data.item(id).unwrap(), targets, positions)
        } else {
            b.resolve_party_spell_packet(source, data.magic(id).unwrap(), targets, positions, true)
                .unwrap()
        };
        assert_eq!(report.targets[0].target, 10);
        assert_eq!(b.actor(10).unwrap().vitals.current.hp, hp, "{id}");
        let meter = b.timeline().meter(10).unwrap();
        assert_eq!((meter.ready, meter.action, meter.held()), (7666, 0, false));
        host.apply_death_presentations()?;
        assert!(entity.visible());
        assert_eq!(host.revival_count(), usize::from(away));
        if away {
            for frame in 0..8 {
                let mut step = PresentationHostStep::default();
                host.advance_revivals(0.125, &mut step)?;
                assert_eq!(
                    role.active_animation_name(),
                    if frame < 5 { "z3" } else { "z1" }
                );
                assert_eq!(step.revival_travel.len(), usize::from(frame < 5));
                assert_eq!(host.revival_count(), usize::from(frame < 7));
            }
            let transform = entity.transform();
            let transform = transform.borrow();
            let yaw = transform.matrix()[0][2].atan2(transform.matrix()[2][2]);
            assert!((yaw.to_degrees() - rest_yaw(10)).abs() < 0.01);
        }
        assert!(host.arena.actor_at_rest(10)?);
        assert_eq!(role.active_animation_name(), "z1");
    }
    Ok(())
}
