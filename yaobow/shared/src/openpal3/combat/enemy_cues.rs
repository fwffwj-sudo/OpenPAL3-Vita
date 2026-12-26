//! Enemy-only 0x50e550 and 0x50eb00 requests. See COMBAT_ENEMY_SKILLS.md.

use super::{
    battle::{AttackPattern, PhysicalActor},
    commands::AttackMarkers,
};
use fileformats::pal3::gdb::RoleDefinition;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct EnemyCues {
    melee: u8,
    reaction: u8,
    group: bool,
}

impl EnemyCues {
    pub(super) fn from_role(role: &RoleDefinition, pattern: AttackPattern) -> Self {
        // 0x553514 uses truncation. The observed indices fit in one byte.
        Self {
            melee: role.melee_sound as u8,
            reaction: role.reaction_sound as u8,
            group: pattern != AttackPattern::Single,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EnemyMeleeCue {
    pub sound: &'static str,
    pub effect: Option<u32>,
}

// The format-string addresses and integer arguments were observed. Each
// prefix below is inferred from the only snd/*.wav family covering every
// nonzero index in its column. Zero bypasses the entire request.
const ATTACK: [&str; 14] = [
    "wd121", "wd122", "wd123", "wd124", "wd125", "wd126", "wd127", "wd128", "wd129", "wd130",
    "wd131", "wd132", "wd133", "wd134",
];
const REACTION: [&str; 15] = [
    "we035", "we036", "we037", "we038", "we039", "we040", "we041", "we042", "we043", "we044",
    "we045", "we046", "we047", "we048", "we049",
];

/// Both markers trigger the sound and optional effect. The distinct
/// 0x50e91e primary-marker check belongs to the damage callback.
pub(super) fn enemy_melee_cue(actor: &PhysicalActor, marker: i32) -> Option<EnemyMeleeCue> {
    let markers = AttackMarkers::NATIVE;
    if marker != markers.primary && marker != markers.secondary {
        return None;
    }
    let index = actor.enemy_cues.melee;
    let sound = *ATTACK.get(usize::from(index.checked_sub(121)?))?;
    // 0x4ef980 writes -1 to the packet's target index for row/column
    // attacks, even if only one target survives in the mask. 0x50e828
    // skips the visual, and 0x50eac8 skips two sound-only indices.
    let effect = match index {
        _ if actor.enemy_cues.group => None,
        121 => Some(324),
        123..=125 => Some(u32::from(index) + 202),
        127..=134 => Some(u32::from(index) + 201),
        _ => None,
    };
    Some(EnemyMeleeCue { sound, effect })
}

pub(super) fn enemy_reaction_sound(actor: &PhysicalActor) -> Option<&'static str> {
    let index = actor.enemy_cues.reaction.checked_sub(35)?;
    REACTION.get(usize::from(index)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{combat::setup::BattleSetup, loaders::stats::test_data_with_combat};

    #[test]
    fn enemy_attack_markers_play_the_same_cue_even_when_only_one_hit_is_due() {
        let mut actor = PhysicalActor::new(1, Default::default(), Default::default());
        let markers = AttackMarkers::NATIVE;
        assert_eq!(enemy_melee_cue(&actor, markers.primary), None);
        assert_eq!(enemy_reaction_sound(&actor), None);
        let effects = [
            324, 0, 325, 326, 327, 0, 328, 329, 330, 331, 332, 333, 334, 335,
        ];
        for (index, effect) in (121..=134).zip(effects) {
            actor.enemy_cues.melee = index;
            for marker in [markers.primary, markers.secondary] {
                let cue = enemy_melee_cue(&actor, marker).unwrap();
                assert_eq!(cue.sound, format!("wd{index}"));
                assert_eq!(cue.effect, (effect != 0).then_some(effect));
            }
            assert_eq!(enemy_melee_cue(&actor, 0), None);
        }
    }

    #[test]
    fn replacement_inherits_its_own_role_cues_and_truncates_table_floats() {
        let role = RoleDefinition {
            id: 7368,
            normal_attack: 922,
            melee_sound: 132.8,
            reaction_sound: 35.8,
            ..Default::default()
        };
        let attack = fileformats::pal3::gdb::MagicDefinition {
            id: 922,
            target_mode: 5,
            ..Default::default()
        };
        let data = test_data_with_combat(&[role], &[attack]);
        let (actor, _) = BattleSetup::build_replacement(&data, 7368).unwrap();
        assert_eq!(
            enemy_melee_cue(&actor, AttackMarkers::NATIVE.primary),
            Some(EnemyMeleeCue {
                sound: "wd132",
                effect: None
            }),
        );
        assert_eq!(enemy_reaction_sound(&actor), Some("we035"));
    }
}
