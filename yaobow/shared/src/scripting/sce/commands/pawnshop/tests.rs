use super::*;
use crate::openpal3::loaders::stats::test_data_with_items;

fn fixture() -> (PawnshopLevels, PersistentState) {
    let text = ["e", "d", "c", "b", "a"].into_iter().enumerate().map(|(grade, key)| {
        let buy = u8::from(grade > 0);
        let manage = u8::from(grade >= 2);
        format!("HL_{key}\nSale $1&\nBuy ${buy}&\nInvest $1&\nDealIn ${manage}&\nMelonCutting ${buy}&\n\
            PropNum $3&\nDisMinNum $3&\nDisMaxNum $4&\nBuyDiscount $1&\nBaseDividend $0.2&\n\
            ANY\nRESUME $1&\n&\nCATHOLICON\nRESUME $1&\n&\nCHANDLERY\nRESUME $1&\n&\n\
            JEWELLERY\nRESUME $1&\n&\nDIVIDEND_CATHOLICON\nlo_PeriodPlus $0.25&\n*\n#\n")
    }).collect::<String>();
    let levels = config::parse(&text).unwrap();
    let mut state = PersistentState::new("test".into());
    state.add_money(MAX_PRINCIPAL);
    (
        PawnshopLevels {
            levels,
            catalog: vec![(42, Some(0))],
        },
        state,
    )
}

fn item(id: u32, category: u8, price: i32) -> ItemDefinition {
    ItemDefinition {
        id,
        price,
        category,
        ..Default::default()
    }
}

#[test]
fn pawnshop_old_save_defaults_grade_and_failed_investments() {
    let (levels, mut state) = fixture();
    let mut old = serde_json::to_value(&state).unwrap();
    old.as_object_mut().unwrap().remove("pawnshop");
    let old = serde_json::from_value::<PersistentState>(old).unwrap();
    assert_eq!(old.pawnshop, PawnshopState::default());
    assert_eq!(
        (
            old.pawnshop.term,
            old.pawnshop.interest,
            old.pawnshop.forfeiture,
            old.pawnshop.policy
        ),
        (1, 1, 1, 0)
    );
    assert!(!levels.invest(&mut state, -1));
    assert!(!levels.invest(&mut state, 0));
    assert!(!levels.invest(&mut state, 500_001));
    assert_eq!(state.money(), 500_000);
    for target in [
        1, 124_999, 125_000, 125_001, 249_999, 250_000, 250_001, 374_999, 375_000, 375_001,
        499_999, 500_000,
    ] {
        let amount = target - state.pawnshop.principal;
        assert!(levels.invest(&mut state, amount));
        assert_eq!(state.pawnshop.grade(), target as usize / 125_000);
        assert_eq!(
            (state.money(), state.pawnshop.principal),
            (500_000 - target, target)
        );
    }
    state.add_money(1);
    assert!(!levels.invest(&mut state, 1));
    assert_eq!(state.money(), 1);
    state.pawnshop.principal = 0;
    assert!(!levels.invest(&mut state, 2));
    assert_eq!((state.money(), state.pawnshop.principal), (1, 0));
    assert!(config::parse("HL_E\nSale $1&").is_err());
}

#[test]
fn pawnshop_settings_follow_ui_order_and_dividend_consumes_one_marker() {
    let (levels, mut state) = fixture();
    state.set_global(PAYOUT_GLOBAL, 1);
    assert_eq!(levels.claim_payout(&mut state), None);
    assert!(levels.invest(&mut state, 125_003));
    assert!(!levels.select(&mut state.pawnshop, 0, 1));
    assert_eq!(levels.claim_payout(&mut state), Some(25_001));
    assert_eq!(levels.claim_payout(&mut state), None);
    assert_eq!(state.get_global(PAYOUT_GLOBAL), Some(0));
    assert_eq!(
        (state.money(), state.pawnshop.principal),
        (399_998, 125_003)
    );
    assert!(levels.invest(&mut state, 124_997));
    let shop = &mut state.pawnshop;
    for (choice, expected) in [1, 2, 3, 0].into_iter().enumerate() {
        assert!(levels.select(shop, 0, choice));
        assert_eq!(shop.policy, expected);
        assert!(levels.select(shop, 0, choice));
        assert_eq!(shop.policy, 0);
    }
    assert!(!levels.select(shop, 0, 4));
    assert!(!levels.select(shop, 3, 3));
    for group in 1..=3 {
        for choice in 0..3 {
            assert!(levels.select(shop, group, choice));
            assert_eq!(
                [shop.term, shop.interest, shop.forfeiture][group - 1],
                choice
            );
            assert!(levels.select(shop, group, choice));
            assert_eq!([shop.term, shop.interest, shop.forfeiture], [1, 1, 1]);
        }
    }
    assert!(levels.select(shop, 0, 0));
    assert!(levels.select(shop, 1, 2));
    assert_eq!(levels.dividend(shop), Some(62_500));
    state.set_global(PAYOUT_GLOBAL, 1);
    state.add_money(i32::MAX - state.money());
    assert_eq!(levels.claim_payout(&mut state), None);
    assert_eq!(state.get_global(PAYOUT_GLOBAL), Some(1));
    state.pawnshop.term = 8;
    assert_eq!(levels.flags(&state.pawnshop), 0);
    assert_eq!(levels.dividend(&state.pawnshop), None);
}

