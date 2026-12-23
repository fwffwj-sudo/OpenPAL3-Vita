//! PC packet comparisons shared by party actions and the repeat controller.
use super::*;
use crate::openpal3::{
    combat::{automatic, tactics::Tactics},
    loaders::stats::StatsData,
    states::inventory::InventoryState,
};
use common::store_ext::StoreExt2;
use serde::Deserialize;
use std::collections::BTreeSet;

type Shape = (i32, [u8; ACTOR_SLOTS], bool);
type Gate = (u32, usize, u8, [u8; 2], [u32; 2], Shape);
type Manual = (u32, usize, String, usize, [u8; ACTOR_SLOTS], Shape, bool);
type Replay = (u32, usize, String, usize, bool, Shape, bool, Shape, u32, u8);
type Physical = (usize, String, bool, Shape, bool, Shape);
type Enemy = (i32, i32, bool, bool);
type Quick = (
    usize,
    String,
    u32,
    u8,
    [Enemy; 2],
    bool,
    Option<usize>,
    Option<usize>,
    u32,
    u32,
);

#[derive(Deserialize)]
struct Snapshot {
    gates: Vec<Gate>,
    manual: Vec<Manual>,
    replays: Vec<Replay>,
    physical: Vec<Physical>,
    quick: Vec<Quick>,
    backups: Vec<[u32; 5]>,
    dispatch: Vec<[u32; 6]>,
    sword: Vec<[u32; 6]>,
    combined: Vec<[u32; 6]>,
    heartbeat: Vec<serde_json::Value>,
}

