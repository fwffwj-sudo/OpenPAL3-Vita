//! File-level checks exercise migrations and backup selection, not just serde.
use super::*;
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

struct Slot(PathBuf);

impl Slot {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pal3-state-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir.join("1.json"))
    }

    fn load(&self) -> PersistentState {
        PersistentState::load_from_path(PAL3_APP_NAME, &self.0).unwrap()
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn menu_snapshot_tracks_only_published_trades_and_party_changes() {
    use crate::openpal3::{loaders::stats::test_data, menu_state::Pal3MenuState};
    use std::{cell::RefCell, rc::Rc};

    let slot = Slot::new();
    let dir = slot.0.parent().unwrap();
    assert!(dir.is_absolute());
    let app = dir.to_str().unwrap();
    let mut seed = PersistentState::new(app.into());
    seed.set_scene_name("M23".into(), "2".into());
    seed.add_money(281);
    seed.inventory.add_stack(6202, 1);
    seed.party.set_in_team(1, true);
    let state = Rc::new(RefCell::new(seed));
    let ui = Pal3MenuState::create(state.clone(), Some(Rc::new(test_data())));
    let menu = ui.inner::<Pal3MenuState>();
    assert!(!ui.save_slot(36));
    menu.set_save_allowed(true);
    for invalid in [0, 37] {
        assert!(!ui.save_slot(invalid));
        assert!(!ui.request_load(invalid));
    }
    assert!(ui.save_slot(36));
    let before = ui.save_slots();
    assert_eq!(before.money(36), 281);
    assert_eq!(before.member_role(36, 1), 1);
    {
        let mut s = state.borrow_mut();
        assert!(s.trade_shop_item(6202, 280, 1, true));
        s.party.set_in_team(1, false);
        s.party.set_in_team(4, true);
        s.set_scene_name("M23".into(), "4".into());
    }
    assert!(ui.save_slot(36));
    let published = ui.save_slots();
    assert_eq!(before.money(36), 281);
    assert_eq!(published.money(36), 1);
    assert_eq!(published.member_role(36, 1), 4);
    assert_eq!(published.role_level(36, 4), 13);
    assert_eq!(published.scene(36), "M23 / 4");
    let path = dir.join("Save/36.json");
    let bytes = fs::read(&path).unwrap();
    state.borrow_mut().add_money(500);
    state.borrow_mut().set_position(Vec3::new(0., f32::NAN, 0.));
    assert!(!ui.save_slot(36));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(ui.save_slots().money(36), 1);
    assert!(ui.request_load(36));
    assert_eq!(menu.take_requested_load(), Some(36));
    assert_eq!(menu.take_requested_load(), None);
    assert_eq!(
        PersistentState::try_load(app, 36)
            .unwrap()
            .inventory
            .quantity(6202),
        2
    );

    fs::write(&path, b"{").unwrap();
    let recovered = ui.save_slots();
    assert_eq!(recovered.money(36), 281);
    assert_eq!(recovered.member_role(36, 1), 1);
    assert_eq!(
        PersistentState::try_load(app, 36)
            .unwrap()
            .inventory
            .quantity(6202),
        1
    );
}

#[test]
fn unreadable_overwrite_keeps_primary_and_backup_intact() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M23".into(), "2".into());
    state.add_money(281);
    state.save_to_path(&slot.0).unwrap();
    state.add_money(-50);
    state.save_to_path(&slot.0).unwrap();
    let backup = slot.0.with_extension("json.bak");
    let before = || (fs::read(&slot.0).unwrap(), fs::read(&backup).unwrap());
    let expected = before();

    let reject = |invalid: &PersistentState| {
        assert!(invalid.save_to_path(&slot.0).is_err());
        assert_eq!(before(), expected);
        assert_eq!(slot.load().money(), 231);
    };
    reject(&PersistentState::new(PAL3_APP_NAME.into()));
    let mut invalid = state.clone();
    invalid.set_scene_name("M23".into(), "".into());
    reject(&invalid);
    invalid.set_scene_name(" ".into(), "3".into());
    reject(&invalid);
    invalid = state.clone();
    invalid.facing_degrees = Some(f32::INFINITY);
    reject(&invalid);
    state.set_position(Vec3::new(1., f32::NAN, 3.));
    reject(&state);
}

