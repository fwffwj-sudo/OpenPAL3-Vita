use super::*;
use crate::openpal3::{
    asset_manager::AssetManager,
    loaders::{scn_loader::scn_load_from_file, stats::test_data_with_items},
    scene::alpha_test_factory,
};
use fileformats::pal3::gdb::ItemDefinition;
use std::{collections::HashSet, rc::Rc};

fn bag(state: &PersistentState) -> Vec<(u32, i32)> {
    state
        .inventory()
        .stacks()
        .iter()
        .map(|s| (s.id, s.count))
        .collect()
}

fn assets() -> AssetManager {
    AssetManager::new(
        alpha_test_factory(),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    )
}

#[test]
fn reject_bad_quantities_and_missing_rows_without_partial_payment() {
    let data = test_data_with_items(&[(1, 50), (2, 80), (3, -1), (4, 0)].map(|(id, price)| {
        ItemDefinition {
            id,
            price,
            category: 1,
            ..Default::default()
        }
    }));
    let config = DealConfig::parse(
        "Begin,sec1\nST $0&\nProp\nItem_ID $1&\nItem_ID $1&\nItem_ID $99&\nItem_ID $3&\nItem_ID $4&\n#\nEnd\nItem_ID $2&",
    );
    let mut state = PersistentState::new("shop".into());
    state.add_money(5000);
    assert_eq!(Mode::Supplies.rows(&config, &data, &state), [1, 4]);
    for (id, n) in [(1, 0), (1, -1), (1, 100), (2, 1), (3, 1), (99, 1)] {
        let mut cart = DealCart::default();
        cart.add(id, n);
        assert_eq!(
            Mode::Supplies.settle(&cart, &config, &data, &mut state, -1),
            None
        );
        assert_eq!((state.money(), bag(&state)), (5000, vec![]));
    }
    let mut order = Order::open(config, &data, &state).unwrap();
    order.quantity = 99;
    assert!(order.stage(&state, &data, 1));
    assert!(!order.stage(&state, &data, 1));
    order.reset();
    assert_eq!((state.money(), bag(&state)), (5000, vec![]));
    order.quantity = 99;
    assert!(order.stage(&state, &data, 1));
    assert!(order.stage(&state, &data, 4));
    assert!(order.checkout(&mut state, &data, -1));
    assert!(!order.checkout(&mut state, &data, -1));
    assert!(!order.stage(&state, &data, 1));
    assert_eq!((state.money(), bag(&state)), (50, vec![(1, 99), (4, 1)]));
    order.switch(Mode::Sell);
    order.quantity = 99;
    assert!(order.stage(&state, &data, 1));
    state.add_money(i32::MAX - 50);
    assert!(!order.checkout(&mut state, &data, -1));
    assert_eq!(
        (state.money(), bag(&state)),
        (i32::MAX, vec![(1, 99), (4, 1)])
    );
    state.add_money(1 - i32::MAX);
    assert!(order.checkout(&mut state, &data, -1));
    assert_eq!((state.money(), bag(&state)), (2476, vec![(4, 1)]));
}

