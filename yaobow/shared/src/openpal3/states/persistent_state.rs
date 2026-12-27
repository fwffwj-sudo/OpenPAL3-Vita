use radiance::math::{Transform, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use crate::openpal3::combat::{encounter_items::EncounterItems, learning};
use crate::openpal3::loaders::stats::StatsData;
use crate::openpal3::scene::MechanismState;
use crate::ydirs;

use super::inventory::{InventoryState, linked_items};
use super::magic::MagicState;
use super::party::PartyState;
use super::pawnshop::PawnshopState;
use super::save_file;
use super::scene_roles::{self, SceneRoles};
use super::stats::{Resource, StatsState};
use crate::openpal3::combat::settlement::{BattleFields, SettlementFailure};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Formula {
    pub learner: i32,
    pub practice: u16,
}

pub const PAL3_APP_NAME: &str = "OpenPAL3";

fn is_pal3_app(name: &str) -> bool {
    // Field tests use absolute save roots so they never touch player saves.
    // A temporary .../OpenPAL3 slot must still use the game's defaults and
    // migrations. A bare temporary path retains the generic state.
    #[cfg(test)]
    if Path::new(name).is_absolute() && Path::new(name).ends_with(PAL3_APP_NAME) {
        return true;
    }
    name == PAL3_APP_NAME
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum HuayingMode {
    Hidden,
    #[serde(alias = "Following")]
    WithParty,
    Scripted,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PersistentState {
    app_name: String,
    global_vars: HashMap<i16, i32>,
    position: Vec3,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    facing_degrees: Option<f32>,
    #[serde(default)]
    nav_layer: usize,
    #[serde(default)]
    role_controlled: i32,
    party: PartyState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    huaying_mode: Option<HuayingMode>,
    #[serde(default)]
    huaying_joined: bool,
    money: i32,
    #[serde(default)]
    pub(crate) pawnshop: PawnshopState,
    #[serde(default)]
    appraisal_attempted: bool,
    #[serde(default)]
    appraisal_won: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) hide_fight_elapsed: Option<f32>,
    #[serde(default)]
    favor: [i32; 5],
    #[serde(default)]
    huaying_favor: i32,
    play_seconds: f64,
    #[serde(default, skip_serializing_if = "EncounterItems::inactive")]
    encounter_items: EncounterItems,
    // Old slots and new adventures start with ordinary map contact enabled.
    #[serde(default)]
    pub(crate) skip_field_battles: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) formulas: BTreeMap<u32, Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumbnail_png: Option<Vec<u8>>,
    stats: StatsState,
    inventory: InventoryState,
    #[serde(default)]
    magic: MagicState,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    encountered_enemies: BTreeSet<u32>,
    #[serde(default)]
    sword_enabled: Option<bool>,
    #[serde(default)]
    handbook_enabled: Option<bool>,
    // Bits are the selectable destinations supplied by SCE 125. None is an
    // older save in which the command was ignored, distinct from a new game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    world_destinations: Option<u64>,
    scene: Option<String>,
    sub_scene: Option<String>,
    #[serde(default)]
    scene_mechanisms: HashMap<String, HashMap<u16, MechanismState>>,
    #[serde(default)]
    scene_object_visibility: HashMap<String, HashMap<u16, bool>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    scene_encounters: HashMap<String, BTreeMap<u8, bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_roles: Option<SceneRoles>,
}

impl PersistentState {
    pub fn new(app_name: String) -> Self {
        // PAL3 0x4094c3..0x4094d9 initializes all six scores together.
        // Only seed a new game. Existing slots can legitimately contain zero.
        let pal3 = is_pal3_app(&app_name);
        let initial_favor = if pal3 { 20 } else { 0 };
        Self {
            app_name,
            global_vars: HashMap::new(),
            position: Vec3::new(0., 0., 0.),
            facing_degrees: None,
            nav_layer: 0,
            role_controlled: 0,
            party: PartyState::default(),
            huaying_mode: None,
            huaying_joined: false,
            money: 0,
            favor: [initial_favor; 5],
            huaying_favor: initial_favor,
            pawnshop: PawnshopState::default(),
            appraisal_attempted: false,
            appraisal_won: false,
            hide_fight_elapsed: None,
            play_seconds: 0.0,
            encounter_items: EncounterItems::default(),
            skip_field_battles: false,
            formulas: BTreeMap::new(),
            thumbnail_png: None,
            stats: StatsState::default(),
            inventory: InventoryState::default(),
            magic: if pal3 {
                MagicState::new_pal3()
            } else {
                MagicState::default()
            },
            encountered_enemies: BTreeSet::new(),
            sword_enabled: Some(false),
            handbook_enabled: Some(false),
            world_destinations: pal3.then_some(0),
            scene: None,
            sub_scene: None,
            scene_mechanisms: HashMap::new(),
            scene_object_visibility: HashMap::new(),
            scene_encounters: HashMap::new(),
            current_roles: None,
        }
    }

    pub fn record_encounter(&mut self, enemies: [Option<u32>; 6]) {
        self.encountered_enemies.extend(enemies.into_iter().flatten());
    }

    pub fn encountered_enemies(&self) -> impl Iterator<Item = u32> + '_ {
        self.encountered_enemies.iter().copied()
    }

    pub(crate) fn world_destinations(&self) -> u64 {
        self.world_destinations.unwrap_or_else(|| {
            // Recover only selectable (option 2) writes from the main story.
            // Q11/1001 opens travel. Later chapters add one destination each.
            let stage = self.get_global(i16::MIN).unwrap_or_default();
            if stage < 111000 {
                return 0;
            }
            let mut bits = 0u64;
            for id in [
                0, 2, 3, 5, 8, 9, 11, 12, 17, 18, 19, 20, 22, 23, 24, 28, 29, 30, 31, 32, 36, 37,
            ] {
                bits |= 1u64 << id;
            }
            for (at, id) in [
                (120100, 10), (130200, 35), (130400, 4), (131100, 1),
                (140200, 14), (140600, 16), (150900, 33),
            ] {
                if stage >= at {
                    bits |= 1u64 << id;
                }
            }
            bits
        })
    }

    pub(crate) fn set_world_destination(&mut self, id: i32, option: i32) {
        if !(0..38).contains(&id) || !(0..=2).contains(&option) {
            return;
        }
        let bit = 1u64 << id;
        let mut bits = self.world_destinations() & !bit;
        if option == 2 {
            bits |= bit;
        }
        self.world_destinations = Some(bits);
    }

    pub fn set_sword_enabled(&mut self, enabled: bool) {
        self.sword_enabled = Some(enabled);
    }

    pub fn set_handbook_enabled(&mut self, enabled: bool) {
        self.handbook_enabled = Some(enabled);
    }

    // Older ports only saved the story markers written after M08/1002
    // and M17/1003. Explicit SCE 109/110 writes always take precedence.
    pub(crate) fn sword_enabled(&self) -> bool {
        self.sword_enabled
            .unwrap_or_else(|| self.get_global(i16::MIN).is_some_and(|story| story >= 40100))
    }

    pub(crate) fn handbook_enabled(&self) -> bool {
        self.handbook_enabled
            .unwrap_or_else(|| self.get_global(-32716) == Some(1))
    }

    fn get_data_dir(app_name: &str) -> PathBuf {
        ydirs::save_dir().join(app_name)
    }

    pub fn try_load(app_name: &str, slot: i32) -> anyhow::Result<Self> {
        let path = Self::get_data_dir(app_name)
            .join("Save")
            .join(format!("{}.json", slot));
        Ok(Self::load_from_path(app_name, &path)?)
    }

    pub(crate) fn load_from_path(app_name: &str, path: &Path) -> io::Result<Self> {
        let mut state = save_file::load(path, Self::read_save)?;
        state.app_name = app_name.to_owned();
        // The requested game owns migration, even for a renamed or recovered slot.
        if is_pal3_app(app_name) {
            state.restore_huaying_mode();
        }
        Ok(state)
    }

    fn read_save(path: &Path) -> io::Result<Self> {
        Self::decode_save(&std::fs::read(path)?)
    }

    fn decode_save(content: &[u8]) -> io::Result<Self> {
        let state: Self = serde_json::from_slice(content)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if state.scene.as_deref().is_none_or(|name| name.trim().is_empty())
            || state.sub_scene.as_deref().is_none_or(|name| name.trim().is_empty())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Save has no scene",
            ));
        }
        state.validate_player_pose()?;
        Ok(state)
    }

    fn validate_player_pose(&self) -> io::Result<()> {
        let Vec3 { x, y, z } = self.position;
        if ![x, y, z].into_iter().chain(self.facing_degrees).all(f32::is_finite) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid saved player pose",
            ));
        }
        Ok(())
    }

    pub fn try_save(&self, slot: i32) -> anyhow::Result<()> {
        anyhow::ensure!(slot >= 0, "Invalid save slot");
        let dir = Self::get_data_dir(&self.app_name).join("Save");
        self.save_to_path(&dir.join(format!("{slot}.json")))
    }

    pub(crate) fn set_thumbnail(&mut self, png: Option<Vec<u8>>) {
        self.thumbnail_png = png;
    }

    pub(crate) fn thumbnail(&self) -> Option<&[u8]> {
        self.thumbnail_png.as_deref()
    }

    pub(crate) fn save_to_path(&self, path: &Path) -> anyhow::Result<()> {
        // An infinite optional heading would otherwise serialize as a missing one.
        self.validate_player_pose()?;
        let content = serde_json::to_vec_pretty(self)?;
        // serde_json can successfully encode non-finite floats as null. Check
        // the exact bytes with the loader before rotating either good copy.
        Self::decode_save(&content)?;
        save_file::save(path, &content, Self::read_save)?;
        Ok(())
    }

    pub fn save(&self, slot: i32) {
        if slot < 0 {
            return;
        }
        if let Err(error) = self.try_save(slot) {
            log::error!("Cannot save slot {slot}: {error}");
        } else {
            log::info!("Game saved");
        }
    }

    pub fn app_name(&self) -> &str {
        self.app_name.as_str()
    }

    pub fn set_global(&mut self, var: i16, value: i32) {
        self.global_vars.insert(var, value);
    }

    pub fn get_global(&self, var: i16) -> Option<i32> {
        self.global_vars.get(&var).and_then(|v| Some(*v))
    }

    pub(crate) fn huaying_mode(&self) -> HuayingMode {
        self.huaying_mode.unwrap_or_else(|| {
            if self.huaying_joined() {
                HuayingMode::WithParty
            } else {
                HuayingMode::Hidden
            }
        })
    }

    pub(crate) fn set_huaying_mode(&mut self, mode: HuayingMode) {
        self.huaying_joined |= mode == HuayingMode::WithParty || self.huaying_joined();
        self.huaying_mode = Some(mode);
    }

    pub(crate) fn huaying_joined(&self) -> bool {
        self.huaying_joined
            || self.huaying_mode == Some(HuayingMode::WithParty)
            || self.get_global(i16::MIN).is_some_and(|plot| plot >= 10400)
    }

    pub(crate) fn huaying_at_first_meeting(&self) -> bool {
        self.get_global(i16::MIN) == Some(10301)
            && self.scene.as_deref().is_some_and(|scene| scene.eq_ignore_ascii_case("Q05"))
            && self.sub_scene.as_deref().is_some_and(|block| block.eq_ignore_ascii_case("n04"))
    }

    fn restore_huaying_mode(&mut self) {
        if self.get_global(i16::MIN).is_some_and(|plot| plot < 10400) {
            self.huaying_joined = false;
            self.huaying_mode = Some(if self.huaying_at_first_meeting() {
                HuayingMode::Scripted
            } else {
                HuayingMode::Hidden
            });
        } else if self.huaying_mode == Some(HuayingMode::Scripted) {
            // An in-flight cutscene entity is not serialized in the save.
            self.huaying_mode = None;
        }
    }

    pub fn position(&self) -> Vec3 {
        self.position
    }

    pub fn set_position(&mut self, position: Vec3) {
        self.position = position;
    }

    // PAL3 0x41bc30 records a heading in degrees. South is zero, east
    // is +90. The engine looks along the negative third matrix column.
    pub(crate) fn capture_facing(&mut self, transform: &Transform) {
        if let Some(degrees) = scene_roles::facing(transform) {
            self.facing_degrees = Some(degrees);
        }
    }

    pub(crate) fn restore_facing(&self, transform: &mut Transform) {
        if let Some(degrees) = self.facing_degrees {
            scene_roles::face(transform, degrees);
        }
    }

    pub fn nav_layer(&self) -> usize {
        self.nav_layer
    }

    pub fn set_nav_layer(&mut self, layer: usize) {
        self.nav_layer = layer;
    }

    pub fn role_controlled(&self) -> i32 {
        self.role_controlled
    }

    pub fn set_role_controlled(&mut self, role: i32) {
        self.role_controlled = role;
    }

    pub fn party(&self) -> &PartyState {
        &self.party
    }

    pub fn party_mut(&mut self) -> &mut PartyState {
        &mut self.party
    }

    pub fn money(&self) -> i32 {
        self.money
    }

    pub fn play_seconds(&self) -> i32 {
        self.play_seconds as i32
    }

    pub fn advance_play_time(&mut self, delta_sec: f32) {
        if delta_sec.is_finite() && delta_sec > 0.0 {
            self.play_seconds += f64::from(delta_sec);
        }
    }

    pub fn add_money(&mut self, amount: i32) {
        // Native 0x40fc90 adds signed 32-bit values before clamping below zero.
        self.money = self.money.wrapping_add(amount).max(0);
    }

    pub fn add_favor(&mut self, role: i32, amount: i32) {
        if role == 5 {
            self.huaying_favor = self.huaying_favor.wrapping_add(amount);
        } else if let Some(value) = usize::try_from(role)
            .ok()
            .and_then(|role| self.favor.get_mut(role))
        {
            // Original 0x40eb10 performs an unclamped signed addition.
            *value = value.wrapping_add(amount);
        }
    }

    pub(crate) fn favor(&self, role: i32) -> i32 {
        if role == 5 {
            self.huaying_favor
        } else {
            self.favor.get(role as usize).copied().unwrap_or(0)
        }
    }

    pub fn stats(&self) -> &StatsState {
        &self.stats
    }

    pub fn magic(&self) -> &MagicState {
        &self.magic
    }

    pub fn magic_mut(&mut self) -> &mut MagicState {
        &mut self.magic
    }

    pub fn stats_mut(&mut self) -> &mut StatsState {
        &mut self.stats
    }

    pub fn inventory(&self) -> &InventoryState {
        &self.inventory
    }

    pub(crate) fn inventory_mut(&mut self) -> &mut InventoryState {
        &mut self.inventory
    }

    pub(crate) fn appraisal_attempted(&self) -> bool {
        self.appraisal_attempted
    }

    pub(crate) fn appraisal_won(&self) -> bool {
        self.appraisal_won
    }

    pub(crate) fn finish_appraisal(&mut self, won: bool) {
        self.appraisal_attempted = true;
        self.appraisal_won = won;
    }

    pub(crate) fn consume_battle_item(&mut self, id: u32) {
        self.inventory.remove_one(id);
    }

    pub(crate) fn spend_attack_item(&mut self, id: u32) -> bool {
        if self.inventory.pearl_uses.remaining(id).is_some() {
            return self.inventory.pearl_uses.spend(id);
        }
        // 0x514fe0 spends a committed throw via 0x40cf60. This
        // looks up a row even after its quantity became nonpositive.
        if !self.inventory.contains(id) {
            return false;
        }
        self.inventory.remove_one(id);
        true
    }

    pub(crate) fn lose_battle_stack(&mut self, loss: crate::openpal3::combat::loot::StackLoss) -> bool {
        self.inventory.remove_matching_stack(loss.index, loss.id, loss.count)
    }

    pub(crate) fn battle_fields(&self) -> BattleFields {
        BattleFields {
            stats: self.stats.clone(),
            magic: self.magic.clone(),
            inventory: self.inventory.clone(),
            money: self.money,
            favor: self.favor,
            members: std::array::from_fn(|role| self.party.contains(role as i32)),
        }
    }

    pub(crate) fn commit_battle_fields(
        &mut self,
        expected: &BattleFields,
        next: BattleFields,
    ) -> Result<(), SettlementFailure> {
        if self.battle_fields() != *expected {
            return Err(SettlementFailure::StaleWorld);
        }
        self.stats = next.stats;
        self.magic = next.magic;
        self.inventory = next.inventory;
        self.money = next.money;
        self.favor = next.favor;
        Ok(())
    }

    pub(crate) fn set_battle_money(&mut self, money: i32) {
        self.money = money;
    }
    pub(crate) fn set_battle_favor(&mut self, role: usize, favor: i32) {
        self.favor[role] = favor;
    }

    pub(crate) fn learn_formula(&mut self, id: u32, learner: i32) -> bool {
        if !self.party.contains(learner) || self.formulas.contains_key(&id) {
            return false;
        }
        self.formulas.insert(id, Formula { learner, practice: 0 });
        true
    }

    // Beta tuning until the original per-character aptitude table is known.
    // The same number is displayed before spending the ingredients.
    pub(crate) fn formula_chance(&self, id: u32) -> i32 {
        self.formulas.get(&id).map_or(0, |f| (75 + 5 * i32::from(f.practice)).min(100))
    }

    pub(crate) fn compound(&mut self, data: &StatsData, id: u32, roll: u8) -> i32 {
        let Some(known) = self.formulas.get(&id) else { return -1 };
        let Some(parts) = data.formula(id) else { return -1 };
        if !self.party.contains(known.learner) || data.item(id).is_none() {
            return -1;
        }
        if self.inventory.quantity(id) >= super::inventory::STACK_LIMIT {
            return -2;
        }
        for &part in parts {
            let need = parts.iter().filter(|&&p| p == part).count() as i32;
            if self.inventory.quantity(part) < need {
                return -3;
            }
        }
        let success = i32::from(roll) < self.formula_chance(id);
        for &part in parts {
            self.inventory.remove_one(part);
        }
        let known = self.formulas.get_mut(&id).unwrap();
        known.practice = known.practice.saturating_add(1);
        if success {
            self.inventory.add_stack(id, 1);
        }
        i32::from(success)
    }

    pub(crate) fn consume_world_item(&mut self, id: u32) -> bool {
        if !self.inventory.contains(id) {
            return false;
        }
        self.inventory.remove_one(id);
        true
    }

    pub(crate) fn shop_quantity_limit(&self, id: u32, price: i32, buying: bool) -> i32 {
        use super::inventory::STACK_LIMIT;

        let owned = self.inventory.quantity(id);
        if price < 0 || owned < 0 {
            return 0;
        }
        // PAL3 0x476b7c / 0x475556: selling a one-coin item removes it
        // even when the half-price proceeds round down to zero.
        if price == 0 {
            return if buying { 0 } else { owned.min(STACK_LIMIT) };
        }
        if buying {
            (STACK_LIMIT - owned).max(0).min(self.money / price).max(0)
        } else {
            owned.clamp(0, STACK_LIMIT).min(i32::MAX.saturating_sub(self.money) / price)
        }
    }

    pub(crate) fn trade_shop_item(&mut self, id: u32, price: i32, count: i32, buying: bool) -> bool {
        if count <= 0 || count > self.shop_quantity_limit(id, price, buying) {
            return false;
        }
        if buying {
            self.inventory.add_stack(id, count);
            self.money -= price * count;
        } else {
            for _ in 0..count {
                self.inventory.remove_one(id);
            }
            self.money += price * count;
        }
        true
    }

    pub fn can_equip_item(&self, role: i32, slot: i32, id: i32, data: &StatsData) -> bool {
        if !self.party.contains(role) || !(0..6).contains(&slot) {
            return false;
        }
        let current = self.stats.character(role).unwrap().equipment()[slot as usize];
        // Returning an equipped item to a full stack would drop a copy.
        if current.is_some_and(|id| self.inventory.quantity(id) >= super::inventory::STACK_LIMIT) {
            return false;
        }
        if id == 0 {
            return current.is_some();
        }
        let Some(item) = data.item(id as u32) else {
            return false;
        };
        // 0x494d70 lists cloth before headgear. 0x494880 writes them
        // to persistent slots 1 and 0 respectively.
        item.category == [8, 7, 9, 10, 10, 11][slot as usize]
            && item.usable_by[role as usize]
            && self.inventory.quantity(item.id) > 0
            && current != Some(item.id)
    }

    pub fn equip_item(&mut self, role: i32, slot: i32, id: i32, data: &StatsData) -> bool {
        if !self.can_equip_item(role, slot, id, data) {
            return false;
        }
        let previous = self.stats.character(role).unwrap().equipment()[slot as usize];
        // Native 0x494880 swaps bag copies without SCE's automatic weapons or linked-item cleanup.
        if id != 0 {
            self.inventory.remove_one(id as u32);
        }
        self.stats.set_equipment(
            role,
            slot as usize,
            if id == 0 { None } else { Some(id as u32) },
            data,
        );
        if let Some(previous) = previous {
            self.inventory.add_stack(previous, 1);
        }
        true
    }

    pub(crate) fn encounter_items(&self) -> EncounterItems {
        self.encounter_items
    }

    pub(crate) fn advance_encounter_items(&mut self, elapsed: f32) {
        self.encounter_items.advance(elapsed);
    }

    pub fn item_use_scope(&self, id: i32, data: &StatsData) -> i32 {
        let Some(item) = data.item(id as u32) else {
            return 0;
        };
        if learning::book_spell(id, data).is_some() {
            return i32::from(is_pal3_app(&self.app_name));
        }
        if EncounterItems::accepts(item) {
            return 2;
        }
        if !matches!(item.category, 1 | 3)
            || item.use_context & 2 == 0
            || !matches!(item.use_scope, 1 | 2)
            || !matches!(item.use_kind, 0 | 12..=15)
            || item.conditions[27..].iter().any(|&effect| effect != 0)
        {
            return 0;
        }
        item.use_scope as i32
    }

    pub fn can_use_item(&self, role: i32, id: i32, data: &StatsData) -> bool {
        if !self.inventory.contains(id as u32) {
            return false;
        }
        let scope = self.item_use_scope(id, data);
        let Some(item) = data.item(id as u32) else {
            return false;
        };
        match scope {
            2 if EncounterItems::accepts(item) => role == -1,
            1 if learning::book_spell(id, data).is_some() => {
                learning::can_read_book(self, role, id, data)
            }
            1 => self.party.contains(role) && self.stats.item_applies(role, item, data),
            2 if role == -1 => self
                .party
                .members()
                .any(|role| self.stats.item_applies(role, item, data)),
            _ => false,
        }
    }

    pub fn use_item(&mut self, role: i32, id: i32, data: &StatsData) -> bool {
        if !self.can_use_item(role, id, data) {
            return false;
        }
        let item = data.item(id as u32).unwrap();
        if learning::book_spell(id, data).is_some() {
            // Learning owns the single consumption after a successful append.
            return learning::read_book(self, role, id, data).is_some();
        }
        if EncounterItems::accepts(item) {
            self.encounter_items.activate(item.id);
        } else if item.use_scope == 2 {
            for role in self.party.members() {
                if self.stats.item_applies(role, item, data) {
                    self.stats.apply_item(role, item, data);
                }
            }
        } else {
            self.stats.apply_item(role, item, data);
        }
        self.inventory.remove_one(item.id);
        true
    }

    pub fn grant_world_item(&mut self, item_id: i32, data: &StatsData) -> bool {
        // Native pickup 0x42bef0 adds directly to the bag, without SCE grant side effects.
        let id = item_id as u32;
        if data.item(id).is_none() {
            return false;
        }
        self.inventory.add_stack(id, 1);
        true
    }

    pub fn add_item(&mut self, item_id: i32, count: i32, data: &StatsData) -> bool {
        let id = item_id as u32;
        let Some(item) = data.item(id) else {
            return false;
        };
        // Native AddItem auto-equips only weapons usable by Jing Tian.
        if item.category == 11 && item.usable_by[0] {
            let current = self.stats.character(0).unwrap().equipment()[5];
            let equipped = match current {
                Some(6603) => {
                    self.inventory.add_stack(id, count);
                    6603
                }
                // While Zhenyaojian is equipped, other grants are discarded except Mojian.
                Some(6602) if id != 6603 => 6602,
                _ => {
                    if let Some(previous) = current {
                        self.inventory.add_stack(previous, 1);
                    }
                    id
                }
            };
            self.stats.set_jingtian_weapon(equipped, data);
        } else {
            self.inventory.add_stack(id, count);
            for &linked in linked_items(id) {
                self.inventory.add_stack(linked, 1);
            }
        }
        true
    }

    pub fn remove_item(&mut self, item_id: i32, data: &StatsData) -> bool {
        let id = item_id as u32;
        if data.item(id).is_none() {
            return false;
        }
        self.stats.remove_equipped_item(id, 0..6);
        self.inventory.remove_one(id);
        for &linked in linked_items(id) {
            self.inventory.remove_one(linked);
        }
        // The extra earth-pearl consumable (6427) is removed only from the bag.
        for &linked in linked_items(id).iter().take(1) {
            self.stats.remove_equipped_item(linked, 3..5);
        }
        true
    }

    pub fn restore_attribute(&mut self, role_id: i32, selector: i32, data: &StatsData) -> bool {
        let Ok(resource) = Resource::try_from(selector) else {
            return false;
        };
        // FullRoleAtt truncates role IDs to u16; 6 selects current party members.
        let role_id = i32::from(role_id as u16);
        if role_id == 6 {
            for role in self.party.members() {
                self.stats.restore_resource(role, resource, data);
            }
            true
        } else {
            self.stats.restore_resource(role_id, resource, data)
        }
    }

    pub fn restore_team_attributes(&mut self, data: &StatsData) {
        for selector in 0..3 {
            self.restore_attribute(6, selector, data);
        }
    }

    pub fn average_level(&mut self, role_id: i32, offset: i32, data: &StatsData) -> bool {
        let has_others = self.party.members().any(|role| role != role_id);
        if !self.stats.average_level(&self.party, role_id, offset, data) {
            return false;
        }
        if has_others {
            let level = self.stats.character(role_id).unwrap().level();
            self.magic.learn_from_script_level(role_id, level, data);
        }
        true
    }

    pub fn advance_level(&mut self, role_id: i32, data: &StatsData) -> bool {
        if !self.stats.advance_level(role_id, data) {
            return false;
        }
        let level = self.stats.character(role_id).unwrap().level();
        self.magic.learn_after_level_up(role_id, level, data);
        true
    }

    pub fn set_scene_name(&mut self, scene: String, sub_scene: String) {
        // SCE LoadScene starts a fresh visit even when the names are equal.
        self.release_current_roles();
        self.scene = Some(scene);
        self.sub_scene = Some(sub_scene);
    }

    pub(crate) fn release_current_roles(&mut self) {
        self.current_roles = None;
    }

    pub(crate) fn bind_current_roles(&mut self, roles: SceneRoles, layers: usize) {
        if let Some(saved) = self.current_roles.as_ref() {
            roles.restore_from(saved, layers);
        }
        self.current_roles = Some(roles);
    }

    pub fn scene_name(&self) -> Option<String> {
        self.scene.clone()
    }

    pub fn sub_scene_name(&self) -> Option<String> {
        self.sub_scene.clone()
    }

    pub fn mechanism_states(
        &self,
        scene: &str,
        sub_scene: &str,
    ) -> Option<&HashMap<u16, MechanismState>> {
        self.scene_mechanisms
            .get(&format!("{}/{}", scene, sub_scene).to_lowercase())
    }

    pub fn set_mechanism_states(
        &mut self,
        scene: &str,
        sub_scene: &str,
        states: HashMap<u16, MechanismState>,
    ) {
        self.scene_mechanisms
            .insert(format!("{}/{}", scene, sub_scene).to_lowercase(), states);
    }

    pub(crate) fn scene_encounters(
        &self,
        scene: &str,
        sub_scene: &str,
    ) -> Option<&BTreeMap<u8, bool>> {
        self.scene_encounters
            .get(&format!("{scene}/{sub_scene}").to_lowercase())
    }

    pub(crate) fn record_scene_encounters(
        &mut self,
        scene: &str,
        sub_scene: &str,
        roles: impl IntoIterator<Item = (u8, bool)>,
    ) {
        // Keep entries for models unavailable in this session.
        self.scene_encounters
            .entry(format!("{scene}/{sub_scene}").to_lowercase())
            .or_default()
            .extend(roles);
    }

    pub fn object_visibility(&self, scene: &str, sub_scene: &str) -> Option<&HashMap<u16, bool>> {
        self.scene_object_visibility
            .get(&format!("{}/{}", scene, sub_scene).to_lowercase())
    }

    pub fn set_object_visibility(
        &mut self,
        scene: &str,
        sub_scene: &str,
        visibility: HashMap<u16, bool>,
    ) {
        self.scene_object_visibility.insert(
            format!("{}/{}", scene, sub_scene).to_lowercase(),
            visibility,
        );
    }
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod save_tests;