#[test]
fn overflowed_checkpoint_coordinates_and_headings_recover_the_last_good_slot() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M01".into(), "1".into());
    state.add_money(281);
    state.save_to_path(&slot.0).unwrap();
    state.add_money(-280);
    state.save_to_path(&slot.0).unwrap();
    let mut sample = serde_json::to_value(&state).unwrap();
    let pose = |id| {
        serde_json::json!({
            "id": id, "active": true, "layer": 1, "position": {"x":1., "y":2., "z":3.},
            "facing_degrees": 90., "procedure": 0
        })
    };
    sample["current_roles"] = serde_json::json!({
        "players": [null, null, pose(2), null, null], "actors": [pose(11)]
    });
    fs::write(&slot.0, serde_json::to_vec(&sample).unwrap()).unwrap();
    assert_eq!(slot.load().money(), 1);
    // JSON permits numbers that are finite in f64 but overflow f32.
    for field in [
        "/facing_degrees",
        "/current_roles/players/2/position/x",
        "/current_roles/players/2/facing_degrees",
        "/current_roles/actors/0/position/z",
        "/current_roles/actors/0/facing_degrees",
    ] {
        let mut damaged = sample.clone();
        damaged["facing_degrees"] = 45.into();
        *damaged.pointer_mut(field).unwrap() = 1e40_f64.into();
        fs::write(&slot.0, serde_json::to_vec(&damaged).unwrap()).unwrap();
        assert_eq!(slot.load().money(), 281, "{field}");
        state.save_to_path(&slot.0).unwrap();
        assert_eq!(slot.load().money(), 1);
        assert_eq!(
            PersistentState::read_save(&slot.0.with_extension("json.bak"))
                .unwrap()
                .money(),
            281
        );
    }
}

#[test]
fn migration_uses_the_loading_game_even_for_a_recovered_copy() {
    let slot = Slot::new();
    let mut state = PersistentState::new("old-profile".into());
    state.set_scene_name("Q01".into(), "yn02".into());
    state.set_global(i16::MIN, 10200);
    state.set_huaying_mode(HuayingMode::WithParty);
    let mut old = serde_json::to_value(&state).unwrap();
    old["huaying_mode"] = "Following".into();
    fs::write(
        slot.0.with_extension("json.bak"),
        serde_json::to_vec(&old).unwrap(),
    )
    .unwrap();
    fs::write(&slot.0, b"{").unwrap();

    let loaded = slot.load();
    assert_eq!(loaded.app_name(), PAL3_APP_NAME);
    assert_eq!(loaded.huaying_mode(), HuayingMode::Hidden);
    assert!(!loaded.huaying_joined());
    state.app_name = PAL3_APP_NAME.into();
    state.save_to_path(&slot.0).unwrap();
    let other = PersistentState::load_from_path("OpenPAL3A", &slot.0).unwrap();
    assert_eq!(other.huaying_mode(), HuayingMode::WithParty);
}

fn checkpoint(slot: &Slot, state: &PersistentState) -> PersistentState {
    state.save_to_path(&slot.0).unwrap();
    let snapshot = serde_json::to_value(state).unwrap();
    let loaded = slot.load();
    assert_eq!(serde_json::to_value(&loaded).unwrap(), snapshot);
    assert_eq!(serde_json::to_value(slot.load()).unwrap(), snapshot);
    loaded
}

#[test]
fn repeated_loads_preserve_elapsed_seconds_at_the_minute_boundary() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M23".into(), "4".into());
    // One value from a fourth-floor save and one just below two minutes.
    for seconds in [1933.6700883330777, 120.0_f64.next_down()] {
        state.play_seconds = seconds;
        for _ in 0..3 {
            state.save_to_path(&slot.0).unwrap();
            state = slot.load();
            assert_eq!(state.play_seconds(), seconds as i32);
            assert_eq!(state.play_seconds.to_bits(), seconds.to_bits());
        }
    }
}

