//! Native out-of-battle spell books. The field inventory UI owns selection
//! and feedback. A book teaches the base spell without resolving a cast or
//! triggering the end-of-battle rank and successor scans.

use crate::openpal3::{
    loaders::stats::StatsData,
    states::persistent_state::PersistentState,
};

/// 0x49ca70 maps use_kind, not item order, to one spell. Keep context and
/// scope checks here so the adventure menu can use the same classification.
pub(crate) fn book_spell(id: i32, data: &StatsData) -> Option<u32> {
    let item = data.item(u32::try_from(id).ok()?)?;
    if item.category != 3 || item.use_context & 2 == 0 || item.use_scope != 1 {
        return None;
    }
    let spell = match item.use_kind {
        7 => 306,
        8 => 311,
        9 => 301,
        10 => 316,
        11 => 321,
        _ => return None,
    };
    let magic = data.magic(spell)?;
    (matches!(magic.kind, 1..=3) && magic.elements.contains(&true)).then_some(spell)
}

/// A book can only be used by a party member with that spell in their
/// catalog. Books do not use the item's equipment mask or HP restrictions.
pub(crate) fn can_read_book(
    state: &PersistentState,
    role: i32,
    id: i32,
    data: &StatsData,
) -> bool {
    let Some(spell) = book_spell(id, data) else {
        return false;
    };
    state.party().contains(role)
        && state.inventory().quantity(id as u32) > 0
        && data.magic(spell).is_some_and(|def| def.usable_by[role as usize])
        && state.magic().progress(role, spell).is_none()
}

