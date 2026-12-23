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