fn snapshot() -> Snapshot {
    let bytes = std::fs::read(std::env::var("PAL3_REPEAT_ORACLE").unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn stats() -> StatsData {
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    StatsData::load(
        &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap(),
        &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap(),
    )
    .unwrap()
}

fn state() -> BattleState {
    let actors = std::array::from_fn(|slot| {
        (slot < 5 || slot >= 9).then(|| {
            let hp = if slot < 5 { 400 + slot as i32 } else { 900 };
            PhysicalActor::new(
                20,
                Attributes {
                    hp,
                    qi: 100,
                    mp: 1000,
                    speed: 8,
                    ..Default::default()
                },
                Resources {
                    hp,
                    qi: 100,
                    mp: 500,
                },
            )
        })
    });
    BattleState::new(actors, Opening::PartyReady, 1, 5000)
}

fn prepare(b: &mut BattleState, data: &StatsData, j: usize, id: u32, mode: &str) -> MagicState {
    let mut magic: MagicState = serde_json::from_str(r#"{"learned":[{},{},{},{},{}]}"#).unwrap();
    if mode != "unknown" {
        assert!(magic.learn(j as i32, id, data));
    }
    if mode != "no_gu" {
        let mut bag = InventoryState::default();
        bag.add_stack(GU, 1);
        b.item_bag.load(&bag, data);
    }
    match mode {
        "no_money" => b.money = 0,
        "sealed" => {
            b.apply_party_condition(j, 15, true);
        }
        "source_gone" => b.actor_mut_for_test(j).vitals.removed = true,
        "exhausted" => {
            let current = &mut b.actor_mut_for_test(j).vitals.current;
            current.qi = 0;
            current.mp = 0;
        }
        _ => {}
    }
    magic
}

fn target(b: &mut BattleState, i: usize, mode: &str) {
    match mode {
        "dead" | "partial" | "anchor" | "stale" => {
            let v = &mut b.actor_mut_for_test(i).vitals;
            v.current.hp = 0;
            v.enabled = false;
        }
        "cond23" => {
            b.apply_party_condition(i, 23, true);
        }
        "off" => b.actor_mut_for_test(i).vitals.enabled = false,
        "removed" => b.actor_mut_for_test(i).vitals.removed = true,
        "escaping" => b.actor_mut_for_test(i).escaping = true,
        "dying" => b.actor_mut_for_test(i).vitals.current.hp = 0,
        "ties" => {
            for unit in b.actors.iter_mut().flatten() {
                unit.vitals.current.hp = 128;
            }
        }
        "all_down" => {
            for unit in b.actors[5..].iter_mut().flatten() {
                unit.vitals.current.hp = 0;
                unit.vitals.enabled = false;
            }
        }
        _ => {}
    }
}

fn parts(shape: Shape) -> (Option<usize>, [bool; ACTOR_SLOTS]) {
    (usize::try_from(shape.0).ok(), shape.1.map(|on| on != 0))
}

#[test]
fn repeat_checks_the_anchor_before_considering_the_previous_group() {
    let mut b = state();
    let previous = std::array::from_fn(|i| i >= 9);
    target(&mut b, 10, "dead");
    assert_eq!(b.repeat_attack_target(None, previous, false), (None, false));
    assert_eq!(
        b.repeat_attack_target(Some(10), previous, false),
        (Some(9), true)
    );
    assert_eq!(
        b.repeat_action_targets(true, 4, Some(10), previous, false),
        (Some(9), previous)
    );
    b.actor_mut_for_test(9).escaping = true;
    assert_eq!(b.repeat_attack_target(None, previous, true), (None, true));
}

#[test]
fn quick_attack_compares_against_the_previous_single_precision_fraction() {
    let mut b = state();
    let mut set = |i, current, maximum| {
        let v = &mut b.actor_mut_for_test(i).vitals;
        v.current.hp = current;
        v.maximum.hp = maximum;
    };
    set(9, 10, 100);
    set(10, 40, 400);
    // The saved single-precision 0.1 is larger than the second exact 1/10.
    assert_eq!(b.fallback_attack_target(), Some(10));
    b.actor_mut_for_test(9).vitals.current.hp = 50;
    b.actor_mut_for_test(10).vitals.current.hp = 200;
    assert_eq!(b.fallback_attack_target(), Some(9));
}

#[test]
fn manual_revive_allows_living_members_and_only_4401_can_target_hidden_foes() {
    let mut b = state();
    let mut spell = MagicDefinition {
        id: 318,
        target_mode: 1,
        ..Default::default()
    };
    spell.conditions[24] = 2;
    target(&mut b, 4, "dead");
    assert!(b.manual_spell_targets(&spell)[..5].iter().all(|&on| on));
    spell.target_mode = 2;
    spell.conditions[24] = 0;
    assert!(!b.manual_spell_targets(&spell)[4]);
    target(&mut b, 10, "cond23");
    spell.target_mode = 3;
    spell.id = 4101;
    assert!(!b.manual_spell_targets(&spell)[10]);
    spell.id = 4401;
    assert!(b.manual_spell_targets(&spell)[10]);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_REPEAT_ORACLE from pal3_party_repeat.py"]
fn pc_party_repeat_catalog_and_manual_targets_match_x86() {
    let data = stats();
    let observed = snapshot();
    assert_eq!(observed.gates.len(), 163);
    let mut seen = BTreeSet::new();
    let mut attacks = BTreeSet::new();
    for (id, source, scope, gate, attack, auto) in observed.gates {
        let spell = data.magic(id).unwrap();
        let mut b = state();
        let magic = prepare(&mut b, &data, source, id, "ordinary");
        assert_eq!(scope, spell.target_mode);
        let valid = b.repeat_spell_targets(source, spell, &magic, None, [false; ACTOR_SLOTS], true);
        assert_eq!(gate, [u8::from(valid.is_some()); 2]);
        assert_eq!(valid.unwrap().1, parts(auto).1);
        let flags = Tactics {
            magic: true,
            skill: true,
            ..Tactics::default()
        };
        let order = automatic::select(
            &b.actors,
            source,
            None,
            [true; ACTOR_SLOTS],
            &mut CombatRng::new(1),
            &magic,
            &data,
            &b.item_bag,
            |k| b.party_extra_available(source, data.magic(k).unwrap()),
            flags,
            &automatic::AttackPriorities::default(),
        );
        let mut chosen = [0; 2];
        if let Some((automatic::Order::Cast { id, targets, .. }, _)) = order {
            let area = matches!(targets, SpellTargets::Group(_));
            chosen[usize::from(area)] = id;
            attacks.insert(id);
        } else {
            assert!(order.is_none());
        }
        assert_eq!(attack, chosen, "role {source} ID {id} attack candidates");
        seen.insert(id);
    }
    assert_eq!((seen.len(), attacks.len()), (59, 29));
    assert_eq!(observed.manual.len(), 472);
    for (id, source, mode, slot, mask, saved, accepted) in observed.manual {
        let spell = data.magic(id).unwrap();
        let mut b = state();
        target(&mut b, slot, &mode);
        let actual = b.manual_spell_targets(spell);
        assert_eq!(actual.map(u8::from), mask, "role {source} ID {id} {mode}");
        if matches!(spell.target_mode, 2 | 4) {
            assert_eq!(actual, parts(saved).1, "ID {id} manual packet");
        }
        assert!(accepted);
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_REPEAT_ORACLE from pal3_party_repeat.py"]
fn pc_party_repeat_895_spell_packets_match_x86() {
    let data = stats();
    let observed = snapshot();
    assert_eq!(observed.replays.len(), 895);
    let mut seen = BTreeSet::new();
    for (id, source, mode, slot, force, previous, allowed, expected, callback, ok) in
        observed.replays
    {
        let mut b = state();
        let magic = prepare(&mut b, &data, source, id, &mode);
        target(&mut b, slot, &mode);
        let spell = data.magic(id).unwrap();
        let (anchor, mask) = parts(previous);
        let result = b.repeat_spell_targets(source, spell, &magic, anchor, mask, force);
        assert_eq!(result, allowed.then(|| parts(expected)), "ID {id} {mode}");
        if allowed {
            assert_eq!(callback, if spell.kind == 0 { 0x514d60 } else { 0x514870 });
            assert_eq!(ok, 1);
        } else {
            assert_eq!(expected, previous);
            assert_eq!(callback, 0x513fd0);
        }
        seen.insert(id);
    }
    assert_eq!(seen.len(), 59);
}

#[test]
#[ignore = "requires PAL3_REPEAT_ORACLE from pal3_party_repeat.py"]
fn pc_party_repeat_and_quick_attack_targets_match_x86() {
    let observed = snapshot();
    assert_eq!(observed.physical.len(), 70);
    for (source, mode, force, before, rebuild, expected) in observed.physical {
        let mut b = state();
        b.actor_mut_for_test(9).vitals.current.hp = 70;
        b.actor_mut_for_test(10).vitals.current.hp = 80;
        target(&mut b, 10, &mode);
        if mode == "summon" {
            b.actors[5] = b.actors[9].clone();
            b.actor_mut_for_test(5).vitals.current.hp = 8;
        }
        let (anchor, mask) = parts(before);
        let result = b.repeat_attack_target(anchor, mask, force);
        assert_eq!(
            result,
            (parts(expected).0, rebuild),
            "repeat role {source} {mode}"
        );
    }
    assert_eq!(observed.quick.len(), 570);
    for (source, mode, seed, save, enemies, found, sent, backup, draws, end) in observed.quick {
        let mut b = state();
        b.rng = CombatRng::new(seed);
        for (i, &(hp, maximum, enabled, removed)) in enemies.iter().enumerate() {
            let v = &mut b.actor_mut_for_test(9 + i).vitals;
            v.current.hp = hp;
            v.maximum.hp = maximum;
            v.enabled = enabled;
            v.removed = removed;
        }
        let actual = b.fallback_attack_target();
        assert_eq!(actual.is_some(), found, "quick role {source} {mode}");
        if save == 1 {
            assert_eq!(actual, backup, "quick role {source} {mode} seed {seed}");
        }
        if sent.is_some() {
            assert_eq!(actual, sent);
        }
        assert_eq!(
            (b.rng.draws(), b.rng.state()),
            (draws, end),
            "quick {mode} seed {seed}"
        );
    }
    // Independently confirm switch routes and counts. The controller and
    // backup copy are exercised natively by pal3_party_repeat.py.
    assert_eq!(observed.heartbeat.len(), 40);
    assert_eq!(observed.dispatch.len(), 16);
    assert_eq!(observed.backups.len(), 80);
    assert_eq!(observed.sword.len(), 24);
    assert_eq!(observed.combined.len(), 10);
    for [op, _, callback, actual, _, _] in observed.sword.into_iter().chain(observed.combined) {
        assert!(matches!(op, 0x10d | 0x10e));
        assert_eq!((callback, actual), (0x513fd0, 0x103));
    }
}