#[test]
fn pawnshop_cart_rechecks_ids_and_money_and_retains_sold_slots_across_reload() {
    let (levels, mut state) = fixture();
    let data = test_data_with_items(&[item(42, 1, 51), item(43, 1, 50), item(6119, 2, 5)]);
    assert!(levels.offers(&mut state, &data).is_empty());
    assert!(levels.invest(&mut state, 499_900));
    state.pawnshop.stock[0] = vec![Some(42), None, Some(43)];
    assert_eq!(levels.offers(&mut state, &data), [(42, 51), (43, 50)]);
    for ids in [&[43, 42][..], &[42, 42], &[6119], &[]] {
        assert_eq!(levels.buy(&mut state, &data, ids), None);
        assert_eq!(state.money(), 100);
        assert!(state.inventory().stacks().is_empty());
    }
    state.add_money(1);
    assert_eq!(levels.buy(&mut state, &data, &[43, 42]), Some(101));
    assert_eq!(levels.buy(&mut state, &data, &[43, 42]), None);
    assert_eq!(
        state
            .inventory()
            .stacks()
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        [42, 43]
    );
    let mut state: PersistentState =
        serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
    assert_eq!(state.money(), 0);
    assert_eq!(state.pawnshop.principal, 499_900);
    assert!(levels.offers(&mut state, &data).is_empty());
    state.inventory_mut().add_stack(6119, 1);
    for lines in [
        &[(42, 1), (6119, 1)][..],
        &[(42, 1), (42, 1)],
        &[(42, 2)],
        &[(43, 0)],
        &[],
    ] {
        assert_eq!(levels.sell(&mut state, &data, lines), None);
        assert_eq!((state.money(), state.inventory().quantity(42)), (0, 1));
    }
    assert_eq!(
        levels.sell(&mut state, &data, &[(42, 1), (43, 1)]),
        Some(50)
    );
    assert_eq!(state.money(), 50);
    assert_eq!(state.inventory().stacks().len(), 1);
    assert!(levels.invest(&mut state, 1));
    assert!(levels.offers(&mut state, &data).is_empty());
    state.add_money(50);
    assert!(levels.invest(&mut state, 99));
    state.inventory_mut().add_stack(42, 99);
    state.add_money(51);
    assert_eq!(levels.offers(&mut state, &data), [(42, 51)]);
    assert_eq!(levels.buy(&mut state, &data, &[42]), None);
    assert_eq!((state.money(), state.inventory().quantity(42)), (51, 99));
}

#[test]
fn pawnshop_corrupt_stock_and_forbidden_sales_cannot_change_accounts() {
    let (levels, mut state) = fixture();
    let data = test_data_with_items(&[
        item(42, 1, 1),
        item(43, 1, 10),
        item(44, 6, 50),
        item(6119, 2, 100),
        item(6408, 3, 100),
        item(8146, 7, 100),
        item(6001, 4, 101),
        item(45, 12, 1),
    ]);
    assert!(levels.invest(&mut state, 125_000));
    state.pawnshop.stock[0] = [42, 42, 43, 44, 6119, 6408, 6001, 123456].map(Some).into();
    assert_eq!(levels.offers(&mut state, &data), [(43, 10)]);
    let before = serde_json::to_value(&state).unwrap();
    for id in [42, 44, 6119, 6408, 6001, 123456] {
        assert_eq!(levels.buy(&mut state, &data, &[id]), None);
    }
    for id in [44, 6119, 6408, 8146] {
        assert_eq!(
            levels.sale_price(&state.pawnshop, data.item(id).unwrap()),
            None
        );
    }
    assert_eq!(
        levels.sale_price(&state.pawnshop, data.item(6001).unwrap()),
        Some(50)
    );
    assert_eq!(
        levels.sale_price(&state.pawnshop, data.item(45).unwrap()),
        Some(0)
    );
    assert_eq!(serde_json::to_value(&state).unwrap(), before);
    state.pawnshop.stock[0].push(Some(43));
    assert_eq!(levels.buy(&mut state, &data, &[43]), None);
    assert_eq!(state.money(), 375_000);
    assert!(state.inventory().stacks().is_empty());
}