#[cfg(test)]
mod gameplay_tests {
    use super::*;
    use crate::openpal3::{
        loaders::stats::test_data,
        states::stats::{Attributes, Resources},
    };
    use fileformats::pal3::gdb::ItemDefinition;

    #[test]
    fn isolated_pal3_slots_match_the_complete_new_game_state() {
        let dir = std::env::temp_dir().join("pal3-test-slot");
        let state = PersistentState::new(dir.join(PAL3_APP_NAME).to_str().unwrap().into());
        let mut expected = PersistentState::new(PAL3_APP_NAME.into());
        assert_eq!(state.favor(1), 20);
        assert_eq!(PersistentState::new(dir.to_str().unwrap().into()).favor(1), 0);
        expected.app_name = state.app_name.clone();
        assert_eq!(serde_json::to_value(state).unwrap(), serde_json::to_value(expected).unwrap());
    }

    #[test]
    fn huaying_save_migration_preserves_the_first_meeting_and_clears_premature_following() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        assert_eq!(state.huaying_mode(), HuayingMode::Hidden);
        state.set_scene_name("Q01".into(), "yn02".into());
        state.set_global(i16::MIN, 10200);
        let mut old_save = serde_json::to_value(&state).unwrap();
        old_save["huaying_mode"] = serde_json::json!("Following");
        old_save["huaying_joined"] = serde_json::json!(true);
        let mut restored: PersistentState = serde_json::from_value(old_save).unwrap();
        assert_eq!(restored.huaying_mode(), HuayingMode::WithParty);
        restored.restore_huaying_mode();
        assert_eq!(restored.huaying_mode(), HuayingMode::Hidden);
        assert!(!restored.huaying_joined());

