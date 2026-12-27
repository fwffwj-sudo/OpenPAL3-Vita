#[cfg(test)]
#[path = "presentation_scenarios.rs"]
mod scenarios;

#[path = "actor_clock.rs"]
mod actor_clock;

#[path = "model_scan.rs"]
mod model_scan;

#[path = "theft_host.rs"]
mod theft_host;

#[path = "revive_host.rs"]
mod revive_host;

#[path = "escape_host.rs"]
mod escape_host;

#[path = "departure_host.rs"]
mod departure_host;

#[path = "protection_host.rs"]
mod protection_host;

use crate::openpal3::scene::RoleController;
use crate::openpal3::states::magic::MagicState;
use anyhow::{Context, Result, bail};
use radiance::{
    comdef::{IEntityExt, ISceneExt},
    components::mesh::AnimatedMeshComponent,
};

use super::{
    actor_tasks::{ActorTaskCallback, ActorTaskMode, ActorTaskQueue},
    ai::EnemyAiProfile,
    arena::{BattleArena, rest_yaw},
    audio_playback::{AudioCue, victory_cleanup_cues},
    camera::EntryCamera,
    casting::{CastingAnimation, SpellTiming, enemy_cast_animation},
    casting_presentation::{CastingPresentation, CastingStep},
    commands::{
        ActionId, AttackMarkers, BattleCommands, CommandError, CommandEvent, TurnGates, TurnReport,
    },
    ending_exp::ExpRowsStep,
    ending_music::EndingMusicState,
    ending_presentation::{BattleEndingHost, EndingHostStep},
    ending_ui::EndingUiInput,
    guard_presentation::{GuardPresentation, GuardStep},
    lifecycle::{BattleTerminal, TerminalPhase, TerminalSignals},
    melee_presentation::{MeleePresentation, MeleeStep, Phase},
    movement::apply_heading,
    reaction_presentation::{
        HitReaction, ReactionStep, restore_death_opacity, restore_status_opacity,
    },
    settlement::SettlementReport,
    status_opacity::ActorOpacityRestore,
    timeline::ACTOR_SLOTS,
    ui::{BattleUi, BattleUiCommand},
};

#[derive(Default)]
pub struct PresentationHostStep {
    pub entry_finished: bool,
    pub(super) selected_ending: bool,
    pub spent_items: Vec<u32>,
    pub escaped: bool,
    pub escape_notices: Vec<(usize, bool)>,
    pub escape_preparations: Vec<usize>,
    pub escape_travel: Vec<(usize, super::movement::TravelStep)>,
    pub revival_travel: Vec<(usize, super::movement::TravelStep)>,
    pub revival_particles: Vec<(usize, u32, radiance::math::Vec3)>,
    pub protection_travel: Option<super::movement::TravelStep>,
    pub cleanup_audio: Vec<AudioCue>,
    pub spell_audio: Vec<AudioCue>,
    pub melees: Vec<(usize, MeleeStep)>,
    pub guards: Vec<(usize, GuardStep)>,
    pub casts: Vec<(usize, CastingStep)>,
    pub reactions: Vec<(usize, ReactionStep)>,
    pub disabled: [bool; ACTOR_SLOTS],
    pub ending: Option<EndingHostStep>,
    pub turns: Option<TurnReport>,
    pub ui_command: Option<Result<ActionId, CommandError>>,
}

