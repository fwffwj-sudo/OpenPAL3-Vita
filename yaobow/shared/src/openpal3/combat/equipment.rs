//! Passive effects and on-hit processing for PAL3 1.04. Entry and turn
//! callbacks are separate, because the former and the latter straddle
//! different draws of the shared combat RNG.

use fileformats::pal3::gdb::ItemDefinition;

use super::{BattleState, PhysicalActor, TimedStatus};

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::openpal3::combat) struct EquipmentEffects {
    // 0x4edf10 stores three additive f32 percentages. These are independent
    // of the menu attributes and of 0x4ee430's item healing modifier.
    regen: [f32; 3],
    weapon_chances: [i16; 23],
    stealth_ornament: bool,
}

impl PhysicalActor {
    /// Invoke once per occupied slot during setup. The sixth slot carries
    /// the weapon (including the native fallback for a missing weapon).
    pub(in crate::openpal3::combat) fn apply_combat_equipment(
        &mut self,
        slot: usize,
        item: &ItemDefinition,
    ) {
        if slot == 5 {
            // 0x4f2560 stops before offset 0x2ea. In particular, condition
            // 24 on 82001 and 82213 consumes no random number.
            for (index, enabled) in item.weapon_condition_flags.iter().enumerate() {
                self.equipment.weapon_chances[index] = if *enabled {
                    item.conditions[index].max(0)
                } else {
                    0
                };
            }
            return;
        }
        let [qi, mp, critical, hit] = item.combat_percentages;
        self.vitals.qi_discount_percent += f32::from(qi);
        self.vitals.mp_discount_percent += f32::from(mp);
        self.critical_bonus_percent += f32::from(critical);
        self.skill_hit_bonus_percent += f32::from(hit);
        for (percent, amount) in self.equipment.regen.iter_mut().zip(item.amounts) {
            *percent += f32::from(amount);
        }
        self.poison_immune |= item.conditions[25] != 0;
        match item.use_kind {
            20 => self.experience_bonus_percent += 5.0,
            21 => {
                self.experience_bonus_percent += 15.0;
                self.money_bonus_percent += 5.0;
                // 0x4ee476 falls through to the effect of type 22.
                self.item_heal_bonus_percent += 10.0;
            }
            22 => self.item_heal_bonus_percent += 10.0,
            23 => self.steal_chance_percent += 5,
            24 => self.experience_bonus_percent += 20.0,
            _ => {}
        }
    }

    pub(in crate::openpal3::combat) fn finish_combat_equipment(
        &mut self,
        slots: &[Option<u32>; 6],
    ) {
        let ornaments = [slots[3], slots[4]];
        self.vitals.money_shield = slots[..3] == [Some(80015), Some(84018), Some(83012)]
            && matches!(
                ornaments,
                [Some(8153), Some(8154)] | [Some(8154), Some(8153)]
            );
        self.counter = ornaments.contains(&Some(8110));
        self.equipment.stealth_ornament = ornaments.contains(&Some(8114));
    }
}

impl BattleState {
    /// 0x512f98 follows ordinary entry. One roll per present wearer in
    /// party-slot order, even for a KO or two copies of the same ornament.
    pub(in crate::openpal3::combat) fn apply_stealth_ornaments(&mut self) {
        for slot in 0..5 {
            if self
                .actor(slot)
                .is_some_and(|actor| actor.equipment.stealth_ornament)
                && self.roll_percent(10)
            {
                self.apply_equipment_condition(slot, 23);
            }
        }
    }

    /// 0x4ecc3f follows status expiry and leech but precedes 0x4f7880.
    /// A lethal fire tick may leave the slot enabled for its HP recovery.
    pub(super) fn apply_equipment_regen(&mut self, slot: usize) {
        let Some(actor) = self.actor(slot) else {
            return;
        };
        let [hp, qi, mp] = actor.equipment.regen;
        let current = actor.vitals.current;
        let max = actor.vitals.maximum;
        // Keep the x87 product through the truncating conversion. For
        // example, 200 * 10 * 0.01f32 is slightly less than 20.
        let amount = |maximum: i32, percent: f32| {
            (f64::from(maximum) * f64::from(percent) * f64::from(0.01f32)) as i32
        };
        if hp > 0.0 && current.hp < max.hp {
            self.apply_hp(slot, amount(max.hp, hp), -1);
        }
        let vitals = &mut self.actors[slot].as_mut().unwrap().vitals;
        if qi > 0.0 && current.qi < max.qi {
            vitals.change_qi(amount(max.qi, qi));
        }
        if mp > 0.0 && current.mp < max.mp {
            vitals.change_mp(amount(max.mp, mp));
        }
    }