        restored.set_scene_name("q05".into(), "N04".into());
        restored.set_global(i16::MIN, 10301);
        restored.restore_huaying_mode();
        assert_eq!(restored.huaying_mode(), HuayingMode::Scripted);
        assert!(restored.huaying_at_first_meeting());
        assert!(!restored.huaying_joined());

        restored.set_scene_name("Q01".into(), "yn02".into());
        restored.set_global(i16::MIN, 10400);
        restored.restore_huaying_mode();
        assert_eq!(restored.huaying_mode(), HuayingMode::WithParty);
        assert!(restored.huaying_joined());
        assert!(!restored.huaying_at_first_meeting());
    }

    fn inventory_data() -> StatsData {
        let medicine = ItemDefinition {
            id: 6201,
            category: 1,
            use_scope: 1,
            use_context: 3,
            amounts: [100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        let mut poison = ItemDefinition {
            id: 6226,
            amounts: [0; 12],
            ..medicine.clone()
        };
        poison.conditions[2] = 2;
        let mut world = ItemDefinition {
            id: 6402,
            category: 3,
            use_scope: 2,
            ..medicine.clone()
        };
        world.conditions[27] = 1;
        crate::openpal3::loaders::stats::test_data_with_items(&[
            medicine.clone(),
            ItemDefinition {
                id: 6211,
                modes: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                amounts: [10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6414,
                category: 3,
                use_kind: 12,
                modes: [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                amounts: [10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6418,
                category: 3,
                modes: [0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0],
                amounts: [0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0],
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6426,
                category: 3,
                use_kind: 15,
                amounts: [0; 12],
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6231,
                use_context: 1,
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6410,
                category: 3,
                use_kind: 8,
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6214,
                amounts: [0; 12],
                ..medicine.clone()
            },
            ItemDefinition {
                id: 6209,
                use_scope: 2,
                ..medicine
            },
            ItemDefinition {
                id: 7000,
                category: 7,
                usable_by: [false, true, false, false, false],
                ..Default::default()
            },
            ItemDefinition {
                id: 8146,
                category: 10,
                usable_by: [true; 5],
                amounts: [15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                ..Default::default()
            },
            poison,
            world,
        ])
    }

    #[test]
    fn manual_equipment_transfers_preserve_other_owners_and_clamp_without_sce_side_effects() {
        let data = inventory_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.party.set_in_team(1, true);
        state.inventory.add_stack(8146, 3);
        for (role, slot) in [(0, 3), (0, 4), (1, 3)] {
            assert!(state.equip_item(role, slot, 8146, &data));
        }
        assert!(!state.inventory.contains(8146));
        assert!(!state.equip_item(1, 4, 8146, &data));
        state.inventory.add_stack(8146, 1);
        state.inventory.add_stack(7000, 1);
        let before = serde_json::to_string(&state).unwrap();
        for (role, slot, id) in [
            (0, 3, 8146),
            (-1, 3, 8146),
            (2, 3, 8146),
            (0, 6, 8146),
            (0, 0, 8146),
            (0, 3, -1),
            (0, 1, 7000),
            (1, 0, 7000),
        ] {
            assert!(!state.equip_item(role, slot, id, &data));
        }
        assert_eq!(serde_json::to_string(&state).unwrap(), before);
        assert!(state.equip_item(1, 1, 7000, &data));
        state.stats.restore_resource(0, Resource::Hp, &data);
        let max = state.stats.attributes(0, &data).unwrap().hp;
        assert!(state.equip_item(0, 3, 0, &data));
        assert_eq!(state.inventory.quantity(8146), 2);
        assert_eq!(state.stats.character(0).unwrap().current().hp, max - 15);
        assert_eq!(state.stats.character(0).unwrap().equipment()[4], Some(8146));
        assert_eq!(state.stats.character(1).unwrap().equipment()[3], Some(8146));
        state.inventory.add_stack(6603, 1);
        state.inventory.add_stack(6601, -2);
        assert!(state.equip_item(0, 5, 6603, &data));
        assert!(!state.equip_item(0, 5, 6601, &data));
        assert_eq!(state.stats.character(0).unwrap().equipment()[5], Some(6603));
        assert_eq!(state.inventory.quantity(6601), -2);
        state.inventory.add_stack(6601, 3);
        assert!(state.equip_item(0, 5, 6601, &data));
        assert_eq!(state.stats.character(0).unwrap().equipment()[5], Some(6601));
        assert_eq!(state.inventory.quantity(6603), 1);
        assert!(!state.inventory.contains(6601));
        assert!(state.equip_item(0, 5, 0, &data));
        assert_eq!(state.stats.character(0).unwrap().equipment()[5], None);
        assert_eq!(state.inventory.quantity(6601), 1);
    }

    #[test]
    fn swapping_or_unequipping_a_weapon_preserves_a_full_stack() {
        use super::super::inventory::STACK_LIMIT;

        let data = inventory_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.inventory.add_stack(6601, 1);
        assert!(state.equip_item(0, 5, 6601, &data));
        state.inventory.add_stack(6601, STACK_LIMIT);
        state.inventory.add_stack(6603, 1);

        assert!(!state.equip_item(0, 5, 0, &data));
        assert!(!state.equip_item(0, 5, 6603, &data));
        assert_eq!(state.inventory.quantity(6601), STACK_LIMIT);
        assert_eq!(state.inventory.quantity(6603), 1);
        assert_eq!(state.stats.character(0).unwrap().equipment()[5], Some(6601));

        state.inventory.remove_one(6601);
        assert!(state.equip_item(0, 5, 6603, &data));
        assert_eq!(state.inventory.quantity(6601), STACK_LIMIT);
        assert_eq!(state.stats.character(0).unwrap().equipment()[5], Some(6603));
    }

    #[test]
    fn adventure_items_match_native_healing_rounding_poison_and_permanent_growth() {
        let data = inventory_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        let base_hp = state.stats.character(0).unwrap().base().hp;
        state.stats.add_base_attributes(
            0,
            Attributes {
                hp: 85 - base_hp,
                ..Default::default()
            },
            &data,
        );
        state.stats.set_resource(0, Resource::Hp, 0, &data);
        state.inventory.add_stack(6211, 2);
        assert!(state.use_item(0, 6211, &data));
        assert_eq!(state.stats.character(0).unwrap().current().hp, 8);
        assert!(state.use_item(0, 6211, &data));
        assert_eq!(state.stats.character(0).unwrap().current().hp, 16);
        state.inventory.add_stack(6414, 1);
        assert!(state.use_item(0, 6414, &data));
        assert_eq!(state.stats.character(0).unwrap().base().hp, 95);
        assert_eq!(state.stats.character(0).unwrap().current().hp, 16);
        let attack = state.stats.attributes(0, &data).unwrap().attack;
        state.inventory.add_stack(6418, 1);
        assert!(state.use_item(0, 6418, &data));
        assert_eq!(state.stats.attributes(0, &data).unwrap().attack, attack + 2);
        assert_eq!(state.stats.character(0).unwrap().current().hp, 16);
        state.stats.set_poison(0, 2, 1);
        state.stats.set_poison(0, 3, 1);
        state.inventory.add_stack(6226, 2);
        assert!(state.use_item(0, 6226, &data));
        assert_eq!(
            state.stats.character(0).unwrap().poisons(),
            &[0, 0, 0, 1, 0]
        );
        assert!(!state.use_item(0, 6226, &data));
        assert_eq!(state.inventory.quantity(6226), 1);
        let experience = state.stats.character(0).unwrap().experience();
        state.inventory.add_stack(6426, 2);
        assert!(state.use_item(0, 6426, &data));
        assert_eq!(state.stats.character(0).unwrap().level(), 2);
        assert_eq!(state.stats.character(0).unwrap().experience(), experience);
        assert_eq!(state.stats.character(0).unwrap().current().hp, 16);
        let restored: PersistentState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(restored.stats, state.stats);
        assert_eq!(restored.inventory.stacks(), state.inventory.stacks());
    }

    #[test]
    fn unsupported_or_inapplicable_items_never_consume_and_party_use_consumes_once() {
        let data = inventory_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        for id in [6201, 6214, 6231, 6402, 6410, 6209] {
            state.inventory.add_stack(id, 3);
        }
        let before = serde_json::to_string(&state).unwrap();
        for (role, id) in [
            (0, 6201),
            (0, 6214),
            (0, 6231),
            (0, 6402),
            (0, 6410),
            (-1, 6201),
            (1, 6201),
            (0, 999),
            (0, 6209),
        ] {
            assert!(!state.use_item(role, id, &data));
        }
        assert_eq!(serde_json::to_string(&state).unwrap(), before);
        assert!(state.use_item(-1, 6402, &data));
        assert!(state.encounter_items().repellent());
        assert_eq!(state.inventory().quantity(6402), 2);
        state.party.set_in_team(1, true);
        state.stats.set_resource(0, Resource::Hp, 0, &data);
        state.stats.set_resource(1, Resource::Hp, 0, &data);
        state.stats.set_resource(2, Resource::Hp, 0, &data);
        assert!(state.use_item(-1, 6209, &data));
        for role in [0, 1] {
            assert_eq!(
                state.stats.character(role).unwrap().current().hp,
                state.stats.attributes(role, &data).unwrap().hp.min(100)
            );
        }
        assert_eq!(state.stats.character(2).unwrap().current().hp, 0);
        assert_eq!(state.inventory.quantity(6209), 2);
        while state.stats.character(0).unwrap().level() < 99 {
            state.stats.advance_level(0, &data);
        }
        state.inventory.add_stack(6426, 1);
        assert!(state.use_item(0, 6426, &data));
        assert_eq!(state.stats.character(0).unwrap().level(), 99);
        assert!(!state.inventory.contains(6426));
        state.average_level(0, 99, &data);
        assert_eq!(state.stats.character(0).unwrap().level(), 100);
        let experience = state.stats.character(0).unwrap().experience();
        state.inventory.add_stack(6426, 1);
        assert!(state.use_item(0, 6426, &data));
        assert_eq!(state.stats.character(0).unwrap().level(), 99);
        assert_eq!(state.stats.character(0).unwrap().experience(), experience);
    }

    #[test]
    fn play_time_preserves_fractional_seconds_across_save_and_ignores_invalid_deltas() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.advance_play_time(0.75);
        assert_eq!(state.play_seconds(), 0);
        let mut restored: PersistentState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        for delta in [-1.0, f32::NAN, f32::INFINITY] {
            restored.advance_play_time(delta);
        }
        restored.advance_play_time(0.5);
        assert_eq!(restored.play_seconds(), 1);
    }

    #[test]
    fn inventory_commands_remove_one_copy_and_clear_even_inactive_roles_equipment() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        assert!(state.inventory().stacks().is_empty());
        state.add_item(42, 3, &data);
        state.add_item(6008, 2, &data);
        state.remove_item(42, &data);
        assert_eq!(state.inventory().quantity(42), 2);
        assert_eq!(state.inventory().quantity(6008), 2);
        assert!(!state.party().contains(1));
        assert_eq!(state.stats().attributes(1, &data).unwrap().attack, 35);
        state.remove_item(82201, &data);
        assert_eq!(state.stats().character(1).unwrap().equipment()[5], None);
        assert_eq!(state.stats().attributes(1, &data).unwrap().attack, 28);
        let before = serde_json::to_string(&state).unwrap();
        assert!(!state.add_item(-1, 1, &data));
        assert!(!state.remove_item(123456, &data));
        assert_eq!(serde_json::to_string(&state).unwrap(), before);
    }

    #[test]
    fn attack_items_use_independent_pearl_counters_across_old_and_new_saves() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.add_item(6119, 1, &test_data());
        state.inventory.add_stack(6101, 1);
        let mut old = serde_json::to_value(state).unwrap();
        old["inventory"].as_object_mut().unwrap().remove("pearl_uses").unwrap();
        let mut state: PersistentState = serde_json::from_value(old).unwrap();
        assert_eq!(state.inventory.pearl_uses.remaining(6119), Some(3));
        assert!(state.spend_attack_item(6101));
        assert!(!state.spend_attack_item(6101));
        assert!(!state.inventory.contains(6101));
        for left in [2, 1, 0] {
            assert!(state.spend_attack_item(6119));
            state = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
            assert_eq!(state.inventory.pearl_uses.remaining(6119), Some(left));
        }
        assert!(!state.spend_attack_item(6119));
        assert_eq!(state.inventory.pearl_uses.remaining(6120), Some(3));
        assert_eq!(state.inventory.quantity(6119), 1);
        assert_eq!(state.inventory.quantity(8146), 1);
    }

    #[test]
    fn pearl_grants_and_removals_apply_linked_items_once_per_command() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        for (primary, linked) in [
            (6119, 8146),
            (6120, 8147),
            (6122, 8149),
            (6123, 8150),
            (6124, 8151),
            (6125, 8152),
        ] {
            state.add_item(primary, 3, &data);
            assert_eq!(state.inventory().quantity(primary as u32), 3);
            assert_eq!(state.inventory().quantity(linked), 1);
            state.remove_item(primary, &data);
            assert_eq!(state.inventory().quantity(primary as u32), 2);
            assert!(!state.inventory().contains(linked));
        }
        assert!(!state.inventory().contains(6427));
        state.add_item(8146, 2, &data);
        for _ in 0..3 {
            state.remove_item(6119, &data);
        }
        assert!(!state.inventory().contains(6119));
        assert!(!state.inventory().contains(8146));
    }

    #[test]
    fn world_pickups_add_one_without_script_equipment_or_linked_item_effects() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.stats_mut().set_resource(0, Resource::Hp, 12, &data);
        let stats = state.stats().clone();
        for id in [6601, 6602, 6603, 6119, 6123] {
            assert!(state.grant_world_item(id, &data));
            assert_eq!(state.inventory().quantity(id as u32), 1);
        }
        assert_eq!(state.stats(), &stats);
        assert!(!state.inventory().contains(8146));
        assert!(!state.inventory().contains(8150));
        let before = serde_json::to_string(&state).unwrap();
        assert!(!state.grant_world_item(-1, &data));
        assert!(!state.grant_world_item(123456, &data));
        assert_eq!(serde_json::to_string(&state).unwrap(), before);
    }

    #[test]
    fn world_pickups_preserve_native_signed_stacks_and_upper_cap() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.inventory.add_stack(42, -2);
        assert!(state.grant_world_item(42, &data));
        assert_eq!(state.inventory().quantity(42), -1);
        state.inventory.add_stack(42, 100);
        assert!(state.grant_world_item(42, &data));
        assert_eq!(state.inventory().quantity(42), 99);
        let restored: PersistentState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(restored.inventory(), state.inventory());
    }

    #[test]
    fn script_weapon_grants_obey_both_story_swords_and_preserve_injuries() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.stats_mut().set_resource(0, Resource::Hp, 12, &data);
        for (id, equipped, wooden_in_bag) in [
            (6601, 6601, 0),
            (6602, 6602, 1),
            (6601, 6602, 1),
            (6603, 6603, 1),
            (6601, 6603, 2),
        ] {
            state.add_item(id, 1, &data);
            assert_eq!(
                state.stats().character(0).unwrap().equipment()[5],
                Some(equipped)
            );
            assert_eq!(state.inventory().quantity(6601), wooden_in_bag);
        }
        assert_eq!(state.inventory().quantity(6602), 1);
        assert!(!state.inventory().contains(6603));
        assert_eq!(state.stats().character(0).unwrap().current().hp, 12);
        assert_eq!(state.stats().attributes(0, &data).unwrap().attack, 65);
        assert_eq!(
            state.stats().attributes(0, &data).unwrap().elements,
            [3, 3, 7, 1, 2]
        );
        // A prior equipment removal may leave a pool above its newly reduced maximum.
        let mut saved = serde_json::to_value(&state).unwrap();
        saved["stats"]["characters"][0]["current"]["hp"] = 120.into();
        let mut state: PersistentState = serde_json::from_value(saved).unwrap();
        state.add_item(6601, 1, &data);
        assert_eq!(state.stats().character(0).unwrap().current().hp, 88);
        assert_eq!(
            state.stats().character(0).unwrap().equipment()[5],
            Some(6603)
        );
    }

    #[test]
    fn inventory_and_equipped_story_sword_survive_save_roundtrip() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.add_item(6603, 1, &data);
        state.add_item(6123, 3, &data);
        state.add_item(42, 0, &data);
        state.remove_item(6123, &data);
        let mut restored: PersistentState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(restored.inventory(), state.inventory());
        assert_eq!(restored.stats(), state.stats());
        assert!(restored.inventory().contains(42));
        assert_eq!(restored.inventory().quantity(6123), 2);
        assert!(!restored.inventory().contains(6427));
        assert_eq!(restored.stats().attributes(0, &data).unwrap().attack, 65);
        restored.remove_item(6603, &data);
        assert_eq!(restored.stats().attributes(0, &data).unwrap().attack, 30);
    }

    #[test]
    fn restoration_uses_actual_party_and_resource_selector_without_recruiting_roles() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.party_mut().set_in_team(2, true);
        for role in 0..5 {
            for resource in [Resource::Hp, Resource::Qi, Resource::Mp] {
                state.stats_mut().set_resource(role, resource, 1, &data);
            }
        }
        assert!(state.restore_attribute(6, 0, &data));
        assert_eq!(
            state.stats().character(0).unwrap().current(),
            Resources {
                hp: 88,
                qi: 1,
                mp: 1
            }
        );
        assert_eq!(state.stats().character(2).unwrap().current().hp, 206);
        assert_eq!(state.stats().character(1).unwrap().current().hp, 1);
        assert!(state.restore_attribute(1, 2, &data));
        assert_eq!(state.stats().character(1).unwrap().current().mp, 30);
        assert!(!state.party().contains(1));
        assert!(!state.restore_attribute(5, 0, &data));
        assert!(!state.restore_attribute(0, 3, &data));
        state.restore_team_attributes(&data);
        assert_eq!(
            state.stats().character(2).unwrap().current(),
            Resources {
                hp: 206,
                qi: 41,
                mp: 78
            }
        );
        assert_eq!(state.stats().character(1).unwrap().current().hp, 1);
    }

    #[test]
    fn stats_roundtrip_preserves_level_exp_bonuses_and_partial_resource_pools() {
        let data = test_data();
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.party_mut().set_in_team(3, true);
        state.average_level(1, 2, &data);
        state.stats_mut().add_base_attributes(
            1,
            Attributes {
                hp: 10,
                speed: 2,
                ..Default::default()
            },
            &data,
        );
        state.stats_mut().add_experience(1, 50);
        state.stats_mut().set_resource(1, Resource::Hp, 12, &data);
        state.stats_mut().set_resource(1, Resource::Mp, 3, &data);
        let json = serde_json::to_string(&state).unwrap();
        let restored: PersistentState = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.stats(), state.stats());
        let character = restored.stats().character(1).unwrap();
        assert_eq!(character.level(), 7);
        assert_eq!(character.experience(), 650);
        assert_eq!(restored.stats().attributes(1, &data).unwrap().hp, 139);
        assert_eq!(character.current().hp, 12);
        assert_eq!(character.current().mp, 3);
        assert_eq!(character.equipment()[5], Some(82201));
    }

    #[test]
    fn party_and_money_roundtrip_independently_of_the_controlled_role() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        state.party_mut().set_in_team(1, true);
        state.party_mut().set_in_team(3, true);
        state.party_mut().set_in_team(1, false);
        state.set_role_controlled(1);
        state.add_money(250);
        state.add_money(-40);

        let json = serde_json::to_string(&state).unwrap();
        let mut restored: PersistentState = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.role_controlled(), 1);
        assert_eq!(restored.party().members().collect::<Vec<_>>(), vec![0, 3]);
        assert_eq!(restored.party().formation_slot(1), Some(1));
        assert_eq!(restored.party().formation_slot(3), Some(2));
        assert_eq!(restored.money(), 210);

        restored.party_mut().set_in_team(4, true);
        assert_eq!(restored.party().formation_slot(4), Some(1));
        assert_eq!(restored.role_controlled(), 1);
    }

    #[test]
    fn money_starts_empty_and_clamps_after_signed_addition() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        assert_eq!(state.money(), 0);
        state.add_money(100);
        state.add_money(-150);
        assert_eq!(state.money(), 0);
        state.add_money(i32::MAX);
        assert_eq!(state.money(), i32::MAX);
        state.add_money(1);
        assert_eq!(state.money(), 0);
        state.add_money(i32::MIN);
        assert_eq!(state.money(), 0);
    }
}

