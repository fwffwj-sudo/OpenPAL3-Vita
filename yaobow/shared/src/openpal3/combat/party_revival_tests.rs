//! Group 9 replay against a CPU scene and five real party models.
use super::*;
use crate::openpal3::{
    asset_manager::AssetManager,
    combat::{
        arena::{ArenaConfig, party_battle_model},
        battle::{BattleState, PhysicalActor},
        timeline::Opening,
    },
    scene::{alpha_test_factory, create_mv3_entity},
    states::stats::{Attributes, Resources},
};
use radiance::{components::mesh::event::AnimationEvent, math::Vec3};
use std::rc::Rc;

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Stages {
    Single([u8; 3]),
    Multiple(Vec<[u8; 3]>),
}

type Frame = (
    usize,
    Stages,
    usize,
    u32,
    u8,
    u32,
    [f32; 3],
    f32,
    f32,
    Vec<u32>,
);
type Replay = (usize, String, [f32; 3], i32, f64, Vec<Frame>);

fn host() -> Box<BattlePresentationHost> {
    let assets = Rc::new(AssetManager::new(
        alpha_test_factory(),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    ));
    let config = ArenaConfig::load(&assets).unwrap();
    let formation = std::array::from_fn(|i| (i < 5).then_some(i as u8 + 1));
    let (mut arena, entry) = BattleArena::load_ordinary_entry(
        &assets,
        &config,
        config.select("q01", "x", 0).unwrap(),
        &formation,
        4. / 3.,
    )
    .unwrap();
    let mut actors = std::array::from_fn(|_| None);
    for slot in 0..5 {
        let model = party_battle_model(slot).unwrap();
        let entity = create_mv3_entity(
            assets.clone(),
            model,
            "z04",
            format!("revived-{slot}"),
            true,
        )
        .unwrap();
        arena.rest_positions[slot] = Some(Vec3::new(0., 0., 0.));
        arena.add_actor(slot, entity).unwrap();
        let mut actor = PhysicalActor::new(
            20,
            Attributes {
                hp: 10000,
                speed: 8,
                ..Default::default()
            },
            Resources {
                hp: 5000,
                ..Default::default()
            },
        );
        actor.weapon_subtype = [1, 2, 5, 3, 1][slot];
        actors[slot] = Some(actor);
    }
    let commands = BattleCommands::new(BattleState::new(actors, Opening::Normal, 1, 0));
    let host = Box::new(BattlePresentationHost::new(arena, commands, entry).unwrap());
    host.arena.scene.set_active(true);
    host.arena.scene.load();
    host
}

fn revive(host: &mut BattlePresentationHost, slot: usize, point: [f32; 3], hp: i32) {
    let entity = host.arena.actor(slot).unwrap();
    let controller = RoleController::get_role_controller(entity.clone()).unwrap();
    let role = controller.inner::<RoleController>();
    assert!(role.try_play_anim("z18", RoleAnimationRepeatMode::Loop));
    assert!(role.set_model_alpha(None));
    let [x, y, z] = point;
    entity
        .transform()
        .borrow_mut()
        .set_position(&Vec3::new(x, y, -z));
    restore_actor(host, slot, hp);
}