    /// Called after the normal-attack effect and before any steal roll.
    /// 0x4f2560 stops on the first successful roll, including a condition
    /// refused by immunity, an existing poison or the hidden state.
    pub(super) fn apply_weapon_on_hit(&mut self, source: usize, target: usize) {
        if source >= 5 {
            return;
        }
        let Some(actor) = self.actor(source) else {
            return;
        };
        for (index, chance) in actor.equipment.weapon_chances.into_iter().enumerate() {
            if self.roll_percent(i32::from(chance)) {
                self.apply_equipment_condition(target, index + 1);
                return;
            }
        }
    }

    pub(super) fn apply_equipment_condition(&mut self, target: usize, condition: usize) {
        let Some(actor) = self.actors[target].as_mut() else {
            return;
        };
        if actor.vitals.invulnerable && condition != 23 {
            return;
        }
        if (20..=23).contains(&condition) {
            self.feedback
                .clear_exclusive(target, condition, actor.vitals.enabled);
        }
        let effects = &mut actor.turn_effects;
        match condition {
            1..=5 => {
                let _ = self.set_poison(target, condition - 1, true);
            }
            6..=13 => {
                self.feedback
                    .condition(target, condition, actor.vitals.current.hp);
                effects.attributes[(condition - 6) / 2] = if condition % 2 == 0 { 5 } else { -5 };
                if condition >= 12 {
                    self.timeline
                        .set_speed(target, actor.effective_attributes().speed);
                }
            }
            14 => self.apply_control(target, TimedStatus::Immobilized),
            15 => self.apply_control(target, TimedStatus::Silenced),
            16 => self.apply_control(target, TimedStatus::ItemSealed),
            17 => self.apply_control(target, TimedStatus::Asleep),
            18 => self.apply_control(target, TimedStatus::Confused),
            19 => self.apply_control(target, TimedStatus::Berserk),
            20 => effects.status = Some((TimedStatus::Mirror, if target < 5 { 3 } else { 5 })),
            21 => effects.status = Some((TimedStatus::PhysicalBarrier, 4)),
            22 => effects.status = Some((TimedStatus::MagicBarrier, 4)),
            23 => {
                effects.status = Some((TimedStatus::Hidden, 5));
                actor.vitals.invulnerable = true;
            }
            _ => unreachable!("only conditions 1..=23 are scanned"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{CombatRng, timeline::Opening},
        states::stats::{Attributes, Resources},
    };

    fn fighter() -> PhysicalActor {
        PhysicalActor::new(
            20,
            Attributes {
                hp: 200,
                qi: 50,
                mp: 100,
                attack: 500,
                defense: 100,
                speed: 8,
                luck: 1,
                ..Default::default()
            },
            Resources {
                hp: 100,
                qi: 10,
                mp: 50,
            },
        )
    }

    fn battle(party: PhysicalActor, seed: u32, money: i32) -> BattleState {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(party);
        actors[10] = Some(PhysicalActor::new(
            5,
            Attributes {
                hp: 1000,
                defense: 6,
                attack: 28,
                speed: 3,
                luck: 1,
                ..Default::default()
            },
            Resources {
                hp: 1000,
                qi: 0,
                mp: 4,
            },
        ));
        let mut state = BattleState::new(actors, Opening::PartyReady, seed, money);
        // Match the observed seed at the effect callback, after setup.
        state.rng = CombatRng::new(seed);
        state
    }

    fn weapon(index: usize, chance: i16) -> ItemDefinition {
        let mut item = ItemDefinition::default();
        item.weapon_condition_flags[index - 1] = true;
        item.conditions[index - 1] = chance;
        item
    }

    #[test]
    fn bonuses_stack_on_five_slots_but_weapon_kind_does_not_trigger_passives() {
        let mut actor = fighter();
        for (slot, kind) in [20, 21, 22, 23, 24, 21].into_iter().enumerate() {
            let mut item = ItemDefinition {
                use_kind: kind,
                combat_percentages: [2, 3, 4, 5],
                ..Default::default()
            };
            item.amounts[..3].copy_from_slice(&[1, 2, 3]);
            item.conditions[25] = i16::from(slot == 5);
            actor.apply_combat_equipment(slot, &item);
        }
        assert_eq!(actor.experience_bonus_percent, 40.0);
        assert_eq!(actor.money_bonus_percent, 5.0);
        assert_eq!(actor.item_heal_bonus_percent, 20.0);
        assert_eq!(actor.steal_chance_percent, 5);
        assert_eq!(actor.critical_bonus_percent, 20.0);
        assert_eq!(actor.skill_hit_bonus_percent, 25.0);
        assert_eq!(actor.vitals.qi_discount_percent, 10.0);
        assert_eq!(actor.vitals.mp_discount_percent, 15.0);
        assert_eq!(actor.equipment.regen, [5.0, 10.0, 15.0]);
        assert!(!actor.poison_immune);
    }

    #[test]
    fn equipment_regen_follows_lethal_fire_and_precedes_normalization() {
        let mut actor = fighter();
        actor.vitals.current.hp = 1;
        let mut item = ItemDefinition::default();
        item.amounts[..3].copy_from_slice(&[10, 10, 2]);
        actor.apply_combat_equipment(3, &item);
        let mut state = battle(actor, 1, 0);
        state.set_poison(0, 3, true).unwrap();
        let ticks = state.process_turn_effects(0).unwrap();
        assert_eq!(
            (ticks[0].requested_hp_change, ticks[0].hp_change),
            (-10, -1)
        );
        assert!(!state.normalize_resources()[0]);
        let survivor = state.actor(0).unwrap();
        assert_eq!(
            survivor.vitals.current,
            Resources {
                hp: 19,
                qi: 14,
                mp: 51
            }
        );
        assert!(survivor.vitals.enabled);
        assert_eq!(survivor.death_credit.unwrap().source, -1);
        assert_eq!(survivor.poison.active, [false; 5]);
        assert_eq!(state.rng.draws(), 0);
    }

    #[test]
    fn hidden_ornament_rolls_once_per_wearer_and_expires_before_recovery() {
        let mut actor = fighter();
        actor.finish_combat_equipment(&[None, None, None, Some(8114), Some(8114), None]);
        actor.equipment.regen = [10.0, 10.0, 2.0];
        let mut state = battle(actor, 1, 0);
        state.apply_stealth_ornaments();
        assert_eq!(state.rng.draws(), 1);
        for remaining in (1..=5).rev() {
            let actor = state.actor(0).unwrap();
            assert_eq!(
                actor.turn_effects.status,
                Some((TimedStatus::Hidden, remaining))
            );
            assert_eq!(
                (actor.vitals.current.hp, actor.vitals.current.mp),
                (100, 50)
            );
            assert!(actor.vitals.invulnerable);
            state.process_turn_effects(0).unwrap();
        }
        let actor = state.actor(0).unwrap();
        assert!(!actor.vitals.invulnerable);
        assert_eq!(
            actor.vitals.current,
            Resources {
                hp: 119,
                qi: 30,
                mp: 51
            }
        );
        assert_eq!(state.rng.draws(), 1);
    }

    #[test]
    fn full_shield_pays_after_defense_and_does_not_wake_a_sleeping_ally() {
        for (accessories, wallet, hp, remaining, asleep) in [
            ([8153, 8154], 4, 100, 0, true),
            ([8154, 8153], 9, 100, 5, true),
            ([8153, 8154], 2, 98, 0, false),
            ([8153, 8153], 4, 96, 4, false),
        ] {
            let mut actor = fighter();
            let slots = [80015, 84018, 83012, accessories[0], accessories[1], 6603];
            actor.finish_combat_equipment(&slots.map(Some));
            actor.vitals.defending = true;
            actor.turn_effects.status = Some((TimedStatus::Asleep, 8));
            let mut state = battle(actor, 1, wallet);
            state.apply_hp(0, -9, 10);
            assert_eq!(state.actor(0).unwrap().vitals.current.hp, hp);
            assert_eq!(state.money(), remaining);
            assert_eq!(state.actor(0).unwrap().cannot_act(), asleep);
        }
    }

    #[test]
    fn first_successful_weapon_roll_stops_even_if_immunity_refuses_poison() {
        for (chance, immune, draws, poisoned, immobilized) in [
            (100, false, 1, true, false),
            (100, true, 1, false, false),
            (1, false, 2, false, true),
            (-1, false, 1, false, true),
        ] {
            let mut actor = fighter();
            let mut weapon = weapon(1, chance);
            weapon.weapon_condition_flags[13] = true;
            weapon.conditions[13] = 100;
            actor.apply_combat_equipment(5, &weapon);
            let mut state = battle(actor, 1, 0);
            state.actors[10].as_mut().unwrap().poison_immune = immune;
            state.apply_weapon_on_hit(0, 10);
            let target = state.actor(10).unwrap();
            assert_eq!(target.poison.active[0], poisoned);
            assert_eq!(target.cannot_act(), immobilized);
            assert_eq!(state.rng.draws(), draws);
        }
    }

    #[test]
    fn sleep_bow_draws_after_a_lethal_hit_and_before_the_glove() {
        let mut actor = fighter();
        actor.apply_combat_equipment(5, &weapon(17, 20));
        actor.apply_combat_equipment(
            3,
            &ItemDefinition {
                use_kind: 23,
                ..Default::default()
            },
        );
        for (hp, expected) in [(1000, 507), (1, 0)] {
            let mut state = battle(actor.clone(), 566, 0);
            state.actors[10].as_mut().unwrap().vitals.current.hp = hp;
            state.resolve_physical(0, 10).unwrap();
            let target = state.actor(10).unwrap();
            assert_eq!(target.vitals.current.hp, expected);
            assert_eq!(target.turn_effects.status, Some((TimedStatus::Asleep, 6)));
            assert_eq!((state.rng.draws(), state.rng.state()), (6, 399929636));
        }
        let mut state = battle(actor, 566, 0);
        state.actors[10].as_mut().unwrap().reflect = true;
        assert!(state.resolve_physical(0, 10).unwrap().reflected);
        assert_eq!(state.actor(10).unwrap().turn_effects.status, None);
        assert_eq!(state.rng.draws(), 2);
    }

    // The private trace comes from tools/pal3_equipment_probe.py. Keep
    // complete weapon callbacks separate from direct post-hit gates so
    // failures localize to the ordering or the gate itself.
    use crate::openpal3::{
        combat::setup::BattleSetup, loaders::stats::StatsData,
        states::persistent_state::PersistentState,
    };
    use serde_json::{Value, json};

    fn read<T: serde::de::DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).unwrap()
    }