#[cfg(test)]
pub(super) mod lineup_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        asset_manager::AssetManager,
        combat::{battle::BattleState, magic::{SpellStatus, SpellTargets}, timeline::Opening},
        scene::mechanism_tests::{UnusedFactory, live_admission_host, live_admission_host_with_hp},
    };
    use std::rc::Rc;

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; controlled party and real battle animations"]
    fn shipped_auto_party_hits_teammate_with_melee_and_magic() {
        use crate::openpal3::states::magic::MagicState;
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None)),
        ));
        for (attack, seed, target) in [(911, 3, 4), (910, 28, 4), (910, 9, 0)] {
            let mut host = casting_host(assets.clone(), 5);
            let mut actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
            let enemy = actors[5].as_mut().unwrap();
            enemy.attributes.luck = 200;
            enemy.normal_attack = attack;
            let mut battle = BattleState::new(actors, Opening::PartyReady, seed, 0);
            battle.resolve_physical(5, 0).unwrap();
            assert_eq!(battle.rng().draws(), 5);
            assert!(battle.actor(0).unwrap().automatic_control().is_some());
            let hp = battle.actor(target).unwrap().vitals.current.hp;
            host.commands = BattleCommands::new(battle);
            host.commands.set_running(true);
            assert!(!host.select_source(0));
            host.queue_ready_trial_orders(&MagicState::default()).unwrap();
            assert!(host.queued[0].is_some());
            for _ in 0..1500 {
                host.advance(1. / 60.).unwrap();
                host.arena().scene.update(1. / 60.);
                assert!(host.blocked().is_none(), "{:?}", host.blocked());
                if host.queued[0].is_none() && host.melees[0].is_none() && host.casts[0].is_none() {
                    break;
                }
            }
            assert!(host.queued[0].is_none() && host.melees[0].is_none() && host.casts[0].is_none());
            let battle = host.commands.battle();
            assert!(battle.actor(target).unwrap().vitals.current.hp < hp, "{attack} target {target}");
            let cost = if attack == 910 { 4 } else { 0 };
            assert_eq!(battle.actor(0).unwrap().vitals.current.mp, 10000 - cost);
        }
    }

    fn casting_host(assets: Rc<AssetManager>, source: usize) -> Box<BattlePresentationHost> {
        let mut host = Box::new(live_admission_host(assets.clone(), source, 0));
        let actors = std::array::from_fn(|slot| {
            host.commands
                .battle()
                .actor(slot)
                .cloned()
                .map(|mut actor| {
                    actor.attributes.mp = 10000;
                    actor.vitals.maximum.mp = 10000;
                    actor.vitals.current.mp = 10000;
                    actor
                })
        });
        host.commands = BattleCommands::new(BattleState::new(actors, Opening::EnemiesReady, 1, 0));
        host.commands.set_running(true);
        host.enable_trial_casting(&assets).unwrap();
        host
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_STATUS_ALPHA_ORACLE; controlled alpha backend"]
    fn shipped_defeat_opacity_matches_native_prefix_and_both_ending_admission_paths() {
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_STATUS_ALPHA_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let assets = Rc::new(AssetManager::new(
            crate::openpal3::scene::alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let mut checked = 0;
        for case in native["terminal_prefixes"].as_array().unwrap() {
            let actors = case["actors"].as_array().unwrap();
            if case["phase"] != 2
                || case["blocking"] != false
                || (0..ACTOR_SLOTS).any(|slot| {
                    actors[slot]["present"].as_bool().unwrap() != [0, 4, 5, 10].contains(&slot)
                })
            {
                continue;
            }
            let defeat = case["phase_after"] == 7;
            for manual in [false, true] {
                if manual && !defeat {
                    continue;
                }
                let mut host = Box::new(live_admission_host(assets.clone(), 0, 0));
                host.set_turns_allowed(false);
                let state = std::array::from_fn(|slot| {
                    host.commands
                        .battle()
                        .actor(slot)
                        .cloned()
                        .map(|mut actor| {
                            actor.vitals.enabled = actors[slot]["enabled"].as_bool().unwrap();
                            actor.vitals.removed = actors[slot]["removed"].as_bool().unwrap();
                            actor.vitals.invulnerable =
                                actors[slot]["invulnerable"].as_bool().unwrap();
                            actor.vitals.current.hp = if actor.vitals.enabled { 100 } else { 0 };
                            actor
                        })
                });
                host.commands =
                    BattleCommands::new(BattleState::new(state, Opening::EnemiesReady, 1, 0));
                for (slot, item) in [(0, 6603), (4, 82001)] {
                    super::super::weapons::attach(
                        &assets,
                        &host.arena.scene,
                        slot,
                        host.arena.actor(slot).unwrap(),
                        assets.stats_data().item(item).unwrap(),
                    )
                    .unwrap();
                }
                let playbacks = std::array::from_fn::<_, ACTOR_SLOTS, _>(|slot| {
                    host.arena.actor(slot).map(|entity| {
                        let controller = RoleController::get_role_controller(entity).unwrap();
                        let role = controller.inner::<RoleController>();
                        assert!(role.set_model_alpha(Some(0.2)));
                        role.playback_id()
                    })
                });
                let mut terminal = BattleTerminal::new(Default::default());
                if manual {
                    assert_eq!(
                        terminal.select(
                            host.commands.battle(),
                            TerminalSignals {
                                rounds: 0,
                                blocking_hit_group: false,
                                victory_group_active: false,
                                active_presentations: 0,
                            },
                        ),
                        Some(TerminalPhase::Defeat)
                    );
                    host.begin_ending(&assets, &terminal, None, EndingMusicState::default())
                        .unwrap();
                } else {
                    let step = host.advance_trial(0., &mut terminal, &MagicState::default()).unwrap();
                    assert!(step.cleanup_audio.is_empty());
                }
                assert_eq!(
                    terminal.phase(),
                    if defeat {
                        TerminalPhase::Defeat
                    } else {
                        TerminalPhase::Fighting
                    }
                );
                for slot in [0, 4, 5, 10] {
                    let controller =
                        RoleController::get_role_controller(host.arena.actor(slot).unwrap())
                            .unwrap();
                    let role = controller.inner::<RoleController>();
                    let request = case["requests"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|request| request["slot"] == slot);
                    let expected = request.map_or(Some(0.2), |request| {
                        request["enabled"]
                            .as_bool()
                            .unwrap()
                            .then(|| request["alpha"].as_f64().unwrap() as f32)
                    });
                    assert_eq!(role.model_alpha(), expected, "{slot}/{case}");
                    assert_eq!(Some(role.playback_id()), playbacks[slot]);
                }
                if defeat && !manual {
                    let controller =
                        RoleController::get_role_controller(host.arena.actor(0).unwrap()).unwrap();
                    let role = controller.inner::<RoleController>();
                    assert!(role.set_model_alpha(Some(0.12)));
                    host.begin_ending(&assets, &terminal, None, EndingMusicState::default())
                        .unwrap();
                    assert_eq!(role.model_alpha(), Some(0.12), "Cleanup must run only once");
                }
                host.arena.scene.unload();
                checked += 1;
            }
        }
        assert_eq!(checked, 12);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_GUARD_ENDING_ORACLE; controlled terminal inputs"]
    fn shipped_held_guard_handoffs_match_native_without_admitting_inflight_or_stale_owners() {
        use crate::openpal3::{
            combat::{
                lifecycle::{BattleOutcome, BattleSettings},
                settlement::BattleSettlement,
            },
            states::persistent_state::PersistentState,
        };
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_GUARD_ENDING_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let mut saved = PersistentState::new("OpenPAL3".into());
        for slot in [0, 4] {
            saved.party_mut().set_in_team(slot as i32, true);
            saved
                .stats_mut()
                .apply_battle_progress(slot, data.experience_threshold(20), 20)
                .unwrap();
        }
        for case in native["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| case["age"] == 12)
        {
            let source = case["source"].as_u64().unwrap() as usize;
            let victory = case["victory"].as_bool().unwrap();
            for stage in [
                "held",
                "unstarted",
                "pose",
                "stale_role",
                "stale_mesh",
                "stale_after_admission",
            ] {
                let mut host = Box::new(live_admission_host(assets.clone(), source, 0));
                let entity = host.arena.actor(source).unwrap();
                let controller = RoleController::get_role_controller(entity.clone()).unwrap();
                let role = controller.inner::<RoleController>();
                let id = host.queue_defend_command(source).unwrap();
                if stage != "unstarted" {
                    host.advance(0.).unwrap();
                    assert_eq!(role.active_animation_name(), "z14");
                    if stage != "pose" {
                        entity.update(10.);
                        entity.update(0.);
                        assert!(host.advance(0.).unwrap().guards[0].1.activated);
                        assert!(host.advance(0.).unwrap().guards[0].1.finished);
                        assert_eq!(role.active_animation_name(), "z141");
                        assert_eq!(case["before"]["defending"], true);
                        assert!(!case["before"]["protected"].as_bool().unwrap());
                    }
                }
                // Match the oracle's synthetic terminal HP/enabled inputs,
                // preserving the existing command and its released guard idle.
                let actors = std::array::from_fn(|slot| {
                    host.commands
                        .battle()
                        .actor(slot)
                        .cloned()
                        .map(|mut actor| {
                            if (slot < 5) != victory {
                                actor.vitals.enabled = false;
                                actor.vitals.current.hp = 0;
                            }
                            actor
                        })
                });
                *host.commands.battle_mut_for_test() =
                    BattleState::new(actors, Opening::EnemiesReady, 1, 0);
                let mut terminal = BattleTerminal::new(BattleSettings::default());
                terminal
                    .select(
                        host.commands.battle(),
                        TerminalSignals {
                            rounds: 0,
                            blocking_hit_group: false,
                            victory_group_active: false,
                            active_presentations: 0,
                        },
                    )
                    .unwrap();
                let settlement = BattleSettlement::prepare(
                    host.commands.battle(),
                    &saved,
                    &data,
                    if victory {
                        BattleOutcome::Victory
                    } else {
                        BattleOutcome::Defeat
                    },
                    true,
                )
                .unwrap();
                if stage == "stale_role" {
                    role.replay_anim();
                } else if stage == "stale_mesh" {
                    role.active_animation().play(true);
                }
                let playback = role.playback_id();
                let admitted = host.begin_ending(
                    &assets,
                    &terminal,
                    victory.then_some(settlement.report()),
                    EndingMusicState::default(),
                );
                if matches!(stage, "unstarted" | "pose" | "stale_role" | "stale_mesh") {
                    assert!(admitted.is_err(), "{source}/{victory}/{stage}");
                    assert!(host.ending.is_none());
                    assert_eq!(role.playback_id(), playback);
                    host.arena.scene.unload();
                    continue;
                }
                admitted.unwrap();
                assert_eq!(role.playback_id(), playback);
                if stage == "stale_after_admission" {
                    role.active_animation().play(true);
                    assert!(host.advance(0.).is_err());
                    assert_eq!(role.playback_id(), playback);
                    assert_eq!(role.active_animation_name(), "z141");
                    assert!(host.blocked().is_some());
                    host.arena.scene.unload();
                    continue;
                }
                host.advance(0.).unwrap();
                assert_eq!(
                    host.commands
                        .battle()
                        .actor(source)
                        .unwrap()
                        .vitals
                        .defending,
                    case["frames"][0]["commands"]["defending"]
                        .as_bool()
                        .unwrap(),
                );
                assert!(
                    host.commands.cancel(id).is_err(),
                    "expired command must be gone"
                );
                let native_clips: Vec<_> = case["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|event| {
                        event[0].as_i64().unwrap() >= case["age"].as_i64().unwrap() + 2
                            && event[1] == "select"
                    })
                    .map(|event| event[2].as_str().unwrap())
                    .collect();
                assert_eq!(role.active_animation_name(), native_clips[0]);
                assert_eq!(
                    role.playback_id(),
                    playback + 1,
                    "no intermediate idle clip"
                );
                if victory {
                    entity.update(10.);
                    entity.update(0.);
                    for _ in 0..3 {
                        host.advance(0.).unwrap();
                    }
                    assert_eq!(role.active_animation_name(), *native_clips.last().unwrap());
                }
                assert!(host.blocked().is_none());
                host.arena.scene.unload();
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; original actors with controlled alpha backend, not native GPU"]
    fn shipped_fatal_damage_restores_opacity_before_normalization_and_reaction() {
        let assets = Rc::new(AssetManager::new(
            crate::openpal3::scene::alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        for victim in [0, 4, 5, 10] {
            let mut host = Box::new(live_admission_host(assets.clone(), victim, 0));
            let killer = if victim < 5 { 5 } else { 0 };
            let entity = host.arena.actor(victim).unwrap();
            let controller = RoleController::get_role_controller(entity.clone()).unwrap();
            let role = controller.inner::<RoleController>();
            assert!(role.set_model_alpha(Some(0.5)));
            host.commands
                .battle_mut_for_test()
                .resolve_physical(killer, victim)
                .unwrap();
            assert!(
                host.commands
                    .battle()
                    .actor(victim)
                    .unwrap()
                    .vitals
                    .current
                    .hp
                    > 0
            );
            host.receive_damage(victim).unwrap();
            host.advance(0.).unwrap();
            assert_eq!(role.model_alpha(), Some(0.5));
            while host
                .commands
                .battle()
                .actor(victim)
                .unwrap()
                .vitals
                .current
                .hp
                > 0
            {
                host.commands
                    .battle_mut_for_test()
                    .resolve_physical(killer, victim)
                    .unwrap();
            }

            assert!(host.commands.battle().actor(victim).unwrap().vitals.enabled);
            assert_eq!(role.model_alpha(), Some(0.5));
            let playback = host.actor_playback(victim).unwrap();
            host.receive_damage(victim).unwrap();
            assert_eq!(role.model_alpha(), None);
            assert_eq!(host.actor_playback(victim).unwrap(), playback);
            assert!(host.commands.battle().actor(victim).unwrap().vitals.enabled);
            for _ in 0..600 {
                host.advance(1. / 60.).unwrap();
                host.arena.scene.update(1. / 60.);
                assert_eq!(role.model_alpha(), None);
                if host.actor_tasks[victim].is_idle() && host.idle_reactions[victim].is_none() {
                    break;
                }
            }
            assert!(host.actor_tasks[victim].is_idle() && host.idle_reactions[victim].is_none());
            assert_eq!(
                role.active_animation_name(),
                if victim < 5 { "z18" } else { "z1" }
            );
            host.arena.scene.unload();
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_VICTORY_OPACITY_ORACLE; controlled renderer"]
    fn shipped_victory_opacity_matches_native_and_is_not_restarted_by_ending_admission() {
        use crate::openpal3::{
            combat::{
                lifecycle::{BattleOutcome, BattleSettings},
                settlement::BattleSettlement,
            },
            states::persistent_state::PersistentState,
        };
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_VICTORY_OPACITY_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let assets = Rc::new(AssetManager::new(
            crate::openpal3::scene::alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let mut saved = PersistentState::new("OpenPAL3".into());
        for slot in [0, 4] {
            saved.party_mut().set_in_team(slot as i32, true);
            saved
                .stats_mut()
                .apply_battle_progress(slot, data.experience_threshold(20), 20)
                .unwrap();
        }
        let mut checked = 0;
        for case in native["cases"].as_array().unwrap() {
            let initial = case["alpha"].as_f64().unwrap() as f32;
            if ![-0.25, 0.44, 1.].contains(&initial)
                || case["start"] != 0.
                || case["cancel"] != true
            {
                continue;
            }
            for manual in [false, true] {
                let ending_supported =
                    !case["removed"].as_bool().unwrap() || !case["enabled"].as_bool().unwrap();
                if manual && !ending_supported {
                    continue;
                }
                let mut host = Box::new(live_admission_host(assets.clone(), 0, 0));
                host.set_turns_allowed(false);
                host.time = 0.;
                host.elapsed = 0.;
                let state = std::array::from_fn(|slot| {
                    host.commands
                        .battle()
                        .actor(slot)
                        .cloned()
                        .map(|mut actor| {
                            actor.vitals.invulnerable =
                                slot != 0 || case["invulnerable"].as_bool().unwrap();
                            if slot == 0 {
                                actor.vitals.enabled = case["enabled"].as_bool().unwrap();
                                actor.vitals.current.hp =
                                    if actor.vitals.enabled { 10000 } else { 0 };
                                actor.vitals.removed = case["removed"].as_bool().unwrap();
                            }
                            actor
                        })
                });
                host.commands =
                    BattleCommands::new(BattleState::new(state, Opening::EnemiesReady, 1, 0));
                for (slot, item) in [(0, 6603), (4, 82001)] {
                    super::super::weapons::attach(
                        &assets,
                        &host.arena.scene,
                        slot,
                        host.arena.actor(slot).unwrap(),
                        data.item(item).unwrap(),
                    )
                    .unwrap();
                }
                for slot in [0, 4, 5, 10] {
                    let controller =
                        RoleController::get_role_controller(host.arena.actor(slot).unwrap())
                            .unwrap();
                    assert!(
                        controller
                            .inner::<RoleController>()
                            .set_model_alpha((initial != 1.).then_some(initial))
                    );
                }
                let mut terminal = BattleTerminal::new(BattleSettings {
                    max_rounds: 0,
                    ..Default::default()
                });
                if manual {
                    terminal
                        .select(
                            host.commands.battle(),
                            TerminalSignals {
                                rounds: 0,
                                blocking_hit_group: false,
                                victory_group_active: false,
                                active_presentations: 0,
                            },
                        )
                        .unwrap();
                } else {
                    let step = host
                        .advance_trial(0., &mut terminal, &MagicState::default())
                        .unwrap();
                    assert_eq!(
                        step.cleanup_audio,
                        vec![
                            AudioCue {
                                name: "wd020".into()
                            };
                            2
                        ]
                    );
                }
                assert_eq!(terminal.phase(), TerminalPhase::Victory);
                let settlement = BattleSettlement::prepare(
                    host.commands.battle(),
                    &saved,
                    &data,
                    BattleOutcome::Victory,
                    true,
                )
                .unwrap();
                let controller =
                    RoleController::get_role_controller(host.arena.actor(0).unwrap()).unwrap();
                let role = controller.inner::<RoleController>();
                for (index, frame) in case["frames"].as_array().unwrap().iter().enumerate() {
                    if ending_supported && ((manual && index == 0) || (!manual && index == 2)) {
                        host.begin_ending(
                            &assets,
                            &terminal,
                            Some(settlement.report()),
                            EndingMusicState::default(),
                        )
                        .unwrap();
                        assert!(host.advance(f64::NAN).is_err());
                    }
                    for slot in [0, 4, 5, 10] {
                        assert_eq!(
                            host.commands
                                .battle()
                                .actor(slot)
                                .unwrap()
                                .vitals
                                .invulnerable,
                            slot >= 5
                        );
                    }
                    let now = frame["now"].as_f64().unwrap() as f32;
                    let step = host.advance(f64::from(now) - f64::from(host.time)).unwrap();
                    assert_eq!(
                        step.cleanup_audio,
                        if manual && index == 0 {
                            vec![
                                AudioCue {
                                    name: "wd020".into()
                                };
                                2
                            ]
                        } else {
                            Vec::new()
                        }
                    );
                    assert_eq!(
                        role.model_alpha(),
                        frame["alpha"].as_f64().map(|v| v as f32),
                        "{manual}/{case}"
                    );
                    assert_eq!(
                        host.victory_opacity.as_ref().unwrap()[0]
                            .as_ref()
                            .is_some_and(ActorOpacityRestore::active),
                        frame["active"].as_bool().unwrap()
                    );
                    for slot in [5, 10] {
                        let controller =
                            RoleController::get_role_controller(host.arena.actor(slot).unwrap())
                                .unwrap();
                        assert_eq!(
                            controller.inner::<RoleController>().model_alpha(),
                            (initial != 1.).then_some(initial)
                        );
                    }
                }
                host.arena.scene.unload();
                checked += 1;
            }
        }
        assert_eq!(checked, 42);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; original actors with controlled alpha backend, not native GPU"]
    fn shipped_fatal_marker_resets_body_opacity_in_the_same_host_update() {
        let assets = Rc::new(AssetManager::new(
            crate::openpal3::scene::alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        for victim in [0, 4, 5, 10] {
            let mut host = Box::new(live_admission_host_with_hp(assets.clone(), victim, 0, 1));
            let killer = if victim < 5 { 5 } else { 0 };
            let entity = host.arena.actor(victim).unwrap();
            let controller = RoleController::get_role_controller(entity).unwrap();
            let role = controller.inner::<RoleController>();
            assert!(role.set_model_alpha(Some(0.5)));
            let id = host
                .commands
                .queue_attack_with_markers(killer, victim, AttackMarkers::NATIVE)
                .unwrap();
            host.queued[killer] = Some(id);
            let mut died = false;
            for _ in 0..600 {
                let report = host.advance(1. / 60.).unwrap();
                if host
                    .commands
                    .battle()
                    .actor(victim)
                    .unwrap()
                    .vitals
                    .current
                    .hp
                    == 0
                {
                    assert!(report.melees.iter().any(|(_, step)| {
                        step.hits
                            .iter()
                            .any(|hit| hit.recipient == Some(victim) && hit.hp_change < 0)
                    }));
                    assert_eq!(role.model_alpha(), None);
                    died = true;
                    break;
                }
                assert_eq!(role.model_alpha(), Some(0.5));
                host.arena.scene.update(1. / 60.);
            }
            assert!(died, "No actual fatal animation marker for slot {victim}");
            host.arena.scene.unload();
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_ROUND_CAST_ORACLE; CPU terminal boundary only"]
    fn shipped_casting_trial_terminal_matches_native_round_limit_boundary() {
        use crate::openpal3::combat::{lifecycle::BattleSettings, timeline::READY_THRESHOLD};
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_ROUND_CAST_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        for case in native["cases"].as_array().unwrap() {
            let source = case["source"].as_u64().unwrap() as usize;
            let spell = case["spell"].as_u64().unwrap() as u32;
            let stage = case["stage"].as_str().unwrap();
            let mut host = casting_host(assets.clone(), source);
            let profile = EnemyAiProfile::from_role(data.combat_role(706).unwrap());
            let id = host
                .commands
                .queue_enemy_spell(source, &profile, spell, SpellTargets::Single(0), &data)
                .unwrap();
            host.queued[source] = Some(id);
            if stage != "queued" {
                host.advance(0.).unwrap();
            }
            if matches!(stage, "casting" | "effect_due") {
                host.commands
                    .battle_mut_for_test()
                    .timeline_mut()
                    .set_progress(source, 0, READY_THRESHOLD, true);
                for _ in 0..3 {
                    host.advance(0.125).unwrap();
                    host.arena.scene.update(0.125);
                }
                assert!(host.casts[source].is_some());
            }
            // Native fixture inserts group 12 directly. An ordinary attack
            // creates 11. The real combination gate is tested with all ten
            // 0x10e groups in all_93_party_actions_hit_once_and_release_their_group.
            let blocking = case["blocking"].as_bool().unwrap();
            assert!(!host.trial_terminal_blocked());
            let mut terminal = BattleTerminal::new(BattleSettings {
                max_rounds: 1,
                must_fail: case["must_fail"].as_bool().unwrap(),
                ..Default::default()
            });
            let selected = terminal.select(
                host.commands.battle(),
                TerminalSignals {
                    rounds: 1,
                    blocking_hit_group: blocking,
                    victory_group_active: false,
                    active_presentations: 0,
                },
            );
            assert_eq!(selected.is_some(), case["mode"] == 5, "{case}");
            assert!(host.commands.spell_action(id).is_ok());
            assert!(host.has_pending_presentations());
            if selected.is_some() {
                assert_eq!(terminal.phase(), TerminalPhase::Victory);
                assert!(
                    !case["cancelled"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v == true)
                );
            }
            if stage == "effect_due" {
                let before = host
                    .commands
                    .battle()
                    .actor(source)
                    .unwrap()
                    .vitals
                    .current
                    .mp;
                let mut boundary = BattleTerminal::new(BattleSettings {
                    max_rounds: 0,
                    must_fail: case["must_fail"].as_bool().unwrap(),
                    ..Default::default()
                });
                host.set_max_rounds(0);
                if blocking {
                    assert_eq!(selected, None);
                    continue;
                }
                let step = host
                    .advance_trial(2., &mut boundary, &MagicState::default())
                    .unwrap();
                if selected.is_some() {
                    assert_eq!(boundary.phase(), TerminalPhase::Victory);
                    assert!(step.casts.is_empty());
                    assert_eq!(
                        host.commands
                            .battle()
                            .actor(source)
                            .unwrap()
                            .vitals
                            .current
                            .mp,
                        before,
                    );
                    assert!(
                        !host
                            .commands
                            .battle()
                            .actor(0)
                            .unwrap()
                            .poison
                            .active
                            .iter()
                            .any(|&v| v)
                    );
                    // The settlement reads the old values above. In the
                    // very same frame, 0x4fca80 then runs group 14.
                    let result = host.scan_ending_for_test(2.).unwrap();
                    assert_eq!(
                        result
                            .casts
                            .iter()
                            .filter(|(_, cast)| cast
                                .callback
                                .as_ref()
                                .is_some_and(|cb| cb.effect.is_some()))
                            .count() as u64,
                        case["late_packets"]
                    );
                    assert_eq!(
                        host.commands
                            .battle()
                            .actor(source)
                            .unwrap()
                            .vitals
                            .current
                            .mp,
                        before - data.magic(spell).unwrap().mp_cost
                    );
                    assert!(
                        host.commands.battle().actor(0).unwrap().poison.active
                            [if spell == 207 { 0 } else { 3 }]
                    );
                    assert_eq!(case["late_packets"], 1);
                } else {
                    assert_eq!(boundary.phase(), TerminalPhase::Fighting);
                    assert!(step.casts.iter().any(|(_, cast)| {
                        cast.callback
                            .as_ref()
                            .is_some_and(|step| step.effect.is_some())
                    }));
                    assert_eq!(
                        host.commands
                            .battle()
                            .actor(source)
                            .unwrap()
                            .vitals
                            .current
                            .mp,
                        before - data.magic(spell).unwrap().mp_cost,
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_CAST_GROUP_ORACLE; controlled model-over events"]
    fn shipped_casting_group_matches_original_ownership_and_callback_clocks() {
        use crate::openpal3::combat::timeline::READY_THRESHOLD;
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_CAST_GROUP_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        let links = assets.combat_effect_links();
        for case in native["cases"].as_array().unwrap() {
            let source = case["source"].as_u64().unwrap() as usize;
            let spell = case["spell"].as_u64().unwrap() as u32;
            let variant = case["variant"].as_str().unwrap();
            let mut host = casting_host(assets.clone(), source);
            let profile = EnemyAiProfile::from_role(data.combat_role(706).unwrap());
            let id = host
                .commands
                .queue_enemy_spell(source, &profile, spell, SpellTargets::Single(0), &data)
                .unwrap();
            host.commands.advance_to(0.).unwrap();
            host.commands
                .battle_mut_for_test()
                .timeline_mut()
                .set_progress(source, 0, READY_THRESHOLD, true);
            host.commands.advance_to(0.).unwrap();
            let entity = host.arena.actor(source).unwrap();
            let mut cast = CastingPresentation::new(
                &mut host.commands,
                id,
                entity.clone(),
                ActorTaskQueue::default(),
                0.,
                &links,
                &data,
            )
            .unwrap();
            let mut effects = 0;
            for (frame, expected) in case["frames"].as_array().unwrap().iter().enumerate() {
                if frame == 4 && variant == "hit" {
                    cast.receive_damage(&host.commands).unwrap();
                }
                if frame == 4 && variant == "death" {
                    while host
                        .commands
                        .battle()
                        .actor(source)
                        .unwrap()
                        .vitals
                        .current
                        .hp
                        > 0
                    {
                        host.commands
                            .battle_mut_for_test()
                            .resolve_physical(0, source)
                            .unwrap();
                    }
                    host.commands.normalize_resources();
                }
                if matches!(frame, 6 | 8) {
                    // Drive only the model to OVER. Steps >= 0.5 seconds
                    // would be replaced with a single 100 ms animation tick.
                    for _ in 0..20 {
                        entity.update(0.25);
                    }
                }
                let step = cast
                    .advance(
                        &mut host.commands,
                        expected["now"].as_f64().unwrap() as f32,
                        [true; ACTOR_SLOTS],
                        &data,
                        &mut host.pearl_effects,
                        &mut host.cast_effects,
                        &host.arena,
                        0.,
                        Some(&assets),
                        false,
                    )
                    .unwrap();
                effects += usize::from(
                    step.callback
                        .as_ref()
                        .is_some_and(|step| step.effect.is_some()),
                );
                let label = format!("{source}/{spell}/{variant}/{frame}");
                assert_eq!(
                    cast.group_state(),
                    (
                        expected["group_active"].as_bool().unwrap(),
                        expected["owner"] != 0
                    ),
                    "{label}"
                );
                assert_eq!(
                    step.finished,
                    !expected["command_active"].as_bool().unwrap(),
                    "{label}"
                );
                assert_eq!(
                    cast.actor_idle(),
                    expected["tasks"].as_u64().unwrap() == 0,
                    "{label}"
                );
                assert_eq!(
                    effects as u64,
                    expected["effects"].as_u64().unwrap(),
                    "{label}"
                );
                assert_eq!(
                    host.commands.spell_action(id).is_ok(),
                    !step.finished,
                    "{label}"
                );
            }
            host.arena.scene.unload();
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail actors and sound data, CPU scene"]
    fn shipped_status_spells_bind_the_target_pay_once_and_retire_after_the_hit() {
        check_status_casts(
            [7398, 7306, 7317, 7364],
            &[
                StatusCast(
                    7,
                    8,
                    206,
                    317,
                    Some(SpellStatus::SpeedUp),
                    "x1",
                    2.,
                    &["wd011"],
                ),
                StatusCast(
                    8,
                    8,
                    235,
                    319,
                    Some(SpellStatus::DefenseUp),
                    "x1",
                    1.5,
                    &["wd011"],
                ),
                StatusCast(
                    9,
                    8,
                    229,
                    323,
                    Some(SpellStatus::Mirror),
                    "x2",
                    1.5,
                    &["wd141"],
                ),
                StatusCast(
                    10,
                    0,
                    214,
                    361,
                    Some(SpellStatus::AttackDown),
                    "x2",
                    1.5,
                    &["wd146", "wd168"],
                ),
            ],
        );
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail actors and sound data, CPU scene"]
    fn shipped_debuffs_and_competing_support_spells_keep_their_own_hit_and_audio_clocks() {
        check_status_casts([7357, 7306, 7355, 7374], &[
            StatusCast(7, 0, 205, 363, Some(SpellStatus::LuckDown), "x1", 2., &["wd146"]),
            StatusCast(8, 0, 238, 364, Some(SpellStatus::DefenseDown), "x2", 2., &["wd170", "wd169", "wd169"]),
            StatusCast(9, 0, 222, 362, Some(SpellStatus::SpeedDown), "x2", 1.5, &["wd146", "wd166"]),
            StatusCast(9, 8, 221, 358, Some(SpellStatus::MagicBarrier), "x1", 1.5, &["wd163", "wd164"]),
            StatusCast(10, 8, 223, 359, Some(SpellStatus::PhysicalBarrier), "x1", 1.5,
                &["wd167", "wd167", "wd166", "wd167", "wd167"]),
        ]);
        check_status_casts([7408, 7306, 730, 7389], &[
            StatusCast(7, 8, 218, 318, Some(SpellStatus::AttackUp), "x2", 1.5, &["wd011"]),
            StatusCast(9, 8, 244, 357, Some(SpellStatus::AllAttributesUp), "x1", 2., &["wd161", "wd162"]),
        ]);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail actors and audio with controlled model opacity"]
    fn shipped_control_spells_keep_their_mask_and_fire_hide_fades_both_ways() {
        check_status_casts([7389, 7342, 7380, 7386], &[
            StatusCast(7, 8, 213, -1, Some(SpellStatus::Hidden), "x1", 0., &[]),
            StatusCast(8, 0, 255, 312, Some(SpellStatus::Asleep), "x1", 1.5, &["wd010"]),
            StatusCast(10, 0, 256, 311, Some(SpellStatus::Confused), "x1", 1.5, &["wd012"]),
            StatusCast(9, 0, 260, 314, Some(SpellStatus::Berserk), "x1", 2., &["wd139"]),
            StatusCast(9, 9, 209, 352, None, "x2", 1.8, &["wd157"]),
        ]);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail spell poses, effects and audio"]
    fn shipped_seals_and_poison_use_the_queued_spell_and_only_pay_at_contact() {
        check_status_casts([7379, 7333, 7360, 7369], &[
            StatusCast(7, 0, 257, 313, Some(SpellStatus::ItemSealed), "x2", 1.5, &["wd138"]),
            StatusCast(8, 0, 250, 308, Some(SpellStatus::Silenced), "x1", 1.8, &["wd008", "wd140"]),
            StatusCast(9, 0, 254, 386, None, "x1", 2., &["wd169"; 4]),
            StatusCast(10, 0, 207, 338, None, "x1", 2., &["wd146"]),
            StatusCast(10, 0, 215, 379, None, "x1", 2., &["wd168", "wd177", "wd168"]),
            StatusCast(10, 0, 232, 380, None, "x1", 2., &["wd178"]),
            StatusCast(10, 0, 224, 378, None, "x1", 1.5, &["wd167", "wd176"]),
            StatusCast(10, 0, 240, 339, None, "x1", 1.5, &["wd005"]),
        ]);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail actors, spell effects and audio"]
    fn shipped_transfer_and_cure_spells_match_the_hit_clock_and_formation() {
        check_status_casts([7395, 7346, 7349, 7313], &[
            StatusCast(7, 0, 263, 360, None, "x2", 2., &["wd165"]),
            StatusCast(8, 0, 258, 342, None, "x1", 2., &["wd150"]),
            StatusCast(9, 9, 226, 353, None, "x1", 1.8, &["wd157"]),
        ]);
        check_status_casts([7401, 7390, 7313, 7414], &[
            StatusCast(7, 7, 242, 295, None, "x2", 1.5, &["wd141"]),
            StatusCast(9, 9, 239, 320, Some(SpellStatus::LuckUp), "x2", 1.5, &["wd011"]),
            StatusCast(10, 0, 263, 360, None, "x1", 2., &["wd165"]),
            StatusCast(8, 0, 259, 348, Some(SpellStatus::InstantDeath), "x2", 1.5, &["wd152"]),
        ]);
    }

    struct StatusCast(usize, usize, u32, i32, Option<SpellStatus>, &'static str, f32, &'static [&'static str]);

    fn retail_casting_host(roles: [u32; 4]) -> (Rc<AssetManager>, Box<BattlePresentationHost>) {
        use crate::openpal3::{
            combat::{arena::ArenaConfig, setup::BattleSetup, CombatRng},
            scene::create_mv3_entity,
            states::persistent_state::PersistentState,
        };
        let assets = Rc::new(AssetManager::new(
            crate::openpal3::scene::alpha_test_factory(),
            Rc::new(packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None)),
        ));
        let data = assets.stats_data();
        let state = PersistentState::new("OpenPAL3".into());
        let setup = BattleSetup::new(
            state.party(), state.stats(), &data,
            std::array::from_fn(|slot| slot.checked_sub(2).map(|index| roles[index])),
            Opening::EnemiesReady, CombatRng::new(1), 0,
        ).unwrap();
        let config = ArenaConfig::load(&assets).unwrap();
        let (mut arena, entry) = BattleArena::load_ordinary_entry(
            &assets, &config, config.select("q01", "x", 0).unwrap(),
            &setup.formation_slots, 4. / 3.,
        ).unwrap();
        for slot in [0, 7, 8, 9, 10] {
            let (model, idle) = if slot == 0 {
                ("101", "z04")
            } else {
                let id = setup.battle.actor(slot).unwrap().role_id.unwrap();
                (data.combat_role(id).unwrap().model.as_str(), "z1")
            };
            arena.add_actor(slot, create_mv3_entity(
                assets.clone(), model, idle, format!("status-{slot}"), true,
            ).unwrap()).unwrap();
        }
        let mut host = Box::new(BattlePresentationHost::new(
            arena, BattleCommands::new(setup.battle), entry,
        ).unwrap());
        host.enable_trial_casting(&assets).unwrap();
        host.arena.scene.set_active(true);
        host.arena.scene.load();
        for _ in 0..240 {
            host.advance(1. / 60.).unwrap();
            host.arena.scene.update(1. / 60.);
            if host.entry_finished() { break }
        }
        assert!(host.entry_finished());
        (assets, host)
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail formations and enemy profiles"]
    fn shipped_enemy_scan_retries_in_slot_order_and_stops_for_manual_input() {
        use crate::openpal3::combat::timeline::READY_THRESHOLD;
        let (_assets, mut host) = retail_casting_host([7390, 7395, 7346, 7386]);
        let magic = MagicState::default();
        let reset = |host: &mut BattlePresentationHost, seed, later: Option<usize>| {
            let actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
            let mut battle = BattleState::new(actors, Opening::EnemiesReady, seed, 0);
            let timeline = battle.timeline_mut();
            for slot in 7..=10 {
                timeline.reset_progress(slot);
            }
            timeline.set_progress(9, READY_THRESHOLD, 0, false);
            if let Some(slot) = later {
                timeline.advance_to(0.01, [false; ACTOR_SLOTS]);
                timeline.set_progress(slot, READY_THRESHOLD, 0, false);
            }
            host.commands = BattleCommands::new(battle);
            host.commands.set_running(true);
            host.queued = [None; ACTOR_SLOTS];
            host.casts = Default::default();
            host.melees = Default::default();
        };
        let ordered = |host: &BattlePresentationHost, slot: usize| {
            host.queued[slot].is_some() || host.casts[slot].is_some() || host.melees[slot].is_some()
        };
        for hz in [30., 60.] {
            let scan = |host: &mut BattlePresentationHost, draws, state| {
                let mut terminal = BattleTerminal::new(Default::default());
                host.advance_trial(1. / hz, &mut terminal, &magic).unwrap();
                for _ in 0..2 {
                    host.queue_ready_trial_orders(&magic).unwrap();
                    let rng = host.commands.battle().rng();
                    assert_eq!((rng.draws(), rng.state()), (draws, state));
                }
            };
            reset(&mut host, 0, None);
            for (draws, state) in [
                (12, 3_989_110_284),
                (27, 4_040_255_757),
                (40, 2_204_347_368),
                (42, 2_598_295_970),
            ] {
                scan(&mut host, draws, state);
                assert_eq!(ordered(&host, 9), draws == 42);
            }
            reset(&mut host, 1, Some(8));
            assert_eq!(host.commands.first_ready(host.actor_idle()), Some(9));
            scan(&mut host, 14, 3_250_303_071);
            assert!(!ordered(&host, 8) && ordered(&host, 9));

            reset(&mut host, 0, Some(0));
            scan(&mut host, 1, 2_531_011);
            assert_eq!(host.commands.first_manual(host.actor_idle()), Some(0));
            assert!(host.queued.iter().all(Option::is_none));
        }

        // 0x513840 calls 0x4d7120 for slot 7 before 0x4ecb20 for slot 8.
        // Seed 1 would summon on the first draw, but not on draw 13.
        for (seed, draws, state, summon) in
            [(1, 24, 10_044_473, None), (0, 28, 146_855_836, Some(7395))]
        {
            reset(&mut host, seed, None);
            let commands = &mut host.commands;
            let timeline = commands.battle_mut_for_test().timeline_mut();
            timeline.reset_progress(9);
            timeline.set_progress(8, READY_THRESHOLD - 1, 0, false);
            timeline.advance_to(0.01, [true; ACTOR_SLOTS]);
            commands
                .accept_turns(TurnGates {
                    actor_idle: [true; ACTOR_SLOTS],
                    ui_open: false,
                    external_mode_allows_turns: true,
                })
                .unwrap();
            assert_eq!(commands.processed_turns()[8], 1);
            let timeline = commands.battle_mut_for_test().timeline_mut();
            timeline.set_progress(7, READY_THRESHOLD, 0, false);
            timeline.set_progress(8, READY_THRESHOLD - 1, 0, false);
            timeline.advance_to(0.02, [true; ACTOR_SLOTS]);
            let mut terminal = BattleTerminal::new(Default::default());
            host.advance_trial(1. / 60., &mut terminal, &magic).unwrap();
            let battle = host.commands.battle();
            assert_eq!(host.commands.processed_turns()[8], 2);
            assert_eq!(battle.actor(5).and_then(|actor| actor.role_id), summon);
            assert_eq!((battle.rng().draws(), battle.rng().state()), (draws, state));
            assert!(host.queued.iter().all(Option::is_none));
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail poison, death and enemy spell orders"]
    fn shipped_lethal_poison_scans_the_next_slot_before_death_presentation() {
        use crate::openpal3::combat::timeline::READY_THRESHOLD;
        let magic = MagicState::default();
        for (role, spell) in [(7325, Some(202)), (7401, Some(242)), (7390, None)] {
            let (_assets, mut host) = retail_casting_host([7390, 7346, role, 7386]);
            let mut actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
            actors[8].as_mut().unwrap().vitals.current.hp = 1;
            let mut battle = BattleState::new(actors, Opening::EnemiesReady, 0, 0);
            for slot in 7..=10 {
                battle.timeline_mut().reset_progress(slot);
            }
            assert_eq!(battle.set_poison(8, 3, true), Ok(true));
            host.commands = BattleCommands::new(battle);
            host.commands.set_running(true);
            let mut terminal = BattleTerminal::new(Default::default());
            // Prime the priority cache without triggering either actor.
            host.advance_trial(0., &mut terminal, &magic).unwrap();
            let timeline = host.commands.battle_mut_for_test().timeline_mut();
            timeline.set_progress(8, READY_THRESHOLD - 1, 0, false);
            timeline.set_progress(9, READY_THRESHOLD, 0, false);
            assert!(timeline.advance_to(timeline.time() + 0.01, [true; ACTOR_SLOTS]));
            let step = host.advance_trial(1. / 60., &mut terminal, &magic).unwrap();
            assert!(step.disabled[8]);
            assert!(!host.commands.battle().actor(8).unwrap().vitals.enabled);
            assert!(host.queued[8].is_none());
            let rng = host.commands.battle().rng();
            // The poison number first draws after slot 9 has decided.
            let expected = |draws: u32, seed| {
                let mut feedback = crate::openpal3::combat::CombatRng::new(seed);
                feedback.next_u15();
                (draws + 1, feedback.state())
            };
            if let Some(spell) = spell {
                let id = host.queued[9]
                    .or_else(|| host.casts[9].as_ref().map(CastingPresentation::action_id))
                    .unwrap();
                assert_eq!(host.commands.spell_action(id), Ok((9, spell)));
                assert_eq!(
                    host.commands.spell_targets(id),
                    Some(SpellTargets::Single(8))
                );
                assert_eq!((rng.draws(), rng.state()), expected(9, 2_832_368_235));
            } else {
                assert!(host.queued[9].is_none());
                assert_eq!((rng.draws(), rng.state()), expected(14, 2_165_923_046));
            }
        }
    }

    fn check_status_casts(roles: [u32; 4], cases: &[StatusCast]) {
        use crate::openpal3::combat::timeline::READY_THRESHOLD;
        let (assets, mut host) = retail_casting_host(roles);
        let data = assets.stats_data();
        for hz in [30., 60.] {
            for &StatusCast(source, target, id, visual, status, pose, due, sounds) in cases {
                let poison = match id {
                    207 | 254 => Some(0),
                    224 => Some(1),
                    232 => Some(2),
                    215 => Some(3),
                    240 => Some(4),
                    _ => None,
                };
                let actors = std::array::from_fn(|i| {
                    host.commands.battle().actor(i).cloned().map(|mut actor| {
                        actor.turn_effects = Default::default();
                        actor.poison = Default::default();
                        actor.vitals.invulnerable = false;
                        actor.vitals.enabled = true;
                        actor.vitals.current.hp = actor.vitals.maximum.hp;
                        if matches!(id, 209 | 226 | 242) && i == source {
                            actor.vitals.current.hp = actor.vitals.maximum.hp * 45 / 100;
                        }
                        actor.vitals.current.mp = actor.vitals.maximum.mp;
                        actor
                    })
                });
                let seed = match id {
                    207 | 254 | 255 => 774_553_834,
                    215 => 2_789_022_526,
                    224 => 922_480_359,
                    232 => 3_450_571_044,
                    240 => 3_964_193_037,
                    209 | 226 => 0,
                    239 => 3_275_964_999,
                    263 => 5,
                    _ => 1_401_181_143,
                };
                let mut battle = BattleState::new(actors, Opening::EnemiesReady, seed, 0);
                battle
                    .timeline_mut()
                    .set_progress(source, READY_THRESHOLD, 0, false);
                host.commands = BattleCommands::new(battle);
                host.commands.set_running(true);
                let profile = host.trial_enemy_profiles[source].unwrap();
                if poison.is_some() && id != 254 {
                    assert!(profile.spells.contains(&7711) && !profile.spells.contains(&id));
                } else {
                    assert!(profile.spells.contains(&id));
                }
                assert_eq!(enemy_cast_animation(&data, profile.role_id, id), Ok(pose));
                let targets = if matches!(id, 256 | 257 | 260 | 263) {
                    SpellTargets::Group(std::array::from_fn(|i| i == target))
                } else {
                    SpellTargets::Single(target)
                };
                let action = if matches!(
                    id,
                    205 | 214 | 222 | 238 | 250 | 256 | 257 | 258 | 259 | 260 | 263
                ) {
                    // Opposing kind 1 has a valid execution packet but no
                    // ordinary AI proposal in 0x4f5070 or 0x4f5330.
                    host.commands
                        .queue_enemy_spell(source, &profile, id, targets, &data)
                        .unwrap()
                } else {
                    let rest = host.at_rest().unwrap();
                    let action = host
                        .commands
                        .queue_enemy_offensive_with_rest(source, &profile, rest, &data)
                        .unwrap()
                        .unwrap();
                    let rng = host.commands.battle().rng();
                    let expected = match id {
                        254 | 255 => (2, 2086626996),
                        209 | 226 => (9, 2832368235),
                        242 => (8, 3118258175),
                        239 => (13, 555588378),
                        207 => (3, 376191655),
                        215 => (3, 3382911947),
                        224 => (3, 988536056),
                        232 => (3, 1972442249),
                        240 => (3, 4244595446),
                        _ => (12, 635840627),
                    };
                    assert_eq!((rng.draws(), rng.state()), expected);
                    action
                };
                assert_eq!(host.commands.spell_action(action), Ok((source, id)));
                let queued_rng = *host.commands.battle().rng();
                let initial_hp = host
                    .commands
                    .battle()
                    .actor(target)
                    .unwrap()
                    .vitals
                    .current
                    .hp;
                host.queued[source] = Some(action);
                let before = host
                    .commands
                    .battle()
                    .actor(source)
                    .unwrap()
                    .vitals
                    .current
                    .mp;
                let cost = data.magic(id).unwrap().mp_cost;
                let mut started = None;
                let mut hits = 0;
                let mut cues = Vec::new();
                let mut cue_times = Vec::new();
                let mut first_visual = None;
                let mut poses = 0;
                let mut visuals = Vec::new();
                for _ in 0..1200 {
                    let step = host.advance(1. / hz).unwrap();
                    // Group 10 can start hit playback for a harmful
                    // condition even when this spell causes no HP loss.
                    for &(slot, _) in &step.reactions {
                        assert_eq!(slot, target, "spell {id} reacted on an unrelated slot");
                        assert!(
                            poison.is_some()
                                || status.is_some_and(|s| matches!(
                                    s as usize,
                                    7 | 9 | 11 | 13..=19 | 25
                                )),
                            "unexpected reaction to support spell {id}"
                        );
                    }
                    for cue in step.spell_audio {
                        assert!(
                            assets
                                .load_snd_data(&cue.name)
                                .unwrap()
                                .starts_with(b"RIFF")
                        );
                        cues.push(cue.name);
                        cue_times.push(host.time);
                    }
                    for (slot, cast) in step.casts {
                        assert_eq!((slot, cast.status_targets), (source, Some(targets)));
                        poses += usize::from(cast.animation_started);
                        if !cast.visuals.is_empty() {
                            first_visual.get_or_insert(host.elapsed);
                        }
                        visuals.extend(cast.visuals.iter().map(|v| v.effect_id));
                        let Some(callback) = cast.callback else {
                            continue;
                        };
                        let elapsed = host.time - *started.get_or_insert(host.time);
                        if id == 263 && elapsed == 0. {
                            host.commands
                                .battle_mut_for_test()
                                .timeline_mut()
                                .set_progress(0, READY_THRESHOLD, 0, false);
                            assert!(host.ui.select_source(&host.commands, 0));
                        }
                        if let Some(effect) = callback.effect {
                            assert!(
                                (due..due + 1.01 / hz as f32).contains(&elapsed),
                                "{id} {elapsed}"
                            );
                            assert_eq!(effect.mp_change, -cost);
                            assert_eq!(effect.targets.len(), 1);
                            let hit = effect.targets[0];
                            let hp = if id == 259 { -initial_hp } else { 0 };
                            assert_eq!(
                                (hit.target, hit.status_applied, hit.hp_change),
                                (target, status, hp)
                            );
                            if id == 263 {
                                assert!(!host.ui.is_open());
                                assert!(host.commands.ready_actors().any(|i| i == 0));
                                assert_eq!(
                                    effect.party_formation,
                                    Some([Some(6), None, None, None, None])
                                );
                                let pos = host.arena.rest_positions[0].unwrap();
                                assert_eq!((pos.x, pos.z), (162.497406, 130.144135));
                                assert!(host.arena.actor_at_rest(0).unwrap());
                                assert_eq!(
                                    host.commands.battle().rng().draws(),
                                    queued_rng.draws() + 64
                                );
                            }
                            if id == 259 {
                                assert!(
                                    !host.commands.battle().actor(target).unwrap().vitals.enabled
                                );
                                assert_eq!(hit.hp_delta, 0);
                            }
                            assert_eq!(hit.poison_changed, poison.is_some());
                            if let Some(index) = poison {
                                let battle = host.commands.battle();
                                assert_eq!(
                                    battle.actor(target).unwrap().poison.active,
                                    std::array::from_fn(|i| i == index)
                                );
                                if id == 254 {
                                    assert_eq!(
                                        (battle.rng().draws(), battle.rng().state()),
                                        (3, 376191655)
                                    );
                                } else {
                                    assert_eq!(*battle.rng(), queued_rng);
                                }
                            }
                            assert!(!hit.missed && !hit.charge_restarted);
                            hits += 1;
                        }
                    }
                    let paid = before
                        - host
                            .commands
                            .battle()
                            .actor(source)
                            .unwrap()
                            .vitals
                            .current
                            .mp;
                    assert_eq!(paid, hits * cost);
                    host.arena.scene.update((1. / hz) as f32);
                    // Late audio is independent of command release. Do not
                    // end the test while 364 is waiting for its last wd169.
                    if !host.has_pending_presentations() && !host.cast_effects.has_audio() {
                        break;
                    }
                }
                assert!(!host.has_pending_presentations());
                assert!(!host.cast_effects.has_audio());
                assert_eq!(
                    host.commands.spell_action(action),
                    Err(CommandError::UnknownAction)
                );
                let expected = if visual < 0 { vec![] } else { vec![visual] };
                assert_eq!((hits, visuals), (1, expected));
                // Both roles request x2 but ship without that clip. Hold
                // the current pose and keep the independent effect clock.
                let missing = matches!((profile.role_id, id), (7395, 263) | (7401, 242));
                if missing {
                    let controller =
                        RoleController::get_role_controller(host.arena.actor(source).unwrap())
                            .unwrap();
                    assert!(!controller.inner::<RoleController>().prepare_anim(pose));
                }
                // The task starts once even when the requested clip is absent.
                assert_eq!(poses, 1, "role {} pose {pose}", profile.role_id);
                assert_eq!(cues, sounds, "{id} at {hz} Hz");
                let offsets: &[f32] = match id {
                    209 | 207 | 226 | 232 | 239 | 240 | 263 => &[0.],
                    242 | 255 | 257 | 259 | 260 => &[0.5],
                    258 => &[0.3],
                    256 => &[1.2],
                    250 => &[0., 1.],
                    254 => &[0., 0.2, 0.3, 0.4],
                    215 => &[0., 0., 1.2],
                    224 => &[0., 0.3],
                    _ => &[],
                };
                for (index, &delay) in offsets.iter().enumerate() {
                    // Two strictly positive ticks arm the audio callback.
                    // Its channel offset starts at activation (0x4c1b00).
                    // 0x513060 stores +48 in f64. Only +50 is rounded to
                    // f32. Feeding the rounded value back can add one frame.
                    let tick = |t: f64| t + 1. / hz;
                    let active = tick(tick(first_visual.unwrap()));
                    let mut due = active;
                    while f64::from(due as f32) - f64::from(active as f32) < f64::from(delay) {
                        due = tick(due);
                    }
                    assert_eq!(cue_times[index], due as f32, "{id} cue {index} at {hz} Hz");
                }
                if id == 213 {
                    let controller =
                        RoleController::get_role_controller(host.arena.actor(target).unwrap())
                            .unwrap();
                    let role = controller.inner::<RoleController>();
                    for _ in 0..=hz as usize {
                        host.advance(1. / hz).unwrap();
                    }
                    assert_eq!(role.model_alpha(), Some(0.44));
                    for turn in 1..=5 {
                        host.commands
                            .battle_mut_for_test()
                            .timeline_mut()
                            .set_progress(target, READY_THRESHOLD - 1, 0, false);
                        let step = host.advance(1. / hz).unwrap();
                        let turns = step.turns.unwrap();
                        let accepted = turns.turns.iter().find(|e| e.source == target).unwrap();
                        assert_eq!(accepted.fire_hide_expired, turn == 5);
                        if turn == 5 {
                            assert_eq!(
                                step.spell_audio,
                                [AudioCue {
                                    name: "wd020".into()
                                }]
                            );
                            assert!(assets.load_snd_data("wd020").unwrap().starts_with(b"RIFF"));
                        } else {
                            assert!(step.spell_audio.is_empty());
                        }
                    }
                    assert!(host.advance(0.).unwrap().spell_audio.is_empty());
                    host.advance(0.5).unwrap();
                    assert!((role.model_alpha().unwrap() - 0.72).abs() < 0.001);
                    host.advance(0.51).unwrap();
                    assert_eq!(role.model_alpha(), None);
                }
                if id == 238 {
                    for (i, delay) in [(1, 2.), (2, 2.2)] {
                        let elapsed = cue_times[i] - cue_times[0];
                        assert!((elapsed - delay).abs() <= 1.01 / hz as f32);
                    }
                }
                assert!(host.arena.actor_at_rest(source).unwrap());
            }
        }
        host.arena.scene.unload();
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; real actor playback and CPU scene, not GPU rendering"]
    fn shipped_casting_host_preserves_poison_costs_interruptions_and_death() {
        let assets = Rc::new(AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        ));
        let data = assets.stats_data();
        for source in [5, 10] {
            for spell in [207, 215] {
                for variant in [
                    "normal",
                    "before_pose",
                    "after_pose",
                    "double_hit",
                    "death",
                    "death_at_effect",
                    "disabled_at_effect",
                ] {
                    let mut host = casting_host(assets.clone(), source);
                    let profile = EnemyAiProfile::from_role(data.combat_role(706).unwrap());
                    let id = host
                        .commands
                        .queue_enemy_spell(source, &profile, spell, SpellTargets::Single(0), &data)
                        .unwrap();
                    host.queued[source] = Some(id);
                    let mut starts = 0;
                    let mut effects = 0;
                    let mut injected = false;
                    let mut poisoned = false;
                    let mut callback_start = None;
                    for _ in 0..1200 {
                        if matches!(variant, "death_at_effect" | "disabled_at_effect")
                            && !injected
                            && callback_start.is_some_and(|start| {
                                let next = (host.elapsed + host.cast_effects.scaled_delta(1. / 60.))
                                    as f32;
                                f64::from(next) - f64::from(start)
                                    >= f64::from(
                                        assets
                                            .combat_effect_links()
                                            .get(spell)
                                            .unwrap()
                                            .effect_time,
                                    )
                            })
                        {
                            while host
                                .commands
                                .battle()
                                .actor(source)
                                .unwrap()
                                .vitals
                                .current
                                .hp
                                > 0
                            {
                                host.commands
                                    .battle_mut_for_test()
                                    .resolve_physical(0, source)
                                    .unwrap();
                            }
                            // PC 0x500220 checks +242 before it checks cancellation.
                            // Compare lethal damage before and after the separate
                            // disable scan (COMBAT_ENEMY_TERMINAL, interrupt_live).
                            let caster = host.commands.battle_mut_for_test()
                                .actor_mut_for_test(source);
                            assert!(caster.vitals.enabled);
                            if variant == "disabled_at_effect" {
                                caster.vitals.enabled = false;
                            }
                            injected = true;
                        }
                        let step = host.advance(1. / 60.).unwrap_or_else(|error| {
                            panic!("{source}/{spell}/{variant}: {error:#}")
                        });
                        for (_, cast) in &step.casts {
                            if cast.callback.is_some() {
                                callback_start.get_or_insert(host.time);
                            }
                            starts += usize::from(cast.animation_started);
                            if let Some(effect) =
                                cast.callback.as_ref().and_then(|step| step.effect.as_ref())
                            {
                                effects += 1;
                                assert_eq!(effect.mp_change, -data.magic(spell).unwrap().mp_cost);
                                assert!(effect.targets[0].poison_changed);
                                assert_eq!(effect.targets[0].hp_change, 0);
                                assert!(
                                    host.commands.battle().actor(0).unwrap().poison.active
                                        [if spell == 207 { 0 } else { 3 }]
                                );
                                poisoned = true;
                                assert!(
                                    host.has_pending_presentations(),
                                    "packet is not group retirement"
                                );
                            }
                        }
                        let before_pose = host.casts[source].is_some() && starts == 0;
                        if !injected
                            && ((variant == "before_pose" && before_pose)
                                || (matches!(variant, "after_pose" | "double_hit" | "death")
                                    && starts > 0))
                        {
                            for _ in 0..if variant == "double_hit" { 2 } else { 1 } {
                                host.commands
                                    .battle_mut_for_test()
                                    .resolve_physical(0, source)
                                    .unwrap();
                                if variant == "death" {
                                    while host
                                        .commands
                                        .battle()
                                        .actor(source)
                                        .unwrap()
                                        .vitals
                                        .current
                                        .hp
                                        > 0
                                    {
                                        host.commands
                                            .battle_mut_for_test()
                                            .resolve_physical(0, source)
                                            .unwrap();
                                    }
                                }
                                host.commands.normalize_resources();
                            }
                            injected = true;
                        }
                        host.arena.scene.update(1. / 60.);
                        if !host.has_pending_presentations() {
                            break;
                        }
                    }
                    assert!(
                        !host.has_pending_presentations(),
                        "{source}/{spell}/{variant}"
                    );
                    assert_eq!(
                        host.commands.spell_action(id),
                        Err(CommandError::UnknownAction)
                    );
                    if variant.ends_with("_at_effect") {
                        assert!(injected, "{source}/{spell}/{variant}");
                    }
                    let hits = !matches!(variant, "death" | "disabled_at_effect");
                    assert_eq!(effects, usize::from(hits), "{source}/{spell}/{variant}");
                    assert_eq!(poisoned, hits);
                    assert!(starts > 0);
                    assert_eq!(
                        host.commands
                            .battle()
                            .actor(source)
                            .unwrap()
                            .vitals
                            .current
                            .mp,
                        10000 - data.magic(spell).unwrap().mp_cost * effects as i32,
                    );
                    if variant == "normal" {
                        let before = host.commands.battle().actor(0).unwrap().vitals.current.hp;
                        let mut poison_damage = false;
                        let mut reaction = false;
                        for _ in 0..3600 {
                            if !host.has_pending_presentations()
                                && host.commands.ready_actors().any(|slot| slot == 0)
                            {
                                host.queue_attack(0, 5).unwrap();
                            }
                            let step = host.advance(1. / 60.).unwrap();
                            if let Some(turns) = &step.turns {
                                poison_damage |= turns.turns.iter().any(|turn| {
                                    turn.source == 0
                                        && turn.poison.iter().any(|tick| tick.hp_change < 0)
                                });
                            }
                            reaction |=
                                poison_damage && step.reactions.iter().any(|(slot, _)| *slot == 0);
                            host.arena.scene.update(1. / 60.);
                            if reaction {
                                break;
                            }
                        }
                        assert!(
                            poison_damage && reaction,
                            "{source}/{spell}: poison turn/reaction missing"
                        );
                        assert!(
                            host.commands.battle().actor(0).unwrap().vitals.current.hp < before
                        );
                    }
                    host.arena.scene.unload();
                }
            }
        }

        let mut host = casting_host(assets, 5);
        let profile = EnemyAiProfile::from_role(data.combat_role(706).unwrap());
        let id = host
            .commands
            .queue_enemy_spell(5, &profile, 207, SpellTargets::Single(0), &data)
            .unwrap();
        host.queued[5] = Some(id);
        for _ in 0..1200 {
            let step = host.advance(1. / 60.).unwrap();
            if step.casts.iter().any(|(_, step)| step.animation_started) {
                let controller =
                    RoleController::get_role_controller(host.arena.actor(5).unwrap()).unwrap();
                assert!(controller.inner::<RoleController>().try_play_anim(
                    "z1", crate::openpal3::scene::RoleAnimationRepeatMode::Loop,
                ));
                assert!(host.advance(1. / 60.).is_err());
                assert!(host.blocked().is_some());
                assert_eq!(
                    host.commands.battle().actor(5).unwrap().vitals.current.mp,
                    10000
                );
                assert!(
                    !host
                        .commands
                        .battle()
                        .actor(0)
                        .unwrap()
                        .poison
                        .active
                        .contains(&true)
                );
                break;
            }
            host.arena.scene.update(1. / 60.);
        }
        assert!(host.blocked().is_some(), "casting pose never started");
        host.arena.scene.unload();
    }
}

impl PresentationHostStep {
    pub fn play_motion_audio(
        &self,
        state: &mut crate::openpal3::states::global_state::GlobalState,
    ) -> std::io::Result<()> {
        for cue in &self.cleanup_audio {
            cue.play(state)?;
        }
        for cue in &self.spell_audio {
            if let Err(error) = cue.play(state) {
                log::warn!("PAL3 spell sound {} skipped: {error}", cue.name);
            }
        }
        if let Some(travel) = self.protection_travel {
            travel.play_audio(state)?;
        }
        for (_, travel) in self.escape_travel.iter().chain(&self.revival_travel) {
            travel.play_audio(state)?;
        }
        for (_, cast) in &self.casts {
            if let Some(travel) = cast.travel {
                travel.play_audio(state)?;
            }
        }
        for (_, melee) in &self.melees {
            melee.play_motion_audio(state)?;
        }
        for (_, reaction) in &self.reactions {
            reaction.play_audio(state)?;
        }
        Ok(())
    }
}

struct TrialOrders<'a> {
    queued: &'a mut [Option<ActionId>; ACTOR_SLOTS],
    profiles: &'a [Option<EnemyAiProfile>; ACTOR_SLOTS],
    rest: [bool; ACTOR_SLOTS],
    magic: &'a MagicState,
    data: &'a crate::openpal3::loaders::stats::StatsData,
    links: &'a fileformats::pal3::effect_link::EffectLinks,
}

impl TrialOrders<'_> {
    fn dispatch(
        &mut self,
        commands: &mut BattleCommands,
        slot: usize,
    ) -> Result<bool, CommandError> {
        if self.queued[slot].is_some() || !commands.is_ready(slot) {
            return Ok(true);
        }
        if commands.stop_for_manual_prompt(slot) {
            use super::commands::party_commands::ManualStep;
            return Ok(
                match commands.manual_step(slot, self.rest, self.magic, self.data)? {
                    ManualStep::Prompt => false,
                    ManualStep::Continue(id) => {
                        self.queued[slot] = id;
                        true
                    }
                },
            );
        }
        if slot < 5 {
            if self.rest[slot] {
                self.queued[slot] = commands.queue_automatic_party_order(
                    slot,
                    self.rest,
                    self.magic,
                    self.data,
                    |id| BattlePresentationHost::valid_spell_timing(self.links, id),
                )?;
            }
        } else {
            // 0x513840 continues past lethal poison while enabled is set.
            let battle = commands.battle();
            if !(0..5).any(|i| {
                battle
                    .actor(i)
                    .is_some_and(|a| a.vitals.enabled && !a.vitals.removed)
            }) {
                return Ok(true);
            }
            let profile = self.profiles[slot]
                .as_ref()
                .ok_or(CommandError::Ai(super::ai::AiError::InvalidActor))?;
            self.queued[slot] = commands.queue_enemy_offensive_with_markers(
                slot,
                profile,
                self.rest,
                self.data,
                Some(AttackMarkers::NATIVE),
            )?;
        }
        Ok(true)
    }
}

#[derive(Clone, Copy)]
enum MeleeTail {
    Restore(ActionId),
    Release(ActionId),
    Retire(ActionId),
}

/// Actual arena/animation driver for supported ordinary presentations.
/// It neither owns the adventure scene stack nor publishes a battle outcome.
/// Casting without cosmetic VFX is available only through explicit trial admission.
pub struct BattlePresentationHost {
    arena: BattleArena,
    commands: BattleCommands,
    entry: EntryCamera,
    entry_finished: bool,
    actor_clock: actor_clock::ActorClock,
    escape: escape_host::EscapePresentation,
    theft: theft_host::TheftPresentation,
    revivals: [Option<revive_host::Revival>; ACTOR_SLOTS],
    departures: [Option<departure_host::Departure>; ACTOR_SLOTS],
    elapsed: f64,
    time: f32,
    queued: [Option<ActionId>; ACTOR_SLOTS],
    melees: [Option<MeleePresentation>; ACTOR_SLOTS],
    melee_tails: [Option<MeleeTail>; ACTOR_SLOTS],
    guards: [Option<GuardPresentation>; ACTOR_SLOTS],
    protection_pose: Option<super::actor_animation::ActorAnimation>,
    casts: [Option<CastingPresentation>; ACTOR_SLOTS],
    pearl_effects: super::pearl_movie::PearlEffects,
    cast_effects: super::cast_effects::CastEffects,
    trial_casting: Option<(
        std::rc::Rc<crate::openpal3::loaders::stats::StatsData>,
        std::rc::Rc<fileformats::pal3::effect_link::EffectLinks>,
    )>,
    trial_enemy_profiles: [Option<EnemyAiProfile>; ACTOR_SLOTS],
    orders_scanned: bool,
    trial_assets: Option<std::rc::Rc<crate::openpal3::asset_manager::AssetManager>>,
    // AssetManager shares successful loads. Remember an unavailable optional
    // effect here only until this battle ends, never retry on every strike.
    loose_catalog_failed: bool,
    summon_serial: u32,
    zhonglou_models: [Option<crosscom::ComRc<radiance::comdef::IEntity>>; 6],
    actor_tasks: [ActorTaskQueue<Phase>; ACTOR_SLOTS],
    reaction_playback: [Option<(u64, u64)>; ACTOR_SLOTS],
    idle_reactions: [Option<HitReaction>; ACTOR_SLOTS],
    guard_idle_playback: [Option<(u64, u64)>; ACTOR_SLOTS],
    ending: Option<BattleEndingHost>,
    selected_ending: Option<TerminalPhase>,
    victory_reward_available: bool,
    blocked: Option<String>,
    ui: BattleUi,
    turns_allowed: bool,
    round_limit_reached: bool,
    defeat_opacity_restored: bool,
    status_opacity: [Option<ActorOpacityRestore>; ACTOR_SLOTS],
    victory_opacity: Option<[Option<ActorOpacityRestore>; 5]>,
    pending_cleanup_audio: Vec<AudioCue>,
}

impl BattlePresentationHost {
    pub fn new(
        arena: BattleArena,
        mut commands: BattleCommands,
        mut entry: EntryCamera,
    ) -> Result<Self> {
        for slot in 0..ACTOR_SLOTS {
            match (commands.battle().actor(slot), arena.actor(slot)) {
                (None, None) => continue,
                (Some(actor), Some(entity)) => {
                    // 0x4ed250 copies saved party HP before 0x4f7880.
                    // An incapacitated member still has a model and a meter.
                    if actor.vitals.removed || (slot >= 5 && actor.vitals.current.hp <= 0) {
                        bail!("Unsupported initial actor state");
                    }
                    if actor.unsupported_turn_effects {
                        bail!("Unsupported rendered turn effects");
                    }
                    MeleePresentation::preflight_actor(commands.battle(), slot, &entity)?;
                    HitReaction::preflight(commands.battle(), slot, &entity)?;
                }
                _ => bail!("Battle scalar/arena actor mismatch at slot {slot}"),
            }
        }
        let time = commands.battle().timeline().time();
        entry.update_camera(&mut arena.scene.camera_mut(), time)?;
        commands.set_running(false);
        commands.set_active(false);
        Ok(Self {
            arena,
            commands,
            entry,
            entry_finished: false,
            actor_clock: Default::default(),
            melee_tails: Default::default(),
            revivals: std::array::from_fn(|_| None),
            escape: Default::default(),
            theft: Default::default(),
            departures: Default::default(),
            elapsed: f64::from(time),
            time,
            queued: [None; ACTOR_SLOTS],
            melees: std::array::from_fn(|_| None),
            guards: std::array::from_fn(|_| None),
            protection_pose: None,
            casts: std::array::from_fn(|_| None),
            pearl_effects: super::pearl_movie::PearlEffects::default(),
            cast_effects: super::cast_effects::CastEffects::new(time),
            trial_casting: None,
            trial_enemy_profiles: [None; ACTOR_SLOTS],
            orders_scanned: false,
            trial_assets: None,
            loose_catalog_failed: false,
            summon_serial: 0,
            zhonglou_models: Default::default(),
            actor_tasks: std::array::from_fn(|_| ActorTaskQueue::default()),
            reaction_playback: [None; ACTOR_SLOTS],
            idle_reactions: std::array::from_fn(|_| None),
            guard_idle_playback: [None; ACTOR_SLOTS],
            ending: None,
            selected_ending: None,
            victory_reward_available: true,
            blocked: None,
            ui: BattleUi::default(),
            turns_allowed: true,
            round_limit_reached: false,
            defeat_opacity_restored: false,
            status_opacity: std::array::from_fn(|_| None),
            victory_opacity: None,
            pending_cleanup_audio: Vec::new(),
        })
    }

    pub(super) fn install_staged_inventory(
        &mut self,
        settlement: &super::settlement::BattleSettlement,
        data: &crate::openpal3::loaders::stats::StatsData,
    ) {
        self.commands.install_staged_inventory(settlement, data);
    }

    pub fn arena(&self) -> &BattleArena {
        &self.arena
    }

    pub(crate) fn enable_trial_casting(
        &mut self,
        assets: &std::rc::Rc<crate::openpal3::asset_manager::AssetManager>,
    ) -> Result<()> {
        let data = assets.stats_data();
        let links = assets.combat_effect_links();
        self.ui.assets = Some(assets.clone());
        self.trial_assets = Some(assets.clone());
        if self.commands.battle().zhonglou_second_form.is_some() {
            let role = data
                .combat_role(739)
                .context("Missing Zhonglou second form")?;
            for (i, model) in self.zhonglou_models.iter_mut().enumerate() {
                let slot = i + 5;
                if self.commands.battle().actor(slot).and_then(|a| a.role_id) != Some(738) {
                    continue;
                }
                let name = format!("trial-zhonglou-739-{slot}");
                *model = Some(
                    crate::openpal3::scene::create_mv3_entity(
                        assets.clone(),
                        &role.model,
                        "z1",
                        name,
                        true,
                    )
                    .map_err(|err| anyhow::anyhow!("Cannot load Zhonglou second form: {err:?}"))?,
                );
            }
        }
        self.prepare_casts(data, links)?;
        self.loose_catalog_failed = false;
        // Enemy attack markers can request a particle and the hit sound on
        // the same frame. Move the first catalog load to arena preparation.
        if (5..ACTOR_SLOTS).any(|slot| {
            self.commands
                .battle()
                .actor(slot)
                .and_then(|actor| {
                    super::enemy_cues::enemy_melee_cue(actor, AttackMarkers::NATIVE.primary)
                })
                .is_some_and(|cue| cue.effect.is_some())
        }) {
            let _ = self.loose_effect_catalog();
        }
        Ok(())
    }

    fn prepare_casts(
        &mut self,
        data: std::rc::Rc<crate::openpal3::loaders::stats::StatsData>,
        links: std::rc::Rc<fileformats::pal3::effect_link::EffectLinks>,
    ) -> Result<()> {
        // AI admission uses a disposable post-0x4f7880 view. The real
        // state still contains the saved HP and +242 until the first scan.
        let mut actors = std::array::from_fn(|slot| self.commands.battle().actor(slot).cloned());
        for member in actors[..5].iter_mut().flatten() {
            if member.vitals.current.hp <= 0 {
                member.vitals.current.hp = 0;
                member.vitals.enabled = false;
            }
        }
        for source in 5..ACTOR_SLOTS {
            let Some(actor) = &actors[source] else {
                continue;
            };
            // Summons and replacements refresh the whole roster. A dead
            // neighbour keeps its original profile for a possible revival,
            // but is not a legal source for a fresh AI choice.
            if !actor.vitals.enabled || actor.vitals.removed || actor.vitals.current.hp <= 0 {
                continue;
            }
            let role = data
                .combat_role(actor.role_id.context("Missing enemy role")?)
                .context("Unknown enemy role")?;
            let mut profile = EnemyAiProfile::from_role(role);
            for i in 0..profile.spells.len() {
                let spell_id = profile.spells[i];
                if spell_id == 0 {
                    continue;
                }
                let candidate = EnemyAiProfile {
                    spells: [spell_id, 0, 0, 0],
                    ..profile
                };
                let Some(spell) = data.magic(spell_id) else {
                    profile.spells[i] = 0;
                    continue;
                };
                let targets = match spell.target_mode {
                    1 => super::magic::SpellTargets::Single(source),
                    2 => super::magic::SpellTargets::Group(std::array::from_fn(|slot| {
                        slot >= 5 && actors[slot].is_some()
                    })),
                    3 => super::magic::SpellTargets::Single(
                        (0..5)
                            .find(|&slot| actors[slot].is_some())
                            .context("Missing player")?,
                    ),
                    _ => super::magic::SpellTargets::Group(std::array::from_fn(|slot| {
                        slot < 5 && actors[slot].is_some()
                    })),
                };
                let supported = candidate.validate_trial_spells(&data).is_ok()
                    && self
                        .commands
                        .battle()
                        .validate_enemy_spell(
                            source, &candidate, spell_id, targets, &data, false, false,
                        )
                        .is_ok()
                    && links.get(spell_id).is_some()
                    && (spell_id != super::magic::POISON_SELECTOR
                        || super::magic::POISON_CHOICES
                            .iter()
                            .all(|&id| links.get(id).is_some()));
                if !supported {
                    profile.spells[i] = 0;
                    log::warn!(
                        "PAL3 enemy {} carries an unsupported spell {spell_id}",
                        role.id
                    );
                }
            }
            if role.id == 739 && profile.spells[3] != 7709 {
                bail!("Zhonglou requires spell 7709 and its authored effect timing");
            }
            self.trial_enemy_profiles[source] = Some(profile);
            super::ai::choose_offensive_action(
                &actors,
                source,
                &profile,
                &mut super::CombatRng::new(0),
                [true; ACTOR_SLOTS],
                &data,
            )
            .map_err(|error| anyhow::anyhow!("Unsupported trial AI {}: {error:?}", role.id))?;
            for spell_id in profile.spells.into_iter().filter(|&id| id != 0) {
                let spell = data.magic(spell_id).context("Unknown trial spell")?;
                let targets = match spell.target_mode {
                    1 => super::magic::SpellTargets::Single(source),
                    2 => super::magic::SpellTargets::Group(std::array::from_fn(|slot| {
                        slot >= 5 && actors[slot].is_some()
                    })),
                    3 => super::magic::SpellTargets::Single(
                        (0..5)
                            .find(|&slot| actors[slot].is_some())
                            .context("Missing trial spell target")?,
                    ),
                    4 => super::magic::SpellTargets::Group(std::array::from_fn(|slot| {
                        slot < 5 && actors[slot].is_some()
                    })),
                    _ => bail!("Unsupported trial spell target mode"),
                };
                self.commands
                    .battle()
                    .validate_enemy_spell(source, &profile, spell_id, targets, &data, false, false)
                    .map_err(|error| {
                        anyhow::anyhow!("Unsupported trial spell {spell_id}: {error:?}")
                    })?;
                let link = links
                    .get(spell_id)
                    .context("Missing authored trial spell timing")?;
                if !(SpellTiming {
                    first_visual: link.stages[0].start_time,
                    second_visual: link.stages[1].start_time,
                    effect: link.effect_time,
                })
                .valid()
                {
                    bail!("Invalid authored trial spell timing");
                }
                let controller = RoleController::get_role_controller(
                    self.arena.actor(source).context("Missing caster entity")?,
                )
                .context("Missing caster controller")?;
                let animation = enemy_cast_animation(&data, profile.role_id, spell_id)
                    .map_err(|error| anyhow::anyhow!("Unsupported trial cast pose: {error:?}"))?;
                if CastingAnimation::prepare_optional(controller, animation)
                    .map_err(|error| anyhow::anyhow!("Cannot preload trial casting: {error:?}"))?
                    .is_none()
                {
                    log::info!(
                        "PAL3 enemy {} uses spell {spell_id} without a cast pose",
                        role.id
                    );
                }
            }
        }
        self.trial_casting = Some((data, links));
        Ok(())
    }

    pub fn commands(&self) -> &BattleCommands {
        &self.commands
    }

    #[cfg(test)]
    pub(super) fn queue_escape_for_test(&mut self) -> bool {
        self.ui.choose_escape()
    }

    #[cfg(test)]
    pub(super) fn commands_mut_for_test(&mut self) -> &mut BattleCommands {
        &mut self.commands
    }

    #[cfg(test)]
    pub(super) fn queue_enemy_spell_for_test(
        &mut self,
        source: usize,
        spell: u32,
        targets: super::magic::SpellTargets,
    ) {
        let (data, _) = self.trial_casting.as_ref().unwrap();
        let role = self
            .commands
            .battle()
            .actor(source)
            .unwrap()
            .role_id
            .unwrap();
        let profile = EnemyAiProfile::from_role(data.combat_role(role).unwrap());
        self.queued[source] = Some(
            self.commands
                .queue_enemy_spell(
                    source,
                    &profile,
                    spell,
                    targets,
                    data,
                )
                .unwrap(),
        );
    }

    pub(super) fn restore_session(
        &mut self,
        session: super::commands::party_commands::PartySession,
    ) {
        self.commands.restore_session(session);
    }

    pub(super) fn poll_shortcuts(&mut self, ui: &imgui::Ui, cancel_pressed: bool, pad: [bool; 3]) {
        if cancel_pressed {
            self.ui.back(&self.commands);
        }
        let keys = [imgui::Key::F5, imgui::Key::R, imgui::Key::F];
        let levels = std::array::from_fn(|i| pad[i] || ui.is_key_down(keys[i]));
        self.ui.poll_shortcuts(
            &mut self.commands,
            levels,
            cancel_pressed || !self.entry_finished || self.ending.is_some() || ui.io().want_text_input,
        );
        if !self.ui.in_formation() {
            self.arena.hide_lineup();
        }
    }

    pub fn command_ui(&self) -> &BattleUi {
        &self.ui
    }

    pub fn select_source(&mut self, source: usize) -> bool {
        if source >= 5
            || !self.entry_finished
            || self.blocked.is_some()
            || self.ending.is_some()
            || !self.turns_allowed
            || self.round_limit_reached
            || !self.arena.scene.is_active()
            || !self.actor_idle()[source]
        {
            return false;
        }
        self.ui.select_source(&self.commands, source)
    }

    pub fn select_attack_target(&mut self, target: usize) -> bool {
        self.ui.begin_attack(&self.commands) && self.ui.choose_target(&self.commands, target)
    }

    pub fn select_defend(&mut self) -> bool {
        self.ui
            .selected_source()
            .is_some_and(|source| self.guard_supported(source))
            && self.ui.choose_defend()
    }

    fn guard_supported(&self, source: usize) -> bool {
        self.arena.actor(source).is_some_and(|entity| {
            GuardPresentation::preflight(self.commands.battle(), source, &entity).is_ok()
        })
    }

    pub fn cancel_guard(&mut self, source: usize) -> Result<()> {
        self.guards
            .get_mut(source)
            .and_then(Option::as_mut)
            .context("Missing owned guard group")?
            .cancel();
        Ok(())
    }

    pub fn cancel_selection(&mut self) {
        self.arena.hide_lineup();
        self.ui.cancel();
    }

    pub(super) fn trial_item_source(&self) -> Option<usize> {
        let source = self.ui.recovery_source()?;
        self.actor_idle()[source].then_some(source)
    }

    pub(super) fn trial_party_action_source(&self) -> Option<(usize, bool)> {
        let (source, skill) = self.ui.party_action_source()?;
        self.actor_idle()[source].then_some((source, skill))
    }

    pub(super) fn has_party_spell_timing(&self, spell: u32) -> bool {
        self.trial_casting
            .as_ref()
            .is_some_and(|(_, links)| Self::valid_spell_timing(links, spell))
    }

    fn valid_spell_timing(links: &fileformats::pal3::effect_link::EffectLinks, spell: u32) -> bool {
        links.get(spell)
            .is_some_and(|link| SpellTiming {
                first_visual: link.stages[0].start_time,
                second_visual: link.stages[1].start_time,
                effect: link.effect_time,
            }.valid())
    }

    pub(super) fn use_trial_party_spell(
        &mut self,
        spell: &fileformats::pal3::gdb::MagicDefinition,
        rank: u8,
        targets: super::magic::SpellTargets,
    ) -> Result<(), CommandError> {
        let (source, skill) = self.trial_party_action_source().ok_or(CommandError::NotReady)?;
        if skill != (spell.kind == 0) || !self.has_party_spell_timing(spell.id) {
            return Err(CommandError::UnknownEffectLink);
        }
        let id = self.commands.queue_party_spell(source, spell, rank, targets)?;
        self.queued[source] = Some(id);
        self.cancel_selection();
        Ok(())
    }

    pub(super) fn use_trial_item(
        &mut self,
        item: &fileformats::pal3::gdb::ItemDefinition,
        target: Option<usize>,
    ) -> Result<(), CommandError> {
        let source = self.trial_item_source().ok_or(CommandError::NotReady)?;
        if !self.has_party_spell_timing(item.id) {
            return Err(CommandError::UnknownEffectLink);
        }
        let id = self.commands.queue_party_item(source, item, target)?;
        self.queued[source] = Some(id);
        self.cancel_selection();
        Ok(())
    }

    pub fn draw_ui(&mut self, ui: &imgui::Ui, names: &[String; ACTOR_SLOTS]) {
        self.draw_controls(ui, names, false, false, false, &Default::default());
    }

    pub(crate) fn draw_trial_ui(
        &mut self,
        ui: &imgui::Ui,
        names: &[String; ACTOR_SLOTS],
        escape_supported: bool,
        pad: &super::trial::TrialInput,
    ) {
        if !self.trial_assets.as_ref().is_some_and(|a| a.ui_art().is_some())
            && self.trial_item_source().is_none()
            && self.trial_party_action_source().is_none()
            && let Some((data, _)) = &self.trial_casting
            && (self.casts.iter().any(Option::is_some)
                || (0..ACTOR_SLOTS).any(|slot| {
                    self.commands.battle().actor(slot).is_some_and(|actor| {
                        actor.vitals.enabled && !actor.vitals.removed
                            && (actor.poison.active.contains(&true) || actor.spell_statuses().next().is_some())
                    })
                }))
        {
            let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
                .map(|font| ui.push_font(font));
            ui.window("战斗状态##pal3-spell-status")
                .position([12., 12.], imgui::Condition::Always)
                .movable(false)
                .always_auto_resize(true)
                .build(|| {
                    for (slot, cast) in self.casts.iter().enumerate() {
                        if let Some(action) = cast.as_ref().and_then(|cast| cast.action_name(data))
                        {
                            ui.text(format!("{}: {action}", names[slot]));
                        }
                    }
                    for (slot, name) in names.iter().enumerate() {
                        if let Some(actor) = self.commands.battle().actor(slot)
                            && actor.vitals.enabled
                            && !actor.vitals.removed
                        {
                            for (status, turns) in actor.spell_statuses() {
                                use super::magic::SpellStatus;
                                if matches!(status, SpellStatus::Silenced | SpellStatus::ItemSealed
                                    | SpellStatus::Confused | SpellStatus::Berserk) {
                                    ui.text(format!("{name}  {}", status.label()));
                                } else {
                                    ui.text(format!("{name}  {}  {turns}", status.label()));
                                }
                            }
                            for (index, poison) in ["风毒", "雷毒", "水毒", "火毒", "土毒"]
                                .into_iter()
                                .enumerate()
                            {
                                if actor.poison.active[index] {
                                    ui.text(format!("{name}  {poison}"));
                                }
                            }
                        }
                    }
                });
        }
        self.draw_controls(ui, names, true, escape_supported, false, pad);
    }

    fn draw_controls(
        &mut self,
        ui: &imgui::Ui,
        names: &[String; ACTOR_SLOTS],
        recovery: bool,
        escape_supported: bool,
        resolving_action: bool,
        pad: &super::trial::TrialInput,
    ) {
        if !self.entry_finished
            || self.blocked.is_some()
            || self.ending.is_some()
            || !self.turns_allowed
            || self.round_limit_reached
            || !self.arena.scene.is_active()
        {
            self.cancel_selection();
            return;
        }
        let guard_supported = self
            .ui
            .selected_source()
            .is_some_and(|source| self.guard_supported(source));
        let formation_supported = !self.party_action_in_progress();
        let movement = self.ui.draw_with_actor_idle(
            ui,
            &self.commands,
            names,
            self.actor_idle(),
            &self.arena.rest_positions,
            guard_supported,
            recovery,
            escape_supported,
            resolving_action,
            formation_supported,
            pad,
        );
        if self.ui.in_formation() {
            if let Some(assets) = &self.trial_assets {
                self.arena.show_lineup(assets);
            }
        } else {
            self.arena.hide_lineup();
        }
        if recovery && !self.ui.in_formation() {
            let acting = (0..ACTOR_SLOTS).find(|&slot| {
                self.melees[slot].is_some() || self.casts[slot].is_some() || self.guards[slot].is_some()
            });
            self.ui.target_markers(ui, &self.commands, &self.arena, acting, pad);
        }
        if let Some((source, slot, to)) = movement
            && self.commands.move_party_member(source, slot, to)
        {
            self.arena
                .sync_party_formation(self.commands.battle().party_formation());
        }
    }

    pub fn set_turns_allowed(&mut self, allowed: bool) {
        self.turns_allowed = allowed;
    }

    pub fn set_max_rounds(&mut self, max_rounds: i32) {
        self.commands.set_max_rounds(max_rounds);
        self.round_limit_reached = false;
    }

    // 0x4df3d0 and 0x4f2390 both scan the party's active groups.
    // Enemy jobs and queued but unstarted commands do not lock the menu.
    fn party_action_in_progress(&self) -> bool {
        (0..5).any(|i| {
            self.commands.battle().actor(i).is_some()
                && (self.melees[i].is_some()
                    || self.casts[i].is_some()
                    || self.guards[i].is_some()
                    || self.revivals[i].is_some()
                    || !self.actor_tasks[i].is_idle()
                    || self.idle_reactions[i].is_some())
        })
    }

    fn actor_idle(&self) -> [bool; ACTOR_SLOTS] {
        std::array::from_fn(|slot| {
            if self.revivals[slot].is_some()
                || self.departures[slot]
                    .as_ref()
                    .is_some_and(departure_host::Departure::walking)
                || self.escape.moving(slot)
                || self.escape.owns(slot)
                || (slot == 0 && self.commands.battle().protection_owns_actor())
            {
                return false;
            }
            if let Some(cast) = &self.casts[slot] {
                return cast.actor_idle();
            }
            if let Some(guard) = &self.guards[slot] {
                return guard.actor_idle();
            }
            self.melees[slot].as_ref().map_or_else(
                || self.actor_tasks[slot].is_idle(),
                MeleePresentation::actor_idle,
            )
        })
    }

    pub fn entry_finished(&self) -> bool {
        self.entry_finished
    }

    pub fn blocked(&self) -> Option<&str> {
        self.blocked.as_deref()
    }

    pub fn ending(&self) -> Option<&BattleEndingHost> {
        self.ending.as_ref()
    }

    pub fn ending_terminal_signals(&self) -> Option<TerminalSignals> {
        if self.blocked.is_some() || !self.arena.scene.is_active() {
            return None;
        }
        self.ending.as_ref().map(|ending| {
            let mut signals = ending.terminal_signals(self.commands.rounds());
            signals.active_presentations += self.theft_group_count() as i32;
            // Group state 4 still has a command callback to dispatch
            // before 0x4f7f69 may publish the defeat result.
            signals.active_presentations += i32::from(self.escape.pending());
            signals.active_presentations += self.revival_count() as i32;
            signals.active_presentations += self.commands.battle().feedback.occupied() as i32;
            signals.active_presentations += self.melee_tails.iter().flatten().count() as i32;
            signals.active_presentations += self.departures.iter().flatten().count() as i32;
            signals.active_presentations +=
                self.melees.iter().filter(|melee| melee.is_some()).count() as i32
                    + self.guards.iter().filter(|guard| guard.is_some()).count() as i32
                    + self.casts.iter().filter(|cast| cast.is_some()).count() as i32
                    + (0..ACTOR_SLOTS)
                        .filter(|&slot| {
                            !self.actor_tasks[slot].is_idle() || self.idle_reactions[slot].is_some()
                        })
                        .count() as i32;
            signals.active_presentations += self
                .victory_opacity
                .iter()
                .flatten()
                .flatten()
                .filter(|restore| restore.active())
                .count() as i32;
            signals
        })
    }

    pub(super) fn prepare_trial_art(&self, assets: &crate::openpal3::asset_manager::AssetManager) {
        self.ui.prepare_battle_art(assets, &self.commands);
    }

    /// The native terminal selector supplies the phase, not a caller-chosen
    /// victory. Verified post-attack party returns and enemy reactions
    /// may overlap victory; other physical/casting ownership must drain first.
    /// Released guard idles transfer after mode-driven command expiry;
    /// in-flight group19 ownership remains gated.
    pub fn begin_ending(
        &mut self,
        assets: &crate::openpal3::asset_manager::AssetManager,
        terminal: &BattleTerminal,
        report: Option<&SettlementReport>,
        music: EndingMusicState,
    ) -> Result<()> {
        let pending_returns = self.pending_returns();
        let unsupported_pending =
            self.selected_ending != Some(terminal.phase())
                && self.has_pending_presentations()
                && (terminal.phase() != TerminalPhase::Victory
                    || self.commands.battle().protection_active()
                    || self.revival_count() != 0
                    || self.queued.iter().any(Option::is_some)
                    || self.guards.iter().any(Option::is_some)
                    || self.casts.iter().any(Option::is_some)
                    || self.melees.iter().enumerate().any(|(slot, melee)| {
                        melee.is_some() && (slot >= 5 || !pending_returns[slot])
                    })
                    || (0..5).any(|slot| {
                        !self.actor_tasks[slot].is_idle() || self.idle_reactions[slot].is_some()
                    }));
        if !self.entry_finished
            || self.blocked.is_some()
            || (self.selected_ending.is_none() && self.commands.has_pending_defend_presentations())
            || unsupported_pending
            || self.ending.is_some()
            || !self.arena.scene.is_active()
            || terminal.outcome().is_some()
        {
            bail!("Physical arena is not ready for ending ownership");
        }
        for slot in 0..ACTOR_SLOTS {
            self.validate_guard_idle(slot)?;
        }
        let ending = match (terminal.phase(), report) {
            (TerminalPhase::Victory, Some(report)) => BattleEndingHost::new_victory_with_handoffs(
                assets,
                &self.arena,
                self.commands.battle(),
                report,
                self.time,
                music,
                pending_returns,
                std::array::from_fn(|slot| {
                    self.guard_idle_playback[slot].is_some()
                        && self
                            .commands
                            .battle()
                            .actor(slot)
                            .is_some_and(|a| a.vitals.defending)
                }),
            )?,
            (TerminalPhase::Defeat, None) => {
                BattleEndingHost::new_defeat(assets, &self.arena, self.time, music)?
            }
            _ => bail!("Unsupported or unstaged terminal ending"),
        };
        if terminal.phase() == TerminalPhase::Victory {
            self.prepare_victory_cleanup()?;
        } else {
            self.restore_defeat_opacity()?;
        }
        self.ending = Some(ending);
        if terminal.phase() == TerminalPhase::Victory {
            self.guard_idle_playback = [None; ACTOR_SLOTS];
        }
        self.cancel_selection();
        // 0x4db940 changes mode without setting the 0x4db910 pause
        // byte. Keep a pre-existing round-limit pause, if present.
        self.commands.set_active(false);
        Ok(())
    }

    /// Separate UI update phase; neither call advances the ending-group clock.
    pub fn advance_ending_rows_to(&mut self, now: f32) -> Result<Option<ExpRowsStep>> {
        let valid = self.blocked.is_none() && self.arena.scene.is_active();
        let result = self
            .ending
            .as_mut()
            .context("No ending UI owner")?
            .advance_rows_to(now, valid);
        self.guard_result(result)
    }

    pub fn advance_ending_gauges(&mut self, delta: f32) -> Result<()> {
        let valid = self.blocked.is_none() && self.arena.scene.is_active();
        let result = self
            .ending
            .as_mut()
            .context("No ending UI owner")?
            .advance_gauges(delta, valid);
        self.guard_result(result)
    }

    pub fn has_pending_presentations(&self) -> bool {
        self.departures.iter().any(Option::is_some)
            || self.revival_count() != 0
            || self.escape.pending()
            || (0..5).any(|slot| self.commands.escape_busy(slot))
            || self.commands.battle().protection_active()
            || self.queued.iter().any(Option::is_some)
            || self.melees.iter().any(Option::is_some)
            // A finished model can still have a group-11 release or
            // retirement pending. Its meter stays held until that callback.
            || self.melee_tails.iter().any(Option::is_some)
            || self.guards.iter().any(Option::is_some)
            || self.casts.iter().any(Option::is_some)
            || self.actor_tasks.iter().any(|tasks| !tasks.is_idle())
            || self.idle_reactions.iter().any(Option::is_some)
    }

    /// 0x4f7910 asks 0x4fca00 about group 12 only. 0x513fd0 creates
    /// group 11 unless it converts a party attack into a combination.
    fn trial_terminal_blocked(&self) -> bool {
        !self.entry_finished || self.commands.combination_active()
    }

    #[cfg(test)]
    fn scan_ending_for_test(&mut self, delta: f64) -> Result<PresentationHostStep> {
        let mut step = PresentationHostStep::default();
        self.advance_presentations(delta, &mut step)?;
        Ok(step)
    }

    fn pending_returns(&self) -> [bool; 5] {
        std::array::from_fn(|slot| {
            if self.selected_ending.is_some() {
                // Survivor group 24 waits for the current owner or reaction
                // independently of the victory panel, music and fade.
                return self.melees[slot].is_some()
                    || self.casts[slot].is_some()
                    || self.revivals[slot].is_some()
                    || matches!(self.melee_tails[slot], Some(MeleeTail::Restore(_)))
                    || self.guards[slot].is_some()
                    || !self.actor_tasks[slot].is_idle()
                    || self.idle_reactions[slot].is_some()
                    || self.escape.moving(slot)
                    || self.escape.owns(slot)
                    || (slot == 0 && self.commands.battle().protection_owns_actor());
            }
            self.melees[slot]
                .as_ref()
                .and_then(|melee| melee.victory_return_slot(&self.commands))
                == Some(slot)
        })
    }

    /// Admission is capability-gated, not an AI fallback or guessed idle signal.
    pub fn queue_attack(&mut self, source: usize, target: usize) -> Result<ActionId> {
        self.queue_attack_command(source, target)
            .map_err(|error| anyhow::anyhow!("Cannot queue physical presentation: {error:?}"))
    }

    fn queue_attack_command(
        &mut self,
        source: usize,
        target: usize,
    ) -> Result<ActionId, CommandError> {
        if !self.entry_finished
            || self.blocked.is_some()
            || !self.turns_allowed
            || self.round_limit_reached
            || !self.arena.scene.is_active()
            || source >= ACTOR_SLOTS
            || self.queued[source].is_some()
            || self.melees[source].is_some()
            || self.guards[source].is_some()
            || self.casts[source].is_some()
            || self.ending.is_some()
        {
            return Err(CommandError::NotReady);
        }
        let id = self
            .commands
            .queue_attack_with_markers(source, target, AttackMarkers::NATIVE)?;
        self.queued[source] = Some(id);
        Ok(id)
    }

    fn queue_sword_command(&mut self, source: usize) -> Result<ActionId, CommandError> {
        if source != 0
            || !self.entry_finished
            || self.blocked.is_some()
            || !self.turns_allowed
            || self.round_limit_reached
            || self.ending.is_some()
            || !self.actor_idle()[0]
            || self.queued[0].is_some()
        {
            return Err(CommandError::NotReady);
        }
        let (data, links) = self.trial_casting.as_ref().ok_or(CommandError::NotActive)?;
        let charge = self
            .commands
            .battle()
            .actor(0)
            .and_then(|a| a.magic_sword_charge)
            .ok_or(CommandError::UnsupportedMagicSword)?;
        let spell = data
            .magic(charge.spell_id)
            .ok_or(CommandError::UnknownEffectLink)?;
        if !Self::valid_spell_timing(links, spell.id) {
            return Err(CommandError::UnknownEffectLink);
        }
        let id = self.commands.queue_party_sword(source, spell)?;
        self.queued[source] = Some(id);
        Ok(id)
    }

    fn queue_defend_command(&mut self, source: usize) -> Result<ActionId, CommandError> {
        if source >= 5
            || !self.entry_finished
            || self.blocked.is_some()
            || self.ending.is_some()
            || !self.turns_allowed
            || self.round_limit_reached
            || !self.arena.scene.is_active()
            || self.queued[source].is_some()
            || self.melees[source].is_some()
            || self.guards[source].is_some()
            || self.casts[source].is_some()
        {
            return Err(CommandError::NotReady);
        }
        if !self.guard_supported(source) {
            return Err(CommandError::UnsupportedPresentation);
        }
        let id = self.commands.queue_defend(source)?;
        self.queued[source] = Some(id);
        Ok(id)
    }

    /// Caller-driven native noncasting decision; no autonomous retry or fallback.
    pub fn queue_enemy_physical(
        &mut self,
        source: usize,
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<Option<ActionId>> {
        if source < 5
            || source >= ACTOR_SLOTS
            || !self.entry_finished
            || self.blocked.is_some()
            || self.ending.is_some()
            || !self.turns_allowed
            || self.round_limit_reached
            || self.ui.is_open()
            || !self.arena.scene.is_active()
            || self.queued[source].is_some()
            || self.melees[source].is_some()
            || self.guards[source].is_some()
            || !self.actor_idle()[source]
        {
            bail!("Physical AI actor is not ready");
        }
        let role_id = self
            .commands
            .battle()
            .actor(source)
            .and_then(|actor| actor.role_id)
            .context("Missing physical AI role")?;
        let profile = EnemyAiProfile::from_role(
            data.combat_role(role_id)
                .context("Missing physical AI profile")?,
        );
        let mut at_rest = [false; ACTOR_SLOTS];
        for (slot, rest) in at_rest.iter_mut().enumerate() {
            if self.commands.battle().actor(slot).is_some() {
                *rest = self.arena.actor_at_rest(slot)?;
            }
        }
        let id = self
            .commands
            .queue_enemy_physical_with_markers(
                source,
                &profile,
                at_rest,
                Some(AttackMarkers::NATIVE),
            )
            .map_err(|error| anyhow::anyhow!("Cannot queue physical AI: {error:?}"))?;
        self.queued[source] = id;
        Ok(id)
    }

    pub(crate) fn queue_ready_trial_orders(
        &mut self,
        magic: &MagicState,
    ) -> Result<()> {
        if !self.entry_finished
            || self.orders_scanned
            || !self.turns_allowed
            || self.round_limit_reached
            || self.ui.is_open()
        {
            return Ok(());
        }
        // Entry can finish with full meters before the first turn update.
        let idle = self.actor_idle();
        let (commands, mut orders) = self.trial_orders(magic)?;
        for (slot, idle) in idle.into_iter().enumerate() {
            if idle && !orders.dispatch(commands, slot)
                .map_err(|e| anyhow::anyhow!("Cannot queue opening action for slot {slot}: {e:?}"))?
            {
                break;
            }
        }
        Ok(())
    }

    fn trial_orders<'a>(&'a mut self, magic: &'a MagicState) -> Result<(&'a mut BattleCommands, TrialOrders<'a>)> {
        let (data, links) = self.trial_casting.as_ref().context("Trial offensive AI has not been admitted")?;
        let rest = self.at_rest()?;
        self.orders_scanned = true;
        Ok((&mut self.commands, TrialOrders {
            queued: &mut self.queued, profiles: &self.trial_enemy_profiles, rest, magic, data, links,
        }))
    }

    fn at_rest(&self) -> Result<[bool; ACTOR_SLOTS]> {
        let mut at_rest = [false; ACTOR_SLOTS];
        for (slot, rest) in at_rest.iter_mut().enumerate() {
            if self.commands.battle().actor(slot).is_some() {
                *rest = self.arena.actor_at_rest(slot)?;
            }
        }
        Ok(at_rest)
    }

    /// Called once before the owner ticks the arena scene with the same clock.
    /// Never tick the scene here: doing so would advance rendered markers twice.
    pub fn advance(&mut self, delta_sec: f64) -> Result<PresentationHostStep> {
        self.advance_with_ending_input(delta_sec, EndingUiInput::default(), true)
    }

    pub fn advance_with_ending_input(
        &mut self,
        delta_sec: f64,
        input: EndingUiInput,
        manage_music: bool,
    ) -> Result<PresentationHostStep> {
        self.advance_with_terminal(delta_sec, input, manage_music, None)
    }

    /// The native effect manager scans before the actor and command groups.
    /// The owner holds this frame while any blocking movie callbacks run.
    pub(super) fn prepare_pearl_movies(
        &mut self,
        delta: f32,
    ) -> Result<std::collections::VecDeque<u16>> {
        let now = (self.elapsed + self.cast_effects.scaled_delta(f64::from(delta))) as f32;
        self.pearl_effects.advance_to(now)
    }

    pub(super) fn advance_trial(
        &mut self,
        delta_sec: f64,
        terminal: &mut BattleTerminal,
        magic: &MagicState,
    ) -> Result<PresentationHostStep> {
        self.advance_trial_input(delta_sec, terminal, magic, false)
    }

    pub(super) fn advance_trial_input(
        &mut self,
        delta_sec: f64,
        terminal: &mut BattleTerminal,
        magic: &MagicState,
        pressed: bool,
    ) -> Result<PresentationHostStep> {
        self.advance_with_terminal(
            delta_sec,
            EndingUiInput {
                pressed,
                ..Default::default()
            },
            true,
            Some((terminal, magic)),
        )
    }

    fn scan_ending(
        &mut self,
        mut report: PresentationHostStep,
        delta_sec: f64,
        input: EndingUiInput,
        manage_music: bool,
    ) -> Result<PresentationHostStep> {
        report.entry_finished = true;
        self.advance_presentations(delta_sec, &mut report)?;
        if self.blocked.is_some() {
            return Ok(report);
        }
        self.scan_theft_groups(input)?;
        let pending_returns = self.pending_returns();
        report.ending = Some(
            self.ending
                .as_mut()
                .unwrap()
                .advance_to_with_pending_returns(
                    self.time,
                    self.commands.battle(),
                    input,
                    manage_music,
                    pending_returns,
                )?,
        );
        Ok(report)
    }

    pub(super) fn advance_trial_ending(
        &mut self,
        first_scan: bool,
        delta: f32,
        input: EndingUiInput,
        manage_music: bool,
    ) -> Result<PresentationHostStep> {
        self.advance_trial_ending_precise(first_scan, f64::from(delta), input, manage_music)
    }

    pub(super) fn advance_trial_ending_precise(
        &mut self,
        first_scan: bool,
        delta: f64,
        input: EndingUiInput,
        manage_music: bool,
    ) -> Result<PresentationHostStep> {
        // 0x4f7910 can allocate group 23/25 in this frame's context update.
        // Continue the original scan without a second meter or FX update.
        let step = if first_scan {
            let scaled = self.cast_effects.scaled_delta(delta);
            let result =
                self.scan_ending(PresentationHostStep::default(), scaled, input, manage_music);
            self.guard_result(result)?
        } else {
            self.advance_with_ending_input(delta, input, manage_music)?
        };
        if self
            .ending
            .as_ref()
            .and_then(BattleEndingHost::victory_presentation)
            .is_some()
        {
            self.advance_ending_rows_to(self.time)?;
            self.advance_ending_gauges(delta as f32)?;
        }
        Ok(step)
    }

    fn advance_with_terminal(
        &mut self,
        delta_sec: f64,
        input: EndingUiInput,
        manage_music: bool,
        terminal: Option<(&mut BattleTerminal, &MagicState)>,
    ) -> Result<PresentationHostStep> {
        if !delta_sec.is_finite() || delta_sec < 0. {
            bail!("Invalid physical presentation delta");
        }
        // 0x513060 accumulates +48 as f64 and publishes +50 as f32.
        let scaled = self.cast_effects.scaled_delta(delta_sec);
        let elapsed = self.elapsed + scaled;
        let now = elapsed as f32;
        if !now.is_finite() {
            bail!("Invalid physical presentation clock");
        }
        self.elapsed = elapsed;
        let result = self.advance_frame(now, scaled, delta_sec, input, manage_music, terminal);
        let mut report = self.guard_result(result)?;
        report.cleanup_audio = std::mem::take(&mut self.pending_cleanup_audio);
        Ok(report)
    }

    fn guard_result<T>(&mut self, result: Result<T>) -> Result<T> {
        if let Err(error) = &result {
            self.blocked = Some(error.to_string());
            self.commands.set_active(false);
            self.commands.set_running(false);
        }
        result
    }

    fn advance_frame(
        &mut self,
        now: f32,
        delta_sec: f64,
        raw_delta: f64,
        input: EndingUiInput,
        manage_music: bool,
        terminal: Option<(&mut BattleTerminal, &MagicState)>,
    ) -> Result<PresentationHostStep> {
        if let Some(reason) = &self.blocked {
            bail!("Physical presentation host blocked: {reason}");
        }
        if !self.arena.scene.is_active() {
            bail!("Physical presentation arena is inactive");
        }
        for slot in 0..ACTOR_SLOTS {
            self.validate_guard_idle(slot)?;
        }
        self.time = now;
        self.commands
            .begin_feedback(now, std::array::from_fn(|i| self.arena.actor(i).is_some()));
        self.orders_scanned = false;
        let mut report = PresentationHostStep::default();
        self.cast_effects.previous_over = self.actor_clock.over;
        report.spell_audio = self
            .cast_effects
            .advance_to(now, raw_delta)
            .map_err(|e| anyhow::anyhow!("Cannot advance cast effect managers: {e:?}"))?;
        self.apply_actor_tracks()?;
        if !self.entry_finished {
            self.cancel_selection();
            self.entry_finished = self
                .entry
                .update_camera(&mut self.arena.scene.camera_mut(), now)?;
            self.commands
                .advance_to(now)
                .map_err(|error| anyhow::anyhow!("Cannot advance entry clock: {error:?}"))?;
            self.scan_entry_models(&mut report)?;
            if self.entry_finished {
                self.commands.set_running(true);
                self.commands.set_active(true);
            }
            report.entry_finished = self.entry_finished;
            return Ok(report);
        }
        // 0x513840 is inactive outside phase 2, but existing 0x514870
        // and 0x514ae0 orders still run in 0x5137f0, including after victory.
        if self.ending.is_none() {
            if let Some(command) = self.ui.take_pending() {
                report.ui_command = match command {
                    BattleUiCommand::Formation { source, before } => {
                        self.commands.confirm_formation(source, before).transpose()
                    }
                    BattleUiCommand::Tactics { source, menu } => {
                        self.commands.confirm_tactics(source, menu).transpose()
                    }
                    command => Some(match command {
                        BattleUiCommand::Attack { source, target } => {
                            self.queue_attack_command(source, target)
                        }
                        BattleUiCommand::Defend { source } => self.queue_defend_command(source),
                        BattleUiCommand::Sword { source } => self.queue_sword_command(source),
                        BattleUiCommand::Protect { source, target } => {
                            self.commands.queue_protect(source, target)
                        }
                        BattleUiCommand::Escape { source }
                            if self.turns_allowed
                                && self.actor_idle().get(source) == Some(&true) =>
                        {
                            self.commands.queue_escape(source)
                        }
                        BattleUiCommand::Escape { .. } => Err(CommandError::NotReady),
                        BattleUiCommand::Formation { .. } | BattleUiCommand::Tactics { .. } => {
                            unreachable!()
                        }
                    }),
                };
            }
            self.commands
                .set_paused(self.escape.leaving || self.ui.is_open() || self.round_limit_reached);
            // 0x513840 is command zero. It consumes completed turns before
            // 0x5137f0 visits the new orders and 0x4db5c0 advances the meters.
            if let Some((_, magic)) = terminal.as_ref() {
                self.accept_rendered_turns(&mut report, Some(magic))?;
            }
        }
        // 0x5137f0 keeps polling 515200/5155d0 after a terminal group
        // was installed. A successful 51571c can replace stage 7 before
        // the defeat publishes. Never commit a second victory plan.
        self.scan_escape_orders(&mut report)?;
        if report.escaped && self.selected_ending != Some(TerminalPhase::Victory) {
            report.entry_finished = true;
            return Ok(report);
        }
        report.escaped = false;
        // 0x513fd0 sees state 4 on the command scan before 0x4db5c0.
        for (slot, tail) in self.melee_tails.iter_mut().enumerate() {
            if let Some(MeleeTail::Retire(id)) = *tail {
                self.commands.feedback_group(slot, false);
                self.commands
                    .complete(id)
                    .map_err(|e| anyhow::anyhow!("Cannot retire physical order: {e:?}"))?;
                *tail = None;
            }
        }
        // Cast commands see an inactive group before this frame's
        // 0x4db5c0 tick, even though the host publishes retirement later.
        for (slot, cast) in self.casts.iter().enumerate() {
            if cast.as_ref().is_some_and(|c| !c.group_state().0) {
                self.commands.feedback_group(slot, false);
                self.commands.release_cast_meter(slot);
            }
        }
        let mut events = self.commands.expire_defends_for_mode(self.turns_allowed);
        let tick = if terminal.is_some() {
            self.commands.advance_trial_clock(now, true)
        } else {
            self.commands.advance_to(now)
        };
        events.extend(
            tick.map_err(|error| anyhow::anyhow!("Cannot advance battle clock: {error:?}"))?,
        );
        let mut expired_guards = vec![];
        for event in events {
            if let CommandEvent::Started { source, .. }
            | CommandEvent::SpellReady { source, .. }
            | CommandEvent::DefendStarted { source, .. } = &event
            {
                self.commands.feedback_group(*source, true);
            }
            match event {
                CommandEvent::Started { id, source, .. } if Some(id) == self.queued[source] => {
                    self.queued[source] = None;
                    if self.melees[source].is_some() {
                        bail!("Physical actor is still owned at action dispatch");
                    }
                    self.validate_reaction_playback(source)?;
                    self.validate_guard_idle(source)?;
                    if let Some(reaction) = &self.idle_reactions[source] {
                        reaction.validate(self.commands.battle())?;
                    }
                    let tasks = std::mem::take(&mut self.actor_tasks[source]);
                    self.melees[source] = Some(self.arena.start_melee_with_tasks(
                        &mut self.commands,
                        id,
                        tasks,
                    )?);
                    self.idle_reactions[source] = None;
                    self.reaction_playback[source] = None;
                    self.guard_idle_playback[source] = None;
                }
                CommandEvent::Cancelled { id, .. } if self.queued.contains(&Some(id)) => {
                    let slot = self
                        .queued
                        .iter()
                        .position(|queued| *queued == Some(id))
                        .unwrap();
                    self.queued[slot] = None;
                }
                CommandEvent::DefendStarted { id, source } if Some(id) == self.queued[source] => {
                    self.queued[source] = None;
                    if self.guards[source].is_some() || self.melees[source].is_some() {
                        bail!("Guard actor is still owned at action dispatch");
                    }
                    self.validate_reaction_playback(source)?;
                    self.validate_guard_idle(source)?;
                    if let Some(reaction) = &self.idle_reactions[source] {
                        reaction.validate(self.commands.battle())?;
                    }
                    let tasks = std::mem::take(&mut self.actor_tasks[source]);
                    self.guards[source] = Some(GuardPresentation::new(
                        &self.commands,
                        id,
                        self.arena.actor(source).context("Missing guard entity")?,
                        tasks,
                    )?);
                    self.idle_reactions[source] = None;
                    self.reaction_playback[source] = None;
                    self.guard_idle_playback[source] = None;
                }
                CommandEvent::DefendEnded { source, .. } => expired_guards.push(source),
                CommandEvent::AttackItemSpent { item_id, .. } => report.spent_items.push(item_id),
                CommandEvent::Combined {
                    original,
                    id,
                    source,
                    ..
                } if self.queued[source] == Some(original) && self.trial_casting.is_some() => {
                    self.queued[source] = Some(id);
                }
                CommandEvent::SpellPreparing {
                    id,
                    source,
                    spell_id,
                } if self.queued[source] == Some(id) && self.trial_casting.is_some() => {
                    log::info!("PAL3 spell preparing slot {source}: {spell_id}");
                }
                CommandEvent::SpellReady { id, source, .. }
                    if self.queued[source] == Some(id) && self.trial_casting.is_some() =>
                {
                    if self.melees[source].is_some()
                        || self.guards[source].is_some()
                        || self.casts[source].is_some()
                    {
                        bail!("Casting actor is still owned at dispatch");
                    }
                    self.validate_reaction_playback(source)?;
                    self.validate_guard_idle(source)?;
                    if let Some(reaction) = &self.idle_reactions[source] {
                        reaction.validate(self.commands.battle())?;
                    }
                    let (data, links) = self.trial_casting.as_ref().unwrap();
                    self.casts[source] = Some(CastingPresentation::new(
                        &mut self.commands,
                        id,
                        self.arena.actor(source).context("Missing casting entity")?,
                        std::mem::take(&mut self.actor_tasks[source]),
                        now,
                        links,
                        data,
                    )?);
                    self.queued[source] = None;
                    self.idle_reactions[source] = None;
                    self.reaction_playback[source] = None;
                    self.guard_idle_playback[source] = None;
                }
                CommandEvent::SpellCancelled { id, .. } if self.queued.contains(&Some(id)) => {
                    let source = self
                        .queued
                        .iter()
                        .position(|queued| *queued == Some(id))
                        .unwrap();
                    self.queued[source] = None;
                }
                _ => bail!("Unexpected command in physical presentation host"),
            }
        }
        for source in expired_guards {
            self.restore_expired_guard_idle(source)?;
        }
        if self.ending.is_some() {
            for (slot, disabled) in self.commands.normalize_resources().into_iter().enumerate() {
                report.disabled[slot] |= disabled;
            }
            for slot in 0..ACTOR_SLOTS {
                self.restore_expired_guard_idle(slot)?;
            }
            return self.scan_ending(report, delta_sec, input, manage_music);
        }
        if let Some((terminal, _)) = terminal {
            self.finish_rendered_turns(&mut report, true)?;
            if let Some(phase) = terminal.select(
                self.commands.battle(),
                TerminalSignals {
                    rounds: self.commands.rounds(),
                    blocking_hit_group: self.trial_terminal_blocked(),
                    victory_group_active: false,
                    active_presentations: 0,
                },
            ) {
                self.turns_allowed = false;
                self.cancel_selection();
                // 0x4f7910 sets phase 5 or 7 without 0x4db910. Only the
                // separate phase-4 escape path freezes the clock here.
                // 0x4f8af0 only cancels the party. Later enemy packets
                // can still mutate the arena, never the staged settlement.
                for queued in self.queued[..5].iter_mut().filter_map(Option::take) {
                    self.commands.cancel(queued).map_err(|error| {
                        anyhow::anyhow!("Cannot cancel preparation at battle end: {error:?}")
                    })?;
                }
                self.selected_ending = Some(phase);
                if phase == TerminalPhase::Victory {
                    for cast in self.casts[..5].iter_mut().flatten() {
                        cast.cancel_for_ending();
                    }
                }
                if phase == TerminalPhase::Defeat {
                    self.restore_defeat_opacity()?;
                } else if phase == TerminalPhase::Victory {
                    self.prepare_victory_cleanup()?;
                }
                report.entry_finished = true;
                report.selected_ending = true;
                return Ok(report);
            }
            self.advance_presentations(delta_sec, &mut report)?;
        } else {
            self.advance_presentations(delta_sec, &mut report)?;
            self.accept_rendered_turns(&mut report, None)?;
            self.finish_rendered_turns(&mut report, false)?;
        }
        self.scan_theft_groups(input)?;
        self.update_status_opacity()?;
        report.entry_finished = true;
        Ok(report)
    }

    fn update_status_opacity(&mut self) -> Result<()> {
        // Unowned tasks keep running after the caster releases its animation.
        // Victory and defeat take over opacity on their own admission paths.
        for (slot, task) in self.status_opacity.iter_mut().enumerate() {
            let Some(actor) = self
                .commands
                .battle()
                .actor(slot)
                .filter(|a| a.vitals.enabled && !a.vitals.removed && a.vitals.current.hp > 0)
            else {
                *task = None;
                continue;
            };
            let hidden = actor.fire_hidden();
            if self.commands.battle().feedback.tracks_opacity(slot, hidden) {
                *task = None;
                continue;
            }
            if hidden != task.as_ref().is_some_and(ActorOpacityRestore::hidden) {
                let entity = self.arena.actor(slot).context("Missing fire hide actor")?;
                *task = Some(ActorOpacityRestore::transition(entity, self.time, hidden)?);
            }
            if let Some(fade) = task
                && fade.active()
            {
                fade.advance_to(self.time, false)?;
                if !fade.active() && !hidden {
                    *task = None;
                }
            }
        }
        Ok(())
    }

    pub(super) fn victory_reward_available(&self) -> bool {
        self.victory_reward_available
    }

    fn prepare_victory_cleanup(&mut self) -> Result<()> {
        if self.victory_opacity.is_some() {
            return Ok(());
        }
        // Count before 0x4f8af0. Marking a pending group as cancelled
        // does not make its slot free in this same callback.
        self.victory_reward_available =
            super::settlement::BattleSettlement::victory_reward_available(
                self.commands.battle(),
                self.occupied_groups(),
            );
        let mut restores = std::array::from_fn(|_| None);
        for (slot, restore) in restores.iter_mut().enumerate() {
            if self
                .commands
                .battle()
                .actor(slot)
                .is_some_and(|actor| actor.vitals.enabled)
            {
                *restore = Some(ActorOpacityRestore::new(
                    self.arena
                        .actor(slot)
                        .context("Missing victory opacity actor")?,
                    self.time,
                )?);
            }
        }
        self.cancel_victory_notices();
        self.pending_cleanup_audio = victory_cleanup_cues(self.commands.battle());
        // Native 0x4f8af0 clears condition23 even when already absent or disabled.
        self.commands.clear_victory_invulnerability();
        for slot in 0..5 {
            if let Some(entity) = self.arena.actor(slot) {
                apply_heading(&mut entity.transform().borrow_mut(), rest_yaw(slot));
            }
        }
        self.victory_opacity = Some(restores);
        Ok(())
    }

    fn restore_defeat_opacity(&mut self) -> Result<()> {
        if self.defeat_opacity_restored {
            return Ok(());
        }
        // Native 0x4f7a83 tests presence only, after selecting defeat phase7.
        for slot in 0..ACTOR_SLOTS {
            if let Some(actor) = self.commands.battle().actor(slot) {
                restore_status_opacity(
                    &self.arena.actor(slot).context("Missing defeat actor")?,
                    actor.vitals.invulnerable,
                )?;
            }
        }
        self.defeat_opacity_restored = true;
        Ok(())
    }

    fn accept_rendered_turns(
        &mut self,
        report: &mut PresentationHostStep,
        magic: Option<&MagicState>,
    ) -> Result<()> {
        if self.blocked.is_none() {
            let gates = TurnGates {
                actor_idle: self.actor_idle(),
                ui_open: self.ui.is_open(),
                external_mode_allows_turns: self.turns_allowed && !self.escape.leaving,
            };
            let turns = if let Some(magic) = magic.filter(|_| self.trial_casting.is_some()) {
                let (commands, mut orders) = self.trial_orders(magic)?;
                commands
                    .accept_turns_in_order(gates, |commands, slot| orders.dispatch(commands, slot))
            } else {
                self.commands.accept_turns(gates)
            }
            .map_err(|error| anyhow::anyhow!("Cannot accept rendered actor turn: {error:?}"))?;
            self.round_limit_reached |= turns.round_limit_reached;
            for turn in &turns.turns {
                if turn.fire_hide_expired {
                    report.spell_audio.push(AudioCue::fire_hide_clear());
                }
                if let Some(slot) = turn.summoned {
                    self.install_summon(turn.source, slot)?;
                    report.disabled[slot] = false;
                }
            }
            // 0x4ecb20 can roll a departure after a fatal poison tick.
            // Only groups already present at death receive the cancel signal.
            self.apply_death_presentations()?;
            for (slot, &started) in turns.departures.iter().enumerate() {
                if started && !turns.replaced(slot) {
                    self.departures[slot] = Some(departure_host::Departure::Waiting);
                }
            }
            report.turns = Some(turns);
        }
        Ok(())
    }

    fn finish_rendered_turns(
        &mut self,
        report: &mut PresentationHostStep,
        trial: bool,
    ) -> Result<()> {
        if report.turns.is_some() {
            let disabled = self.commands.normalize_resources();
            // 0x5130ba -> 0x5130c2 -> 0x5130ca: normalize, cache next
            // scan's priorities, then run the timed presentation groups.
            if trial {
                self.commands.refresh_enemy_priorities();
            }
            for (slot, disabled) in disabled.into_iter().enumerate() {
                report.disabled[slot] |= disabled;
            }
        }
        Ok(())
    }

    fn advance_presentations(
        &mut self,
        delta_sec: f64,
        report: &mut PresentationHostStep,
    ) -> Result<()> {
        self.apply_death_presentations()?;
        self.actor_clock.capture(&self.arena);
        // A rest pose consumes an actor dispatch. On the next 0x4fca80
        // pass the release callback drops the owner. A further pass sees
        // all tasks done and changes group 11 from 3 to 4.
        for (slot, tail) in self.melee_tails.iter_mut().enumerate() {
            *tail = match *tail {
                Some(MeleeTail::Restore(id)) => {
                    self.actor_tasks[slot]
                        .release(id.task_owner())
                        .map_err(|e| anyhow::anyhow!("Cannot release physical owner: {e:?}"))?;
                    Some(MeleeTail::Release(id))
                }
                Some(MeleeTail::Release(id)) => Some(MeleeTail::Retire(id)),
                other => other,
            };
        }
        // Iterate the actor groups in allocation order. A new group in
        // a lower hole is not rescanned on this pass.
        let mut cursor = 0;
        let mut groups: Vec<_> = self
            .casts
            .iter()
            .enumerate()
            .filter_map(|(slot, cast)| {
                if cast.is_none() && self.melees[slot].is_none() {
                    return None;
                }
                Some((
                    self.commands.battle().feedback.index(slot).unwrap_or(0),
                    slot,
                ))
            })
            .collect();
        groups.sort_unstable();
        // 0x4fc0a0 dispatches all timed groups before any 0x5099a0
        // model marker. A party or enemy cast can change the live bag and
        // defender HP before the first weapon packet in the same pass.
        for (index, slot) in groups {
            if self.commands.battle().feedback.index(slot).is_some() {
                self.scan_feedback_range(cursor..index)?;
                cursor = index + 1;
            }
            if let Some(melee) = &mut self.melees[slot] {
                // 0x4fefb0 appends the walk and home-facing task here.
                // Dispatch still belongs to the later 0x5099a0 scan.
                if melee.releasing_source_death(&self.commands) {
                    // A group 6 in an earlier free slot may have tried to
                    // interrupt the owner. Hand that reaction to the actor
                    // here. Later groups already see an unowned actor.
                    melee.managed();
                    let step = melee.advance(&mut self.commands, delta_sec, true, || false)?;
                    self.actor_tasks[slot] = melee.take_tasks();
                    self.melees[slot] = None;
                    self.melee_tails[slot] = step.released_death.map(MeleeTail::Release);
                    if let Some(target) = step.released_reaction {
                        self.queue_reaction(target)?;
                    }
                    if step.cancelled {
                        self.blocked = Some("Invalidated dying melee presentation".into());
                        self.commands.set_active(false);
                        self.commands.set_running(false);
                        // Playback now belongs to someone else. A following
                        // idle scan must not replace it with a death pose.
                        report.melees.push((slot, step));
                        return Ok(());
                    }
                    report.melees.push((slot, step));
                    continue;
                }
                melee.queue_pending_return(&self.commands)?;
            }
            if self.casts[slot].is_some() {
                let at_rest = self.at_rest()?;
                // 0x4fcda0 checks active actor groups, not the ready queue.
                self.commands
                    .set_party_group_active(self.party_action_in_progress());
                self.commands
                    .set_theft_notice_available(self.free_notice_groups() != 0);
                let current = self.casts[slot].as_mut().unwrap();
                let (data, _) = self
                    .trial_casting
                    .as_ref()
                    .context("Missing casting data")?;
                let mut step = current.advance(
                    &mut self.commands,
                    self.time,
                    at_rest,
                    data,
                    &mut self.pearl_effects,
                    &mut self.cast_effects,
                    &self.arena,
                    delta_sec,
                    self.trial_assets.as_deref(),
                    self.actor_clock.has_action(slot),
                )?;
                if let Some(reaction) = step.reaction.take() {
                    report.reactions.push((slot, reaction));
                }
                if step.finished {
                    self.actor_tasks[slot] = current.take_tasks();
                    self.casts[slot] = None;
                }
                if let Some((id, position)) = step.travel_particle {
                    self.loose_effect(id, position);
                }
                if step
                    .callback
                    .as_ref()
                    .and_then(|cb| cb.effect.as_ref())
                    .is_some_and(|effect| effect.self_burst)
                    && let Some(entity) = self.arena.actor(slot)
                {
                    // 0x4f90f0 takes +19b8 before the model is retired.
                    let here = entity.transform().borrow().position();
                    self.loose_effect(324, here);
                    self.loose_effect(325, here);
                }
                if let Some(theft) = step
                    .callback
                    .as_ref()
                    .and_then(|cb| cb.effect.as_ref())
                    .and_then(|e| e.theft)
                {
                    self.present_theft(theft)?;
                }
                if let Some(effect) = step.callback.as_ref().and_then(|cb| cb.effect.as_ref())
                    && !effect.summons.is_empty()
                {
                    // 7710 installs two distinct roles. Neither inherits the caster's spell list.
                    for &(destination, _) in &effect.summons {
                        self.install_summon(slot, destination)?;
                    }
                    let (data, links) = self.trial_casting.clone().context("Missing clone data")?;
                    self.prepare_casts(data, links)?;
                }
                if let Some(formation) = step
                    .callback
                    .as_ref()
                    .and_then(|callback| callback.effect.as_ref())
                    .and_then(|effect| effect.party_formation)
                {
                    // 0x4dc560 schedules closing a stale targeting menu
                    // without consuming a ready actor's turn.
                    self.cancel_selection();
                    self.arena.sync_party_formation(formation);
                }
                self.apply_death_presentations()?;
                report.casts.push((slot, step));
            }
        }
        self.scan_feedback_range(cursor..super::ending_group::GROUP_CAPACITY)?;
        self.advance_revivals(delta_sec, report)?;
        self.scan_idle_models()?;
        for slot in 0..ACTOR_SLOTS {
            if self.melees[slot].is_none()
                && self.guards[slot].is_none()
                && self.casts[slot].is_none()
            {
                if !self.actor_clock.has_action(slot) {
                    self.advance_unowned(slot, report)?;
                }
            }
        }
        self.advance_protector(delta_sec, report)?;
        if self.melees.iter().any(Option::is_some) {
            let positions = self.at_rest()?;
            self.commands.set_target_positions(positions);
        }
        for slot in 0..ACTOR_SLOTS {
            if self.actor_clock.has_action(slot) {
                continue;
            }
            if let Some(current) = &mut self.guards[slot] {
                let mut step = current.advance(&mut self.commands)?;
                if let Some(reaction) = step.reaction.take() {
                    report.reactions.push((slot, reaction));
                }
                if step.finished {
                    self.actor_tasks[slot] = current.take_tasks();
                    self.guards[slot] = None;
                    self.commands.feedback_group(slot, false);
                    self.guard_idle_playback[slot] = Some(self.actor_playback(slot)?);
                }
                report.guards.push((slot, step));
                continue;
            }
            if self.melees[slot].is_none() {
                continue;
            }
            let mut free_groups = self.free_notice_groups();
            let current = self.melees[slot].as_mut().unwrap();
            if let Some((source, target)) = current.pending_approach() {
                current.refresh_approach(self.arena.attack_contact(
                    self.commands.battle(),
                    source,
                    target,
                    current.contact_mask(&self.commands),
                )?)?;
            }
            if let Some(target) = current.aim_target().and_then(|slot| self.arena.actor(slot)) {
                current.update_aim(target.transform().borrow().position());
            }
            current.managed();
            let step = current.advance(&mut self.commands, delta_sec, true, || {
                if free_groups == 0 {
                    return false;
                }
                free_groups -= 1;
                true
            })?;
            for (id, count) in step
                .hits
                .iter()
                .filter_map(|h| h.theft.and_then(|t| t.item))
            {
                let (data, _) = self.trial_casting.as_ref().context("Missing item data")?;
                self.commands.receive_stolen_item(id, count, data);
            }
            if step.cancelled {
                self.blocked = Some(
                    step.failure
                        .clone()
                        .unwrap_or_else(|| "Invalidated melee presentation".into()),
                );
                self.commands.set_active(false);
                self.commands.set_running(false);
            }
            if step.finished {
                self.actor_tasks[slot] = current.take_tasks();
                self.melees[slot] = None;
                self.melee_tails[slot] = step.restored.map(MeleeTail::Restore);
                if self.melee_tails[slot].is_none() {
                    self.commands.feedback_group(slot, false);
                }
            }
            if let Some((id, position)) = step.travel_particle {
                self.loose_effect(id, position);
            }
            for &(id, target) in &step.attack_particles {
                if let Some(mut rest) = self.arena.rest_positions[target] {
                    // 0x50e847 takes rest X/Z but pushes a literal zero Y.
                    rest.y = 0.;
                    self.loose_effect(id, rest);
                }
            }
            for theft in step.hits.iter().filter_map(|hit| hit.theft) {
                self.present_theft(theft)?;
            }
            self.apply_death_presentations()?;
            report.melees.push((slot, step));
            if self.blocked.is_some() {
                break;
            }
        }
        if self.blocked.is_some() {
            return Ok(());
        }
        for (_, melee) in &report.melees {
            if let Some((slot, reaction)) = &melee.reaction {
                report.reactions.push((
                    *slot,
                    ReactionStep {
                        sound: reaction.sound,
                        footstep_volume: reaction.footstep_volume,
                        over: reaction.over,
                        hidden: reaction.hidden,
                        finished: reaction.finished,
                    },
                ));
            }
        }
        for (slot, step) in &report.reactions {
            if step.over
                && self
                    .commands
                    .battle()
                    .actor(*slot)
                    .is_some_and(|a| !a.vitals.enabled)
            {
                self.commands.feedback_model(*slot, false);
            }
        }
        self.commands.finish_feedback(delta_sec);
        self.scan_departures(delta_sec)?;
        if self.escape.pending() {
            self.scan_escape_groups(delta_sec, report)?;
        }
        for restore in self.victory_opacity.iter_mut().flatten().flatten() {
            restore.advance_to(self.time, false)?;
        }
        Ok(())
    }

    fn scan_feedback_range(&mut self, range: std::ops::Range<usize>) -> Result<()> {
        let pending = self.commands.battle().feedback.pending();
        let capacity = super::ending_group::GROUP_CAPACITY
            .saturating_sub(self.occupied_groups().saturating_sub(pending));
        let reactions = self.commands.scan_feedback(&self.arena, range, capacity)?;
        for (slot, dodge) in reactions {
            let Some(actor) = self.commands.battle().actor(slot) else {
                continue;
            };
            if actor.vitals.removed || (dodge && (slot >= 5 || actor.cannot_act())) {
                continue;
            }
            if let Some(owner) = &mut self.melees[slot] {
                owner.receive_reaction(&self.commands, dodge)?;
            } else if let Some(owner) = &mut self.guards[slot] {
                owner.receive_reaction(&self.commands, dodge)?;
            } else if let Some(owner) = &mut self.casts[slot] {
                owner.receive_reaction(&self.commands, dodge)?;
            } else {
                self.queue_reaction_for(slot, dodge)?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn receive_damage(&mut self, slot: usize) -> Result<()> {
        self.apply_death_presentations()?;
        if let Some(recipient) = &mut self.melees[slot] {
            recipient.receive_damage(&self.commands)
        } else if let Some(recipient) = &mut self.guards[slot] {
            recipient.receive_damage(&self.commands)
        } else if let Some(recipient) = &mut self.casts[slot] {
            recipient.receive_damage(&self.commands)
        } else {
            self.queue_reaction(slot)
        }
    }

    fn clear_actor_presentations(&mut self, slot: usize) -> Result<()> {
        self.actor_clock.reset(slot);
        self.commands.feedback_model(slot, true);
        self.departures[slot] = None;
        // A pre-group physical order or a 0x514ae0 handoff survives the
        // model reset. All playback handles and actor tasks still expire.
        self.queued[slot] = self.commands.surviving_order(slot);
        if let Some(cast) = self.casts[slot].as_mut()
            && self.commands.cancelled_before_claim(cast.action_id())
        {
            let role = self
                .commands
                .battle()
                .actor(slot)
                .and_then(|a| a.role_id)
                .context("Missing replacement role")?;
            let (data, _) = self
                .trial_casting
                .as_ref()
                .context("Missing replacement catalog")?;
            cast.rebind_unclaimed(
                self.arena
                    .actor(slot)
                    .context("Missing replacement model")?,
                role,
                data,
            )?;
        } else {
            self.casts[slot] = None;
        }
        self.melees[slot] = None;
        self.melee_tails[slot] = None;
        self.revivals[slot] = None;
        if self.casts[slot].is_none() {
            self.commands.feedback_group(slot, false);
        }
        self.guards[slot] = None;
        self.actor_tasks[slot] = ActorTaskQueue::default();
        self.idle_reactions[slot] = None;
        self.reaction_playback[slot] = None;
        self.guard_idle_playback[slot] = None;
        Ok(())
    }

    fn loose_effect_catalog(&mut self) -> Option<std::rc::Rc<fileformats::pal3::effect::EffectCatalog>> {
        if self.loose_catalog_failed {
            return None;
        }
        let assets = self.trial_assets.as_ref()?;
        let start = std::time::Instant::now();
        match assets.try_combat_effect_catalog() {
            Ok(catalog) => Some(catalog),
            Err(error) => {
                self.loose_catalog_failed = true;
                log::warn!(
                    "PAL3 flexeff unavailable after {}ms, skipping loose effects this battle: {error}",
                    start.elapsed().as_millis()
                );
                None
            }
        }
    }

    // These effects have no owner polling the returned handle. They share
    // the ordinary manager and can outlive the action that spawned them.
    fn loose_effect(&mut self, id: u32, position: radiance::math::Vec3) {
        let Some(catalog) = self.loose_effect_catalog() else {
            return;
        };
        let p = super::movement::reflected(position);
        self.cast_effects
            .start_at(&catalog, id as i32, [p.x, p.y, p.z], None);
    }

    fn summon_effect(&mut self, slot: usize) {
        // 0x4f8f6d uses the newly installed +19c4, including form changes.
        if let Some(rest) = self.arena.rest_positions[slot] {
            self.loose_effect(321, rest);
        }
    }

    fn install_summon(&mut self, source: usize, slot: usize) -> Result<()> {
        let assets = self
            .trial_assets
            .as_ref()
            .context("Missing summon assets")?;
        let id = self
            .commands
            .battle()
            .actor(slot)
            .and_then(|a| a.role_id)
            .context("Missing summoned actor")?;
        let data = assets.stats_data();
        let role = data.combat_role(id).context("Missing summon role")?;
        let profile = self.trial_enemy_profiles[source]
            .filter(|p| p.role_id == id)
            .unwrap_or_else(|| EnemyAiProfile::from_role(role));
        // Replacing the same species twice must not remove the new entity by name.
        self.summon_serial += 1;
        let model = crate::openpal3::scene::create_mv3_entity(
            assets.clone(),
            &role.model,
            "z1",
            format!("trial-summon-{slot}-{}", self.summon_serial),
            true,
        )
        .map_err(|err| anyhow::anyhow!("Cannot load summon {}: {err:?}", role.id))?;
        self.arena.install_summon(slot, model.clone())?;
        self.clear_actor_presentations(slot)?;
        MeleePresentation::preflight_actor(self.commands.battle(), slot, &model)?;
        HitReaction::preflight(self.commands.battle(), slot, &model)?;
        self.trial_enemy_profiles[slot] = Some(profile);
        self.summon_effect(slot);
        log::info!("PAL3 slot {source} summoned {} in slot {slot}", role.id);
        Ok(())
    }

    fn apply_death_presentations(&mut self) -> Result<()> {
        // Called between marker scans. Retire B38 before its old casting or
        // melee task can act on the newly populated slot in this same frame.
        let mut refreshed = false;
        for slot in 5..ACTOR_SLOTS {
            if self.zhonglou_models[slot - 5].is_none()
                || self.commands.battle().actor(slot).and_then(|a| a.role_id) != Some(739)
            {
                continue;
            }
            let model = self.zhonglou_models[slot - 5].take().unwrap();
            self.arena.replace_actor(slot, model.clone())?;
            self.clear_actor_presentations(slot)?;
            MeleePresentation::preflight_actor(self.commands.battle(), slot, &model)?;
            HitReaction::preflight(self.commands.battle(), slot, &model)?;
            self.summon_effect(slot);
            refreshed = true;
            log::info!("PAL3 slot {slot} replaced 738 with 739");
        }
        if refreshed {
            let (data, links) = self.trial_casting.clone().context("Missing battle data")?;
            self.prepare_casts(data, links)?;
        }
        for (slot, died) in self.commands.take_deaths().into_iter().enumerate() {
            if died {
                if let Some(departure) = &mut self.departures[slot] {
                    departure.cancel();
                }
                restore_death_opacity(&self.arena.actor(slot).context("Missing death actor")?)?;
            }
        }
        self.collect_revivals()
    }

    fn actor_playback(&self, slot: usize) -> Result<(u64, u64)> {
        let entity = self.arena.actor(slot).context("Missing reaction entity")?;
        let controller =
            RoleController::get_role_controller(entity).context("Missing reaction controller")?;
        let role = controller.inner::<RoleController>();
        if !role.is_active() || role.auto_play_idle() {
            bail!("Invalidated reaction role");
        }
        Ok((
            role.playback_id(),
            role.active_animation()
                .inner::<AnimatedMeshComponent>()
                .playback_id(),
        ))
    }

    fn validate_reaction_playback(&self, slot: usize) -> Result<()> {
        if let Some(playback) = self.reaction_playback[slot] {
            if self.actor_playback(slot)? != playback {
                bail!("Invalidated unowned reaction playback");
            }
        }
        Ok(())
    }

    fn restore_expired_guard_idle(&mut self, source: usize) -> Result<()> {
        if self.guard_idle_playback[source].is_some() {
            self.validate_guard_idle(source)?;
            let entity = self
                .arena
                .actor(source)
                .context("Missing guard idle actor")?;
            let controller = RoleController::get_role_controller(entity).unwrap();
            let role = controller.inner::<RoleController>();
            let idle = super::reaction_presentation::idle_clip(
                source,
                self.commands.battle().actor(source).unwrap(),
            );
            if role.active_animation_name() != idle
                && !role.try_play_anim(idle, crate::openpal3::scene::RoleAnimationRepeatMode::Loop)
            {
                bail!("Cannot restore expired guard idle");
            }
            self.guard_idle_playback[source] = None;
        }
        Ok(())
    }

    fn validate_guard_idle(&self, slot: usize) -> Result<()> {
        if self.guard_idle_playback[slot]
            .is_some_and(|playback| self.actor_playback(slot).ok() != Some(playback))
        {
            bail!("Invalidated guard idle playback");
        }
        Ok(())
    }

    fn queue_reaction(&mut self, slot: usize) -> Result<()> {
        self.queue_reaction_for(slot, false)
    }

    fn queue_reaction_for(&mut self, slot: usize, dodge: bool) -> Result<()> {
        self.escape.interrupt(slot);
        if let Some(departure) = &mut self.departures[slot] {
            departure.interrupt();
        }
        self.validate_reaction_playback(slot)?;
        self.validate_guard_idle(slot)?;
        if let Some(reaction) = &self.idle_reactions[slot] {
            reaction.validate(self.commands.battle())?;
        }
        HitReaction::preflight(
            self.commands.battle(),
            slot,
            &self.arena.actor(slot).context("Missing reaction actor")?,
        )?;
        if self.actor_tasks[slot].owner().is_some() {
            bail!("Unexpected unowned reaction queue owner");
        }
        self.actor_tasks[slot]
            .inject(ActorTaskMode::Interrupt, Phase::Reaction(None, dodge))
            .map_err(|error| anyhow::anyhow!("Cannot queue unowned reaction: {error:?}"))?;
        if slot == 0 && self.commands.interrupt_protection() {
            self.protection_pose = None;
        }
        self.reaction_playback[slot] = Some(self.actor_playback(slot)?);
        self.idle_reactions[slot] = None;
        self.guard_idle_playback[slot] = None;
        Ok(())
    }

    fn advance_unowned(&mut self, slot: usize, report: &mut PresentationHostStep) -> Result<()> {
        if self.actor_tasks[slot].is_idle() {
            if let Some(reaction) = &mut self.idle_reactions[slot] {
                let step = reaction.advance(self.commands.battle(), true)?;
                if step.finished {
                    self.idle_reactions[slot] = None;
                }
                report.reactions.push((slot, step));
            }
            return Ok(());
        }
        self.validate_reaction_playback(slot)?;
        self.idle_reactions[slot] = None;
        let entity = self
            .arena
            .actor(slot)
            .context("Missing unowned reaction actor")?;
        let event = self.actor_tasks[slot].dispatch_event(|phase, initialized| -> Result<_> {
            let Phase::Reaction(reaction, dodge) = phase else {
                bail!("Unexpected unowned actor task");
            };
            if !*initialized {
                *reaction = Some(HitReaction::start_for(
                    self.commands.battle(),
                    slot,
                    entity,
                    *dodge,
                )?);
                *initialized = true;
            }
            let step = reaction
                .as_mut()
                .context("Missing initialized reaction")?
                .advance(self.commands.battle(), true)?;
            let finished = step.over || step.finished;
            report.reactions.push((slot, step));
            Ok(ActorTaskCallback {
                finished,
                ..Default::default()
            })
        })?;
        if let Some(Phase::Reaction(reaction, _)) = event.completed {
            self.idle_reactions[slot] = reaction;
        }
        self.reaction_playback[slot] = if self.actor_tasks[slot].is_idle() {
            None
        } else {
            Some(self.actor_playback(slot)?)
        };
        Ok(())
    }
}