#[test]
fn pawnshop_draws_reject_forbidden_items_and_do_not_backfill_shortages() {
    let (mut levels, mut state) = fixture();
    for id in [6119, 6125, 6408, 6413, 6427] {
        assert_eq!(stock_category(&item(id, 2, 20)), None);
    }
    for id in [6001, 6010, 6021, 6023, 6025, 6026] {
        assert_eq!(stock_category(&item(id, 4, 20)), None);
    }
    assert_eq!(stock_category(&item(6011, 4, 0)), Some(2));
    assert_eq!(stock_category(&item(42, 1, 0)), None);
    levels.catalog = vec![(123, Some(2))];
    let draw = |bag: &InventoryState| {
        levels.stock(&levels.levels[1], 0, bag, &mut Draws(1), &mut Draws(1))
    };
    assert_eq!(draw(state.inventory()), [Some(123)]);
    state.inventory_mut().add_stack(123, 0);
    assert!(draw(state.inventory()).is_empty());
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH"]
fn shipped_pawnshop_level_layout_and_x87_payout_matrix() {
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    let init = vfs.read_to_end("/basedata/basedata/init.scs").unwrap();
    assert!(init[7 + 23 * 49..].starts_with(b"HockShop_Gut"));
    let levels = PawnshopLevels::load(&vfs).unwrap();
    // 0x5210ce..0x5217e3 with a fixed clock, empty bag and unmodified GDB.
    // Check row counts and one-based ID-weighted sums for all policy lists.
    for (grade, seed, expected) in [
        (
            1,
            1,
            [(12, 484488), (12, 484488), (12, 484488), (11, 407149)],
        ),
        (
            1,
            42,
            [(12, 481568), (11, 410161), (11, 410380), (11, 410161)],
        ),
        (
            2,
            1,
            [(21, 1435753), (22, 1572004), (21, 1450104), (21, 1447178)],
        ),
        (
            2,
            42,
            [(21, 1435661), (22, 1572814), (21, 1432756), (20, 1299500)],
        ),
        (
            3,
            1,
            [(25, 2023934), (24, 1864258), (31, 3102307), (30, 2877239)],
        ),
        (
            3,
            42,
            [(27, 2345207), (23, 1715158), (30, 2898169), (29, 2686001)],
        ),
        (
            4,
            1,
            [(32, 3298784), (24, 1864258), (39, 4881231), (40, 5078939)],
        ),
        (
            4,
            42,
            [(33, 3489648), (23, 1715158), (35, 3921552), (40, 5049656)],
        ),
    ] {
        let mut account = PersistentState::new("shop".into());
        account.add_money(MAX_PRINCIPAL);
        let mut ticks = 0;
        assert!(
            levels.invest_with(&mut account, grade * 125_000, &mut Draws(seed), || {
                ticks += 1;
                seed
            })
        );
        assert_eq!(ticks, 4);
        for (policy, pair) in expected.into_iter().enumerate() {
            let stock = &account.pawnshop.stock[policy];
            let ordered: u32 = stock
                .iter()
                .enumerate()
                .map(|(i, id)| (i as u32 + 1) * id.unwrap())
                .sum();
            assert_eq!(
                (stock.len(), ordered),
                pair,
                "grade {grade}, seed {seed}, policy {policy}"
            );
        }
    }
    let mut shop = PawnshopState::default();
    for (grade, (flags, min, max, price)) in [
        (0x11, 0, 0, 50),
        (0x57, 2, 4, 50),
        (0x5f, 3, 6, 44),
        (0x7f, 5, 7, 40),
        (0x6f, 6, 10, 34),
    ]
    .into_iter()
    .enumerate()
    {
        shop.principal = grade as i32 * 125_000;
        assert_eq!(levels.flags(&shop), flags);
        assert_eq!(
            (levels.levels[grade].min, levels.levels[grade].max),
            (min, max)
        );
        assert_eq!(levels.price(&shop, &item(6201, 1, 50)), Some(price));
    }
    // Aggregates from isolated calls of 0x521067 and 0x51f130 (x87 CW 0x037f).
    for (principal, sum, ordered) in [
        (125000, 2519924, 136987102),
        (125003, 2520032, 136992988),
        (250000, 4769924, 259218352),
        (250003, 4770031, 259224142),
        (375000, 6749924, 366689440),
        (375003, 6750031, 366695392),
        (500000, 10574940, 574253061),
    ] {
        shop.principal = principal;
        let mut actual = (0, 0);
        for i in 0..108 {
            shop.policy = i / 27;
            shop.term = i / 9 % 3;
            shop.interest = i / 3 % 3;
            shop.forfeiture = i % 3;
            let amount = levels.dividend(&shop).unwrap();
            actual.0 += amount;
            actual.1 += amount * (i as i32 + 1);
        }
        assert_eq!(actual, (sum, ordered), "principal={principal}");
    }
}