    fn set_gear(actor: &mut PhysicalActor, ids: &[u32], data: &StatsData) {
        let mut slots = [None; 6];
        for (slot, id) in ids.iter().copied().enumerate().filter(|(_, id)| *id != 0) {
            slots[slot] = Some(id);
            actor.apply_combat_equipment(slot, data.item(id).unwrap());
        }
        actor.finish_combat_equipment(&slots);
    }

    fn pools(input: &Value) -> Resources {
        let [hp, qi, mp]: [i32; 3] = read(input);
        Resources { hp, qi, mp }
    }

    fn check_rng(state: &BattleState, row: &Value) {
        assert_eq!(
            json!([state.rng.draws(), state.rng.state()]),
            row["rng"],
            "{row}"
        );
    }

    fn status(actor: &PhysicalActor, condition: usize) -> [i16; 2] {
        match condition {
            1..=5 => [
                i16::from(actor.poison.active[condition - 1]),
                actor.poison.remaining[condition - 1],
            ],
            26 if actor.poison_immune => [1, i16::MAX],
            _ => actor
                .turn_effects
                .status
                .filter(|(kind, _)| *kind as usize == condition)
                .map_or([0, 0], |(_, turns)| [1, turns as i16]),
        }
    }

    fn check_entry(data: &StatsData, row: &Value) {
        let mut saved = PersistentState::new("OpenPAL3".into());
        let item: u32 = read(&row["item"]);
        let slot: usize = read(&row["slot"]);
        for index in 0..6 {
            saved
                .stats_mut()
                .set_equipment(0, index, (index == slot).then_some(item), data);
        }
        let setup = BattleSetup::new(
            saved.party(),
            saved.stats(),
            data,
            [None, None, None, None, None, Some(7302)],
            Opening::PartyReady,
            CombatRng::new(1),
            0,
        )
        .unwrap();
        let a = setup.battle.actor(0).unwrap();
        let [hp, qi, mp] = a.equipment.regen;
        let actual = [
            a.vitals.qi_discount_percent,
            a.vitals.mp_discount_percent,
            a.critical_bonus_percent,
            a.skill_hit_bonus_percent,
            hp,
            qi,
            mp,
            a.experience_bonus_percent,
            a.money_bonus_percent,
            a.item_heal_bonus_percent,
            a.steal_chance_percent as f32,
            f32::from(a.vitals.money_shield as u8),
            f32::from(a.counter as u8),
            f32::from(status(a, 26)[0]),
            f32::from(status(a, 26)[1]),
        ];
        assert_eq!(actual, read::<[f32; 15]>(&row["bonus"]), "item {item}");
        assert_eq!(a.weapon_subtype, read::<u8>(&row["pattern"][0]));
        assert_eq!(a.magic_sword as u8, read::<u8>(&row["pattern"][4]));
        assert!(!a.unsupported_equipment && !a.unsupported_weapon_on_hit);
    }