#[test]
fn protected_categories_cannot_be_sold_even_by_a_stale_order() {
    for (id, category) in [
        (6119, 2),
        (6125, 2),
        (6427, 2),
        (6408, 3),
        (6413, 3),
        (6427, 3),
        (8146, 7),
        (8149, 11),
        (8152, 10),
        (1, 6),
    ] {
        let item = ItemDefinition {
            id,
            price: 101,
            category,
            ..Default::default()
        };
        assert_eq!(sale_price(&item), None);
        let data = test_data_with_items(&[item]);
        let mut state = PersistentState::new("shop".into());
        state.inventory_mut().add_stack(id, 1);
        let mut cart = DealCart::default();
        cart.add(id, 1);
        assert_eq!(
            Mode::Sell.settle(&cart, &DealConfig::default(), &data, &mut state, -1),
            None
        );
        assert_eq!((state.money(), bag(&state)), (0, vec![(id, 1)]));
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; Q01 drugstore and a temporary save"]
fn shipped_q01_drugstore_preserves_order_through_exit_and_reload() {
    let assets = assets();
    let data = assets.stats_data();
    let sce = assets.load_sce("Q01");
    let path = r"DealScript\dragShop\q01drag.txt";
    for (sub, proc) in [("bn03", 1401), ("bn03a", 1402)] {
        let scn = scn_load_from_file(
            assets.vfs(),
            format!("/scene/Q01/{sub}.scn"),
            GameType::PAL3,
        );
        let npc = scn.roles.iter().find(|r| r.index == 11).unwrap();
        assert_eq!((npc.name.as_str(), npc.sce_proc_id), ("223", proc));
        let inst = &sce.procs[&proc].inst;
        assert_eq!(inst.len(), 38);
        assert_eq!(&inst[0..2], &100u16.to_le_bytes());
        assert_eq!(&inst[6..37], path.as_bytes());
    }
    let config = DealConfig::parse(&assets.shop_config(path).unwrap());
    assert_eq!(
        (
            config.merchant_name.as_str(),
            config.merchant_id,
            config.st,
            config.dk
        ),
        ("方驰海", 1403, 0, 0)
    );
    let ids = [6201, 6205, 6211, 6225, 6226, 6227, 6228, 6229];
    assert_eq!(
        ids.map(|id| data.item(id).unwrap().price),
        [50, 80, 700, 60, 60, 60, 60, 60]
    );
    let mut state = PersistentState::new("OpenPAL3".into());
    state.set_scene_name("Q01".into(), "bn03".into());
    state.inventory_mut().add_stack(6226, 4);
    state.inventory_mut().add_stack(6205, 2);
    state.add_money(1129);
    let before = bag(&state);
    let mut order = Order::open(config.clone(), &data, &state).unwrap();
    assert_eq!(order.mode.rows(&config, &data, &state), ids);
    for id in ids.into_iter().rev() {
        assert!(order.stage(&state, &data, id));
    }
    assert!(!order.checkout(&mut state, &data, -1));
    assert_eq!((state.money(), bag(&state)), (1129, before.clone()));
    state.add_money(1);
    assert!(order.checkout(&mut state, &data, -1));
    assert_eq!(
        (state.money(), bag(&state)),
        (
            0,
            vec![
                (6226, 5),
                (6205, 3),
                (6201, 1),
                (6211, 1),
                (6225, 1),
                (6227, 1),
                (6228, 1),
                (6229, 1)
            ]
        )
    );
    drop(order);
    let dir = std::env::temp_dir().join(format!(
        "pal3-shop-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir(&dir).unwrap();
    let slot = dir.join("0.json");
    state.save_to_path(&slot).unwrap();
    let mut restored = PersistentState::load_from_path("OpenPAL3", &slot).unwrap();
    std::fs::remove_file(&slot).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!((restored.money(), bag(&restored)), (0, bag(&state)));
    let mut order = Order::open(config, &data, &restored).unwrap();
    order.switch(Mode::Sell);
    for id in ids {
        assert!(order.stage(&restored, &data, id));
    }
    assert!(order.checkout(&mut restored, &data, -1));
    assert_eq!((restored.money(), bag(&restored)), (565, before));
    for (id, price) in [
        (80002, 65),
        (6509, 1),
        (6516, 1),
        (6522, 1),
        (6523, 1),
        (6527, 1),
    ] {
        assert_eq!(data.item(id).unwrap().price, price);
        for qty in [1, 2, 99] {
            let money = restored.money();
            restored.inventory_mut().add_stack(id, qty);
            order.quantity = qty;
            assert!(order.stage(&restored, &data, id));
            assert!(order.checkout(&mut restored, &data, -1));
            assert_eq!(restored.money(), money + qty * (price / 2));
            assert_eq!(restored.inventory().quantity(id), 0);
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; PAL3 scene entry procedures"]
fn shipped_ordinary_shops_resolve_all_51_calls_and_36_configs() {
    let assets = assets();
    let data = assets.stats_data();
    let state = PersistentState::new("shop".into());
    let mut paths = HashSet::new();
    let mut trials = 0;
    let mut outcomes = [0usize; 4];
    let mut ids = HashSet::new();
    let (mut calls, mut rows) = (0, 0);
    for scene in (1..=17)
        .map(|i| format!("Q{i:02}"))
        .chain(["M06", "T01", "T02"].map(String::from))
    {
        let sce = assets.load_sce(&scene);
        for proc in sce
            .procs
            .values()
            .filter(|p| p.inst.starts_with(&100u16.to_le_bytes()))
        {
            let size = u16::from_le_bytes(proc.inst[4..6].try_into().unwrap()) as usize;
            let path = std::str::from_utf8(&proc.inst[6..6 + size])
                .unwrap()
                .trim_end_matches('\0');
            calls += 1;
            if !paths.insert(path.to_ascii_lowercase()) {
                continue;
            }
            let config = DealConfig::parse(&assets.shop_config(path).unwrap());
            assert!(!config.merchant_name.is_empty(), "{path}");
            if config.dk != 0 {
                for tier in 0..5 {
                    for previous in [0, config.patience - 1] {
                        for seed in [
                            0u32,
                            1,
                            42,
                            71,
                            142,
                            213,
                            284,
                            923,
                            1846,
                            12345,
                            i32::MAX as u32,
                            u32::MAX,
                        ] {
                            let mut fallback = DealRng::seeded(seed.wrapping_add(1));
                            let result = config
                                .bargain(tier, previous, &mut DealRng::seeded(seed), &mut || {
                                    fallback.next15()
                                })
                                .unwrap();
                            outcomes[match result {
                                BargainOutcome::Refused => 0,
                                BargainOutcome::Accepted => 1,
                                BargainOutcome::Forced => 2,
                                BargainOutcome::Harsh => 3,
                            }] += 1;
                        }
                    }
                }
            }
            for (mode, stock) in [(Mode::Gear, &config.equip), (Mode::Supplies, &config.prop)] {
                let items = mode.rows(&config, &data, &state);
                assert_eq!(
                    items.iter().map(|&id| id as i32).collect::<Vec<_>>(),
                    *stock,
                    "{path}"
                );
                if !items.is_empty() {
                    let singles = items
                        .iter()
                        .flat_map(|&id| [1, 2, 99].map(|n| vec![(id, n)]));
                    let whole = items.iter().map(|&id| (id, 1)).collect::<Vec<_>>();
                    for lines in singles.chain([whole]) {
                        let mut cart = DealCart::default();
                        for &(id, n) in lines.iter().rev() {
                            cart.add(id, n);
                        }
                        let base: i32 = lines
                            .iter()
                            .map(|&(id, n)| n * data.item(id).unwrap().price)
                            .sum();
                        let tiers = if mode == Mode::Gear && config.dk != 0 {
                            5
                        } else {
                            0
                        };
                        for tier in -1..tiers {
                            let price = if tier == -1 {
                                base
                            } else {
                                base * (5 + tier) / 10
                            };
                            for cash in [price, price - 1] {
                                let mut account = state.clone();
                                account.add_money(cash);
                                let paid = mode.settle(&cart, &config, &data, &mut account, tier);
                                if cash == price {
                                    assert_eq!(paid, Some(price), "{path} {tier}");
                                    assert_eq!(account.money(), 0);
                                    assert_eq!(bag(&account), lines);
                                } else {
                                    assert_eq!(paid, None, "{path} {tier}");
                                    assert_eq!(account.money(), cash);
                                    assert!(bag(&account).is_empty());
                                }
                                trials += 1;
                            }
                        }
                    }
                }
                rows += items.len();
                ids.extend(items);
            }
            assert!(Order::open(config, &data, &state).is_some(), "{path}");
        }
    }
    assert_eq!((calls, paths.len(), rows, ids.len()), (51, 36, 503, 204));
    assert_eq!(trials, 7672);
    assert_eq!(outcomes, [235, 928, 235, 402]);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; compare the complete PAL3 GDB sale matrix"]
fn shipped_sale_matrix_matches_all_retail_categories() {
    let data = assets().stats_data();
    let mut free = vec![];
    let mut rejected = vec![];
    let mut sales = 0;
    let mut groups = [0; 6];
    for item in data.items() {
        let Some(unit) = sale_price(item) else {
            rejected.push(item.id);
            continue;
        };
        groups[match item.category {
            1 => 0,
            3 => 1,
            2 => 2,
            5 | 12 => 3,
            4 => 4,
            7..=11 => 5,
            _ => panic!("bad category"),
        }] += 1;
        if unit == 0 {
            free.push(item.id);
        }
        for n in [1, 2, 99] {
            let mut state = PersistentState::new("shop".into());
            state.inventory_mut().add_stack(item.id, n);
            let mut cart = DealCart::default();
            cart.add(item.id, n);
            let total = (item.price / 2) * n;
            assert_eq!(
                Mode::Sell.settle(&cart, &DealConfig::default(), &data, &mut state, -1),
                Some(total)
            );
            assert_eq!((state.money(), bag(&state)), (total, vec![]));
            sales += 1;
        }
    }
    assert_eq!(groups, [34, 20, 18, 37, 30, 220]);
    assert_eq!((rejected.len(), sales), (49, 1077));
    rejected.retain(|&id| data.item(id).unwrap().price > 0);
    assert_eq!(rejected, [6408]);
    free.sort_unstable();
    assert_eq!(
        free,
        [
            6509, 6516, 6522, 6523, 6527, 6601, 6602, 6603, 8148, 8153, 8154, 80015, 83012, 84018
        ]
    );
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; Q01 equipment offers"]
fn shipped_q01_offer_replies_are_not_second_transactions() {
    let assets = assets();
    let data = assets.stats_data();
    let path = r"DealScript\anyShop\q01any.txt";
    let config = DealConfig::parse(&assets.shop_config(path).unwrap());
    assert_eq!((config.st, config.dk, config.patience), (2, 1, 10));
    assert!(DealOfferDialogue::intro(assets.vfs()).is_ok());
    for (seed, refusals, cash, paid, angry) in [
        (0, 0, 65, 65, false),
        (0, 0, 64, 0, false),
        (71, 0, 130, 0, true),
        (142, 0, 130, 0, false),
        (142, 9, 65, 0, false),
        (142, 9, 129, 0, false),
        (142, 9, 130, 130, false),
        (142, 9, 150, 130, false),
    ] {
        let mut state = PersistentState::new("shop".into());
        state.add_money(cash);
        let mut order = Order::open(config.clone(), &data, &state).unwrap();
        order.rng = DealRng::seeded(seed);
        order.quantity = 2;
        assert!(order.stage(&state, &data, 80002));
        order.offer = Some(0);
        order.refusals = refusals;
        order.bid(&mut state, &data, 0);
        // A click on a dialogue must not reroll or repeat the payment.
        order.bid(&mut state, &data, 0);
        while order.dialogue.is_some() {
            order.advance();
        }
        assert_eq!(order.angry, angry, "seed {seed}");
        assert_eq!(state.money(), cash - paid, "{seed}, {cash}");
        assert_eq!(
            state.inventory().quantity(80002),
            if paid == 0 { 0 } else { 2 }
        );
        if angry {
            let visit = Visit {
                path: path.into(),
                angry,
                rng: order.rng,
                fallback: order.fallback,
            };
            let mut next = Order::open(config.clone(), &data, &state).unwrap();
            visit.resume(path, &mut next);
            assert!(!next.stage(&state, &data, 80002));
            state.inventory_mut().add_stack(6201, 1);
            next.switch(Mode::Sell);
            assert!(next.stage(&state, &data, 6201));
            assert!(next.checkout(&mut state, &data, -1));
            assert!(!next.angry);
            visit.resume("other", &mut next);
            assert!(!next.angry);
        }
    }
}

#[test]
fn negative_probabilities_draw_both_fallbacks_before_acceptance() {
    let mut config = DealConfig {
        dk: 1,
        ..Default::default()
    };
    let mut rng = DealRng::default();
    assert_eq!(
        config.bargain(0, 0, &mut rng, &mut || panic!()),
        Some(BargainOutcome::Harsh)
    );
    assert_eq!(rng.draw(), 38);
    config.harsh[0].accept_quantum = -1.;
    config.harsh[0].refuse_quantum = -1.;
    let mut calls = 0;
    assert_eq!(
        config.bargain(0, 0, &mut rng, &mut || {
            calls += 1;
            99
        }),
        Some(BargainOutcome::Accepted)
    );
    assert_eq!(calls, 2);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a single ImGui test thread"]
fn shipped_shop_input_replays_cancel_and_checkout_in_separate_frames() {
    let assets = assets();
    crate::openpal3::ui_art::fixture::install(&assets);
    let art = assets.ui_art().unwrap();
    let data = assets.stats_data();
    let sce = assets.load_sce("Q01");
    let mut state = PersistentState::new("shop".into());
    state.add_money(100);
    let mut imgui = imgui::Context::create();
    imgui.set_ini_filename(None);
    imgui.io_mut().display_size = [960., 544.];
    imgui.fonts().build_rgba32_texture();
    let mut render = |order: &mut Order, state: &mut PersistentState, keys: Keys| {
        let ui = imgui.frame();
        let exit = ui
            .window("shop-test")
            .size([800., 480.], Condition::Always)
            .build(|| order.draw(ui, state, &data, keys, TradeArt(Some(&art))))
            .unwrap();
        assert!(imgui.render().total_vtx_count > 0);
        exit
    };
    let confirm = || Keys {
        confirm: true,
        ..Default::default()
    };
    let cancel = || Keys {
        confirm: true,
        close: true,
        ..Default::default()
    };
    let cfg = DealConfig::parse(
        &assets
            .shop_config(r"DealScript\dragShop\q01drag.txt")
            .unwrap(),
    );
    assert!(sce.procs.contains_key(&u32::from(cfg.merchant_id)));
    let mut order = Order::open(cfg.clone(), &data, &state).unwrap();
    assert!(!render(&mut order, &mut state, confirm()));
    assert!(order.reviewing);
    assert!(!render(&mut order, &mut state, cancel()));
    assert!(!order.reviewing);
    assert!(render(&mut order, &mut state, cancel()));
    assert!(order.cart.lines().is_empty());
    assert!(!order.chat);
    assert_eq!((state.money(), bag(&state)), (100, vec![]));
    let mut order = Order::open(cfg, &data, &state).unwrap();
    assert!(!render(&mut order, &mut state, Keys { maximum: true, ..Default::default() }));
    assert_eq!(order.quantity, order.mode.limit(&state, 6201));
    assert!(!render(&mut order, &mut state, Keys { add_line: true, ..Default::default() }));
    assert_eq!(order.cart.quantity(6201), order.mode.limit(&state, 6201));
    assert!(!order.reviewing);
    assert_eq!(state.money(), 100);
    order.reset();
    assert!(!render(
        &mut order,
        &mut state,
        Keys {
            horizontal: 1,
            ..confirm()
        }
    ));
    assert_eq!(state.money(), 100);
    let mut edit = order.clone();
    assert!(!render(&mut edit, &mut state, Keys { add_line: true, ..Default::default() }));
    assert!(!render(&mut edit, &mut state, confirm()));
    assert_eq!(edit.cart.quantity(6201), 1);
    assert!(!render(&mut edit, &mut state, cancel()));
    assert!(edit.reviewing && edit.editing.is_none());
    assert_eq!(state.money(), 100);
    assert!(!render(&mut order, &mut state, confirm()));
    assert_eq!((state.money(), bag(&state)), (0, vec![(6201, 2)]));
    assert!(!order.ready);
    assert!(!render(
        &mut order,
        &mut state,
        Keys {
            switch: true,
            ..Default::default()
        }
    ));
    assert_eq!(order.mode, Mode::Sell);
    assert!(!render(&mut order, &mut state, confirm()));
    assert!(!render(&mut order, &mut state, confirm()));
    assert_eq!((state.money(), bag(&state)), (25, vec![(6201, 1)]));
    let gear = DealConfig::parse(
        &assets
            .shop_config(r"DealScript\anyShop\q01any.txt")
            .unwrap(),
    );
    let mut order = Order::open(gear, &data, &state).unwrap();
    assert!(!render(&mut order, &mut state, confirm()));
    assert!(!render(&mut order, &mut state, Keys::default()));
    assert!(!render(&mut order, &mut state, Keys { review: true, ..Default::default() }));
    assert_eq!(order.offer, Some(0));
    assert!(!render(&mut order, &mut state, Keys { vertical: 1, ..Default::default() }));
    assert_eq!(order.tier, 1);
    assert!(!render(&mut order, &mut state, cancel()));
    assert_eq!(state.money(), 25);
}
