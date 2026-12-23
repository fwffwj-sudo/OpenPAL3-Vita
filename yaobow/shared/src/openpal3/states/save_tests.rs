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
    state.set_position(Vec3::new(1., f32::NAN, 3.));
    reject(&state);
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
fn center_swaps_only_present_members_and_reentry_uses_the_first_free_slot() {
    let slot = Slot::new();
    let mut state = PersistentState::new(PAL3_APP_NAME.into());
    state.set_scene_name("Q03".into(), "q03".into());
    for role in 1..5 {
        assert!(state.party.set_in_team(role, true));
    }
    for invalid in [0, 7, 255] {
        assert!(!state.party.place_member(0, invalid));
    }
    assert!(state.party.place_member(2, 6));
    assert!(state.party.place_member(4, 6));
    assert_eq!(state.party.formation_slot(2), Some(5));
    assert_eq!(state.party.formation_slot(4), Some(6));
    state = checkpoint(&slot, &state);
    assert!(state.party.set_in_team(4, false));
    assert!(!state.party.place_member(4, 2));
    assert!(state.party.place_member(0, 6));
    assert_eq!(state.party.formation_slot(4), Some(6));
    state = checkpoint(&slot, &state);
    assert!(state.party.set_in_team(4, true));
    let loaded = checkpoint(&slot, &state);
    assert_eq!(
        [0, 1, 2, 3, 4].map(|r| loaded.party.formation_slot(r).unwrap()),
        [6, 1, 5, 4, 2]
    );
}