    fn check_gate(data: &StatsData, row: &Value) {
        let mut actor = fighter();
        actor.apply_combat_equipment(5, data.item(read(&row["item"])).unwrap());
        let mut b = battle(actor, read(&row["seed"]), 0);
        let target = b.actors[10].as_mut().unwrap();
        match row["case"].as_str().unwrap() {
            "immune" => target.poison_immune = true,
            "hidden" => b.apply_equipment_condition(10, 23),
            "ko" | "disabled" | "absent" => {
                target.vitals.current.hp = 0;
                target.vitals.enabled = row["case"] == "ko";
            }
            "absent_src" => b.actors[0] = None,
            _ => {}
        }
        b.apply_weapon_on_hit(read(&row["source"]), 10);
        let actor = b.actor(10).unwrap();
        let condition = read(&row["condition"]);
        assert_eq!(json!(status(actor, condition)), row["state"], "{row}");
        if (1..=5).contains(&condition) {
            assert_eq!(
                actor.poison.delay[condition - 1],
                read::<i16>(&row["delay"])
            );
        }
        check_rng(&b, row);
    }

    fn check_attack(data: &StatsData, row: &Value) {
        let mut actor = fighter();
        let weapon = data.item(read(&row["item"])).unwrap();
        actor.hit_divisor = weapon.hit_divisor.max(1);
        actor.apply_combat_equipment(5, weapon);
        if row["case"] == "glove" {
            actor.apply_combat_equipment(3, data.item(8130).unwrap());
        }
        let mut b = battle(actor, read(&row["seed"]), 0);
        match row["case"].as_str().unwrap() {
            "lethal" => b.actors[10].as_mut().unwrap().vitals.current.hp = 1,
            "mirror" => b.apply_equipment_condition(10, 20),
            "wall" => b.apply_equipment_condition(10, 21),
            "hidden" => b.apply_equipment_condition(10, 23),
            _ => {}
        }
        b.resolve_physical(0, 10).unwrap();
        let enemy = b.actor(10).unwrap();
        assert_eq!(
            b.actor(0).unwrap().vitals.current,
            pools(&row["src"]),
            "{row}"
        );
        assert_eq!(enemy.vitals.current, pools(&row["dst"]), "{row}");
        assert_eq!(
            json!(status(enemy, read(&row["condition"]))),
            row["result"],
            "{row}"
        );
        check_rng(&b, row);
    }

