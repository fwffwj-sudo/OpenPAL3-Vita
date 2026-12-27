use super::*;
use crate::openpal3::combat::{
    casting::{SpellAnimationSignals, SpellTiming},
    commands::{ActionId, AttackMarkers, BattleCommands, CommandError, CommandEvent},
};
use crate::openpal3::loaders::stats::{StatsData, test_data_with_combat};
use common::store_ext::StoreExt2;
use fileformats::pal3::{
    effect::EffectCatalog,
    effect_link::EffectLinks,
    gdb::{CombinedActionDefinition, MagicDefinition},
};

const REST: [bool; ACTOR_SLOTS] = [true; ACTOR_SLOTS];
const PARTY: [u32; 5] = [101, 104, 106, 107, 102];

fn signals(actor_idle: bool) -> SpellAnimationSignals {
    SpellAnimationSignals {
        actor_idle,
        group_valid: true,
        aborted: false,
    }
}

fn controlled() -> BattleState {
    let actors = std::array::from_fn(|i| {
        if i >= 7 {
            return None;
        }
        let mut a = PhysicalActor::new(
            20,
            Attributes {
                hp: 10000,
                qi: 200,
                mp: 500,
                attack: 120,
                defense: 80,
                speed: 8,
                luck: 1,
                ..Default::default()
            },
            Resources {
                hp: 8000,
                qi: 200,
                mp: 500,
            },
        );
        a.role_id = PARTY.get(i).copied();
        Some(a)
    });
    let mut b = BattleState::new(actors, Opening::PartyReady, 1, 100000);
    b.formation_slots = [
        Some(1),
        Some(2),
        Some(3),
        Some(4),
        Some(5),
        Some(1),
        Some(2),
        None,
        None,
        None,
        None,
    ];
    b
}

pub(in crate::openpal3::combat) fn arm_sword(b: &mut BattleState, id: u32) {
    let hero = b.actors[0].as_mut().unwrap();
    hero.magic_sword = true;
    hero.magic_sword_charge = Some(MagicSwordCharge {
        spell_id: id,
        gain_per_marker: 10,
        charge: 200.,
    });
}

fn targeted_spell(id: u32) -> MagicDefinition {
    let mut spell = MagicDefinition {
        id,
        kind: 2,
        target_mode: 3,
        mp_cost: 4,
        prerequisite: -1,
        ..Default::default()
    };
    spell.resource_amounts[0] = -50;
    spell
}

pub(in crate::openpal3::combat) fn join(
    b: &mut BattleState,
    rule: &CombinedActionDefinition,
) -> usize {
    for i in 0..4 {
        if rule.roles[i] == 0 {
            continue;
        }
        let slot = PARTY.iter().position(|r| *r == rule.roles[i]).unwrap();
        let actor = b.actors[slot].as_mut().unwrap();
        actor.weapon_subtype = rule.weapons[i];
        b.formation_slots[slot] = Some(match rule.formations[i] {
            0 => (slot + 1) as u8,
            7 => i as u8 + 1,
            8 => [6, 1, 2, 5][i],
            position => position,
        });
        if i == 0 {
            continue;
        }
        match rule.conditions[i] {
            -1 => {}
            23 => actor.vitals.current.hp = 500,
            24 => actor.vitals.current.hp = 0,
            26 => {
                b.set_poison(slot, 0, true).unwrap();
            }
            selector => {
                assert!(b.apply_party_condition(slot, selector as usize + 1, true));
            }
        }
    }
    b.normalize_resources();
    let source = PARTY.iter().position(|r| *r == rule.roles[0]).unwrap();
    assert!(b.party_combined_trigger(source, rule.action, rule));
    source
}

