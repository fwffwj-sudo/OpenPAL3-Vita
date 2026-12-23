//! Separate visible rows from the click-time checks at 4dce73/4dd16c/4dd490.
use super::*;
use crate::openpal3::{loaders::stats, states::magic::SpellProgress};
use fileformats::pal3::gdb::ItemDefinition;
use std::collections::BTreeMap;

type SpellMenu = (
    usize,
    String,
    Vec<(u32, u8, u8)>,
    i32,
    i32,
    i32,
    Option<i32>,
    Vec<Vec<[i32; 6]>>,
);
type ItemMenu = (usize, String, Vec<(u32, i32)>, [u8; 7], Vec<Vec<[i32; 4]>>);

#[derive(Deserialize)]
struct Theft {
    mode: String,
    seed: u32,
    available: bool,
    attempts: usize,
    notices: Vec<[i32; 3]>,
    reached: bool,
    pool: [i32; 2],
    gold: i32,
    stock: i32,
    draws: u32,
    rng: u32,
}

#[derive(Deserialize)]
struct Menus {
    spells: Vec<SpellMenu>,
    items: Vec<ItemMenu>,
    theft: Vec<Theft>,
}

fn menus() -> Menus {
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_MENU_ORACLE").unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn menu_actor(b: &mut BattleState, source: usize, mode: &str) {
    match mode {
        "removed" => target(b, source, 3),
        "disabled" => target(b, source, 6),
        "silenced" => {
            b.apply_party_condition(source, 15, true);
        }
        "sealed" => {
            b.apply_party_condition(source, 16, true);
        }
        "hidden" => {
            b.apply_party_condition(source, 23, true);
        }
        _ => {}
    }
}

#[test]
fn item_rows_keep_exhausted_pearls_and_do_not_reorder_the_main_bag() {
    let mut heal = ItemDefinition {
        id: 6201,
        category: 1,
        ..Default::default()
    };
    heal.amounts[0] = 50;
    let mut cure = ItemDefinition {
        id: 6214,
        category: 1,
        ..Default::default()
    };
    cure.conditions[0] = 2;
    let data = stats::test_data_with_items(&[
        heal,
        cure,
        ItemDefinition {
            id: 6119,
            category: 2,
            ..Default::default()
        },
        ItemDefinition {
            id: 6101,
            category: 2,
            ..Default::default()
        },
    ]);
    let mut bag = InventoryState::default();
    let original = [6214, 6119, 6101, 6201];
    for id in original {
        bag.add_stack(id, 1);
    }
    for _ in 0..3 {
        assert!(bag.pearl_uses.spend(6119));
    }
    let mut b = state(false);
    b.item_bag.load(&bag, &data);
    let rows = b.party_item_rows(&data);
    let actual = rows
        .iter()
        .map(|r| (r.page, r.item.id, r.enabled))
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            (0, 6201, true),
            (1, 6101, true),
            (1, 6119, false),
            (2, 6214, true)
        ]
    );
    assert_eq!(rows[2].remaining, Some(0));
    assert_eq!(
        b.item_bag.menu_entries().map(|r| r.0).collect::<Vec<_>>(),
        original
    );
}