    fn check_regen(data: &StatsData, row: &Value) {
        let mut actor = fighter();
        actor.vitals.maximum = pools(&row["maxima"]);
        actor.vitals.current = pools(&row["current"]);
        let label = row["case"].as_str().unwrap();
        if label.starts_with("fire") {
            actor.poison.set(3, true, false, false);
        }
        if matches!(label, "fire_hidden" | "hidden" | "hidden_expires") {
            let turns = if label == "hidden_expires" { 1 } else { 5 };
            actor.turn_effects.status = Some((TimedStatus::Hidden, turns));
            actor.vitals.invulnerable = true;
        }
        actor.vitals.removed = label == "removed";
        actor.vitals.enabled = label != "disabled";
        set_gear(&mut actor, &read::<Vec<_>>(&row["gear"]), data);
        let mut b = battle(actor, 1, 0);
        b.process_turn_effects(0).unwrap();
        b.normalize_resources();
        let actor = b.actor(0).unwrap();
        assert_eq!(actor.vitals.current, pools(&row["after"]), "{row}");
        assert_eq!(actor.vitals.enabled, read::<bool>(&row["enabled"]), "{row}");
        for (condition, field) in [(4, "fire"), (23, "hidden"), (26, "immune")] {
            assert_eq!(json!(status(actor, condition)), row[field], "{row}");
        }
        assert_eq!(b.rng.draws(), 0);
    }