#[test]
fn scene_encounters_roundtrip_by_block_without_replacing_missing_roles() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M01".into(), "1".into());
    assert!(
        serde_json::to_value(&state)
            .unwrap()
            .get("scene_encounters")
            .is_none()
    );
    let mut state = checkpoint(&slot, &state);
    assert_eq!(state.scene_encounters("m01", "1"), None);
    state.record_scene_encounters("M01", "1", [(11, true), (13, false)]);
    state.record_scene_encounters("M01", "2", [(11, true), (14, false)]);
    state.record_scene_encounters("m01", "1", [(11, false)]);
    let restored = checkpoint(&slot, &state);
    assert_eq!(
        restored.scene_encounters("M01", "1"),
        Some(&BTreeMap::from([(11, false), (13, false)]))
    );
    assert_eq!(
        restored.scene_encounters("m01", "2"),
        Some(&BTreeMap::from([(11, true), (14, false)]))
    );
    assert_eq!(restored.scene_encounters("m02", "1"), None);
}

#[test]
fn scene_checkpoint_preserves_empty_ordinals_and_expires_on_reentry() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("q03".into(), "q03".into());
    state.record_scene_encounters("M01", "1", [(11, false)]);
    let mut old = serde_json::to_value(&state).unwrap();
    assert!(old.get("current_roles").is_none());
    let record = |id, procedure| {
        serde_json::json!({
            "id":id, "active":false, "position":{"x":1., "y":2., "z":3.},
            "layer":0, "facing_degrees":-430., "procedure":procedure
        })
    };
    old["current_roles"] = serde_json::json!({
        "players":[record(0,0),null,null,null,null],
        "actors":[record(12,1102),null,record(11,1004)]
    });
    let loaded: PersistentState = serde_json::from_value(old.clone()).unwrap();
    let mut restored = checkpoint(&slot, &loaded);
    assert_eq!(
        serde_json::to_value(&restored).unwrap()["current_roles"],
        old["current_roles"]
    );
    restored.set_scene_name("q03".into(), "q03".into());
    let fresh = checkpoint(&slot, &restored);
    assert!(
        serde_json::to_value(&fresh)
            .unwrap()
            .get("current_roles")
            .is_none()
    );
    assert!(!fresh.scene_encounters("m01", "1").unwrap()[&11]);
}

#[test]
fn facing_roundtrips_without_overwriting_the_legacy_default_or_position() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M01".into(), "1".into());
    let mut actor = Transform::new();
    actor
        .set_position(&Vec3::new(15., 8., 37.))
        .rotate_axis_angle_local(&Vec3::UP, 0.75);
    let initial = *actor.matrix();
    assert!(
        serde_json::to_value(&state)
            .unwrap()
            .get("facing_degrees")
            .is_none()
    );
    checkpoint(&slot, &state).restore_facing(&mut actor);
    assert_eq!(actor.matrix().floats(), initial.floats());

    for degrees in [0_f32, 45., 90., 180., 255.02919, 278.6505, 359.75] {
        let radians = degrees.to_radians();
        let mut source = Transform::new();
        source.look_at(&Vec3::new(radians.sin(), 0., radians.cos()));
        state.capture_facing(&source);
        for _ in 0..2 {
            state = checkpoint(&slot, &state);
            state.restore_facing(&mut actor);
            let pose = actor.matrix();
            assert!((-pose[0][2] - radians.sin()).abs() < 0.00001);
            assert!((-pose[2][2] - radians.cos()).abs() < 0.00001);
            assert_eq!([pose[0][3], pose[1][3], pose[2][3]], [15., 8., 37.]);
            state.capture_facing(&actor);
        }
    }
}