#[cfg(test)]
mod mechanism_tests {
    use super::*;

    #[test]
    fn old_saves_without_mechanisms_remain_readable() {
        let mut json = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
        json.as_object_mut().unwrap().remove("scene_mechanisms");
        json.as_object_mut().unwrap().remove("nav_layer");
        json.as_object_mut().unwrap().remove("role_controlled");
        let state: PersistentState = serde_json::from_value(json).unwrap();
        assert!(state.mechanism_states("m17", "7").is_none());
    }

    #[test]
    fn mechanism_state_roundtrips_with_case_insensitive_scene_keys() {
        let mut state = PersistentState::new("OpenPAL3".into());
        state.set_role_controlled(1);
        state.set_nav_layer(1);
        state.set_mechanism_states(
            "M17",
            "D1",
            HashMap::from([(
                8,
                MechanismState {
                    remaining: 254,
                    switched: 1,
                    height: 25.,
                    raised: false,
                    floor_passable: Some(false),
                    motion: Some(40.),
                    animation_time: None,
                    native: None,
                    layer: None,
                    platform: None,
                    interaction: None,
                    action: None,
                    hazard: None,
                    chest: None,
                },
            )]),
        );
        let mut json = serde_json::to_value(&state).unwrap();
        for field in ["native", "layer", "platform", "interaction", "floor_passable"] {
            json["scene_mechanisms"]["m17/d1"]["8"]
                .as_object_mut()
                .unwrap()
                .remove(field);
        }

        let restored: PersistentState = serde_json::from_value(json).unwrap();
        assert_eq!(restored.role_controlled(), 1);
        assert_eq!(restored.nav_layer(), 1);
        let mechanism = &restored.mechanism_states("m17", "d1").unwrap()[&8];
        assert_eq!(mechanism.switched, 1);
        assert_eq!(mechanism.remaining, 254);
        assert_eq!(mechanism.height, 25.);
        assert_eq!(mechanism.motion, Some(40.));
        assert_eq!(mechanism.floor_passable, None);
        assert!(restored.mechanism_states("m18", "d1").is_none());
    }