    fn check_shield(data: &StatsData, row: &Value) {
        let mut actor = fighter();
        set_gear(&mut actor, &read::<Vec<_>>(&row["gear"]), data);
        actor.vitals.defending = read(&row["guard"]);
        let mut b = battle(actor, 1, read(&row["money"]));
        let condition: usize = read(&row["status"]);
        if condition != 0 {
            b.apply_equipment_condition(0, condition);
        }
        let delta = b.apply_hp(0, read(&row["delta"]), 10);
        let actor = b.actor(0).unwrap();
        assert_eq!(delta, read::<i32>(&row["change"]), "{row}");
        assert_eq!(b.money(), read::<i32>(&row["wallet"]), "{row}");
        assert_eq!(actor.vitals.current.hp, read::<i32>(&row["hp"]), "{row}");
        assert_eq!(actor.cannot_act(), read::<bool>(&row["asleep"]), "{row}");
    }

    fn check_stealth(row: &Value) {
        let mut slots = [[None; 6]; 5];
        for [role, slot] in read::<Vec<[usize; 2]>>(&row["ornaments"]) {
            slots[role][slot] = Some(8114);
        }
        let mut b = battle(fighter(), read(&row["seed"]), 0);
        for role in read::<Vec<usize>>(&row["present"]) {
            let mut actor = fighter();
            if row["case"] == "ko" {
                actor.vitals.current.hp = 0;
                actor.vitals.enabled = false;
            }
            actor.finish_combat_equipment(&slots[role]);
            b.actors[role] = Some(actor);
        }
        b.apply_stealth_ornaments();
        for role in 0..5 {
            let turns = b.actor(role).map_or(0, |a| status(a, 23)[1]);
            assert_eq!(turns, read::<i16>(&row["states"][role]), "{row}");
        }
        check_rng(&b, row);
    }

    fn incoming(data: &StatsData, actor: PhysicalActor, seed: u32, money: i32) -> BattleState {
        let mut b = battle(actor, seed, money);
        let (mut enemy, _, _) = BattleSetup::build_enemy(data, 701).unwrap();
        enemy.attributes.attack = 250;
        b.actors[10] = Some(enemy);
        b
    }

    fn check_counter(data: &StatsData, row: &Value) {
        let mut slots = [0; 6];
        for slot in read::<Vec<usize>>(&row["slots"]) {
            slots[slot] = 8110;
        }
        let mut actor = fighter();
        set_gear(&mut actor, &slots, data);
        let mut b = incoming(data, actor, read(&row["seed"]), 0);
        if row["case"] == "mirror" {
            b.apply_equipment_condition(0, 20);
        }
        let hit = b.resolve_physical(10, 0).unwrap();
        assert_eq!(hit.reflected, read::<bool>(&row["reflected"]), "{row}");
        assert_eq!(
            b.actor(0).unwrap().vitals.current,
            pools(&row["party"]),
            "{row}"
        );
        assert_eq!(
            b.actor(10).unwrap().vitals.current,
            pools(&row["enemy"]),
            "{row}"
        );
        check_rng(&b, row);
    }