fn replacement(events: &[CommandEvent], primary: ActionId, action: u32) -> ActionId {
    events
        .iter()
        .find_map(|event| match *event {
            CommandEvent::Combined {
                original,
                id,
                spell_id,
                ..
            } if original == primary && action == spell_id => Some(id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing combination {action} in {events:?}"))
}

#[test]
fn combination_takes_a_new_handle_and_resumes_other_actors_without_charging_the_original() {
    let mut b = controlled();
    let mut rule = CombinedActionDefinition {
        id: 504,
        roles: [101, 104, 106, 0],
        formations: [6, 4, 5, 0],
        action: 309,
        weapons: [2, 6, 5, 0],
        conditions: [0, 5, 7, -1],
        target_mode: 3,
        amounts: [-1, 0, 0],
        ..Default::default()
    };
    join(&mut b, &rule);
    b.combinations.push(rule.clone());
    rule.id = 999;
    b.combinations.push(rule);
    let spell = targeted_spell(309);
    let other = targeted_spell(301);
    let data = test_data_with_combat(&[], &[spell.clone(), other.clone()]);
    let mut cmd = BattleCommands::new(b);
    cmd.set_running(true);
    let old = cmd
        .queue_party_spell(1, &other, 1, SpellTargets::Single(6))
        .unwrap();
    cmd.advance_to(0.).unwrap();
    cmd.battle_mut_for_test()
        .timeline
        .set_progress(1, 0, 1234, true);
    let primary = cmd
        .queue_party_spell(0, &spell, 1, SpellTargets::Single(5))
        .unwrap();
    let mut silence = [false; ACTOR_SLOTS];
    silence[0] = true;
    let events = cmd
        .advance_to_with_casting_signals(0., [0; ACTOR_SLOTS], silence)
        .unwrap();
    let id = replacement(&events, primary, 504);
    assert_ne!(primary, id);
    assert_eq!(cmd.cancel(primary), Err(CommandError::UnknownAction));
    assert!(cmd.combination_active());
    assert_eq!(
        cmd.spell_targets(id),
        Some(SpellTargets::Group(std::array::from_fn(
            |i| i == 5 || i == 6
        )))
    );
    cmd.start_spell_presentation(
        id,
        SpellTiming {
            first_visual: 0.,
            second_visual: 0.,
            effect: 12.,
        },
    )
    .unwrap();
    cmd.battle_mut_for_test().actors[1]
        .as_mut()
        .unwrap()
        .turn_effects = TurnEffects::default();
    let before = *cmd.battle().timeline.meter(1).unwrap();
    cmd.advance_to(15.).unwrap();
    assert_eq!(cmd.battle().timeline.meter(1), Some(&before));
    assert_eq!(cmd.spell_action(old), Ok((1, 301)));
    assert!(
        cmd.advance_spell_presentation(id, 11.999, signals(true), REST, &data)
            .unwrap()
            .effect
            .is_none()
    );
    let hit = cmd
        .advance_spell_presentation(id, 12., signals(true), REST, &data)
        .unwrap();
    assert_eq!(hit.effect.unwrap().targets.len(), 2);
    assert_eq!(cmd.battle().actor(0).unwrap().vitals.current.mp, 500);
    cmd.complete(id).unwrap();
    assert!(!cmd.combination_active());
    cmd.advance_to(15.01).unwrap();
    assert!(cmd.battle().timeline.meter(1).unwrap().action > before.action);
    cmd.cancel(old).unwrap();
}

#[test]
fn sword_spends_at_start_and_waits_for_first_effect_even_with_a_zero_timestamp() {
    let mut b = controlled();
    arm_sword(&mut b, 2224);
    b.sword_cultivation = 3;
    let mut sword = targeted_spell(2224);
    sword.kind = 4;
    sword.target_mode = 4;
    sword.mp_cost = 0;
    let data = test_data_with_combat(&[], &[sword.clone()]);
    let mut cmd = BattleCommands::new(b);
    cmd.set_running(true);
    let id = cmd.queue_party_sword(0, &sword).unwrap();
    let energy = |cmd: &BattleCommands| {
        cmd.battle()
            .actor(0)
            .unwrap()
            .magic_sword_charge
            .unwrap()
            .charge
    };
    assert_eq!(energy(&cmd), 200.);
    cmd.advance_to(0.).unwrap();
    assert_eq!(energy(&cmd), 0.);
    assert!(!cmd.combination_active());
    assert!(cmd.battle().timeline.meter(0).unwrap().held());
    cmd.start_spell_presentation(
        id,
        SpellTiming {
            first_visual: 0.,
            second_visual: 0.,
            effect: 0.,
        },
    )
    .unwrap();
    for t in [0., 1., 2.] {
        let frame = cmd
            .advance_cast_with_visual(id, t, signals(true), REST, &data, |_| true)
            .unwrap();
        assert!(frame.effect.is_none() && !frame.presentation.ended);
    }
    arm_sword(cmd.battle_mut_for_test(), 2224);
    let hit = cmd
        .advance_cast_with_visual(id, 2.01, signals(true), REST, &data, |_| false)
        .unwrap();
    assert_eq!(hit.effect.unwrap().targets[0].hp_change, -125);
    assert_eq!(energy(&cmd), 0.);
    cmd.complete(id).unwrap();
    assert!(!cmd.battle().timeline.meter(0).unwrap().held());
    arm_sword(cmd.battle_mut_for_test(), 2224);
    cmd.battle_mut_for_test()
        .timeline
        .set_progress(0, READY_THRESHOLD, 0, false);
    let cancelled = cmd.queue_party_sword(0, &sword).unwrap();
    cmd.advance_to(0.).unwrap();
    cmd.cancel(cancelled).unwrap();
    assert_eq!(energy(&cmd), 0.);
    assert!(!cmd.battle().timeline.meter(0).unwrap().held());
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; all retail 0x10d releases and 0x10e conversions"]
fn shipped_sword_and_combination_groups_keep_their_native_targets_and_costs() {
    let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let read = |file: &str| {
        fs.read_to_end(&format!("/basedata/basedata/cbdata/{file}"))
            .unwrap()
    };
    let database = read("PAL3_Softstar.gdb");
    let ini = fs
        .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
        .unwrap();
    let data = StatsData::load(&database, &ini).unwrap();
    let links = EffectLinks::read(&read("efflinker.dat")).unwrap();
    assert_eq!(data.combined_actions().len(), 10);
    for id in (2201..=2224).chain(501..=510) {
        let mut b = controlled();
        b.combinations = data.combined_actions().to_vec();
        let link = links.get(id).unwrap();
        let (source, action) = if id < 1000 {
            let rule = data.combined_actions().iter().find(|r| r.id == id).unwrap();
            (join(&mut b, rule), rule.action)
        } else {
            arm_sword(&mut b, id);
            (0, id)
        };
        let mut cmd = BattleCommands::new(b);
        cmd.set_running(true);
        let before = cmd.battle().actor(source).unwrap().vitals.current;
        let original = if id >= 2201 {
            cmd.queue_party_sword(0, data.magic(id).unwrap()).unwrap()
        } else if action == 0 {
            cmd.queue_attack_with_markers(source, 5, AttackMarkers::NATIVE)
                .unwrap()
        } else {
            let spell = data.magic(action).unwrap();
            let mask = cmd.battle().party_spell_target_mask(spell);
            let targets = match spell.target_mode {
                1 | 3 => SpellTargets::Single(mask.iter().position(|v| *v).unwrap()),
                2 | 4 => SpellTargets::Group(mask),
                _ => panic!("unexpected target mode {action}"),
            };
            cmd.queue_party_spell(source, spell, 1, targets)
                .unwrap_or_else(|e| panic!("{id} {action} {e:?}"))
        };
        let events = cmd.advance_to(0.).unwrap();
        let current = if id < 1000 {
            replacement(&events, original, id)
        } else {
            original
        };
        assert_eq!(cmd.spell_action(current), Ok((source, id)));
        let plan = cmd
            .start_authored_spell_presentation(current, &links, &data)
            .unwrap();
        assert_eq!(plan.stages[0].unwrap().effect_id, link.stages[0].effect_id);
        let callback = cmd
            .advance_cast_with_visual(current, 0., signals(true), REST, &data, |_| id >= 2201)
            .unwrap();
        assert!(callback.effect.is_none());
        let at = link.effect_time;
        if id < 1000 {
            let early = cmd
                .advance_spell_presentation(current, at - 0.001, signals(false), REST, &data)
                .unwrap();
            assert!(early.effect.is_none());
        }
        let result = cmd
            .advance_cast_with_visual(current, at, signals(true), REST, &data, |_| false)
            .unwrap();
        let effect = result.effect.unwrap();
        let count = match cmd.spell_targets(current).unwrap() {
            SpellTargets::Single(_) => 1,
            SpellTargets::Group(mask) => mask.into_iter().filter(|v| *v).count(),
        };
        assert_eq!(effect.targets.len(), count, "packet {id}");
        let after = cmd.battle().actor(source).unwrap().vitals.current;
        assert_eq!(before.qi, after.qi);
        if id < 1000 {
            assert_eq!(before.mp, after.mp);
            assert_eq!(cmd.battle().money(), 100000);
        } else {
            assert_eq!(
                cmd.battle()
                    .actor(source)
                    .unwrap()
                    .magic_sword_charge
                    .unwrap()
                    .charge,
                0.
            );
        }
        assert!(cmd.battle().timeline.meter(source).unwrap().held());
        cmd.complete(current).unwrap();
        assert_eq!(cmd.complete(current), Err(CommandError::UnknownAction));
        assert!(!cmd.combination_active());
        assert!(!cmd.battle().timeline.meter(source).unwrap().held());
    }
}

#[test]
#[ignore = "private input for tools/pal3_technique_probe.py, requires PAL3_ASSET_PATH and PAL3_FX_DUMP"]
fn isolated_flex_catalog() {
    use std::io::Write;
    let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let raw = fs
        .read_to_end("/basedata/basedata/cbdata/flexeff.data")
        .unwrap();
    let cat = EffectCatalog::read(&raw).unwrap();
    let file = std::fs::File::create(std::env::var("PAL3_FX_DUMP").unwrap()).unwrap();
    let mut out = std::io::BufWriter::new(file);
    for id in 0..560 {
        let elements = cat
            .effect(id)
            .unwrap()
            .objects
            .iter()
            .map(|o| {
                let k = cat
                    .template(o.template_id)
                    .map(|t| format!("{:?}", t.kind))
                    .unwrap_or_else(|| "Missing".into());
                (
                    k,
                    o.tracks.iter().map(|tr| tr.words).collect::<Vec<_>>(),
                    o.template_id,
                )
            })
            .collect::<Vec<_>>();
        serde_json::to_writer(&mut out, &elements).unwrap();
        writeln!(out).unwrap();
    }
    out.flush().unwrap();
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_TECHNIQUE_TRACE from pal3_technique_probe.py"]
fn native_technique_clocks_match_admission_hit_release_and_time_scale() {
    use crate::openpal3::combat::{
        cast_effects::{CastEffects, CastVisuals},
        casting::{SpellPresentation, SpellPresentationSignals},
        commands::CastKind,
    };
    let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let read = |f: &str| {
        fs.read_to_end(&format!("/basedata/basedata/cbdata/{f}"))
            .unwrap()
    };
    let fx = std::rc::Rc::new(EffectCatalog::read(&read("flexeff.data")).unwrap());
    let links = EffectLinks::read(&read("efflinker.dat")).unwrap();
    let cases: Vec<serde_json::Value> = serde_json::from_slice(
        &std::fs::read(std::env::var("PAL3_TECHNIQUE_TRACE").unwrap()).unwrap(),
    )
    .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut frames = 0;
    for row in cases {
        let id = row["id"].as_u64().unwrap() as u32;
        let hz = row["hz"].as_u64().unwrap() as u32;
        let failed = row["failed"].as_bool().unwrap();
        assert!(seen.insert((id, hz, failed)));
        let sword = id >= 2201;
        let kind = if sword {
            CastKind::Sword
        } else {
            CastKind::Combined
        };
        let link = links.get(id).unwrap();
        let catalog = (!failed).then_some(&fx);
        let stages = link.stages.map(|s| (s.effect_id >= 0).then_some(s));
        let mut presentation = SpellPresentation::new(SpellTiming {
            first_visual: link.stages[0].start_time,
            second_visual: link.stages[1].start_time,
            effect: if sword {
                link.stages[0].start_time
            } else {
                link.effect_time
            },
        });
        let mut effects = CastEffects::new(0.);
        let mut visuals = CastVisuals::default();
        let mut hits = Vec::new();
        let mut changes = Vec::new();
        let mut starts = Vec::new();
        let mut cues = Vec::new();
        let mut elapsed = 0.0f64;
        let mut previous = 1f32;
        let dt = 1. / f64::from(hz);
        let mut frame = 0u32;
        loop {
            assert!(frame < 60 * hz, "stalled {id}");
            frames += 1;
            if frame > 0 {
                elapsed += effects.scaled_delta(dt);
                for sound in effects.advance_to(elapsed as f32, dt).unwrap() {
                    cues.push((
                        frame,
                        sound
                            .name
                            .strip_prefix("wd")
                            .unwrap()
                            .parse::<u32>()
                            .unwrap(),
                    ));
                }
            }
            if !visuals.ended {
                let step = presentation
                    .advance_with_visual(
                        elapsed as f32,
                        SpellPresentationSignals {
                            group_valid: true,
                            actor_idle: true,
                            actor_enabled: true,
                            affordable: true,
                            aborted: false,
                        },
                        |start| {
                            sword && visuals.sword_wait(start, &mut effects, catalog, stages[0])
                        },
                    )
                    .unwrap();
                for (requested, stage) in [step.first_visual, step.second_visual]
                    .into_iter()
                    .zip(stages)
                {
                    if let Some(stage) = requested.then_some(stage).flatten() {
                        starts.push((frame, stage.effect_id));
                    }
                }
                visuals.consume(kind, &step, &mut effects, catalog, stages);
                if step.apply_effect {
                    hits.push(frame)
                }
            }
            if previous != effects.scale() {
                previous = effects.scale();
                changes.push((frame, previous.to_bits()));
            }
            if visuals.finished(kind, &effects) {
                break;
            }
            frame += 1;
        }
        let key = (id, hz, failed);
        assert_eq!(serde_json::json!(cues), row["cues"], "{key:?}");
        assert_eq!(serde_json::json!(starts), row["start"], "{key:?}");
        assert_eq!(serde_json::json!(changes), row["scales"], "{key:?}");
        assert_eq!(
            serde_json::json!(hits),
            serde_json::json!([row["hit"]]),
            "{key:?}"
        );
        assert_eq!(frame, row["finish"], "{key:?}");
        assert_eq!((elapsed as f32).to_bits(), row["clock"], "{key:?}");
    }
    let expected: std::collections::BTreeSet<_> = (2201..=2224)
        .chain(501..=510)
        .flat_map(|id| {
            [30, 60]
                .into_iter()
                .flat_map(move |hz| [false, true].map(|failed| (id, hz, failed)))
        })
        .collect();
    assert_eq!(seen, expected);
    eprintln!(
        "Checked {} PC technique callbacks, {frames} frames",
        seen.len()
    );
}

#[test]
#[ignore = "private neutral playback of non-Bink combat links from PAL3_GRAPH_TRACE and PAL3_ASSET_PATH"]
fn native_combat_effect_graphs_visit_children_in_order_and_retire_at_the_pc_marker() {
    use crate::openpal3::combat::{
        effect_instances::EffectGroupIds,
        effect_world::{EffectPlan, EffectWorld},
    };
    use std::{collections::BTreeSet, rc::Rc};
    let fs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let read = |f: &str| {
        fs.read_to_end(&format!("/basedata/basedata/cbdata/{f}"))
            .unwrap()
    };
    let fx = std::rc::Rc::new(EffectCatalog::read(&read("flexeff.data")).unwrap());
    let links = EffectLinks::read(&read("efflinker.dat")).unwrap();
    let expected: BTreeSet<_> = links
        .iter()
        .flat_map(|l| l.stages)
        .filter_map(|s| {
            let root = s.effect_id;
            let effect = fx.effect(root)?;
            effect
                .objects
                .iter()
                .all(|o| {
                    fx.template(o.template_id).unwrap().kind
                        != fileformats::pal3::effect::EffectKind::Bink
                })
                .then_some(root)
        })
        .flat_map(|root| [30, 60].map(|hz| (root, hz)))
        .collect();
    let path = std::env::var("PAL3_GRAPH_TRACE").unwrap();
    let cases: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut checked = BTreeSet::new();
    let mut differences = vec![];
    let mut frames = 0;
    let mut audio_count = 0;
    let mut admissions = 0;
    for row in cases {
        let root = row["root"].as_i64().unwrap() as i32;
        let hz = row["hz"].as_u64().unwrap() as i32;
        let end = row["end"].as_u64().unwrap() as i32;
        assert!(checked.insert((root, hz)));
        let mut world = EffectWorld::new(0.).unwrap();
        let plan =
            EffectPlan::prepare_clocks(&fx, root).unwrap_or_else(|e| panic!("graph {root} {e:?}"));
        let group = world
            .start(&mut EffectGroupIds::default(), Rc::new(plan), [0.; 3])
            .unwrap();
        let mut actual = vec![(0, root)];
        let mut cues = Vec::new();
        let mut frame = 0;
        while world.group_active(group).unwrap() {
            frame += 1;
            assert!(frame < hz * 60, "stalled {root}");
            for sound in world
                .advance_to((f64::from(frame) / f64::from(hz)) as f32)
                .unwrap()
            {
                cues.push((
                    frame,
                    sound
                        .name
                        .strip_prefix("wd")
                        .unwrap()
                        .parse::<u32>()
                        .unwrap(),
                ));
                audio_count += 1;
            }
            actual.extend(world.children.drain(..).map(|id| (frame, id)));
        }
        assert_eq!(serde_json::json!(cues), row["cues"], "{root} @ {hz}");
        assert_eq!(serde_json::json!(actual), row["events"], "{root} @ {hz}");
        if end != frame {
            differences.push((root, hz, end, frame));
        }
        frames += frame;
        admissions += actual.len();
    }
    assert!(
        differences.is_empty(),
        "root, Hz, PC, desktop {differences:?}"
    );
    assert_eq!(checked, expected);
    assert_eq!(checked.len(), 364);
    eprintln!(
        "Checked {} graph clocks, {frames} frames, {admissions} admissions, {audio_count} desktop cues",
        checked.len()
    );
}
