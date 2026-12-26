//! Native selection and committed-callback probes. Input is generated locally
//! by tools/pal3_party_admission.py and contains no game assets or save data.
use super::*;
use crate::openpal3::{
    combat::{
        casting::{SpellAnimationSignals, SpellTiming},
        commands::{BattleCommands, CommandEvent},
    },
    loaders::stats::StatsData,
    states::{
        inventory::InventoryState,
        persistent_state::{PAL3_APP_NAME, PersistentState},
    },
};
use common::store_ext::StoreExt2;
use serde::Deserialize;
use std::collections::BTreeSet;

#[path = "party_cast_tests.rs"]
mod party_cast_tests;
#[path = "party_entry_tests.rs"]
mod party_entry_tests;
#[path = "party_menu_tests.rs"]
mod party_menu_tests;
#[path = "party_range_tests.rs"]
mod party_range_tests;
#[path = "party_recovery_tests.rs"]
mod party_recovery_tests;
#[path = "party_technique_tests.rs"]
mod party_technique_tests;

type Mask = [u8; ACTOR_SLOTS];
type Group = (u32, usize, Vec<u8>, Mask, (i32, Mask, bool), bool);
type Ingredient = (u32, Option<i32>, u8, u8, bool, Option<i32>);
type Charge = (String, u32, Vec<(u32, i32)>, [u8; 8], usize, [u8; 8]);
type Skill = (u32, usize, String, [f32; 3], [u8; 3], i32, i32, Option<i32>);

#[derive(Deserialize)]
struct Oracle {
    gates: Vec<(u32, usize, Vec<u8>)>,
    group_masks: Vec<Group>,
    anchor_checks: Vec<(u8, i32, Vec<usize>, bool)>,
    ingredients: Vec<Ingredient>,
    wallet: Vec<(u32, usize, i32, usize, i32, u8)>,
    charges: Vec<Charge>,
    edited_save: Vec<(u32, [u8; 8], u8, [u8; 8])>,
    skills: Vec<Skill>,
    items: Vec<(u32, String, [f32; 3], u8)>,
}

fn retail_stats() -> StatsData {
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    StatsData::load(
        &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap(),
        &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap(),
    )
    .unwrap()
}

fn load() -> (StatsData, Oracle) {
    let bytes = std::fs::read(std::env::var("PAL3_ADMISSION_ORACLE").unwrap()).unwrap();
    (retail_stats(), serde_json::from_slice(&bytes).unwrap())
}

fn state(wide: bool) -> BattleState {
    let actors = std::array::from_fn(|slot| {
        (wide || slot < 5 || slot >= 9).then(|| {
            PhysicalActor::new(
                20,
                Attributes {
                    hp: 10_000,
                    qi: 100,
                    mp: 1000,
                    attack: 80,
                    defense: 30,
                    speed: 8,
                    luck: 1,
                    ..Default::default()
                },
                Resources {
                    hp: 3000,
                    qi: 100,
                    mp: 500,
                },
            )
        })
    });
    BattleState::new(actors, Opening::PartyReady, 1, 5000)
}

fn stock(b: &mut BattleState, data: &StatsData, id: u32, count: Option<i32>) {
    let mut bag = InventoryState::default();
    if let Some(n) = count {
        bag.add_stack(id, n);
    }
    b.item_bag.load(&bag, data);
}

fn target(b: &mut BattleState, slot: usize, mode: u8) {
    match mode {
        0 => {}
        1 => {
            b.apply_party_condition(slot, 23, true);
        }
        2 => {
            b.apply_party_condition(slot, 25, true);
            b.actor_mut_for_test(slot).vitals.enabled = false;
        }
        3 => b.actor_mut_for_test(slot).vitals.removed = true,
        4 => b.actor_mut_for_test(slot).escaping = true,
        5 => b.actor_mut_for_test(slot).vitals.current.hp = 0,
        6 => b.actor_mut_for_test(slot).vitals.enabled = false,
        7 => b.actors[slot] = None,
        _ => panic!("unknown target mode {mode}"),
    }
}