/// 0x49cf80 appends to the role's learned list, writes back the field
/// catalog, then 0x49e616 consumes one. A refusal leaves both unchanged.
/// Returns the spell ID for the menu's learned-spell message.
pub(crate) fn read_book(
    state: &mut PersistentState,
    role: i32,
    id: i32,
    data: &StatsData,
) -> Option<u32> {
    let spell = book_spell(id, data)?;
    if !can_read_book(state, role, id, data) || !state.magic_mut().learn(role, spell, data) {
        return None;
    }
    // The bag was checked above and learn does not change it.
    let consumed = state.consume_world_item(id as u32);
    debug_assert!(consumed);
    Some(spell)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        loaders::stats::test_data_with_combat_items,
        states::magic::{MagicCatalogCursor, MagicGain, MagicState},
    };
    use fileformats::pal3::gdb::{ItemDefinition, MagicDefinition};
    use serde::Deserialize;
    use serde_json::json;

    fn book_data() -> StatsData {
        let spell = MagicDefinition {
            id: 306,
            kind: 1,
            elements: [false, true, false, false, false],
            usable_by: [true, true, false, true, true],
            ..Default::default()
        };
        let book = ItemDefinition {
            id: 6409,
            category: 3,
            use_scope: 1,
            use_kind: 7,
            use_context: 2,
            ..Default::default()
        };
        test_data_with_combat_items(&[], &[spell], &[book])
    }

    #[test]
    fn field_menu_teaches_a_book_and_advances_the_target() {
        use crate::openpal3::menu_state::Pal3MenuState;
        use std::{cell::RefCell, rc::Rc};
        let data = Rc::new(book_data());
        let mut state = PersistentState::new("OpenPAL3".into());
        state.party_mut().set_in_team(1, true);
        assert!(state.add_item(6409, 2, &data));
        let state = Rc::new(RefCell::new(state));
        let menu = Pal3MenuState::create(state.clone(), Some(data));
        assert_eq!(menu.item_use_scope(6409), 1);
        assert_eq!(menu.book_skill(6409), 306);
        assert_eq!(menu.item_target_hint(6409), 0);
        assert_eq!(menu.item_target_mask(6409, -1, true), 1);
        assert!(menu.use_item(0, 6409));
        assert!(!menu.use_item(0, 6409));
        assert_eq!(menu.item_target_hint(6409), 1);
        assert_eq!(menu.item_target_mask(6409, -1, false), 2);
        assert_eq!(state.borrow().inventory().quantity(6409), 1);
        assert!(menu.use_item(1, 6409));
        assert_eq!(menu.item_target_mask(6409, -1, true), 0);
    }

    #[test]
    fn books_require_the_recipient_and_do_not_consume_on_rejection() {
        let data = book_data();
        let mut state = PersistentState::new("OpenPAL3".into());
        assert_eq!(read_book(&mut state, 0, 6409, &data), None);
        assert!(state.grant_world_item(6409, &data));
        state.party_mut().set_in_team(2, true);
        for role in [-1, 1, 2, 5] {
            assert!(!can_read_book(&state, role, 6409, &data));
            assert_eq!(read_book(&mut state, role, 6409, &data), None);
            assert_eq!(state.inventory().quantity(6409), 1);
            assert_eq!(state.magic().progress(role, 306), None);
        }
        for invalid in [-1, 6408, 6411, 6427] {
            assert_eq!(book_spell(invalid, &data), None);
            assert_eq!(read_book(&mut state, 0, invalid, &data), None);
        }
        assert_eq!(state.inventory().quantity(6409), 1);
    }

    #[test]
    fn a_book_teaches_rank_one_once_without_refreshing_successors() {
        let data = book_data();
        let mut state = PersistentState::new("OpenPAL3".into());
        assert!(state.add_item(6409, 2, &data));
        assert_eq!(read_book(&mut state, 0, 6409, &data), Some(306));
        let spell = state.magic().progress(0, 306).unwrap();
        assert_eq!((spell.level, spell.uses), (0, 0));
        assert_eq!(state.inventory().quantity(6409), 1);
        state.magic_mut().record_cast(0, 306);
        assert_eq!(read_book(&mut state, 0, 6409, &data), None);
        assert_eq!(state.magic().progress(0, 306).unwrap().uses, 1);
        assert_eq!(state.inventory().quantity(6409), 1);
        state.party_mut().set_in_team(1, true);
        assert_eq!(read_book(&mut state, 1, 6409, &data), Some(306));
        assert!(!state.inventory().contains(6409));
        assert_eq!(state.magic().progress(1, 306).unwrap().uses, 0);
    }

    type Progress = Vec<[u32; 3]>;

    #[test]
    fn successor_lookup_reuses_a_valid_coordinate_only_during_one_victory() {
        let water = MagicDefinition {
            id: 316,
            kind: 2,
            elements: [true, false, false, false, false],
            usable_by: [true; 5],
            proficiency_uses: [15, 30, 45],
            learning_level: 3,
            successor_rank: 2,
            successor: 317,
            ..Default::default()
        };
        let after_water = MagicDefinition {
            id: 317,
            successor: 0,
            ..water.clone()
        };
        let wind = MagicDefinition {
            id: 303,
            elements: [false, false, true, false, false],
            learning_level: 20,
            successor_rank: 3,
            successor: 304,
            ..water.clone()
        };
        let data = test_data_with_combat_items(&[], &[water, after_water, wind], &[]);
        let mut state = restored(1, &[[303, 3, 0]]);
        let mut previous = restored(0, &[[316, 2, 0]]);
        let mut cursor = MagicCatalogCursor::default();
        let expected = vec![MagicGain::Learned(317)];
        assert_eq!(previous.victory_gains(0, 3, &data, false, &mut cursor), expected);
        // The standalone entry point has no access to another victory's cursor.
        assert!(state.refresh_spell_learning(1, 20, &data).is_empty());
        assert_eq!(state.victory_gains(1, 20, &data, false, &mut cursor), expected);
        assert!(state.progress(1, 304).is_none());
        assert_eq!(state.progress(1, 317).unwrap().level, 0);
    }

    #[derive(Deserialize)]
    struct LearningSnapshot {
        catalog: Vec<(Vec<u32>, Vec<u32>)>,
        levels: Vec<i32>,
        books: Vec<(i32, i32, i32, Progress, bool, i32, Progress)>,
        grants: Vec<(i32, u32, bool)>,
        script: Vec<(i32, i32, Progress)>,
        battle: Vec<Victory>,
        pairs: Vec<Pair>,
    }

    #[derive(Deserialize)]
    struct Pair {
        actors: [(i32, i32, Progress); 2],
        after: [Progress; 2],
        notices: Vec<Vec<u32>>,
        position: [usize; 2],
        ghost: bool,
    }

    #[derive(Deserialize)]
    struct Victory {
        name: String,
        role: i32,
        level: i32,
        gain: bool,
        active: bool,
        packet: u32,
        emit: bool,
        before: Progress,
        marked: Progress,
        after: Option<Progress>,
        partial: Option<Progress>,
        notices: Vec<Vec<u32>>,
        missing: Vec<[i32; 2]>,
    }

    fn pc_data() -> (StatsData, LearningSnapshot) {
        use common::store_ext::StoreExt2;
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let raw = std::fs::read(std::env::var("PAL3_LEARNING_ORACLE").unwrap()).unwrap();
        let snapshot: LearningSnapshot = serde_json::from_slice(&raw).unwrap();
        assert_eq!(snapshot.catalog.len(), 5);
        assert_eq!(snapshot.levels.len(), 100);
        for (index, &xp) in snapshot.levels.iter().enumerate() {
            assert_eq!(data.experience_threshold(index as i32 + 1), xp);
        }
        (data, snapshot)
    }

    fn restored(role: i32, before: &[[u32; 3]]) -> MagicState {
        let mut save = json!({"learned": [{}, {}, {}, {}, {}]});
        for &[id, rank, uses] in before {
            save["learned"][role as usize][id.to_string()] =
                json!({"level": rank - 1, "uses": uses});
        }
        serde_json::from_value(save).unwrap()
    }

    fn progress(state: &MagicState, role: i32, data: &StatsData) -> Progress {
        data.magics()
            .filter_map(|def| {
                let p = state.progress(role, def.id)?;
                Some([def.id, u32::from(p.level) + 1, u32::from(p.uses)])
            })
            .collect()
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_LEARNING_ORACLE from pal3_party_learning.py"]
    fn pc_party_learning_books_grants_and_script_levels_match_x86() {
        let (data, snapshot) = pc_data();
        assert_eq!(snapshot.books.len(), 90);
        assert_eq!(snapshot.grants.len(), 935);
        assert_eq!(snapshot.script.len(), 495);
        assert_eq!(snapshot.grants.iter().filter(|g| g.2).count(), 163);
        for (role, id, count, before, allowed, left, after) in snapshot.books {
            let mut state = PersistentState::new("OpenPAL3".into());
            state.party_mut().set_in_team(role, true);
            *state.magic_mut() = restored(role, &before);
            assert!(state.add_item(id, count, &data));
            let grant = book_spell(id, &data).unwrap();
            assert_eq!(can_read_book(&state, role, id, &data), allowed);
            assert_eq!(read_book(&mut state, role, id, &data), allowed.then_some(grant));
            assert_eq!(state.inventory().quantity(id as u32), left);
            assert_eq!(progress(state.magic(), role, &data), after, "role={role} book={id}");
        }
        for (role, spell, expected) in snapshot.grants {
            let mut state = restored(role, &[]);
            let (skills, catalog) = &snapshot.catalog[role as usize];
            assert_eq!(skills.contains(&spell) || catalog.contains(&spell), expected);
            assert_eq!(state.learn(role, spell, &data), expected, "role={role} spell={spell}");
            if expected {
                let rank = if catalog.contains(&spell) { 3 } else { 1 };
                let uses = if catalog.contains(&spell) { 29 } else { 0 };
                let original = restored(role, &[[spell, rank, uses]]);
                let mut retry = original.clone();
                assert!(retry.learn(role, spell, &data));
                assert_eq!(original, retry);
            } else {
                assert!(state.progress(role, spell).is_none());
            }
        }
        for (role, level, after) in snapshot.script {
            let mut state = restored(role, &[]);
            state.learn_from_script_level(role, level, &data);
            assert_eq!(progress(&state, role, &data), after, "role={role} level={level}");
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_LEARNING_ORACLE from pal3_party_learning.py"]
    fn pc_party_learning_packets_and_victory_notices_match_x86() {
        let (data, snapshot) = pc_data();
        assert_eq!(snapshot.battle.len(), 3063);
        let mut partial = 0;
        let mut emitted = 0;
        let mut missing = 0;
        for (index, row) in snapshot.battle.iter().enumerate() {
            let case = format!("#{index} {} role={} level={}", row.name, row.role, row.level);
            let mut state = restored(row.role, &row.before);
            if row.emit {
                assert_ne!(row.packet, 0);
                state.record_cast(row.role as usize, row.packet);
                emitted += 1;
            }
            assert_eq!(progress(&state, row.role, &data), row.marked, "{case}");
            let mut events = Vec::new();
            let role = row.role as u32;
            let gains = if !row.active {
                Vec::new()
            } else if row.gain {
                events.push(vec![0x5025c0, role, row.level as u32]);
                state.learn_after_level_up_gains(row.role, row.level, &data)
            } else {
                state.refresh_spell_learning_gains(row.role, row.level, &data)
            };
            for gain in gains {
                events.push(match gain {
                    MagicGain::Learned(id) => vec![0x502950, role, id],
                    MagicGain::Rank { spell, level } => {
                        vec![0x502cc0, role, spell, u32::from(level)]
                    }
                });
            }
            let result = progress(&state, row.role, &data);
            missing += row.missing.len();
            if let Some(after) = &row.after {
                assert_eq!(&result, after, "{case}");
                assert_eq!(events, row.notices, "{case}");
            } else {
                // The native lookup failed without initializing the result
                // coordinates. Compare only observations before the bad read.
                assert_eq!(row.missing.last(), Some(&[0, -1]));
                assert!(events.starts_with(&row.notices), "{case}");
                for known in row.partial.as_ref().unwrap() {
                    assert!(result.contains(known), "{case}");
                }
                partial += 1;
            }
            let (skills, spells) = &snapshot.catalog[row.role as usize];
            assert!(result.iter().all(|r| skills.contains(&r[0]) || spells.contains(&r[0])));
        }
        assert_eq!((partial, emitted, missing), (16, 772, 117));
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_LEARNING_ORACLE from pal3_party_learning.py"]
    fn pc_party_learning_cross_role_cursor_lasts_one_victory() {
        let (data, snapshot) = pc_data();
        assert_eq!(snapshot.pairs.len(), 161);
        let mut empty_slots = 0;
        for (index, pair) in snapshot.pairs.iter().enumerate() {
            let mut cursor = MagicCatalogCursor::default();
            let mut notices = vec![];
            for (i, (role, level, before)) in pair.actors.iter().enumerate() {
                let mut state = restored(*role, before);
                if i == 1 {
                    let mut isolated = state.clone();
                    assert!(isolated.refresh_spell_learning(*role, *level, &data).is_empty());
                }
                for gain in state.victory_gains(*role, *level, &data, false, &mut cursor) {
                    let MagicGain::Learned(id) = gain else {
                        panic!("unexpected rank change in pair {index}");
                    };
                    notices.push(vec![0x502950, *role as u32, id]);
                }
                assert_eq!(progress(&state, *role, &data), pair.after[i], "pair {index}");
            }
            let [row, col] = pair.position;
            let target = pair.actors[1].0 as usize;
            let slot = snapshot.catalog[target].1[row * 8 + col];
            assert_eq!(slot == 0, pair.ghost);
            if pair.ghost {
                // The PC sets a flag on a zero slot and announces ID 0. No
                // spell is learned, and the port emits no invalid UI event.
                assert_eq!(pair.notices.len(), 2);
                assert_eq!(pair.notices[1], vec![0x502950, target as u32, 0]);
                assert_eq!(notices, pair.notices[..1]);
                empty_slots += 1;
            } else {
                assert_eq!(notices, pair.notices, "pair {index}");
            }
        }
        assert_eq!(empty_slots, 33);
    }
}