fn restore_actor(host: &mut BattlePresentationHost, slot: usize, hp: i32) {
    let b = host.commands.battle_mut_for_test();
    b.apply_party_condition(slot, 25, true);
    b.actor_mut_for_test(slot).vitals.enabled = false;
    b.timeline_mut().hold_actor(slot, true);
    assert!(b.apply_party_condition(slot, 25, false));
    b.actor_mut_for_test(slot).vitals.current.hp = hp;
    let meter = b.timeline().meter(slot).unwrap();
    assert_eq!((meter.ready, meter.action, meter.held()), (7666, 0, false));
    host.collect_revivals().unwrap();
    assert!(!host.commands.take_revivals().contains(&true));
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_REVIVAL_ORACLE from pal3_party_revival.py"]
fn pc_party_revival_group_frames_and_poses_match_x86() {
    let data = std::fs::read(std::env::var("PAL3_PARTY_REVIVAL_ORACLE").unwrap()).unwrap();
    let samples: Vec<Replay> = serde_json::from_slice(&data).unwrap();
    assert_eq!(samples.len(), 60);
    replay(
        samples.into_iter().map(|row| (Vec::new(), row)).collect(),
        634,
    );
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and the repeated-cure sibling of PAL3_PARTY_REVIVAL_ORACLE"]
fn pc_party_revival_multiple_rescues_while_returning_match_x86() {
    let path = std::path::PathBuf::from(std::env::var("PAL3_PARTY_REVIVAL_ORACLE").unwrap())
        .with_file_name("party_revival_repeat.json");
    let samples: Vec<(Vec<usize>, Replay)> =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(samples.len(), 65);
    assert_eq!(samples.iter().map(|r| r.0.len()).sum::<usize>(), 165);
    replay(samples, 1045);
}

fn replay(samples: Vec<(Vec<usize>, Replay)>, expected_count: usize) {
    let mut host = host();
    let mut count = 0;
    for (rescues, (slot, mode, point, hp, delta, frames)) in samples {
        let entity = host.arena.actor(slot).unwrap();
        let controller = RoleController::get_role_controller(entity.clone()).unwrap();
        let role = controller.inner::<RoleController>();
        if matches!(mode.as_str(), "blocked" | "loose") {
            assert!(host.actor_tasks[slot].acquire(77, mode == "blocked"));
        }
        revive(&mut host, slot, point, hp);
        for (
            frame,
            (groups, stages, tasks, callback, marker, clip, expected, yaw, alpha, particles),
        ) in frames.into_iter().enumerate()
        {
            count += 1;
            let ctx = format!("slot {slot} {mode} {rescues:?} frame {frame} {callback:#x}");
            if rescues.contains(&frame) {
                restore_actor(&mut host, slot, hp);
            }
            if mode == "blocked" && frame == 2 {
                host.actor_tasks[slot].release(77).unwrap();
            }
            if mode == "disabled" && frame == 2 {
                let actor = host.commands.battle_mut_for_test().actor_mut_for_test(slot);
                actor.vitals.enabled = false;
                actor.vitals.current.hp = 0;
            }
            let interrupt = (mode == "busy" && frame == 0) || (mode == "interrupt" && frame == 2);
            if interrupt {
                host.actor_tasks[slot]
                    .inject(ActorTaskMode::Interrupt, Phase::Reaction(None, false))
                    .unwrap();
            }
            // Control only the published event. Playback, motion, opacity,
            // task transitions and the group scans use the real desktop code.
            if marker != 0 {
                let event = ["", "flyup", "flydown", "over"][marker as usize];
                let anim = role.active_animation();
                anim.inner::<AnimatedMeshComponent>()
                    .set_animation_events(vec![AnimationEvent::new(event.to_string(), 0.)]);
                host.arena.scene.update(0.0001);
            }
            let mut report = PresentationHostStep::default();
            host.advance_revivals(delta, &mut report)
                .unwrap_or_else(|err| panic!("{ctx}: {err:?}"));
            if interrupt {
                // Same one-scan stand-in as the x86 probe's 0x50b070.
                let event = host.actor_tasks[slot]
                    .dispatch_event(|_, _| {
                        assert!(role.try_play_anim("z04", RoleAnimationRepeatMode::Loop));
                        Ok::<_, ()>(ActorTaskCallback {
                            finished: true,
                            ..Default::default()
                        })
                    })
                    .unwrap();
                assert!(event.completed.is_some());
            }
            assert_eq!(host.revival_count(), groups, "{ctx}");
            let stage = host.revivals[slot].as_ref().map(|groups| &groups.head);
            let expected_stage = match stage {
                Some(RevivalStage::Acquire) if interrupt => [4, 3, 2],
                Some(RevivalStage::Acquire) => [3, 2, 2],
                Some(RevivalStage::Travel { .. } | RevivalStage::Release) => [4, 3, 2],
                Some(RevivalStage::Retire) => [4, 4, 4],
                None => [0, 0, 0],
            };
            match stages {
                Stages::Single(single) => assert_eq!(single, expected_stage, "{ctx}"),
                Stages::Multiple(many) => {
                    let mut actual = Vec::new();
                    if let Some(queue) = &host.revivals[slot] {
                        if queue.retiring {
                            actual.push([4, 4, 4]);
                        }
                        actual.push(expected_stage);
                        actual.resize(actual.len() + queue.queued, [3, 2, 2]);
                    }
                    assert_eq!(actual, many, "{ctx}");
                }
            }
            let moving = matches!(callback, 0x50bcd0 | 0x50cde0 | 0x50c970);
            assert_eq!(report.revival_travel.len(), usize::from(moving), "{ctx}");
            if moving {
                assert_eq!(report.revival_travel[0].0, slot);
                assert_eq!(report.revival_travel[0].1.finished, tasks == 1, "{ctx}");
            }
            let ids = report
                .revival_particles
                .iter()
                .map(|r| r.1)
                .collect::<Vec<_>>();
            assert_eq!(ids, particles, "{ctx}");
            let transform = entity.transform();
            let transform = transform.borrow();
            let p = transform.position();
            for (actual, want) in [p.x, p.y, -p.z].into_iter().zip(expected) {
                assert!((actual - want).abs() < 0.0003, "{ctx} {actual} != {want}");
            }
            if callback == 0x50e0d0 && !interrupt {
                let angle = transform.matrix()[0][2]
                    .atan2(transform.matrix()[2][2])
                    .to_degrees();
                assert!((angle - yaw).abs() < 0.001, "{ctx}");
            }
            assert!(
                (role.model_alpha().unwrap_or(1.) - alpha).abs() < 0.00001,
                "{ctx}"
            );
            let name = match clip {
                31 => "z03",
                32 => "z04",
                46 => "z17",
                47 => "z18",
                other => panic!("{ctx} unknown motion {other}"),
            };
            assert_eq!(role.active_animation_name(), name, "{ctx}");
        }
        assert_eq!(host.revival_count(), 0);
        assert!(host.actor_tasks[slot].is_idle());
        assert!(host.actor_tasks[slot].owner().is_none());
    }
    assert_eq!(count, expected_count);
    host.arena.scene.unload();
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and the five shipped battle bodies"]
fn pc_party_revival_simultaneous_real_models_and_hit_interruption() {
    let mut host = host();
    for slot in 0..5 {
        revive(
            &mut host,
            slot,
            [120., 0., 160.],
            if slot == 2 { 2499 } else { 5000 },
        );
    }
    assert_eq!(host.revival_count(), 5);
    let mut paths = [0usize; 5];
    let mut particles = Vec::new();
    for frame in 0..300 {
        if frame == 2 {
            host.queue_reaction(0).unwrap();
        }
        let mut report = PresentationHostStep::default();
        host.advance_revivals(1. / 60., &mut report).unwrap();
        for slot in 0..5 {
            host.advance_unowned(slot, &mut report).unwrap();
        }
        for (slot, _) in report.revival_travel {
            paths[slot] += 1;
        }
        particles.extend(
            report
                .revival_particles
                .into_iter()
                .map(|(slot, id, _)| (slot, id)),
        );
        host.arena.scene.update(1. / 60.);
        if host.revival_count() == 0 {
            break;
        }
    }
    assert_eq!(host.revival_count(), 0);
    assert!(paths.iter().all(|&n| n > 1));
    assert_eq!(particles, [(2, 221)]);
    for slot in 0..5 {
        assert!(host.arena.actor_at_rest(slot).unwrap());
        let entity = host.arena.actor(slot).unwrap();
        let ctl = RoleController::get_role_controller(entity).unwrap();
        let role = ctl.inner::<RoleController>();
        assert_eq!(
            role.active_animation_name(),
            if slot == 2 { "z17" } else { "z04" }
        );
    }
    host.arena.scene.unload();
}