#[test]
fn zero_proceeds_sale_removes_only_the_sold_items_after_reload() {
    let slot = Slot::new();
    for id in [6509, 6516, 6522, 6523, 6527] {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.set_scene_name("Q01".into(), "yn02".into());
        state.add_money(900);
        for item in [6306, id, 6202] {
            state
                .inventory
                .add_stack(item, if item == id { 2 } else { 1 });
        }
        assert_eq!(state.shop_quantity_limit(id, 0, false), 2);
        let before = state.battle_fields();
        assert!(!state.trade_shop_item(id, 0, 1, true));
        assert!(!state.trade_shop_item(id, -1, 1, false));
        assert!(!state.trade_shop_item(id, 0, 0, false));
        assert!(!state.trade_shop_item(id, 0, 3, false));
        assert_eq!(state.battle_fields(), before);
        for remaining in [1, 0] {
            assert!(state.trade_shop_item(id, 0, 1, false));
            state = checkpoint(&slot, &state);
            assert_eq!(state.inventory.quantity(id), remaining);
            assert_eq!(state.money(), 900);
        }
        assert!(!state.trade_shop_item(id, 0, 1, false));
        assert_eq!(
            state
                .inventory
                .stacks()
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            [6306, 6202]
        );
    }
}

#[test]
fn purchases_and_recruitment_resume_once_from_current_and_legacy_slots() {
    for legacy in [false, true] {
        let slot = Slot::new();
        let mut seed = PersistentState::new(PAL3_APP_NAME.into());
        seed.set_scene_name("M23".into(), "2".into());
        seed.set_position(Vec3::new(981.1263, 81.066, 675.1522));
        seed.set_global(i16::MIN, 40100);
        seed.set_global(-32716, 1);
        seed.set_sword_enabled(false);
        seed.set_handbook_enabled(true);
        seed.add_favor(1, -2);
        seed.add_favor(5, 7);
        seed.add_money(250);
        for (id, quantity) in [(6306, 1), (6201, 97), (6202, 1)] {
            seed.inventory.add_stack(id, quantity);
        }
        let mut state = if legacy {
            // Earlier slots stored Following and inferred menu features from story markers.
            let mut old = serde_json::to_value(seed).unwrap();
            old["huaying_mode"] = "Following".into();
            old["huaying_joined"] = true.into();
            old["favor"] = serde_json::json!([0, -2, 0, 0, 0]);
            old["huaying_favor"] = 7.into();
            old["inventory"]
                .as_object_mut()
                .unwrap()
                .remove("pearl_uses");
            for key in ["sword_enabled", "handbook_enabled"] {
                old.as_object_mut().unwrap().remove(key);
            }
            fs::write(&slot.0, serde_json::to_vec(&old).unwrap()).unwrap();
            slot.load()
        } else {
            checkpoint(&slot, &seed)
        };

        // Native 0x461286: sufficient funds and two units of free stack space.
        let before = state.battle_fields();
        assert_eq!(state.shop_quantity_limit(6201, 101, true), 2);
        for quantity in [0, -1, 3] {
            assert!(!state.trade_shop_item(6201, 101, quantity, true));
            assert_eq!(state.battle_fields(), before);
        }
        assert!(state.trade_shop_item(6201, 101, 2, true));
        state = checkpoint(&slot, &state);
        assert!(!state.trade_shop_item(6201, 101, 1, true));
        assert_eq!(state.money(), 48);
        let bag = |s: &PersistentState| {
            s.inventory
                .stacks()
                .iter()
                .map(|i| (i.id, i.count))
                .collect::<Vec<_>>()
        };
        assert_eq!(bag(&state), [(6306, 1), (6201, 99), (6202, 1)]);
        assert!(!state.trade_shop_item(6201, 50, 100, false));
        assert!(state.trade_shop_item(6201, 50, 2, false));
        state = checkpoint(&slot, &state);
        assert_eq!(state.money(), 148);
        assert_eq!(state.inventory, before.inventory);

        // SCE 202 retains the absent member's slot. Only active slots block re-entry.
        for (role, joined, members, slots) in [
            (1, true, 0b011, [3, 1, 1]),
            (1, false, 0b001, [3, 1, 1]),
            (1, false, 0b001, [3, 1, 1]),
            (2, true, 0b101, [3, 1, 1]),
            (1, true, 0b111, [3, 2, 1]),
            (1, true, 0b111, [3, 2, 1]),
        ] {
            assert!(state.party.set_in_team(role, joined));
            state = checkpoint(&slot, &state);
            assert_eq!(state.party.members().fold(0, |m, r| m | (1 << r)), members);
            assert_eq!(
                [0, 1, 2].map(|r| state.party.formation_slot(r).unwrap()),
                slots
            );
            assert_eq!(state.role_controlled(), 0);
            assert_eq!(state.stats, before.stats);
            assert_eq!(state.magic, before.magic);
            assert_eq!(state.inventory, before.inventory);
            assert_eq!(state.money(), 148);
            let expected_favor = if legacy { (-2, 7) } else { (18, 27) };
            assert_eq!((state.favor(1), state.favor(5)), expected_favor);
            assert_eq!(state.sword_enabled(), legacy);
            assert!(state.handbook_enabled());
        }
    }
}

