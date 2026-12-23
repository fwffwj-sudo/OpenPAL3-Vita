//! Magic sword purification, from the field menu to the battle weapon.
//!
//! Keep the UI's reserved materials separate from persistent state. Selection,
//! preview, decline and confirmation have different side effects on PC.

use crate::openpal3::{
    loaders::stats::StatsData,
    states::inventory::{InventoryState, ItemStack},
};
use fileformats::pal3::gdb::ItemDefinition;

use super::{native_integer, sword::MagicSwordCharge};

#[path = "forge_menu.rs"]
pub(crate) mod menu;

const STONE: u32 = 6408;
const SWORD: u32 = 6603;
const MAX_POINTS: i32 = 300;
const MAX_ROWS: usize = 99;
const FALLBACK: u32 = 2224;

// 0x4ab5e0 initializes eleven pairs. 0x4aaa22 caps the preview index at
// nine, so the final 205..265 range is never used for a normal confirmation.
const ATTACK_LIMITS: [(i32, i32); 11] = [
    (40, 70),
    (60, 90),
    (70, 110),
    (90, 120),
    (90, 130),
    (95, 145),
    (110, 160),
    (120, 185),
    (140, 200),
    (150, 220),
    (205, 265),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ForgeState {
    pub attack_bonus: i32,
    /// Native selection order is water, fire, thunder, wind, earth.
    pub element: u8,
    pub charge: MagicSwordCharge,
    pub cultivation: i32,
    /// DE5F98 and DE5FA0 / DE5FA5 each have five bytes. Pack the low bits
    /// independently. Completing a pair does not set the second face byte.
    pub completed: u8,
    pub face_one: u8,
    pub face_zero: u8,
}

impl Default for ForgeState {
    fn default() -> Self {
        Self {
            attack_bonus: 35,
            element: 3,
            charge: MagicSwordCharge::new(FALLBACK, 10),
            cultivation: 0,
            completed: 0,
            face_one: 0,
            face_zero: 0,
        }
    }
}

/// Mask comparison at 0x4aafe0. Select by the exact five GDB flags. There
/// are fewer sword techniques than masks, including several three-element gaps.
fn sword_spell(data: &StatsData, completed: u8) -> u32 {
    let mask = [0, 1, 3, 2, 4].map(|bit| completed & (1 << bit) != 0);
    data.magics()
        .find(|m| m.kind == 4 && m.elements == mask)
        .map_or(FALLBACK, |m| m.id)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Materials {
    points: i32,
    non_weapons: i32,
    weapons: i32,
    weapon_attack: i32,
    accessory_attack: i32,
    accessory_defense: i32,
    armor_defense: i32,
    accessories: i32,
    armor: i32,
}

impl Materials {
    /// 0x4aa320 and 0x4aa680 add or remove exactly one copy.
    fn update(&mut self, item: &ItemDefinition, count: i32) {
        self.points += item.forge_points * count;
        let attack = i32::from(item.amounts[3]) * count;
        let defense = i32::from(item.amounts[4]) * count;
        match item.category {
            11 => {
                self.weapons += count;
                self.weapon_attack += attack;
            }
            10 => {
                self.non_weapons += count;
                self.accessories += count;
                self.accessory_attack += attack;
                self.accessory_defense += defense;
            }
            7..=9 => {
                self.non_weapons += count;
                self.armor += count;
                self.armor_defense += defense;
            }
            _ => unreachable!("only the five equipment tabs supply materials"),
        }
    }

    fn gain(&self, previous: i32) -> i32 {
        previous
            .wrapping_add(self.non_weapons / 5 - self.weapons / 2)
            .clamp(1, 20)
    }

    fn attack(&self, cultivation: i32) -> i32 {
        // 0x4ab0a0: test positive sums separately. IDIV precedes floating
        // arithmetic. Two single-precision stores precede FISTP.
        let average = |sum: i32, n: i32| if sum > 0 && n > 0 { sum / n } else { 0 };
        let defense = average(self.armor_defense, self.armor);
        let factor = f64::from(self.armor) * f64::from(0.01f32) + f64::from(0.9f32);
        let armor = native_integer((f64::from(defense) * factor * f64::from(0.2f32)) as f32);
        let total = average(self.weapon_attack, self.weapons)
            + average(self.accessory_attack, self.accessories)
            + average(self.accessory_defense, self.accessories)
            + armor;
        let multiplier = 1.0 + f64::from(cultivation) * f64::from(0.02f32);
        native_integer((multiplier * f64::from(total)) as f32)
    }
}

/// Inputs to the two sets of element controls in 0x4adc30.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ForgeControls {
    pub equipped_weapon: u32,
    pub panel_active: bool,
    pub buttons_enabled: bool,
    pub visible_side: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ForgePreview {
    pub raw_attack: i32,
    pub result: ForgeState,
}

/// A session starts with a copy of the sword and inventory. The caller applies
/// both values returned by close together. No implicit auto-equip or script
/// item grants occur while moving materials between the bag and the list.
pub(crate) struct ForgeSession<D: std::ops::Deref<Target = StatsData>> {
    data: D,
    state: ForgeState,
    bag: InventoryState,
    side: Option<u8>,
    selected: Vec<ItemStack>,
    totals: Materials,
    pending: Option<ForgePreview>,
}

impl<D: std::ops::Deref<Target = StatsData>> ForgeSession<D> {
    pub(crate) fn new(state: ForgeState, bag: &InventoryState, data: D) -> Self {
        Self {
            data,
            state,
            bag: bag.clone(),
            side: None,
            selected: Vec::new(),
            totals: Materials::default(),
            pending: None,
        }
    }

    pub(crate) fn state(&self) -> ForgeState {
        self.state
    }

    pub(crate) fn inventory(&self) -> &InventoryState {
        &self.bag
    }

    pub(crate) fn selected(&self) -> &[ItemStack] {
        &self.selected
    }

    pub(crate) fn points(&self) -> i32 {
        self.totals.points
    }

    pub(crate) fn select(&mut self, controls: ForgeControls, element: u8, side: u8) -> bool {
        if self.side.is_some()
            || controls.equipped_weapon != SWORD
            || !controls.panel_active
            || !controls.buttons_enabled
            || controls.visible_side != side
            || side > 1
            || element >= 5
            || self.bag.quantity(STONE) <= 0
        {
            return false;
        }
        // The PC stores the element even if that face is already marked.
        self.state.element = element;
        let marked = if side == 1 { self.state.face_one } else { self.state.face_zero };
        if (self.state.completed | marked) & (1 << element) != 0 {
            return false;
        }
        self.side = Some(side);
        true
    }

    pub(crate) fn add_material(&mut self, id: u32) -> bool {
        let Some(item) = self.data.item(id) else {
            return false;
        };
        if self.side.is_none()
            || self.pending.is_some()
            || self.bag.quantity(id) <= 0
            || !matches!(item.category, 7..=11)
            || !(1..=MAX_POINTS - self.totals.points).contains(&item.forge_points)
        {
            return false;
        }
        if let Some(stack) = self.selected.iter_mut().find(|s| s.id == id) {
            stack.count += 1;
        } else if self.selected.len() < MAX_ROWS {
            self.selected.push(ItemStack { id, count: 1 });
        } else {
            return false;
        }
        self.totals.update(item, 1);
        self.bag.remove_one(id);
        true
    }

    pub(crate) fn remove_material(&mut self, row: usize) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(stack) = self.selected.get_mut(row) else {
            return false;
        };
        let Some(item) = self.data.item(stack.id) else {
            return false;
        };
        self.bag.add_stack(stack.id, 1);
        self.totals.update(item, -1);
        stack.count -= 1;
        if stack.count == 0 {
            self.selected.remove(row);
        }
        true
    }

    pub(crate) fn preview(&mut self) -> Option<ForgePreview> {
        let side = self.side?;
        if self.totals.points <= 0 {
            return None;
        }
        if self.pending.is_some() {
            return self.pending;
        }
        let bit = 1 << self.state.element;
        // 0x4aa9c0 mutates these two fields before asking for confirmation.
        self.state.cultivation = (self.state.cultivation.clamp(0, 9) + 1).min(9);
        if (self.state.face_one | self.state.face_zero) & bit != 0 {
            self.state.completed |= bit;
        }
        let mut result = self.state;
        let raw_attack = self.totals.attack(result.cultivation);
        let (min, max) = ATTACK_LIMITS[result.cultivation as usize];
        result.attack_bonus = raw_attack.clamp(min, max);
        result.charge.spell_id = sword_spell(&self.data, result.completed);
        result.charge.gain_per_marker = self.totals.gain(result.charge.gain_per_marker);
        if result.completed & bit == 0 {
            if side == 1 {
                result.face_one |= bit;
            } else {
                result.face_zero |= bit;
            }
        }
        self.pending = Some(ForgePreview { raw_attack, result });
        self.pending
    }

    /// 0x4ad9f1 subtracts one even when preview hit the cap of nine.
    /// The reserved list remains intact until the player leaves or confirms.
    pub(crate) fn decline(&mut self) -> bool {
        if self.pending.take().is_none() {
            return false;
        }
        self.state.cultivation = (self.state.cultivation - 1).max(0);
        self.state.completed &= !(1 << self.state.element);
        true
    }

    pub(crate) fn confirm(&mut self) -> bool {
        let Some(preview) = self.pending.take() else {
            return false;
        };
        self.state = preview.result;
        self.bag.remove_one(STONE);
        self.side = None;
        self.totals = Materials::default();
        self.selected.clear();
        true
    }

    pub(crate) fn cancel_selection(&mut self) {
        self.decline();
        for stack in self.selected.drain(..) {
            self.bag.add_stack(stack.id, stack.count);
        }
        self.totals = Materials::default();
        self.side = None;
    }

    pub(crate) fn close(mut self) -> (ForgeState, InventoryState) {
        self.cancel_selection();
        (self.state, self.bag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        loaders::stats::test_data_with_combat_items,
        states::stats::{Attributes, StatsState},
    };
    use fileformats::pal3::gdb::MagicDefinition;
    use serde::Deserialize;
    use std::collections::{BTreeMap, BTreeSet};

    fn controls(side: u8) -> ForgeControls {
        ForgeControls {
            equipped_weapon: SWORD,
            panel_active: true,
            buttons_enabled: true,
            visible_side: side,
        }
    }

    fn sample() -> (InventoryState, StatsData) {
        let mut weapon = ItemDefinition {
            id: 82005,
            category: 11,
            forge_points: 99,
            ..Default::default()
        };
        weapon.amounts[3] = 250;
        let armor = ItemDefinition {
            id: 80003,
            category: 8,
            forge_points: 3,
            ..Default::default()
        };
        let wind = MagicDefinition {
            id: 2201,
            kind: 4,
            elements: [false, false, true, false, false],
            ..Default::default()
        };
        let mut bag = InventoryState::default();
        bag.add_stack(6408, 2);
        bag.add_stack(82005, 4);
        bag.add_stack(80003, 10);
        (bag, test_data_with_combat_items(&[], &[wind], &[weapon, armor]))
    }

    #[test]
    fn field_menu_forges_two_faces_without_losing_the_charge_or_stale_items() {
        use crate::openpal3::{menu_state::Pal3MenuState, states::persistent_state::PersistentState};
        use std::{cell::RefCell, rc::Rc};
        let (bag, data) = sample();
        let data = Rc::new(data);
        let mut state = PersistentState::new("OpenPAL3".into());
        state.set_sword_enabled(true);
        state.stats_mut().set_jingtian_weapon(SWORD, &data);
        state.stats_mut().set_magic_sword_charge(73.5);
        let before = state.battle_fields();
        let mut next = before.clone();
        next.inventory = bag.clone();
        state.commit_battle_fields(&before, next).unwrap();
        let state = Rc::new(RefCell::new(state));
        let menu = Pal3MenuState::create(state.clone(), Some(data.clone()));
        assert!(menu.forge_select(3, 0));
        assert_eq!(menu.forge_row(false, -1, 0), 2);
        assert!(menu.forge_add(82005));
        assert_eq!(menu.forge_row(true, 0, 2), 99);
        assert!(menu.forge_preview());
        assert_eq!(menu.sword_value(0, true), 90);
        assert_eq!(menu.sword_value(0, false), 35);
        assert!(!menu.forge_remove(0));
        assert!(menu.forge_confirm(false));
        assert!(menu.forge_remove(0));
        menu.forge_cancel();
        assert_eq!(state.borrow().inventory(), &bag);
        for side in 0..2 {
            assert!(menu.forge_select(3, side));
            assert!(menu.forge_add(82005));
            assert!(menu.forge_preview());
            if side == 1 {
                assert_eq!(menu.sword_value(1, true), 2201);
                assert_eq!(menu.sword_value(1, false), 2224);
            }
            assert!(menu.forge_confirm(true));
            assert!(!menu.forge_confirm(true));
            assert_eq!(menu.sword_value(16 + side, false), 1);
        }
        let world = state.borrow();
        assert_eq!(world.inventory().quantity(STONE), 0);
        assert_eq!(world.inventory().quantity(82005), 2);
        let json = serde_json::to_value(world.stats()).unwrap();
        let restored: StatsState = serde_json::from_value(json.clone()).unwrap();
        let sword = restored.sword_state();
        assert_eq!((sword.completed, sword.face_zero, sword.face_one), (8, 8, 0));
        assert_eq!(restored.magic_sword_charge_config().0, 2201);
        assert_eq!(restored.magic_sword_charge(), 73.5);
        let mut old = json;
        for name in ["completed", "face_one", "face_zero"] {
            old["magic_sword"].as_object_mut().unwrap().remove(name);
        }
        let restored: StatsState = serde_json::from_value(old).unwrap();
        assert_eq!(restored.sword_state().completed, 0);
        assert_eq!(restored.magic_sword_charge(), 73.5);
        drop(world);
        let before = state.borrow().battle_fields();
        let mut next = before.clone();
        next.inventory.add_stack(STONE, 1);
        state.borrow_mut().commit_battle_fields(&before, next).unwrap();
        assert!(!menu.forge_select(3, 1));
        assert!(menu.forge_select(4, 1));
        assert!(menu.forge_add(82005));
        assert!(menu.forge_preview());
        assert!(state.borrow_mut().grant_world_item(80003, &data));
        assert!(!menu.forge_confirm(true));
        assert_eq!(state.borrow().inventory().quantity(80003), 11);
        assert_eq!(state.borrow().inventory().quantity(STONE), 1);
    }

    #[test]
    fn reserved_materials_are_reversible_and_the_stone_is_not_spent_at_preview() {
        let (bag, data) = sample();
        let mut menu = ForgeSession::new(ForgeState::default(), &bag, &data);
        assert!(!menu.add_material(82005));
        assert!(menu.select(controls(0), 3, 0));
        assert_eq!(menu.preview(), None);
        for id in [82005, 82005, 82005, 80003] {
            assert!(menu.add_material(id));
        }
        assert_eq!(menu.points(), 300);
        assert_eq!(menu.selected().len(), 2);
        assert_eq!(menu.selected()[0].count, 3);
        assert!(!menu.add_material(80003));
        assert_eq!(menu.inventory().quantity(80003), 9);
        assert_eq!(menu.preview().unwrap().result.attack_bonus, 90);
        assert_eq!(menu.inventory().quantity(STONE), 2);
        assert!(!menu.remove_material(0));
        assert!(menu.decline());
        assert!(menu.remove_material(0));
        assert!(menu.remove_material(1));
        assert_eq!(menu.points(), 198);
        assert_eq!(menu.selected().len(), 1);
        assert_eq!(menu.close(), (ForgeState::default(), bag));
    }

    #[test]
    fn two_faces_unlock_a_spell_and_preserve_existing_charge() {
        let (bag, data) = sample();
        let mut state = ForgeState::default();
        state.charge.charge = 187.5;
        let mut menu = ForgeSession::new(state, &bag, &data);
        for side in [0, 1] {
            assert!(menu.select(controls(side), 3, side));
            for _ in 0..5 {
                assert!(menu.add_material(80003));
            }
            let staged = menu.preview().unwrap();
            assert_eq!(menu.preview(), Some(staged));
            assert!(menu.confirm());
            assert!(!menu.confirm());
            assert!(!menu.select(controls(side), 3, side));
            assert_eq!(menu.state.charge.spell_id, if side == 0 { FALLBACK } else { 2201 });
        }
        let (mut result, next) = menu.close();
        assert_eq!(next.quantity(STONE), 0);
        assert_eq!(result.completed, 8);
        assert_eq!((result.face_zero, result.face_one), (8, 0));
        assert_eq!(result.charge.charge, 187.5);
        result.charge.advance_marker();
        assert_eq!(result.charge.charge, 199.5);
        assert!(!result.charge.can_release());
    }

    #[test]
    fn decline_at_the_ninth_stage_decrements_from_the_cap() {
        let (bag, data) = sample();
        let state = ForgeState {
            cultivation: 9,
            face_one: 31,
            completed: 15,
            ..Default::default()
        };
        let mut menu = ForgeSession::new(state, &bag, &data);
        assert!(menu.select(controls(0), 4, 0));
        assert!(menu.add_material(82005));
        let preview = menu.preview().unwrap();
        assert_eq!(preview.result.cultivation, 9);
        assert_eq!(preview.result.attack_bonus, 220);
        assert_eq!(menu.state().completed, 31);
        assert!(menu.decline());
        assert_eq!(menu.state().completed, 15);
        assert_eq!(menu.state().cultivation, 8);
        assert_eq!(menu.inventory().quantity(82005), 3);
        let (after, _) = menu.close();
        assert_eq!(after.element, 4);
        assert_eq!(after.attack_bonus, 35);
    }

    #[test]
    fn armor_contribution_and_final_attack_are_independently_rounded() {
        let materials = Materials {
            armor_defense: 35 * 22,
            armor: 35,
            weapons: 1,
            weapon_attack: 130,
            ..Default::default()
        };
        // The armor contribution is 5.5 before rounding to six.
        assert_eq!(materials.attack(1), 139);
        let ties = Materials {
            weapons: 1,
            weapon_attack: 35,
            ..Default::default()
        };
        assert_eq!(ties.attack(5), 38);
    }

    type Snapshot = [i32; 9];
    type Stacks = Vec<(u32, i32)>;
    type Operation = (i32, bool, [i32; 9], Stacks, Stacks);

    fn restore(r: Snapshot) -> ForgeState {
        ForgeState {
            element: r[0] as u8,
            cultivation: r[1],
            attack_bonus: r[2],
            charge: MagicSwordCharge {
                spell_id: r[3] as u32,
                gain_per_marker: r[4],
                charge: f32::from_bits(r[5] as u32),
            },
            completed: r[6] as u8,
            face_one: r[7] as u8,
            face_zero: r[8] as u8,
        }
    }

    fn counters(m: Materials) -> [i32; 9] {
        [
            m.points,
            m.non_weapons,
            m.weapons,
            m.weapon_attack,
            m.accessory_attack,
            m.accessory_defense,
            m.armor_defense,
            m.accessories,
            m.armor,
        ]
    }

    #[derive(Deserialize)]
    struct Trace {
        bounds: [(i32, i32); 11],
        gates: Vec<(u8, u8, String, Snapshot, bool, Snapshot)>,
        materials: Vec<(u32, i32, bool, [i32; 9])>,
        recipes: Vec<Recipe>,
        chain: Vec<(Snapshot, u8, u8, Snapshot, u32)>,
        queue: Vec<(Stacks, Vec<Operation>, Stacks)>,
    }

    #[derive(Deserialize)]
    struct Recipe {
        before: Snapshot,
        element: u8,
        side: u8,
        materials: Vec<u32>,
        flags: Vec<bool>,
        totals: [i32; 9],
        preview: Snapshot,
        predicted: [i32; 3],
        declined: Option<Snapshot>,
        raw: Option<i32>,
        after: Snapshot,
        bag: BTreeMap<u32, i32>,
        attributes: Option<[i32; 12]>,
        charged: Option<u32>,
    }

    fn pc_data() -> (StatsData, Trace) {
        use common::store_ext::StoreExt2;
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let raw = std::fs::read(std::env::var("PAL3_FORGE_ORACLE").unwrap()).unwrap();
        let trace: Trace = serde_json::from_slice(&raw).unwrap();
        assert_eq!(trace.bounds, ATTACK_LIMITS);
        (data, trace)
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_FORGE_ORACLE from pal3_party_forge.py"]
    fn pc_party_forge_gates_and_materials_match_x86() {
        let (data, trace) = pc_data();
        assert_eq!(trace.gates.len(), 240);
        for (element, side, block, before, ok, after) in trace.gates {
            let mut bag = InventoryState::default();
            let mut gate = controls(side);
            if block != "stone" {
                bag.add_stack(STONE, 1);
            }
            match block.as_str() {
                "weapon" => gate.equipped_weapon = 6602,
                "off" => gate.panel_active = false,
                "locked" => gate.buttons_enabled = false,
                "wrong_side" => gate.visible_side = 1 - side,
                "ok" | "stone" => {}
                _ => unreachable!(),
            }
            let mut menu = ForgeSession::new(restore(before), &bag, &data);
            assert_eq!(menu.select(gate, element, side), ok, "{block}");
            assert_eq!(menu.state(), restore(after));
        }
        assert_eq!(trace.materials.len(), 408);
        assert_eq!(trace.materials.iter().filter(|row| row.2).count(), 202);
        for (id, count, expected, totals) in trace.materials {
            let mut bag = InventoryState::default();
            bag.add_stack(id, count);
            if id != STONE {
                bag.add_stack(STONE, 1);
            }
            let mut menu = ForgeSession::new(ForgeState::default(), &bag, &data);
            assert!(menu.select(controls(1), 0, 1));
            assert_eq!(menu.add_material(id), expected, "item {id}");
            assert_eq!(counters(menu.totals), totals);
            assert_eq!(menu.remove_material(0), expected);
            assert_eq!(menu.inventory(), &bag);
            assert!(menu.preview().is_none());
        }
    }


    fn check_saved_attributes(data: &StatsData, state: ForgeState, expected: [i32; 12]) {
        // The field-state branch owns the save schema. Exercise its real
        // attribute computation with a zero base as in the PC fixture.
        let mut save = serde_json::to_value(StatsState::default()).unwrap();
        save["characters"][0]["base"] = serde_json::to_value(Attributes::default()).unwrap();
        save["magic_sword"] = serde_json::json!({
            "element": state.element,
            "attack_bonus": state.attack_bonus,
            "spell_id": state.charge.spell_id,
            "charge_per_marker": state.charge.gain_per_marker,
            "charge_bits": state.charge.charge.to_bits(),
            "cultivation": state.cultivation
        });
        let mut stats: StatsState = serde_json::from_value(save).unwrap();
        stats.set_equipment(0, 5, Some(SWORD), data);
        let a = stats.attributes(0, data).unwrap();
        assert_eq!(a.attack, expected[3]);
        assert_eq!(a.elements, expected[7..]);
        assert_eq!(stats.magic_sword_charge_config(), (state.charge.spell_id, state.charge.gain_per_marker));
        assert_eq!(stats.magic_sword_charge().to_bits(), state.charge.charge.to_bits());
        assert_eq!(stats.magic_sword_cultivation(), state.cultivation);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_FORGE_ORACLE from pal3_party_forge.py"]
    fn pc_party_forge_recipes_and_marker_charge_match_x86() {
        let (data, trace) = pc_data();
        let mut masks = BTreeSet::new();
        let mut spells = BTreeSet::new();
        assert_eq!(trace.recipes.len(), 626);
        for (index, row) in trace.recipes.into_iter().enumerate() {
            let mut bag = InventoryState::default();
            bag.add_stack(STONE, 2);
            for &k in &row.materials {
                bag.add_stack(k, 1);
            }
            let mut menu = ForgeSession::new(restore(row.before), &bag, &data);
            assert!(menu.select(controls(row.side), row.element, row.side));
            assert_eq!(row.materials.len(), row.flags.len());
            for (id, accepted) in row.materials.into_iter().zip(row.flags) {
                assert_eq!(menu.add_material(id), accepted, "recipe {index} item {id}");
            }
            assert_eq!(counters(menu.totals), row.totals, "recipe {index}");
            let mut preview = menu.preview().unwrap();
            assert_eq!(menu.state(), restore(row.preview));
            assert_eq!(
                [preview.raw_attack, preview.result.attack_bonus, preview.result.charge.gain_per_marker],
                row.predicted,
                "preview {index}"
            );
            if let Some(declined) = row.declined {
                assert!(menu.decline());
                assert_eq!(menu.state(), restore(declined));
                if row.raw.is_some() {
                    preview = menu.preview().unwrap();
                }
            }
            if let Some(raw) = row.raw {
                assert_eq!(preview.raw_attack, raw, "recipe {index}");
                assert!(menu.confirm());
                masks.insert(menu.state.completed);
                spells.insert(menu.state.charge.spell_id);
                check_saved_attributes(&data, menu.state(), row.attributes.unwrap());
            }
            let (state, inventory) = menu.close();
            assert_eq!(state, restore(row.after), "recipe {index}");
            let result: BTreeMap<_, _> = inventory.stacks().iter().map(|s| (s.id, s.count)).collect();
            assert_eq!(result, row.bag, "recipe {index}");
            if let Some(bits) = row.charged {
                let mut charge = state.charge;
                charge.advance_marker();
                assert_eq!(charge.charge.to_bits(), bits);
            }
        }
        assert_eq!(masks.len(), 32);
        assert_eq!(spells, (2201..=2224).collect());
        let mut bag = InventoryState::default();
        bag.add_stack(STONE, 10);
        bag.add_stack(82002, 10);
        bag.add_stack(8101, 51);
        let mut state = ForgeState::default();
        state.charge.charge = 73.5;
        assert_eq!(trace.chain.len(), 10);
        for (before, element, side, after, charged) in trace.chain {
            assert_eq!(state, restore(before));
            let mut menu = ForgeSession::new(state, &bag, &data);
            assert!(menu.select(controls(side), element, side));
            for id in [82002, 8101, 8101, 8101, 8101, 8101] {
                assert!(menu.add_material(id));
            }
            assert!(menu.preview().is_some());
            assert!(menu.confirm());
            (state, bag) = menu.close();
            assert_eq!(state, restore(after));
            state.charge.advance_marker();
            assert_eq!(state.charge.charge.to_bits(), charged);
        }
        assert_eq!(state.charge.spell_id, 2223);
        assert_eq!(bag.stacks(), &[ItemStack { id: 8101, count: 1 }]);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_FORGE_ORACLE from pal3_party_forge.py"]
    fn pc_party_forge_material_list_and_refund_order_match_x86() {
        fn stacks(rows: &[ItemStack]) -> Stacks {
            rows.iter().map(|s| (s.id, s.count)).collect()
        }
        let (data, trace) = pc_data();
        assert_eq!(trace.queue.len(), 48);
        let mut removed = 0;
        let mut rejected = 0;
        for (i, (before, operations, after)) in trace.queue.into_iter().enumerate() {
            let mut bag = InventoryState::default();
            for (id, count) in before {
                bag.add_stack(id, count);
            }
            let mut menu = ForgeSession::new(ForgeState::default(), &bag, &data);
            let side = (i % 2) as u8;
            assert!(menu.select(controls(side), (i % 5) as u8, side));
            assert_eq!(operations.len(), 20);
            for (action, ok, totals, selected, inventory) in operations {
                let success = if action < 0 {
                    removed += 1;
                    menu.remove_material((-action - 1) as usize)
                } else {
                    menu.add_material(action as u32)
                };
                if !success {
                    rejected += 1;
                }
                assert_eq!(success, ok);
                assert_eq!(counters(menu.totals), totals);
                assert_eq!(stacks(menu.selected()), selected);
                assert_eq!(stacks(menu.inventory().stacks()), inventory);
            }
            let (_, next) = menu.close();
            assert_eq!(stacks(next.stacks()), after);
        }
        assert_eq!((removed, rejected), (297, 140));
    }
}