#[test]
fn skill_and_magic_lists_use_live_catalog_rows_and_show_progress_before_submission() {
    let spell = |id, element: usize| {
        let mut def = MagicDefinition {
            id,
            kind: 2,
            usable_by: [true; 5],
            mp_cost: 6,
            prerequisite: -1,
            ..Default::default()
        };
        def.elements[element] = true;
        def
    };
    let data = stats::test_data_with_magic(&[spell(301, 2), spell(316, 0)]);
    let fallback = MagicState::default();
    let mut live = fallback.clone();
    assert!(live.learn(0, 316, &data));
    live.record_cast(0, 316);
    let mut b = state(false);
    b.party_magic = Some(live);
    b.apply_party_condition(0, 15, true);
    let rows = b.party_spell_rows(&data, &fallback, 0, false);
    assert_eq!(
        rows.iter().map(|r| r.spell.id).collect::<Vec<_>>(),
        [316, 301]
    );
    assert_eq!((rows[0].page, rows[0].rank, rows[0].uses), (0, 1, 1));
    assert!(rows.iter().all(|r| r.enabled));
    b.actor_mut_for_test(0).vitals.current.mp = 5;
    assert!(
        b.party_spell_rows(&data, &fallback, 0, false)
            .iter()
            .all(|r| !r.enabled)
    );
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_MENU_ORACLE from pal3_party_menu.py"]
fn pc_party_menu_spell_pages_and_submission_match_x86() {
    let data = retail_stats();
    let cases = menus().spells;
    assert_eq!(cases.len(), 65);
    let mut rows_seen = 0;
    let mut different = 0;
    for (source, mode, progress, qi, mp, wallet, gu, expected) in cases {
        let mut b = state(false);
        b.money = wallet;
        let current = &mut b.actor_mut_for_test(source).vitals.current;
        current.qi = qi;
        current.mp = mp;
        stock(&mut b, &data, GU, gu);
        menu_actor(&mut b, source, &mode);
        let mut learned: [BTreeMap<u32, SpellProgress>; 5] = Default::default();
        for (id, rank, uses) in progress {
            learned[source].insert(
                id,
                SpellProgress {
                    level: rank - 1,
                    uses,
                },
            );
        }
        let magic: MagicState =
            serde_json::from_value(serde_json::json!({ "learned": learned })).unwrap();
        b.party_magic = Some(magic);
        let fallback = MagicState::default();
        let mut pages = vec![Vec::new(); 7];
        for skill in [true, false] {
            for row in b.party_spell_rows(&data, &fallback, source, skill) {
                let def = row.spell;
                let accepted = b
                    .repeat_spell_targets(source, def, &fallback, None, [false; ACTOR_SLOTS], false)
                    .is_some();
                let page = if skill { 0 } else { row.page + 1 };
                pages[page].push([
                    def.id as i32,
                    if skill { def.qi_cost } else { def.mp_cost },
                    i32::from(row.rank),
                    i32::from(row.uses),
                    i32::from(row.enabled),
                    i32::from(accepted),
                ]);
                rows_seen += 1;
                different += usize::from(row.enabled != accepted);
            }
        }
        assert_eq!(pages, expected, "role {source}, mode {mode}");
    }
    assert_eq!((rows_seen, different), (1766, 300));
    eprintln!("Compared {rows_seen} skill and spell list rows in 65 menus");
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_MENU_ORACLE from pal3_party_menu.py"]
fn pc_party_menu_item_sort_and_submission_match_x86() {
    let data = retail_stats();
    let cases = menus().items;
    assert_eq!(cases.len(), 55);
    let mut rows_seen = 0;
    let mut different = 0;
    for (source, mode, inventory, charges, expected) in cases {
        let mut b = state(false);
        menu_actor(&mut b, source, &mode);
        let mut bag = InventoryState::default();
        for &(id, count) in &inventory {
            bag.add_stack(id, count);
        }
        for (id, n) in NATIVE_IDS.into_iter().zip(charges) {
            for _ in n..3 {
                assert!(bag.pearl_uses.spend(id));
            }
        }
        b.item_bag.load(&bag, &data);
        let mut pages = vec![Vec::new(); 3];
        for row in b.party_item_rows(&data) {
            let id = row.item.id;
            assert_eq!(row.remaining, bag.pearl_uses.remaining(id));
            let accepted =
                b.item_bag.usable_item(id) && b.party_item_targets(source, row.item).is_some();
            pages[row.page].push([
                id as i32,
                row.count,
                i32::from(row.enabled),
                i32::from(accepted),
            ]);
            rows_seen += 1;
            different += usize::from(row.enabled != accepted);
        }
        let after = b
            .item_bag
            .menu_entries()
            .map(|(id, n, _)| (id, n))
            .collect::<Vec<_>>();
        assert_eq!(after, inventory, "menu changed bag, slot {source} {mode}");
        assert_eq!(pages, expected, "slot {source} {mode}");
    }
    assert_eq!((rows_seen, different), (2855, 1475));
    eprintln!("Compared {rows_seen} item list rows in 55 menus");
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_MENU_ORACLE from pal3_party_menu.py"]
fn pc_party_menu_skill_4101_notice_and_debit_match_x86() {
    let data = retail_stats();
    let cases = menus().theft;
    assert_eq!(cases.len(), 154);
    let mut reached = 0;
    for row in cases {
        let mut b = state(false);
        let stock_before = if row.mode == "full_bag" { 99 } else { 3 };
        stock(&mut b, &data, GU, Some(stock_before));
        let pool = StealPool {
            money: if matches!(row.mode.as_str(), "no_gold" | "empty") {
                0
            } else {
                87
            },
            item_id: GU,
            item_count: if matches!(row.mode.as_str(), "no_item" | "empty") {
                0
            } else {
                5
            },
        };
        b.actor_mut_for_test(10).steal_pool = pool;
        let mut commands = BattleCommands::new(b);
        let id = commands
            .queue_party_spell(0, data.magic(4101).unwrap(), 1, SpellTargets::Single(10))
            .unwrap();
        commands.advance_to(0.).unwrap();
        commands
            .start_spell_presentation(id, timing([0.; 3]))
            .unwrap();
        commands.set_theft_notice_available(row.available);
        let b = commands.battle_mut_for_test();
        menu_actor(b, 10, &row.mode);
        if row.mode == "luck" {
            b.actor_mut_for_test(10).attributes.luck = 10;
        }
        b.rng = CombatRng::new(row.seed);
        let mut rest = [true; ACTOR_SLOTS];
        rest[10] = row.mode != "moving";
        for (elapsed, idle) in [(0., true), (1., false)] {
            let step = commands
                .advance_spell_presentation(id, elapsed, animation(idle), rest, &data)
                .unwrap();
            assert!(step.effect.is_none());
        }
        let report = commands
            .advance_spell_presentation(id, 2., animation(true), rest, &data)
            .unwrap()
            .effect
            .unwrap();
        let b = commands.battle();
        let name = format!("4101 {} seed {} pool {}", row.mode, row.seed, row.available);
        assert_eq!(report.theft.is_some(), row.reached, "{name}");
        reached += usize::from(row.reached);
        let theft = report.theft.unwrap_or_default();
        assert_eq!(report.stolen_item, theft.item);
        assert_eq!(theft.presented, !row.notices.is_empty());
        let mut notices = Vec::new();
        if theft.money > 0 {
            notices.push([1, 0, theft.money]);
        }
        if let Some((id, amount)) = theft.item {
            notices.push([0, id as i32, amount]);
        }
        assert_eq!(notices, row.notices, "{name}");
        let remaining = b.actor(10).unwrap().steal_pool;
        let money = remaining.money < pool.money;
        let item = remaining.item_count < pool.item_count;
        let attempts = usize::from(money) + usize::from(item && !(money && row.available));
        assert_eq!(attempts, row.attempts);
        assert_eq!([remaining.money, remaining.item_count], row.pool, "{name}");
        assert_eq!(
            (b.money(), b.rng().draws(), b.rng().state()),
            (row.gold, row.draws, row.rng),
            "{name}"
        );
        assert_eq!(
            b.item_bag.menu_entries().next(),
            Some((GU, row.stock, None)),
            "{name}"
        );
    }
    assert_eq!(reached, 90);
    eprintln!("Compared 154 skill 4101 callbacks including {reached} calls to 0x4f17c0");
}