#[test]
fn pearl_uses_survive_trades_and_recruitment_without_consuming_the_bag_stack() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M23".into(), "2".into());
    state.add_money(281);
    for id in 6119..=6125 {
        state.inventory.add_stack(id, 1);
    }
    state.inventory.add_stack(6202, 1);
    let mut expected = [3u8; 7];
    for round in 0..4 {
        // PC counters have a different order from consecutive item IDs.
        for i in [0, 5, 2, 4, 6, 1, 3] {
            assert_eq!(state.spend_attack_item(6119 + i as u32), round < 3);
            expected[i] = expected[i].saturating_sub(1);
            state = checkpoint(&slot, &state);
            for (j, &remaining) in expected.iter().enumerate() {
                let id = 6119 + j as u32;
                assert_eq!(state.inventory.pearl_uses.remaining(id), Some(remaining));
                let stack = &state.inventory.stacks()[j];
                assert_eq!((stack.id, stack.count), (id, 1));
            }
        }
        if round == 0 {
            assert!(state.trade_shop_item(6202, 280, 1, true));
        } else {
            assert!(state.party.set_in_team(1, round != 2));
        }
        state = checkpoint(&slot, &state);
        assert_eq!((state.money(), state.inventory.quantity(6202)), (1, 2));
    }
}

#[test]
fn center_swaps_only_present_members_and_reentry_uses_the_first_free_slot() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("Q03".into(), "q03".into());
    for role in 1..5 {
        assert!(state.party.set_in_team(role, true));
    }
    let old = serde_json::to_value(&state).unwrap();
    assert!(old["party"].get("formation_flags").is_none());
    state = checkpoint(&slot, &state);
    let initial = [false, false, false, false, false, true];
    assert_eq!(state.party.formation_flags(4), Some(initial));
    let custom = [true, false, true, false, true, false];
    assert!(state.party.set_formation_flags(4, custom));
    assert!(state.party.set_formation_flags(0, [false; 6]));
    for invalid in [0, 7, 255] {
        assert!(!state.party.place_member(0, invalid));
    }
    assert!(state.party.place_member(2, 6));
    assert!(state.party.place_member(4, 6));
    assert_eq!(state.party.formation_slot(2), Some(5));
    assert_eq!(state.party.formation_slot(4), Some(6));
    state = checkpoint(&slot, &state);
    assert!(state.party.set_in_team(4, false));
    assert!(!state.party.set_formation_flags(4, [false; 6]));
    assert!(!state.party.place_member(4, 2));
    assert!(state.party.place_member(0, 6));
    assert_eq!(state.party.formation_slot(4), Some(6));
    state = checkpoint(&slot, &state);
    assert!(state.party.set_in_team(4, true));
    let loaded = checkpoint(&slot, &state);
    assert_eq!(loaded.party.formation_flags(4), Some(custom));
    assert_eq!(loaded.party.formation_flags(0), Some([false; 6]));
    assert_eq!(loaded.party.formation_flags(2), Some(initial));
    assert_eq!(
        [0, 1, 2, 3, 4].map(|r| loaded.party.formation_slot(r).unwrap()),
        [6, 1, 5, 4, 2]
    );
}