    #[test]
    fn script_menu_unlocks_roundtrip_independently_and_recover_legacy_markers() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        assert!(!state.sword_enabled() && !state.handbook_enabled());
        state.record_encounter([Some(7), None, None, None, None, None]);
        state.set_handbook_enabled(true);
        let mut saved = serde_json::to_value(&state).unwrap();
        let restored: PersistentState = serde_json::from_value(saved.clone()).unwrap();
        assert!(!restored.sword_enabled() && restored.handbook_enabled());
        assert_eq!(restored.encountered_enemies().collect::<Vec<_>>(), vec![7]);
        saved.as_object_mut().unwrap().remove("sword_enabled");
        saved.as_object_mut().unwrap().remove("handbook_enabled");
        let mut old: PersistentState = serde_json::from_value(saved).unwrap();
        old.set_global(i16::MIN, 31400);
        assert!(!old.sword_enabled() && !old.handbook_enabled());
        old.set_global(i16::MIN, 40100);
        assert!(old.sword_enabled() && !old.handbook_enabled());
        old.set_global(-32716, 1);
        assert!(old.handbook_enabled());
        old.set_sword_enabled(false);
        old.set_handbook_enabled(false);
        let restored: PersistentState = serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
        assert!(!restored.sword_enabled() && !restored.handbook_enabled());
    }

    #[test]
    fn favor_penalties_wrap_and_roundtrip_without_breaking_old_saves() {
        let mut state = PersistentState::new(PAL3_APP_NAME.into());
        assert_eq!(state.favor, [20; 5]);
        assert_eq!(state.favor(5), 20);
        state.add_favor(1, -2);
        state.add_favor(2, i32::MAX - 20);
        state.add_favor(2, 1);
        state.add_favor(-1, 20);
        state.add_favor(5, -20);
        let json = serde_json::to_string(&state).unwrap();
        let restored: PersistentState = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.favor, [20, 18, i32::MIN, 20, 20]);
        assert_eq!(restored.favor(5), 0);
        assert_eq!(PersistentState::new("OpenPAL3A".into()).favor, [0; 5]);
        let mut old = serde_json::to_value(state).unwrap();
        old.as_object_mut().unwrap().remove("favor");
        let restored: PersistentState = serde_json::from_value(old).unwrap();
        assert_eq!(restored.favor, [0; 5]);
    }
}