    fn check_shield_contact(data: &StatsData, row: &Value) {
        let mut actor = fighter();
        let label = row["case"].as_str().unwrap();
        if label != "none" {
            set_gear(&mut actor, &[80015, 84018, 83012, 8153, 8154], data);
        }
        if label == "fire_ko" {
            actor.vitals.current.hp = 1;
        }
        let mut b = incoming(data, actor, 2, read(&row["money"]));
        if label.starts_with("fire") {
            b.set_poison(0, 3, true).unwrap();
            b.process_turn_effects(0).unwrap();
        } else {
            if label == "hidden" {
                b.apply_equipment_condition(0, 23);
            }
            b.resolve_physical(10, 0).unwrap();
        }
        assert_eq!(
            b.actor(0).unwrap().vitals.current,
            pools(&row["after"]),
            "{row}"
        );
        assert_eq!(b.money(), read::<i32>(&row["wallet"]), "{row}");
        check_rng(&b, row);
    }

    #[test]
    #[ignore = "requires original assets and PAL3_EQUIPMENT_TRACE"]
    fn original_equipment_entries_turns_and_attack_effects_match_pc() {
        use common::store_ext::StoreExt2;
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let combat = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        let data = StatsData::load(&database, &combat).unwrap();
        let path = std::env::var("PAL3_EQUIPMENT_TRACE").expect("PAL3_EQUIPMENT_TRACE");
        let trace: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let rows = |name: &str, count: usize| {
            let rows = trace[name].as_array().unwrap();
            assert_eq!(rows.len(), count, "{name}");
            rows
        };
        for row in rows("gear_entries", 226) {
            check_entry(&data, row);
        }
        for row in rows("weapon_gates", 211) {
            check_gate(&data, row);
        }
        for row in rows("regenerate", 39) {
            check_regen(&data, row);
        }
        for row in rows("shield", 75) {
            check_shield(&data, row);
        }
        for row in rows("stealth", 21) {
            check_stealth(row);
        }
        for row in rows("attacks", 163) {
            check_attack(&data, row);
        }
        for row in rows("weapon_order", 6) {
            let label = row["case"].as_str().unwrap();
            let mut item = weapon(
                1,
                match label {
                    "miss" => 1,
                    "negative" => -1,
                    "zero" => 0,
                    _ => 100,
                },
            );
            item.weapon_condition_flags[0] = label != "no_flag";
            item.weapon_condition_flags[13] = true;
            item.conditions[13] = 100;
            let mut actor = fighter();
            actor.apply_combat_equipment(5, &item);
            let mut b = battle(actor, 1, 0);
            b.actors[10].as_mut().unwrap().poison_immune = label == "immune";
            b.apply_weapon_on_hit(0, 10);
            let target = b.actor(10).unwrap();
            assert_eq!(json!(status(target, 1)), row["first"], "{row}");
            assert_eq!(json!(status(target, 14)), row["second"], "{row}");
            check_rng(&b, row);
        }
        for row in rows("counters", 12) {
            check_counter(&data, row);
        }
        for row in rows("shield_contacts", 7) {
            check_shield_contact(&data, row);
        }
        for row in rows("costs", 81) {
            let mut actor = fighter();
            set_gear(&mut actor, &read::<Vec<_>>(&row["gear"]), &data);
            actor.vitals.maximum = Resources {
                hp: 100,
                qi: 200,
                mp: 200,
            };
            actor.vitals.current = actor.vitals.maximum;
            let cost: i32 = read(&row["cost"]);
            assert_eq!(
                actor.vitals.change_qi(-cost),
                read::<i32>(&row["qi"]),
                "{row}"
            );
            assert_eq!(
                actor.vitals.change_mp(-cost),
                read::<i32>(&row["mp"]),
                "{row}"
            );
            assert_eq!(actor.vitals.current, pools(&row["after"]));
        }
        for row in rows("modifiers", 15) {
            let mut actor = fighter();
            set_gear(&mut actor, &read::<Vec<_>>(&row["gear"]), &data);
            if row["case"] == "chance" {
                let mut b = battle(actor, 1, 0);
                let chance = b.party_skill_chance(0, 10, read(&row["variance"]));
                assert_eq!(chance, read::<i32>(&row["chance"]), "{row}");
                check_rng(&b, row);
                continue;
            }
            actor.attributes.luck = 20;
            let mut b = battle(actor, 1, 0);
            let target = &mut b.actors[10].as_mut().unwrap().vitals;
            target.maximum.hp = 2000;
            target.current.hp = 2000;
            let hit = b.resolve_physical(0, 10).unwrap();
            assert_eq!(-hit.hp_change, read::<i32>(&row["damage"]), "{row}");
            check_rng(&b, row);
        }
    }
}
