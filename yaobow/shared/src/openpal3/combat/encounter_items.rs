//! 0x49d11e routes five items to 0x410580. Four flags in the party
//! block and one separate byte share the same elapsed time (0xc10cd0).
use fileformats::pal3::gdb::ItemDefinition;
use serde::{Deserialize, Serialize};

const ITEMS: [u32; 5] = [6402, 6404, 6403, 6406, 6405];

#[derive(Default, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub(crate) struct EncounterItems {
    flags: [bool; 5],
    elapsed: f32,
}

impl EncounterItems {
    pub(crate) fn inactive(&self) -> bool {
        !self.flags.contains(&true)
    }

    pub(crate) fn accepts(item: &ItemDefinition) -> bool {
        item.category == 3
            && item.use_context & 2 != 0
            && item.use_scope == 2
            && item.use_kind == if item.id == 6405 { 4 } else { 0 }
            && ITEMS.contains(&item.id)
    }

    pub(crate) fn activate(&mut self, id: u32) {
        let index = ITEMS
            .iter()
            .position(|&v| v == id)
            .expect("checked encounter item");
        self.flags[index] = true;
        self.elapsed = 0.;
    }

    pub(crate) fn advance(&mut self, elapsed: f32) {
        if self.inactive() || !elapsed.is_finite() || elapsed < 0. {
            return;
        }
        // 0x40c54b stores f32 without popping the x87 sum. The comparison
        // may still see a value just below 60 when the stored value is 60.
        let sum = f64::from(self.elapsed) + f64::from(elapsed);
        self.elapsed = sum as f32;
        if sum >= 60. {
            self.flags.fill(false);
        }
    }

    pub(crate) fn repellent(self) -> bool {
        self.flags[0]
    }
    pub(crate) fn fear(self) -> bool {
        self.flags[1]
    }
    pub(crate) fn show_count(self) -> bool {
        self.flags[2]
    }
    pub(crate) fn experience_bonus(self) -> f32 {
        if self.flags[3] { 20. } else { 0. }
    }
    pub(crate) fn formation_size(self, count: u8) -> u8 {
        if self.flags[4] { 6 } else { count }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        asset_manager::AssetManager, scene::mechanism_tests::UnusedFactory,
        states::persistent_state::PersistentState,
    };
    use std::rc::Rc;

    #[test]
    fn using_a_second_item_refreshes_all_effects_and_compare_precedes_rounding() {
        let mut items = EncounterItems::default();
        items.activate(6402);
        items.advance(59.);
        items.activate(6405);
        items.advance(59.875);
        items.advance(0.124999);
        assert_eq!(items.elapsed, 60.);
        assert!(items.repellent());
        assert_eq!(items.formation_size(2), 6);
        items.advance(0.);
        assert!(items.inactive());
        assert_eq!(items.formation_size(2), 2);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_ENCOUNTER_ITEMS from pal3_encounter_items.py"]
    fn native_encounter_item_sequences_use_the_real_inventory_and_timer() {
        let assets = AssetManager::new(
            Rc::new(UnusedFactory),
            Rc::new(packfs::init_virtual_fs(
                std::env::var("PAL3_ASSET_PATH").unwrap(),
                None,
            )),
        );
        let data = assets.stats_data();
        let bytes = std::fs::read(std::env::var("PAL3_ENCOUNTER_ITEMS").unwrap()).unwrap();
        let cases: Vec<Vec<(u32, u32, [u32; 6])>> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(cases.len(), 655);
        let mut checks = 0;
        for rows in cases {
            let mut save = PersistentState::new(String::new());
            for (id, delta, expected) in rows {
                if id != 0 {
                    assert_eq!(save.item_use_scope(id as i32, &data), 2);
                    assert!(save.add_item(id as i32, 1, &data));
                    assert!(!save.use_item(0, id as i32, &data));
                    assert!(save.use_item(-1, id as i32, &data));
                    assert!(!save.use_item(-1, id as i32, &data));
                } else {
                    save.advance_encounter_items(f32::from_bits(delta));
                }
                let items = save.encounter_items();
                let actual = [
                    items.repellent() as u32,
                    items.fear() as u32,
                    items.show_count() as u32,
                    (items.experience_bonus() == 20.) as u32,
                    (items.formation_size(3) == 6) as u32,
                    items.elapsed.to_bits(),
                ];
                assert_eq!(actual, expected, "row {checks}: {id}/{delta}");
                if id != 0 {
                    let json = serde_json::to_vec(&save).unwrap();
                    save = serde_json::from_slice(&json).unwrap();
                    assert_eq!(save.encounter_items(), items);
                }
                checks += 1;
            }
        }
        assert_eq!(checks, 7195);
        eprintln!("Checked {checks} timed effects on 655 menu sequences");
    }
}