#[test]
fn absent_roles_start_trained_and_rejoining_never_resets_a_saved_cast_count() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("M01".into(), "1".into());
    assert_eq!(state.party.members().collect::<Vec<_>>(), [0]);
    for (role, spell, rank, casts) in [
        (0, 301, 0, 0),
        (1, 321, 0, 0),
        (2, 4302, 0, 0),
        (2, 311, 3, 45),
        (3, 317, 3, 15),
        (4, 306, 3, 45),
        (4, 308, 0, 0),
    ] {
        let saved = state.magic.progress(role, spell).unwrap();
        assert_eq!((saved.level, saved.uses), (rank, casts));
    }
    state.party.set_in_team(3, true);
    state.magic.record_cast(3, 317);
    state.party.set_in_team(3, false);
    let mut state = checkpoint(&slot, &state);
    state.party.set_in_team(3, true);
    let state = checkpoint(&slot, &state);
    let spell = state.magic.progress(3, 317).unwrap();
    assert_eq!((spell.level, spell.uses), (3, 16));

    // An earlier port may explicitly have empty lists for all absent roles.
    let mut legacy = PersistentState::new("OpenPAL3A".into());
    assert!(legacy.magic.progress(1, 321).is_none());
    legacy.app_name = PAL3_APP_NAME.into();
    legacy.set_scene_name("M01".into(), "1".into());
    assert!(checkpoint(&slot, &legacy).magic.progress(1, 321).is_none());
}

