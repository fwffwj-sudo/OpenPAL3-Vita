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