#[test]
fn packet_anchor_is_an_index_not_a_liveness_test() {
    let mut b = state(false);
    assert!(b.packet_has_target(Some(5), [false; ACTOR_SLOTS]));
    assert!(!b.packet_has_target(Some(ACTOR_SLOTS), [false; ACTOR_SLOTS]));
    let mask = std::array::from_fn(|i| i >= 9);
    target(&mut b, 9, 3);
    target(&mut b, 10, 4);
    assert!(!b.packet_has_target(None, mask));
    assert!(b.packet_has_target(Some(9), mask));
    b.actor_mut_for_test(10).escaping = false;
    target(&mut b, 10, 5);
    assert!(b.packet_has_target(None, mask));
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_ADMISSION_ORACLE from pal3_party_admission.py"]
fn pc_party_admission_status_and_resource_gates_match_x86() {
    let (data, oracle) = load();
    assert_eq!(oracle.gates.len(), 458);
    let mut ids = BTreeSet::new();
    for (id, source, allowed) in oracle.gates {
        assert_eq!(allowed.len(), 34);
        ids.insert(id);
        let mut magic: MagicState =
            serde_json::from_str(r#"{"learned":[{},{},{},{},{}]}"#).unwrap();
        let spell = data.magic(id);
        if spell.is_some() {
            assert!(magic.learn(source as i32, id, &data));
        }
        for (scenario, expected) in allowed.into_iter().enumerate() {
            let mut b = state(false);
            let (ingredient, count) = if spell.is_some() {
                (GU, 1)
            } else {
                (id, i32::from(scenario != 31))
            };
            stock(&mut b, &data, ingredient, Some(count));
            match scenario {
                1..=26 => {
                    b.apply_party_condition(source, scenario, true);
                }
                27 => target(&mut b, source, 6),
                28 => target(&mut b, source, 3),
                29 => target(&mut b, source, 4),
                30 => target(&mut b, source, 5),
                31 | 32 => {
                    if let Some(def) = spell {
                        let res = &mut b.actor_mut_for_test(source).vitals.current;
                        let debit = i32::from(scenario == 31);
                        if def.kind == 0 {
                            res.qi = def.qi_cost - debit;
                        } else {
                            res.mp = def.mp_cost - debit;
                        }
                    }
                }
                // The last PC case clears action-profile preferences. These
                // preferences are consulted outside 0x4f7500.
                0 | 33 => {}
                _ => unreachable!(),
            }
            let empty = [false; ACTOR_SLOTS];
            let result = if let Some(def) = spell {
                b.repeat_spell_targets(source, def, &magic, None, empty, false)
                    .is_some()
            } else {
                let item = data.item(id).unwrap();
                let repeat = b.repeat_item_targets(source, item, None, empty, false);
                assert_eq!(
                    b.party_item_targets(source, item).is_some(),
                    repeat.is_some()
                );
                b.item_bag.usable_item(id) && repeat.is_some()
            };
            assert_eq!(
                result,
                expected != 0,
                "source {source}, ID {id}, scenario {scenario}"
            );
        }
    }
    assert_eq!(ids.len(), 118);
    assert_eq!(oracle.wallet.len(), 398);
    for (id, source, level, count, money, allowed) in oracle.wallet {
        let mut b = state(false);
        b.money = money;
        b.actor_mut_for_test(0).level = level;
        for slot in (0..5).filter(|&i| i != source).take(5 - count) {
            target(&mut b, slot, if slot % 2 == 1 { 6 } else { 3 });
        }
        assert_eq!(
            b.party_extra_available(source, data.magic(id).unwrap()),
            allowed != 0,
            "ID {id}, level {level}, count {count}, gold {money}"
        );
    }
    eprintln!("Compared 458 role/action pairs x 34 gates and 398 wallet boundaries");
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_ADMISSION_ORACLE from pal3_party_admission.py"]
fn pc_party_admission_group_masks_and_anchors_match_x86() {
    let (data, oracle) = load();
    assert_eq!(oracle.group_masks.len(), 2992);
    let mut ids = BTreeSet::new();
    for (id, source, modes, lit, saved, accepted) in oracle.group_masks {
        let mut b = state(true);
        let first = if modes.len() == 5 { 0 } else { 5 };
        for (i, &mode) in modes.iter().enumerate() {
            target(&mut b, first + i, mode);
        }
        let mask = if let Some(spell) = data.magic(id) {
            b.manual_spell_targets(spell)
        } else {
            b.party_item_targets(source, data.item(id).unwrap())
                .unwrap_or_default()
        };
        assert_eq!(mask.map(u8::from), lit, "ID {id}, {modes:?}");
        if id == 4401 {
            // Single-target visibility is the union of all six valid hovers.
            assert_eq!(mask.contains(&true), accepted);
        } else {
            assert_eq!((saved.0, saved.1), (-1, lit));
            assert_eq!(
                b.packet_has_target(None, mask),
                accepted,
                "ID {id}, {modes:?}"
            );
        }
        ids.insert(id);
    }
    assert_eq!(ids.len(), 40);
    assert_eq!(oracle.anchor_checks.len(), 256);
    for (mode, anchor, members, accepted) in oracle.anchor_checks {
        let mut b = state(false);
        target(&mut b, 10, mode);
        let mask = std::array::from_fn(|i| members.contains(&i));
        assert_eq!(
            b.packet_has_target(usize::try_from(anchor).ok(), mask),
            accepted
        );
    }
    eprintln!("Compared 2992 manual selections and 256 packet-anchor checks");
}

// Native 0xbfdb70[0] has no item. The save stores water, fire, wind,
// thunder, earth, five-poison and sacred pearl in this order.
const NATIVE_IDS: [u32; 7] = [6121, 6122, 6119, 6120, 6123, 6125, 6124];
const ID_ORDER: [u32; 8] = [6114, 6119, 6120, 6121, 6122, 6123, 6124, 6125];

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_ADMISSION_ORACLE from pal3_party_admission.py"]
fn pc_party_admission_inventory_save_and_reacquisition_match_x86() {
    let (data, oracle) = load();
    assert_eq!(oracle.charges.len(), 97);
    let mut save = PersistentState::new(PAL3_APP_NAME.into());
    let mut mirror = BattleBag::default();
    for (tag, id, rows, bytes, size, usable) in oracle.charges {
        match tag.as_str() {
            "new" => {}
            "add" => assert!(save.add_item(id as i32, 1, &data)),
            "stack" => assert!(save.add_item(id as i32, 3, &data)),
            "remove" => assert!(save.remove_item(id as i32, &data)),
            "spend" | "empty" => {
                let expected = tag == "spend";
                assert_eq!(mirror.spend_attack_item(id), expected);
                assert_eq!(save.spend_attack_item(id), expected);
                assert_eq!(ID_ORDER.map(|k| u8::from(mirror.usable_item(k))), usable);
            }
            _ => panic!("unexpected item lifecycle action {tag}"),
        }
        // Persist through the port's serializer. Compare the semantic rows
        // and counters of the same native save-load after each operation.
        save = serde_json::from_slice(&serde_json::to_vec(&save).unwrap()).unwrap();
        let bag = save.inventory();
        mirror.load(bag, &data);
        assert_eq!(bytes[0], 3);
        for (i, k) in NATIVE_IDS.into_iter().enumerate() {
            assert_eq!(
                bag.pearl_uses.remaining(k),
                Some(bytes[i + 1]),
                "{tag} {id} -> {k}"
            );
        }
        assert_eq!(bag.pearl_uses.remaining(6114), None);
        let actual: Vec<_> = bag.stacks().iter().map(|s| (s.id, s.count)).collect();
        assert_eq!(actual, rows, "{tag} {id}");
        assert_eq!(size, 7217 + 12 * rows.len());
        assert_eq!(
            ID_ORDER.map(|k| u8::from(mirror.usable_item(k))),
            usable,
            "{tag} {id}"
        );
    }
    assert_eq!(oracle.edited_save.len(), 56);
    for (id, before, gate, after) in oracle.edited_save {
        let counters = ID_ORDER[1..]
            .iter()
            .map(|k| before[1 + NATIVE_IDS.iter().position(|n| n == k).unwrap()])
            .collect::<Vec<_>>();
        let mut bag: InventoryState = serde_json::from_value(
            serde_json::json!({"stacks": [{"id": id, "count": 1}], "pearl_uses": counters}),
        )
        .unwrap();
        mirror.load(&bag, &data);
        assert_eq!(mirror.usable_item(id), gate != 0);
        assert_eq!(bag.pearl_uses.spend(id), gate != 0);
        assert_eq!(after[0], before[0]);
        for (i, k) in NATIVE_IDS.into_iter().enumerate() {
            assert_eq!(bag.pearl_uses.remaining(k), Some(after[i + 1]));
        }
    }
    assert_eq!(oracle.ingredients.len(), 35);
    for (id, count, ok, thrown, paid, after) in oracle.ingredients {
        let mut b = state(false);
        let mut save = PersistentState::new(PAL3_APP_NAME.into());
        if let Some(n) = count {
            assert!(save.add_item(GU as i32, n, &data));
        }
        b.item_bag.load(save.inventory(), &data);
        let spell = data.magic(id).unwrap();
        assert_eq!(b.party_extra_available(3, spell), ok != 0);
        assert_eq!(b.item_bag.usable_item(GU), thrown != 0);
        assert_eq!(b.item_bag.consume_ingredient(GU), paid);
        if paid {
            save.consume_battle_item(GU);
        }
        assert_eq!(b.item_bag.ingredient_present(GU), after.is_some());
        assert_eq!(b.item_bag.usable_item(GU), after.is_some_and(|n| n > 0));
        assert_eq!(save.inventory().contains(GU), after.is_some());
        assert_eq!(save.inventory().quantity(GU), after.unwrap_or(0));
    }
    eprintln!("Compared 97 save/reloads, 56 counter cases and 35 ingredient boundaries");
}

fn timing([first_visual, second_visual, effect]: [f32; 3]) -> SpellTiming {
    SpellTiming {
        first_visual,
        second_visual,
        effect,
    }
}

fn animation(actor_idle: bool) -> SpellAnimationSignals {
    SpellAnimationSignals {
        group_valid: true,
        actor_idle,
        aborted: false,
    }
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_ADMISSION_ORACLE from pal3_party_admission.py"]
fn pc_party_admission_committed_skills_match_x86() {
    let (data, oracle) = load();
    assert_eq!(oracle.skills.len(), 260);
    let mut ids = BTreeSet::new();
    for (id, source, mode, times, markers, gold, qi, remaining) in oracle.skills {
        let mut b = state(false);
        stock(&mut b, &data, GU, Some(3));
        let spell = data.magic(id).unwrap();
        let targets = match spell.target_mode {
            1 => SpellTargets::Single(4),
            3 => SpellTargets::Single(10),
            2 | 4 => SpellTargets::Group(b.manual_spell_targets(spell)),
            _ => unreachable!(),
        };
        let mut commands = BattleCommands::new(b);
        let action = commands
            .queue_party_spell(source, spell, 1, targets)
            .unwrap();
        let events = commands.advance_to(0.).unwrap();
        assert!(events.contains(&CommandEvent::SpellReady {
            id: action,
            source,
            spell_id: id
        }));
        commands
            .start_spell_presentation(action, timing(times))
            .unwrap();
        let b = commands.battle_mut_for_test();
        match mode.as_str() {
            "ordinary" | "late" => {}
            "money" => b.money = 1,
            "missing" => stock(b, &data, GU, None),
            "qi" => b.actor_mut_for_test(source).vitals.current.qi = 0,
            "disabled" | "return" => b.actor_mut_for_test(source).vitals.enabled = false,
            "removed" => b.actor_mut_for_test(source).vitals.removed = true,
            "silenced" => {
                b.apply_party_condition(source, 15, true);
            }
            "asleep" => {
                b.apply_party_condition(source, 17, true);
            }
            _ => panic!("unknown skill perturbation {mode}"),
        }
        let mut actual = [0; 3];
        let mut consumed = None;
        for (phase, elapsed) in [0., times[2], times[2] + 1.].into_iter().enumerate() {
            if phase == 1 && matches!(mode.as_str(), "return" | "late") {
                commands
                    .battle_mut_for_test()
                    .actor_mut_for_test(source)
                    .vitals
                    .enabled = mode == "return";
            }
            let step = commands
                .advance_spell_presentation(
                    action,
                    elapsed,
                    animation(phase != 1),
                    [true; ACTOR_SLOTS],
                    &data,
                )
                .unwrap();
            assert_eq!(
                step.presentation.start_animation,
                phase == 0,
                "ID {id} {mode}"
            );
            actual[phase] = u8::from(step.effect.is_some());
            if let Some(effect) = step.effect {
                consumed = effect.consumed_item;
            }
            if step.presentation.ended {
                break;
            }
        }
        let b = commands.battle_mut_for_test();
        assert_eq!(actual, markers, "ID {id} {mode}");
        assert_eq!(b.money(), gold, "ID {id} {mode}");
        assert_eq!(
            b.actor(source).unwrap().vitals.current.qi,
            qi,
            "ID {id} {mode}"
        );
        assert_eq!(
            consumed,
            (remaining == Some(2)).then_some(GU),
            "ID {id} {mode}"
        );
        for _ in 0..remaining.unwrap_or(0) {
            assert!(b.item_bag.consume_ingredient(GU), "ID {id} {mode}");
        }
        assert!(!b.item_bag.ingredient_present(GU));
        ids.insert(id);
    }
    assert_eq!(ids.len(), 26);
    eprintln!("Compared 260 skill callbacks across 26 skills after queueing and group creation");
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_ADMISSION_ORACLE from pal3_party_admission.py"]
fn pc_party_admission_committed_items_match_x86() {
    let (data, oracle) = load();
    assert_eq!(oracle.items.len(), 177);
    let mut ids = BTreeSet::new();
    for (id, mode, times, fired) in oracle.items {
        let mut b = state(false);
        let mut bag = InventoryState::default();
        bag.add_stack(id, 1);
        let pearl = bag.pearl_uses.remaining(id).is_some();
        if pearl {
            assert!(bag.pearl_uses.spend(id));
            assert!(bag.pearl_uses.spend(id));
        }
        b.item_bag.load(&bag, &data);
        let item = data.item(id).unwrap();
        let selected = match item.use_scope {
            1 => Some(4),
            3 => Some(10),
            4 => None,
            _ => unreachable!(),
        };
        let mut commands = BattleCommands::new(b);
        let action = commands.queue_party_item(0, item, selected).unwrap();
        assert!(commands.battle().item_bag.usable_item(id));
        let events = commands.advance_to(0.).unwrap();
        assert!(events.contains(&CommandEvent::AttackItemSpent {
            source: 0,
            item_id: id
        }));
        assert!(events.contains(&CommandEvent::SpellReady {
            id: action,
            source: 0,
            spell_id: id
        }));
        assert!(!commands.battle().item_bag.usable_item(id));
        assert_eq!(commands.battle().item_bag.has_party_item(id), pearl);
        commands
            .start_spell_presentation(action, timing(times))
            .unwrap();
        match mode.as_str() {
            "normal" => {}
            "disabled" => {
                commands
                    .battle_mut_for_test()
                    .actor_mut_for_test(0)
                    .vitals
                    .enabled = false
            }
            "sealed" => {
                commands
                    .battle_mut_for_test()
                    .apply_party_condition(0, 16, true);
            }
            _ => panic!("unknown item perturbation {mode}"),
        }
        let mut actual = 0;
        for (phase, elapsed) in [0., times[2], times[2] + 1.].into_iter().enumerate() {
            let step = commands
                .advance_cast_with_visual(
                    action,
                    elapsed,
                    animation(true),
                    [true; ACTOR_SLOTS],
                    &data,
                    |_| pearl && phase == 0,
                )
                .unwrap();
            assert_eq!(
                step.presentation.start_animation,
                phase == 0,
                "ID {id} {mode}"
            );
            if phase == 0 {
                assert!(step.effect.is_none(), "ID {id} {mode}");
            }
            actual += u8::from(step.effect.is_some());
            if step.presentation.ended {
                break;
            }
        }
        assert_eq!(actual, fired, "ID {id} {mode}");
        assert!(!commands.battle().item_bag.usable_item(id));
        ids.insert(id);
    }
    assert_eq!(ids.len(), 59);
    eprintln!("Compared 177 committed item callbacks and dispatch debits");
}