#[test]
fn spell_book_targeting_and_learning_survive_departure_and_reload() {
    use crate::openpal3::{loaders::stats::test_data_with_combat_items, menu_state::Pal3MenuState};
    use fileformats::pal3::gdb::{ItemDefinition, MagicDefinition};
    use std::{cell::RefCell, rc::Rc};

    let data = Rc::new(test_data_with_combat_items(
        &[],
        &[MagicDefinition {
            id: 311,
            kind: 2,
            elements: [false, false, false, true, false],
            usable_by: [false, true, true, true, true],
            ..Default::default()
        }],
        &[ItemDefinition {
            id: 6410,
            category: 3,
            use_kind: 8,
            use_context: 2,
            use_scope: 1,
            usable_by: [false; 5],
            ..Default::default()
        }],
    ));
    let slot = Slot::new();
    let state = Rc::new(RefCell::new(PersistentState::new(PAL3_APP_NAME.into())));
    {
        let mut s = state.borrow_mut();
        s.set_scene_name("Q03".into(), "q03".into());
        s.party_mut().set_in_team(1, true);
        s.inventory.add_stack(6410, 2);
    }
    let menu = Pal3MenuState::create(state.clone(), Some(data.clone()));
    assert_eq!(menu.item_use_scope(6410), 1);
    assert_eq!(menu.item_target_hint(6410), 1);
    assert_eq!(menu.item_target_mask(6410, -1, true), 2);
    assert_eq!(menu.item_target_mask(6410, 0, false), 0);
    assert_eq!(menu.item_target_mask(6410, 1, false), 2);
    for invalid in [-1, 0, 2, 5] {
        assert!(!menu.use_item(invalid, 6410));
    }
    assert!(menu.use_item(1, 6410));
    assert_eq!(menu.item_target_mask(6410, -1, true), 0);
    assert_eq!(menu.item_target_hint(6410), -1);
    let mut s = state.borrow_mut();
    s.magic.record_cast(1, 311);
    s.party.set_in_team(1, false);
    let mut loaded = checkpoint(&slot, &s);
    loaded.party.set_in_team(1, true);
    assert!(!loaded.use_item(1, 6410, &data));
    assert_eq!(loaded.inventory.quantity(6410), 1);
    assert_eq!(loaded.magic.progress(1, 311).unwrap().uses, 1);
    let mut old = serde_json::to_value(&loaded).unwrap();
    old.as_object_mut().unwrap().remove("magic");
    fs::write(&slot.0, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut migrated = slot.load();
    assert!(migrated.magic.progress(0, 301).is_some());
    assert!(migrated.use_item(1, 6410, &data));
    let migrated = checkpoint(&slot, &migrated);
    assert!(migrated.magic.progress(1, 311).is_some());
    assert!(!migrated.inventory.contains(6410));
    assert!(!migrated.can_use_item(2, 6410, &data));
}

fn shipped_stats_data() -> StatsData {
    use common::store_ext::StoreExt2;
    let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
    StatsData::load(
        &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap(),
        &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap(),
    )
    .unwrap()
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_antidotes_only_clear_the_selected_members_matching_poisons_once() {
    let data = shipped_stats_data();
    let slot = Slot::new();
    let mut seed = PersistentState::new(PAL3_APP_NAME.into());
    seed.set_scene_name("Q01".into(), "b".into());
    seed.stats.fill_all_resources(&data);
    for role in 0..5 {
        for element in 0..5 {
            assert!(
                seed.stats
                    .set_poison(role, element, 1 + role as u8 * 5 + element as u8)
            );
        }
    }
    let mut accepted = 0;
    // PC menu 0x49d024. 6230 clears the entire row, the other items
    // follow the first five conditions in wind/thunder/water/fire/earth order.
    for (item, cures) in [
        (6225, 8),
        (6226, 4),
        (6227, 1),
        (6228, 2),
        (6229, 16),
        (6230, 31),
    ] {
        for role in 0..5 {
            for mask in 0..32 {
                let mut state = seed.clone();
                state.inventory.add_stack(6306, 1);
                state.inventory.add_stack(item, 2);
                state.inventory.add_stack(6205, 1);
                for element in 0..5 {
                    if mask & (1 << element) == 0 {
                        assert!(state.stats.set_poison(role, element, 0));
                    }
                }
                if role != 0 {
                    let absent = state.battle_fields();
                    assert!(!state.use_item(role, item as i32, &data));
                    assert_eq!(state.battle_fields(), absent);
                    assert!(state.party.set_in_team(role, true));
                }
                let usable = mask & cures != 0;
                let mut expected = state.battle_fields();
                if usable {
                    accepted += 1;
                    for element in 0..5 {
                        if cures & (1 << element) != 0 {
                            assert!(expected.stats.set_poison(role, element, 0));
                        }
                    }
                    expected.inventory.remove_one(item);
                }
                assert_eq!(state.can_use_item(role, item as i32, &data), usable);
                assert_eq!(state.use_item(role, item as i32, &data), usable);
                assert_eq!(
                    state.battle_fields(),
                    expected,
                    "{role}, {item}, mask {mask}"
                );
                let mut restored = checkpoint(&slot, &state);
                assert!(!restored.use_item(role, item as i32, &data));
                assert_eq!(restored.battle_fields(), expected);
            }
        }
    }
    assert_eq!(accepted, 555);
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_spell_books_use_the_magic_role_mask_and_consume_once() {
    let data = shipped_stats_data();
    for (book, spell, excluded) in [
        (6409, 306, 2),
        (6410, 311, 0),
        (6411, 301, 1),
        (6412, 316, 4),
        (6413, 321, 3),
    ] {
        let item = data.item(book).unwrap();
        assert_eq!(
            (item.category, item.use_scope, item.use_context & 2),
            (3, 1, 2)
        );
        assert_eq!(item.usable_by, [false; 5]);
        for role in 0..5 {
            let mut state = PersistentState::new(PAL3_APP_NAME.into());
            state.party.set_in_team(role, true);
            state.inventory.add_stack(book, 2);
            let starter = [301, 321, 311, 316, 306][role as usize];
            let expected = role != excluded && spell != starter;
            assert_eq!(state.can_use_item(role, book as i32, &data), expected);
            assert_eq!(state.use_item(role, book as i32, &data), expected);
            assert!(!state.use_item(role, book as i32, &data));
            assert_eq!(state.inventory.quantity(book), 2 - i32::from(expected));
            assert_eq!(
                state.magic.progress(role, spell).is_some(),
                role != excluded
            );
        }
    }
}

#[test]
#[ignore = "requires original PAL3_ASSET_PATH"]
fn shipped_book_choices_keep_learned_spells_and_cast_counts_through_level_99() {
    // From PAL3 0x49ca70 and 0x4fa930. Each role can add three schools.
    // A mixed spell needs the indicated subset of that role's books, in
    // ascending item order (bit zero is the first usable book).
    const BOOKS: [[u32; 3]; 5] = [
        [6409, 6412, 6413],
        [6409, 6410, 6412],
        [6411, 6412, 6413],
        [6409, 6410, 6411],
        [6410, 6411, 6413],
    ];
    const MIXED: [&[(u8, u32)]; 5] = [
        &[(2, 326), (3, 327), (2, 329), (1, 332), (5, 333)],
        &[(5, 327), (6, 328), (2, 330), (3, 331), (1, 333)],
        &[(2, 328), (3, 329), (4, 330)],
        &[(4, 326), (1, 327), (2, 328), (4, 329), (3, 331), (5, 332)],
        &[(5, 330), (1, 331), (2, 332), (4, 333)],
    ];
    let data = shipped_stats_data();
    let mut gains = 0;
    for (index, books) in BOOKS.into_iter().enumerate() {
        let role = index as i32;
        for mask in 0u8..8 {
            let slot = Slot::new();
            let mut state = PersistentState::new(PAL3_APP_NAME.into());
            state.set_scene_name("Q01".into(), "b".into());
            state.party.set_in_team((role + 1) % 5, true);
            state.party.set_in_team(role, true);
            let mut schools = vec![[301, 321, 311, 316, 306][index]];
            for id in 6409..=6413 {
                state.inventory.add_stack(id, 2);
            }
            for (bit, book) in books.into_iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    assert!(state.use_item(role, book as i32, &data));
                    assert!(!state.use_item(role, book as i32, &data));
                    assert_eq!(state.inventory.quantity(book), 1);
                    schools.push([306, 311, 301, 316, 321][(book - 6409) as usize]);
                }
            }
            let inventory = state.inventory.clone();
            let start = state.stats.character(role).unwrap().level();
            assert_eq!(start, [1, 1, 14, 10, 13][index]);
            for level in start..=99 {
                if level > start {
                    // Advance to the next use threshold on already learned
                    // spells. Let the actual learning pass resolve all gains.
                    for id in 301..=333 {
                        let Some(p) = state.magic.progress(role, id) else {
                            continue;
                        };
                        if p.level < 3 {
                            let target = data.magic(id).unwrap().proficiency_uses[p.level as usize];
                            for _ in p.uses..target {
                                state.magic.record_cast(index, id);
                            }
                        }
                    }
                    assert!(state.stats.advance_level(role, &data));
                    assert_eq!(state.stats.character(role).unwrap().level(), level);
                    gains += state
                        .magic
                        .learn_after_level_up_gains(role, level, &data)
                        .len();
                }
                if level == start || matches!(level, 25 | 50 | 99) {
                    let before = state.battle_fields();
                    for active in [false, false, true, true] {
                        assert!(state.party.set_in_team(role, active));
                        state = checkpoint(&slot, &state);
                        assert_eq!(state.party.contains(role), active);
                        assert_eq!(state.inventory, inventory);
                        assert_eq!(state.magic, before.magic);
                        assert_eq!(state.stats, before.stats);
                    }
                    assert_eq!(state.battle_fields(), before);
                }
            }
            let expected = schools
                .into_iter()
                .flat_map(|first| first..first + 5)
                .chain(
                    MIXED[index]
                        .iter()
                        .filter_map(|&(required, id)| (mask & required == required).then_some(id)),
                )
                .collect::<BTreeSet<_>>();
            for id in 301..=333 {
                assert_eq!(
                    state.magic.progress(role, id).map(|p| p.level),
                    expected.contains(&id).then_some(3),
                    "role {role}, book mask {mask}, spell {id}"
                );
            }
        }
    }
    assert_eq!(gains, 2164); // 1,602 rank changes and 562 new spells or skills.
}
