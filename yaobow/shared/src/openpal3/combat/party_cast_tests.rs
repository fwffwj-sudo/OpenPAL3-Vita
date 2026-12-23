//! 0x5137f0 + PAL3patch clock + 0x500220. The ordinary cases use every
//! permitted actor and rank. Changed conditions are injected after dispatch
//! or while charging, strictly after the menu's admission check.
use super::*;
use crate::openpal3::{combat::commands::ActionId, states::magic::SpellProgress};
use std::collections::BTreeMap;

type Frame = (f32, i32, i32, u8, u8, u8, u8, bool);
type Prepare = (u32, usize, u8, String, Vec<Frame>, bool, u8, u32);
type Step = (f32, bool, u8, u8, bool, i32, u8);
type Cast = (
    u32,
    usize,
    u8,
    String,
    usize,
    Vec<Frame>,
    [f32; 3],
    Vec<Step>,
    [(i32, u8, u32); 7],
    u32,
    u32,
);

#[derive(Deserialize)]
struct CastOracle {
    gates: Vec<(usize, u8, u8, i32, i32)>,
    prepare: Vec<Prepare>,
    casts: Vec<Cast>,
}

fn oracle() -> CastOracle {
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_CAST_ORACLE").unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
#[ignore = "needs PAL3_PARTY_CAST_ORACLE from pal3_party_casts.py"]
fn pc_party_cast_meter_flags_match_x86() {
    let rows = oracle().gates;
    assert_eq!(rows.len(), 704);
    for (slot, bits, preparing, ready, action) in rows {
        let mut b = state(true);
        b.timeline_mut().enable_patch_precision();
        assert!(
            b.timeline_mut()
                .set_progress(slot, 100, 200, preparing != 0)
        );
        assert!(b.timeline_mut().hold_actor(slot, bits & 16 != 0));
        let actor = b.actor_mut_for_test(slot);
        actor.vitals.enabled = bits & 2 != 0;
        actor.escaping = bits & 4 != 0;
        actor.vitals.removed = bits & 8 != 0;
        if bits & 1 == 0 {
            // Keep the registered meter while clearing +241.
            b.actors[slot] = None;
        }
        let mut commands = BattleCommands::new(b);
        commands.set_running(true);
        commands.advance_to(0.5).unwrap();
        let m = commands.battle().timeline().meter(slot).unwrap();
        assert_eq!(
            (m.ready, m.action),
            (ready, action),
            "slot {slot} flags {bits} prep {preparing}"
        );
    }
}

fn begin(
    data: &StatsData,
    source: usize,
    id: u32,
    rank: u8,
    mode: &str,
) -> (BattleCommands, ActionId, usize) {
    let spell = data.magic(id).unwrap();
    let mut b = state(false);
    b.timeline_mut().enable_patch_precision();
    let mut learned: [BTreeMap<u32, SpellProgress>; 5] = Default::default();
    let uses = match mode {
        "near_max" => 254,
        "saturated" => 255,
        _ => 5,
    };
    learned[source].insert(
        id,
        SpellProgress {
            level: rank - 1,
            uses,
        },
    );
    b.set_party_magic(serde_json::from_value(serde_json::json!({ "learned": learned })).unwrap());
    let dst = match spell.target_mode {
        1 | 2 if source == 4 => 3,
        1 | 2 => 4,
        _ => 10,
    };
    let targets = match spell.target_mode {
        1 | 3 => SpellTargets::Single(dst),
        2 | 4 => SpellTargets::Group(b.manual_spell_targets(spell)),
        _ => unreachable!(),
    };
    let mut commands = BattleCommands::new(b);
    commands.set_running(true);
    let action = commands
        .queue_party_spell(source, spell, rank, targets)
        .unwrap();
    (commands, action, dst)
}

fn change(b: &mut BattleState, source: usize, dst: usize, spell: &MagicDefinition, mode: &str) {
    match mode {
        "ordinary" | "saturated" | "near_max" | "moving" | "edge" => {}
        "exact" => b.actor_mut_for_test(source).vitals.current.mp = spell.mp_cost,
        "low" => b.actor_mut_for_test(source).vitals.current.mp = spell.mp_cost - 1,
        "disabled" => target(b, source, 6),
        "removed" => target(b, source, 3),
        "disabled_target" => target(b, dst, 6),
        "dead_target" => target(b, dst, 2),
        "removed_target" => target(b, dst, 3),
        "hidden_target" => target(b, dst, 1),
        "barrier" => {
            b.apply_party_condition(dst, 22, true);
        }
        _ => {
            let status = match mode {
                "fast" => 12,
                "slow" => 13,
                "frozen" => 14,
                "silenced" | "silence" => 15,
                "seal" => 16,
                "asleep" => 17,
                "confused" => 18,
                "berserk" => 19,
                "hidden" => 23,
                _ => panic!("unknown mode {mode}"),
            };
            b.apply_party_condition(source, status, true);
        }
    }
}

fn scan(
    commands: &mut BattleCommands,
    action: ActionId,
    id: u32,
    source: usize,
    frame: Frame,
    context: &str,
) {
    let (now, ready, charge, rr, ar, preparing, held, handoff) = frame;
    let events = commands.advance_to(now).unwrap();
    let m = commands.battle().timeline().meter(source).unwrap();
    let ready_event = events.contains(&CommandEvent::SpellReady {
        id: action,
        source,
        spell_id: id,
    });
    assert_eq!(
        (
            m.ready,
            m.action,
            m.ready_rate,
            m.action_rate,
            m.preparing,
            m.held(),
            ready_event
        ),
        (ready, charge, rr, ar, preparing != 0, held != 0, handoff),
        "{context} t={now} events {events:?}",
    );
}

fn uses(b: &BattleState, source: usize, id: u32) -> u8 {
    b.party_magic()
        .unwrap()
        .progress(source as i32, id)
        .unwrap()
        .uses
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_CAST_ORACLE from pal3_party_casts.py"]
fn pc_party_cast_interruptions_match_x86() {
    let data = retail_stats();
    let rows = oracle().prepare;
    assert_eq!(rows.len(), 1188);
    for (id, source, rank, mode, frames, live, count, draws) in rows {
        let ctx = format!("ID {id} source {source} rank {rank} {mode}");
        let (mut commands, action, dst) = begin(&data, source, id, rank, &mode);
        for (i, frame) in frames.into_iter().enumerate() {
            if i == 1 {
                change(
                    commands.battle_mut_for_test(),
                    source,
                    dst,
                    data.magic(id).unwrap(),
                    &mode,
                );
            }
            scan(&mut commands, action, id, source, frame, &ctx);
        }
        let b = commands.battle();
        assert_eq!(commands.spell_action(action).is_ok(), live, "{ctx}");
        assert_eq!(
            (uses(b, source, id), b.rng.draws()),
            (count, draws),
            "{ctx}"
        );
    }
}

pub(super) fn snapshot(actor: &PhysicalActor) -> (i32, u8, u32) {
    let mut flags = 0u32;
    for (i, &active) in actor.poison.active.iter().enumerate() {
        flags |= u32::from(active) << i;
    }
    for (i, &turns) in actor.turn_effects.attributes.iter().enumerate() {
        if turns != 0 {
            flags |= 1 << (5 + 2 * i + usize::from(turns < 0));
        }
    }
    if let Some((status, _)) = actor.turn_effects.status {
        flags |= 1 << (status as usize - 1);
    }
    flags |= u32::from(actor.low_hp_latched) << 23;
    flags |= u32::from(actor.death_condition) << 24;
    flags |= u32::from(actor.poison_immune) << 25;
    (
        actor.vitals.current.hp,
        u8::from(actor.vitals.enabled),
        flags,
    )
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_CAST_ORACLE from pal3_party_casts.py"]
fn pc_party_cast_all_roles_and_ranks_match_x86() {
    let data = retail_stats();
    let rows = oracle().casts;
    assert_eq!(rows.len(), 3584);
    let mut owners = BTreeSet::new();
    let mut effects = 0;
    for (id, source, rank, mode, slot, frames, times, steps, actors, draws, rng) in rows {
        let ctx = format!("ID {id} source {source} rank {rank} {mode}");
        let (mut commands, action, dst) = begin(&data, source, id, rank, &mode);
        assert_eq!(dst, slot, "{ctx}");
        if mode == "ordinary" {
            assert!(owners.insert((id, source, rank)));
        }
        for frame in frames {
            scan(&mut commands, action, id, source, frame, &ctx);
        }
        commands
            .start_spell_presentation(action, timing(times))
            .unwrap();
        let (when, perturb) = if let Some(late) = mode.strip_prefix("during_") {
            (1, late)
        } else if mode == "busy_drain" {
            (1, "low")
        } else {
            (0, mode.as_str())
        };
        let mut rest = [true; ACTOR_SLOTS];
        rest[dst] = mode != "moving";
        for (i, (t, idle, start, hit, ended, mp, count)) in steps.into_iter().enumerate() {
            if i == when {
                change(
                    commands.battle_mut_for_test(),
                    source,
                    dst,
                    data.magic(id).unwrap(),
                    perturb,
                );
            }
            let step = commands
                .advance_spell_presentation(action, t, animation(idle), rest, &data)
                .unwrap_or_else(|err| panic!("{ctx} callback {i} t={t} {err:?}"));
            let b = commands.battle();
            assert_eq!(
                (
                    step.presentation.start_animation,
                    step.effect.is_some(),
                    step.presentation.ended
                ),
                (start != 0, hit != 0, ended),
                "{ctx} callback {i} t={t}",
            );
            let remaining = b.actor(source).unwrap().vitals.current.mp;
            assert_eq!(
                (remaining, uses(b, source, id)),
                (mp, count),
                "{ctx} callback {i} t={t}"
            );
            effects += usize::from(step.effect.is_some());
        }
        let b = commands.battle();
        let actual = [0, 1, 2, 3, 4, 9, 10].map(|i| snapshot(b.actor(i).unwrap()));
        assert_eq!(actual, actors, "{ctx}");
        assert_eq!((b.rng.draws(), b.rng.state()), (draws, rng), "{ctx}");
    }
    assert_eq!(owners.len(), 548);
    assert_eq!(effects, 3056);
    eprintln!("Compared 548 role/rank combinations and 3036 changed casts through 0x500220");
}
