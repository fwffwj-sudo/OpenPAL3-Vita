use std::io::{self, ErrorKind};

const MAGIC: &[u8] = b"__PAL(Softstar_Ltd: Cool_J)_GameDataBase_OutFile__";
const ROLE_SIZE: usize = 852;
const ITEM_SIZE: usize = 800;
const MAGIC_SIZE: usize = 760;
const COMBINED_ACTION_SIZE: usize = 632;

#[derive(Debug, Default, Clone)]
pub struct RoleDefinition {
    pub id: u32,
    pub kind: u8,
    pub description: String,
    pub model: String,
    pub image: String,
    pub name: String,
    pub level: i32,
    /// HP/Qi/MP/attack/defense/speed/luck, then water/fire/wind/thunder/earth.
    pub attributes: [i32; 12],
    pub attack_elements: [i32; 5],
    pub experience: i32,
    pub normal_attack: u32,
    /// Raw field encounter parameters consumed by PC 0x417040.
    pub pursuit: [u8; 4],
    pub spells: [u32; 4],
    pub spell_levels: [u8; 4],
    /// Native conditions 1..23 installed at battle entry.
    pub initial_conditions: [bool; 23],
    pub status_immune: bool,
    pub turn_escape_chance: f32,
    pub corpse_item: u32,
    pub corpse_spell: u32,
    pub corpse_chance: i16,
    pub stealable_money: i16,
    pub stealable_item: u32,
    pub stealable_item_count: i16,
    pub qi_gain: i32,
    /// Enemy attack and hit sound indices. Native 0x553514 truncates these floats.
    pub melee_sound: f32,
    pub reaction_sound: f32,
    pub money: i16,
    pub reward_item: u32,
    pub reward_item_count: i16,
}

/// Native 0x478fd0 indexes 852-byte records; 0x4ed47d initializes enemy stats.
/// This block also contains the authored party-role definitions.
pub fn read_roles(bytes: &[u8]) -> io::Result<Vec<RoleDefinition>> {
    let invalid = || io::Error::new(ErrorKind::InvalidData, "Invalid PAL3 GDB role block");
    if bytes.len() < 0xa0 || !bytes.starts_with(MAGIC) {
        return Err(invalid());
    }
    let offset = u32::from_le_bytes(bytes[0x80..0x84].try_into().unwrap()) as usize;
    let count = u32::from_le_bytes(bytes[0x84..0x88].try_into().unwrap()) as usize;
    if count == 0 && offset == 0 {
        return Ok(vec![]);
    }
    let end = offset
        .checked_add(count.checked_mul(ROLE_SIZE).ok_or_else(invalid)?)
        .ok_or_else(invalid)?;
    if offset < 0xa0 {
        return Err(invalid());
    }
    let records = bytes.get(offset..end).ok_or_else(invalid)?;
    let text = |bytes: &[u8]| {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        crate::utils::to_gbk_string(&bytes[..end]).map_err(|_| invalid())
    };
    records
        .chunks_exact(ROLE_SIZE)
        .map(|record| {
            let integer =
                |offset| i32::from_le_bytes(record[offset..offset + 4].try_into().unwrap());
            Ok(RoleDefinition {
                id: u32::from_le_bytes(record[..4].try_into().unwrap()),
                kind: record[4],
                description: text(&record[6..0x206])?,
                model: text(&record[0x206..0x224])?,
                image: text(&record[0x224..0x244])?,
                name: text(&record[0x258..0x278])?,
                level: integer(0x278),
                attributes: std::array::from_fn(|i| integer(0x27c + i * 4)),
                attack_elements: std::array::from_fn(|i| integer(0x244 + i * 4)),
                experience: integer(0x2e4),
                normal_attack: integer(0x2ec) as u32,
                pursuit: record[0x2f1..0x2f5].try_into().unwrap(),
                spells: std::array::from_fn(|i| integer(0x2f8 + i * 4) as u32),
                spell_levels: record[0x308..0x30c].try_into().unwrap(),
                initial_conditions: std::array::from_fn(|i| record[0x2ac + i] != 0),
                status_immune: record[0x2c5] != 0,
                turn_escape_chance: f32::from_le_bytes(record[0x2d4..0x2d8].try_into().unwrap()),
                corpse_item: integer(0x340) as u32,
                corpse_spell: integer(0x344) as u32,
                corpse_chance: i16::from_le_bytes(record[0x348..0x34a].try_into().unwrap()),
                stealable_money: i16::from_le_bytes(record[0x34a..0x34c].try_into().unwrap()),
                stealable_item: integer(0x34c) as u32,
                stealable_item_count: i16::from_le_bytes(record[0x350..0x352].try_into().unwrap()),
                qi_gain: integer(0x30c),
                melee_sound: f32::from_le_bytes(record[0x310..0x314].try_into().unwrap()),
                reaction_sound: f32::from_le_bytes(record[0x314..0x318].try_into().unwrap()),
                // Native settlement 0x4fb3f0 sign-extends this field.
                money: i16::from_le_bytes(record[0x352..0x354].try_into().unwrap()),
                reward_item: integer(0x338) as u32,
                reward_item_count: i16::from_le_bytes(record[0x33c..0x33e].try_into().unwrap()),
            })
        })
        .collect()
}

#[derive(Debug, Default, Clone)]
pub struct MagicDefinition {
    pub id: u32,
    pub kind: u8,
    /// 1/2: single/all allies; 3/4: single/all opponents.
    pub target_mode: u8,
    /// Dispatched by 0x4f2350 before condition and resource requests.
    pub special_effect: u8,
    pub base_effect: i16,
    pub qi_cost: i32,
    pub mp_cost: i32,
    pub prerequisite: i32,
    pub prerequisite_value: i32,
    /// 0x4f1070 uses eighths of the ready bar on a spell interruption.
    pub interrupt_eighths: u8,
    pub resource_amounts: [i16; 12],
    pub resource_modes: [u8; 12],
    /// Native set/clear condition requests 1..25.
    pub conditions: [i16; 25],
    pub allow_moving_target: bool,
    /// Water/fire/wind/thunder/earth, encoded as five native 32-bit flags.
    pub elements: [bool; 5],
    pub name: String,
    pub description: String,
    /// Gameplay order: Jingtian, Xuejian, Longkui, Zixuan, Changqing.
    pub usable_by: [bool; 5],
    /// Cumulative uses required for the three proficiency increases.
    pub proficiency_uses: [u8; 3],
    /// Skill unlock level for kind 0; successor unlock level for elemental magic.
    pub learning_level: u8,
    /// One-based proficiency required to learn `successor`.
    pub successor_rank: u8,
    pub successor: u32,
    pub mixed_recipes: [MagicRecipe; 3],
}

#[derive(Debug, Default, Clone)]
pub struct MagicRecipe {
    pub spell: u32,
    pub other_spell: u32,
    pub source_rank: u8,
    pub other_rank: u8,
    pub character_level: u8,
}

pub fn read_magic(bytes: &[u8]) -> io::Result<Vec<MagicDefinition>> {
    let invalid = || io::Error::new(ErrorKind::InvalidData, "Invalid PAL3 GDB magic block");
    if bytes.len() < 0xa0 || !bytes.starts_with(MAGIC) {
        return Err(invalid());
    }
    let offset = u32::from_le_bytes(bytes[0x88..0x8c].try_into().unwrap()) as usize;
    let count = u32::from_le_bytes(bytes[0x8c..0x90].try_into().unwrap()) as usize;
    if count == 0 && offset == 0 {
        return Ok(vec![]);
    }
    let end = offset
        .checked_add(count.checked_mul(MAGIC_SIZE).ok_or_else(invalid)?)
        .ok_or_else(invalid)?;
    if offset < 0xa0 {
        return Err(invalid());
    }
    let records = bytes.get(offset..end).ok_or_else(invalid)?;
    let text = |bytes: &[u8]| {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        crate::utils::to_gbk_string(&bytes[..end]).map_err(|_| invalid())
    };
    records
        .chunks_exact(MAGIC_SIZE)
        .map(|record| {
            Ok(MagicDefinition {
                id: u32::from_le_bytes(record[..4].try_into().unwrap()),
                kind: record[4],
                target_mode: record[0x241],
                special_effect: record[0x242],
                base_effect: i16::from_le_bytes(record[0x250..0x252].try_into().unwrap()),
                qi_cost: i32::from_le_bytes(record[0x2b0..0x2b4].try_into().unwrap()),
                mp_cost: i32::from_le_bytes(record[0x2b4..0x2b8].try_into().unwrap()),
                prerequisite: i32::from_le_bytes(record[0x2b8..0x2bc].try_into().unwrap()),
                prerequisite_value: i32::from_le_bytes(record[0x2c0..0x2c4].try_into().unwrap()),
                interrupt_eighths: record[0x2c4],
                resource_amounts: std::array::from_fn(|i| {
                    i16::from_le_bytes(record[0x250 + i * 2..0x252 + i * 2].try_into().unwrap())
                }),
                resource_modes: record[0x243..0x24f].try_into().unwrap(),
                conditions: std::array::from_fn(|i| {
                    i16::from_le_bytes(record[0x26a + i * 2..0x26c + i * 2].try_into().unwrap())
                }),
                allow_moving_target: i16::from_le_bytes(record[0x29a..0x29c].try_into().unwrap())
                    == 2,
                elements: std::array::from_fn(|i| {
                    u32::from_le_bytes(record[8 + i * 4..12 + i * 4].try_into().unwrap()) == 1
                }),
                name: text(&record[0x1c..0x3c])?,
                description: text(&record[0x3c..0x23c])?,
                usable_by: std::array::from_fn(|i| record[0x23c + i] != 0),
                proficiency_uses: record[0x2c6..0x2c9].try_into().unwrap(),
                learning_level: record[0x2c9],
                successor_rank: record[0x2ca],
                successor: u32::from_le_bytes(record[0x2cc..0x2d0].try_into().unwrap()),
                mixed_recipes: std::array::from_fn(|i| MagicRecipe {
                    spell: u32::from_le_bytes(
                        record[0x2d4 + i * 4..0x2d8 + i * 4].try_into().unwrap(),
                    ),
                    other_spell: u32::from_le_bytes(
                        record[0x2e0 + i * 4..0x2e4 + i * 4].try_into().unwrap(),
                    ),
                    source_rank: record[0x2ef + i],
                    other_rank: record[0x2ec + i],
                    character_level: record[0x2f2 + i],
                }),
            })
        })
        .collect()
}

/// Original PAL3 combination rules, in lookup order. The first entry in
/// `roles` is the leader. An action of zero means a normal attack.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CombinedActionDefinition {
    pub id: u32,
    pub name: String,
    pub roles: [u32; 4],
    pub formations: [u8; 4],
    pub action: u32,
    pub weapons: [u8; 4],
    /// Zero-based selectors, not one-based condition numbers. 26 means any poison.
    pub conditions: [i32; 4],
    pub target_mode: u8,
    /// HP, Qi and MP. 0x4eef20 uses only the sign of each nonzero entry.
    pub amounts: [i16; 3],
}

/// 0x4791e0 indexes 632-byte records. PAL3A has a different stride and layout.
pub fn read_combined_actions(bytes: &[u8]) -> io::Result<Vec<CombinedActionDefinition>> {
    let invalid = || io::Error::new(ErrorKind::InvalidData, "Invalid PAL3 GDB combined action block");
    if bytes.len() < 0xa0 || !bytes.starts_with(MAGIC) {
        return Err(invalid());
    }
    let offset = u32::from_le_bytes(bytes[0x98..0x9c].try_into().unwrap()) as usize;
    let count = u32::from_le_bytes(bytes[0x9c..0xa0].try_into().unwrap()) as usize;
    if count == 0 && offset == 0 {
        return Ok(vec![]);
    }
    let end = offset
        .checked_add(count.checked_mul(COMBINED_ACTION_SIZE).ok_or_else(invalid)?)
        .ok_or_else(invalid)?;
    if offset < 0xa0 {
        return Err(invalid());
    }
    bytes
        .get(offset..end)
        .ok_or_else(invalid)?
        .chunks_exact(COMBINED_ACTION_SIZE)
        .map(|record| {
            let integer =
                |offset| u32::from_le_bytes(record[offset..offset + 4].try_into().unwrap());
            let name = &record[..0x20];
            let end = name.iter().position(|&byte| byte == 0).unwrap_or(name.len());
            Ok(CombinedActionDefinition {
                id: integer(0x20),
                name: crate::utils::to_gbk_string(&name[..end]).map_err(|_| invalid())?,
                roles: std::array::from_fn(|i| integer(0x24 + i * 4)),
                formations: record[0x34..0x38].try_into().unwrap(),
                action: integer(0x38),
                weapons: record[0x3c..0x40].try_into().unwrap(),
                conditions: std::array::from_fn(|i| integer(0x40 + i * 4) as i32),
                target_mode: record[0x250],
                amounts: std::array::from_fn(|i| {
                    i16::from_le_bytes(record[0x25e + i * 2..0x260 + i * 2].try_into().unwrap())
                }),
            })
        })
        .collect()
}

#[derive(Debug, Default, Clone)]
pub struct ItemDefinition {
    pub id: u32,
    pub name: String,
    pub model: String,
    pub image: String,
    pub description: String,
    pub price: i32,
    pub category: u8,
    pub subtype: u8,
    pub usable_by: [bool; 5],
    /// 0x4aa320 accepts positive item costs up to the sword's 300-point limit.
    pub forge_points: i32,
    pub use_kind: u8,
    /// 1: single character; 2: party/world.
    pub use_scope: u8,
    /// Bit 0: battle; bit 1: adventure.
    pub use_context: u8,
    /// Native condition effects, starting with wind/thunder/water/fire/earth poison.
    pub conditions: [i16; 31],
    pub modes: [u8; 12],
    pub amounts: [i16; 12],
    pub elements: [bool; 5],
    pub hit_divisor: i32,
    /// Qi discount, MP discount, critical bonus, native fourth percentage.
    pub combat_percentages: [i16; 4],
    /// Native weapon conditions 1..23; positive amounts are on-hit percentages.
    pub weapon_condition_flags: [bool; 23],
}

fn item_records(bytes: &[u8]) -> io::Result<&[u8]> {
    let invalid = || io::Error::new(ErrorKind::InvalidData, "Invalid PAL3 GDB item block");
    if bytes.len() < 0xa0 || !bytes.starts_with(MAGIC) {
        return Err(invalid());
    }

    let offset = u32::from_le_bytes(bytes[0x90..0x94].try_into().unwrap()) as usize;
    let count = u32::from_le_bytes(bytes[0x94..0x98].try_into().unwrap()) as usize;
    let size = count.checked_mul(ITEM_SIZE).ok_or_else(invalid)?;
    let end = offset.checked_add(size).ok_or_else(invalid)?;
    if offset < 0xa0 {
        return Err(invalid());
    }
    bytes.get(offset..end).ok_or_else(invalid)
}

/// An ingredient names up to two partners and the result in its last
/// three words. Mirrored rows describe the same recipe. Preserve repeats.
pub fn read_formulas(bytes: &[u8]) -> io::Result<std::collections::BTreeMap<u32, Vec<u32>>> {
    let mut recipes = std::collections::BTreeMap::new();
    for row in item_records(bytes)?.chunks_exact(ITEM_SIZE) {
        let word = |i: usize| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        let product = word(796);
        if product != 0 && word(788) != 0 {
            let mut ingredients = vec![word(0), word(788)];
            if word(792) != 0 {
                ingredients.push(word(792));
            }
            ingredients.sort_unstable();
            recipes.entry(product).or_insert(ingredients);
        }
    }
    Ok(recipes)
}

/// Read common metadata and stat effects from the compiled database's item block.
pub fn read_items(bytes: &[u8]) -> io::Result<Vec<ItemDefinition>> {
    let invalid = || io::Error::new(ErrorKind::InvalidData, "Invalid PAL3 GDB item block");
    let records = item_records(bytes)?;
    let text = |bytes: &[u8]| {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        crate::utils::to_gbk_string(&bytes[..end]).map_err(|_| invalid())
    };
    records
        .chunks_exact(ITEM_SIZE)
        .map(|record| {
            Ok(ItemDefinition {
                id: u32::from_le_bytes(record[..4].try_into().unwrap()),
                name: text(&record[4..0x24])?,
                model: text(&record[0x24..0x42])?,
                image: text(&record[0x42..0x60])?,
                description: text(&record[0x60..0x260])?,
                price: i32::from_le_bytes(record[0x260..0x264].try_into().unwrap()),
                category: record[0x264],
                subtype: record[0x265],
                // PAL3 1.04 0x494823 compares the byte at 0x266 + role
                // as unsigned against 1. Some items (e.g. 83006) store 2.
                usable_by: std::array::from_fn(|role| record[0x266 + role] != 0),
                forge_points: i32::from_le_bytes(record[0x270..0x274].try_into().unwrap()),
                use_kind: record[0x274],
                use_scope: record[0x275],
                use_context: record[0x276],
                conditions: std::array::from_fn(|i| {
                    i16::from_le_bytes(record[0x2bc + i * 2..0x2be + i * 2].try_into().unwrap())
                }),
                modes: record[0x277..0x283].try_into().unwrap(),
                amounts: std::array::from_fn(|i| {
                    i16::from_le_bytes(record[0x284 + i * 2..0x286 + i * 2].try_into().unwrap())
                }),
                elements: std::array::from_fn(|i| record[0x26b + i] != 0),
                hit_divisor: i32::from_le_bytes(record[0x2fc..0x300].try_into().unwrap()),
                combat_percentages: std::array::from_fn(|i| {
                    i16::from_le_bytes(record[0x300 + i * 2..0x302 + i * 2].try_into().unwrap())
                }),
                weapon_condition_flags: std::array::from_fn(|i| record[0x29c + i] != 0),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_actions_preserve_record_order_and_signed_selectors() {
        let mut bytes = vec![0; 0xa0 + 2 * 632];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x98..0x9c].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x9c..0xa0].copy_from_slice(&2u32.to_le_bytes());
        let first = &mut bytes[0xa0..];
        first[..6].copy_from_slice(&[0xb2, 0xe2, 0xca, 0xd4, 0, 0xff]);
        first[0x20..0x24].copy_from_slice(&510u32.to_le_bytes());
        first[0x24..0x28].copy_from_slice(&107u32.to_le_bytes());
        first[0x30..0x34].copy_from_slice(&102u32.to_le_bytes());
        first[0x34..0x38].copy_from_slice(&[1, 6, 7, 8]);
        first[0x38..0x3c].copy_from_slice(&4103u32.to_le_bytes());
        first[0x3c..0x40].copy_from_slice(&[2, 6, 7, 3]);
        first[0x44..0x48].copy_from_slice(&(-1i32).to_le_bytes());
        first[0x4c..0x50].copy_from_slice(&26i32.to_le_bytes());
        first[0x250] = 2;
        first[0x25e..0x260].copy_from_slice(&(-1200i16).to_le_bytes());
        first[0x262..0x264].copy_from_slice(&500i16.to_le_bytes());
        first[632 + 0x20..632 + 0x24].copy_from_slice(&501u32.to_le_bytes());
        let rows = read_combined_actions(&bytes).unwrap();
        assert_eq!((rows.len(), rows[0].id, rows[1].id), (2, 510, 501));
        let rule = &rows[0];
        assert_eq!(rule.name, "测试");
        assert_eq!(rule.roles, [107, 0, 0, 102]);
        assert_eq!(rule.formations, [1, 6, 7, 8]);
        assert_eq!(rule.action, 4103);
        assert_eq!(rule.weapons, [2, 6, 7, 3]);
        assert_eq!(rule.conditions, [0, -1, 0, 26]);
        assert_eq!(rule.target_mode, 2);
        assert_eq!(rule.amounts, [-1200, 0, 500]);
        bytes.pop();
        assert!(read_combined_actions(&bytes).is_err());
    }

    #[test]
    fn combined_actions_validate_header_and_bounds_before_allocating() {
        let mut bytes = [0; 0xa0];
        assert!(read_combined_actions(&bytes).is_err());
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        assert!(read_combined_actions(&bytes[..0x9f]).is_err());
        assert!(read_combined_actions(&bytes).unwrap().is_empty());
        bytes[0x98..0x9c].copy_from_slice(&1u32.to_le_bytes());
        assert!(read_combined_actions(&bytes).is_err());
        bytes[0x98..0x9c].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x9c..0xa0].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_combined_actions(&bytes).is_err());
    }

    #[test]
    fn reads_role_combat_metadata_and_signed_values_in_native_order() {
        let mut bytes = vec![0; 0xa0 + ROLE_SIZE];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x80..0x84].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x84..0x88].copy_from_slice(&1u32.to_le_bytes());
        let record = &mut bytes[0xa0..];
        record[..4].copy_from_slice(&701u32.to_le_bytes());
        record[4] = 1;
        record[6..10].copy_from_slice(b"desc");
        record[0x206..0x209].copy_from_slice(b"B01");
        record[0x224] = b'1';
        record[0x258..0x25c].copy_from_slice(&[0xb2, 0xe2, 0xca, 0xd4]);
        record[0x278..0x27c].copy_from_slice(&2i32.to_le_bytes());
        let attributes = [350i32, 0, 26, 60, 8, 3, 10, -1, 1, 2, 3, 4];
        for (i, value) in attributes.iter().enumerate() {
            record[0x27c + i * 4..0x280 + i * 4].copy_from_slice(&value.to_le_bytes());
        }
        for (i, value) in [5i32, 4, 3, 2, 1].iter().enumerate() {
            record[0x244 + i * 4..0x248 + i * 4].copy_from_slice(&value.to_le_bytes());
        }
        record[0x2e4..0x2e8].copy_from_slice(&36i32.to_le_bytes());
        record[0x2ec..0x2f0].copy_from_slice(&924u32.to_le_bytes());
        record[0x2f1..0x2f5].copy_from_slice(&[7, 2, 1, 3]);
        for (i, value) in [210u32, 206, 0, 0].iter().enumerate() {
            record[0x2f8 + i * 4..0x2fc + i * 4].copy_from_slice(&value.to_le_bytes());
        }
        record[0x308..0x30c].copy_from_slice(&[1, 3, 0, 0]);
        record[0x2ac + 5] = 1;
        record[0x2ac + 22] = 1;
        record[0x2c5] = 1;
        record[0x30c..0x310].copy_from_slice(&8i32.to_le_bytes());
        record[0x310..0x314].copy_from_slice(&132f32.to_le_bytes());
        record[0x314..0x318].copy_from_slice(&36f32.to_le_bytes());
        record[0x350..0x352].copy_from_slice(&123i16.to_le_bytes());
        record[0x340..0x344].copy_from_slice(&6523u32.to_le_bytes());
        record[0x344..0x348].copy_from_slice(&310u32.to_le_bytes());
        record[0x348..0x34a].copy_from_slice(&(-1i16).to_le_bytes());
        record[0x34a..0x34c].copy_from_slice(&(-12i16).to_le_bytes());
        record[0x34c..0x350].copy_from_slice(&6119u32.to_le_bytes());
        record[0x352..0x354].copy_from_slice(&(-30i16).to_le_bytes());
        let roles = read_roles(&bytes).unwrap();
        let role = &roles[0];
        assert_eq!((role.id, role.kind, role.level), (701, 1, 2));
        assert_eq!(role.name, "测试");
        assert_eq!(
            (&*role.description, &*role.model, &*role.image),
            ("desc", "B01", "1")
        );
        assert_eq!(role.attributes, attributes);
        assert_eq!(role.attack_elements, [5, 4, 3, 2, 1]);
        assert_eq!((role.melee_sound, role.reaction_sound), (132.0, 36.0));
        assert_eq!(
            (
                role.experience,
                role.normal_attack,
                role.qi_gain,
                role.money
            ),
            (36, 924, 8, -30)
        );
        assert_eq!(role.pursuit, [7, 2, 1, 3]);
        assert_eq!(role.spells, [210, 206, 0, 0]);
        assert_eq!(role.spell_levels, [1, 3, 0, 0]);
        assert_eq!(
            role.initial_conditions,
            std::array::from_fn(|i| matches!(i, 5 | 22))
        );
        assert!(role.status_immune);
        assert_eq!((role.corpse_item, role.corpse_spell, role.corpse_chance), (6523, 310, -1));
        assert_eq!(
            (
                role.stealable_money,
                role.stealable_item,
                role.stealable_item_count
            ),
            (-12, 6119, 123)
        );
    }

    #[test]
    fn rejects_invalid_role_blocks_and_accepts_absent_fixture_data() {
        let mut bytes = vec![0; 0xa0];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        assert!(read_roles(&bytes).unwrap().is_empty());
        bytes[0x84..0x88].copy_from_slice(&1u32.to_le_bytes());
        assert!(read_roles(&bytes).is_err());
        bytes[0x80..0x84].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes.resize(0xa0 + ROLE_SIZE - 1, 0);
        assert!(read_roles(&bytes).is_err());
        bytes[0x80..0x84].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes[0x84..0x88].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_roles(&bytes).is_err());
        bytes[0] = 0;
        assert!(read_roles(&bytes).is_err());
        assert!(read_roles(&[]).is_err());
    }

    #[test]
    fn reads_magic_records_without_reordering_role_or_element_flags() {
        let mut bytes = vec![0; 0xa0 + MAGIC_SIZE * 2];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x88..0x8c].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x8c..0x90].copy_from_slice(&2u32.to_le_bytes());
        let record = &mut bytes[0xa0..0xa0 + MAGIC_SIZE];
        record[..4].copy_from_slice(&301u32.to_le_bytes());
        record[4] = 2;
        record[8..12].copy_from_slice(&2u32.to_le_bytes());
        record[16..20].copy_from_slice(&1u32.to_le_bytes());
        record[0x1c..0x20].copy_from_slice(&[0xb2, 0xe2, 0xca, 0xd4]);
        record[0x3c..0x41].copy_from_slice(b"$desc");
        record[0x23c..0x241].copy_from_slice(&[1, 0, 1, 0, 0]);
        record[0x241] = 3;
        record[0x242] = 31;
        record[0x250..0x252].copy_from_slice(&(-40i16).to_le_bytes());
        record[0x2b0..0x2b4].copy_from_slice(&0i32.to_le_bytes());
        record[0x2b4..0x2b8].copy_from_slice(&20i32.to_le_bytes());
        record[0x2b8..0x2bc].copy_from_slice(&(-1i32).to_le_bytes());
        record[0x2c0..0x2c4].copy_from_slice(&7i32.to_le_bytes());
        record[0x26a..0x26c].copy_from_slice(&1i16.to_le_bytes());
        record[0x29a..0x29c].copy_from_slice(&2i16.to_le_bytes());
        record[0x2c6..0x2cb].copy_from_slice(&[15, 30, 45, 4, 2]);
        record[0x2cc..0x2d0].copy_from_slice(&302u32.to_le_bytes());
        record[0x2d4..0x2d8].copy_from_slice(&326u32.to_le_bytes());
        record[0x2e0..0x2e4].copy_from_slice(&319u32.to_le_bytes());
        record[0x2ec] = 2;
        record[0x2ef] = 3;
        record[0x2f2] = 35;
        bytes[0xa0 + MAGIC_SIZE..0xa4 + MAGIC_SIZE].copy_from_slice(&4101u32.to_le_bytes());
        let spells = read_magic(&bytes).unwrap();
        assert_eq!(spells.len(), 2);
        assert_eq!(spells[0].id, 301);
        assert_eq!(spells[0].kind, 2);
        assert_eq!(spells[0].special_effect, 31);
        assert_eq!(
            (
                spells[0].target_mode,
                spells[0].base_effect,
                spells[0].qi_cost,
                spells[0].mp_cost,
                spells[0].prerequisite,
                spells[0].prerequisite_value
            ),
            (3, -40, 0, 20, -1, 7)
        );
        assert_eq!(spells[0].resource_amounts[0], -40);
        assert_eq!(spells[0].resource_modes, [0; 12]);
        assert_eq!((spells[0].conditions[0], spells[0].conditions[24]), (1, 2));
        assert!(spells[0].allow_moving_target);
        assert_eq!(spells[0].name, "\u{6d4b}\u{8bd5}");
        assert_eq!(spells[0].description, "$desc");
        assert_eq!(spells[0].elements, [false, false, true, false, false]);
        assert_eq!(spells[0].usable_by, [true, false, true, false, false]);
        assert_eq!(spells[0].proficiency_uses, [15, 30, 45]);
        assert_eq!(
            (
                spells[0].learning_level,
                spells[0].successor_rank,
                spells[0].successor
            ),
            (4, 2, 302)
        );
        let recipe = &spells[0].mixed_recipes[0];
        assert_eq!(
            (
                recipe.spell,
                recipe.other_spell,
                recipe.source_rank,
                recipe.other_rank,
                recipe.character_level
            ),
            (326, 319, 3, 2, 35)
        );
        assert_eq!(spells[1].id, 4101);
        assert_eq!(spells[1].kind, 0);
    }

    #[test]
    fn rejects_invalid_magic_ranges_but_accepts_absent_fixture_blocks() {
        assert!(read_magic(&[0; 0xa0]).is_err());
        let mut bytes = vec![0; 0xa0 + MAGIC_SIZE - 1];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x88..0x8c].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x8c..0x90].copy_from_slice(&1u32.to_le_bytes());
        assert!(read_magic(&bytes).is_err());
        bytes[0x88..0x8c].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes[0x8c..0x90].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_magic(&bytes).is_err());
        bytes[0x88..0x8c].fill(0);
        assert!(read_magic(&bytes).is_err());
        bytes[0x8c..0x90].fill(0);
        assert!(read_magic(&bytes).unwrap().is_empty());
    }

    #[test]
    fn item_permissions_follow_the_combat_slot_for_each_character() {
        let mut bytes = vec![0; 0xa0 + ITEM_SIZE * 5];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x90..0x94].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x94..0x98].copy_from_slice(&5u32.to_le_bytes());
        for (slot, flag) in [2, 1, 1, 1, 255].into_iter().enumerate() {
            let start = 0xa0 + ITEM_SIZE * slot;
            bytes[start..start + 4].copy_from_slice(&(slot as u32 + 1).to_le_bytes());
            bytes[start + 0x266 + slot] = flag;
        }
        let items = read_items(&bytes).unwrap();
        assert_eq!(items.len(), 5);
        for (slot, item) in items.iter().enumerate() {
            assert_eq!(item.usable_by, std::array::from_fn(|role| role == slot));
        }
    }

    #[test]
    fn reads_item_stat_modes_signed_amounts_and_element_flags() {
        let mut bytes = vec![0; 0xa0 + ITEM_SIZE * 2];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x90..0x94].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x94..0x98].copy_from_slice(&2u32.to_le_bytes());
        bytes[0xa0..0xa4].copy_from_slice(&123u32.to_le_bytes());
        bytes[0xa0 + 0x277] = 1;
        bytes[0xa0 + 0x28a..0xa0 + 0x28c].copy_from_slice(&(-7i16).to_le_bytes());
        bytes[0xa0 + 0x26d] = 1;
        bytes[0xa0 + ITEM_SIZE..0xa4 + ITEM_SIZE].copy_from_slice(&456u32.to_le_bytes());
        bytes[0xa4..0xa8].copy_from_slice(&[0xb2, 0xe2, 0xca, 0xd4]);
        bytes[0xa0 + 0x24..0xa0 + 0x29].copy_from_slice(b"model");
        bytes[0xa0 + 0x42] = b'7';
        bytes[0xa0 + 0x60..0xa0 + 0x64].copy_from_slice(b"desc");
        bytes[0xa0 + 0x260..0xa0 + 0x264].copy_from_slice(&1234i32.to_le_bytes());
        bytes[0xa0 + 0x264] = 11;
        bytes[0xa0 + 0x265] = 2;
        bytes[0xa0 + 0x268] = 1;
        bytes[0xa0 + 0x270..0xa0 + 0x274].copy_from_slice(&99i32.to_le_bytes());
        bytes[0xa0 + ITEM_SIZE + 0x270..0xa0 + ITEM_SIZE + 0x274]
            .copy_from_slice(&(-1i32).to_le_bytes());
        bytes[0xa0 + 0x274] = 15;
        bytes[0xa0 + 0x275] = 2;
        bytes[0xa0 + 0x276] = 3;
        bytes[0xa0 + 0x2c0..0xa0 + 0x2c2].copy_from_slice(&2i16.to_le_bytes());
        bytes[0xa0 + 0x29e] = 1;
        bytes[0xa0 + 0x2f8..0xa0 + 0x2fa].copy_from_slice(&(-1i16).to_le_bytes());
        bytes[0xa0 + 0x2fc..0xa0 + 0x300].copy_from_slice(&3i32.to_le_bytes());
        for (i, percentage) in [-10i16, 20, -30, 40].iter().enumerate() {
            bytes[0xa0 + 0x300 + i * 2..0xa0 + 0x302 + i * 2]
                .copy_from_slice(&percentage.to_le_bytes());
        }
        let items = read_items(&bytes).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, 123);
        assert_eq!(items[0].name, "\u{6d4b}\u{8bd5}");
        assert_eq!(items[0].model, "model");
        assert_eq!(items[0].image, "7");
        assert_eq!(items[0].description, "desc");
        assert_eq!(items[0].price, 1234);
        assert_eq!(items[0].category, 11);
        assert_eq!(items[0].subtype, 2);
        assert_eq!(items[0].forge_points, 99);
        assert_eq!(items[1].forge_points, -1);
        assert_eq!(items[0].use_kind, 15);
        assert_eq!(items[0].use_scope, 2);
        assert_eq!(items[0].use_context, 3);
        assert_eq!(items[0].conditions[2], 2);
        assert_eq!(items[0].conditions[30], -1);
        assert_eq!(items[0].usable_by, [false, false, true, false, false]);
        assert_eq!(items[0].modes[0], 1);
        assert_eq!(items[0].amounts[3], -7);
        assert_eq!(items[0].elements, [false, false, true, false, false]);
        assert_eq!(items[0].hit_divisor, 3);
        assert_eq!(items[0].combat_percentages, [-10, 20, -30, 40]);
        assert_eq!(
            items[0].weapon_condition_flags,
            std::array::from_fn(|i| i == 2)
        );
        assert_eq!(items[1].id, 456);
        assert_eq!(items[1].amounts, [0; 12]);
    }

    #[test]
    fn rejects_truncated_or_out_of_bounds_item_blocks() {
        assert!(read_items(&[0; 0xa0]).is_err());
        let mut bytes = vec![0; 0xa0 + ITEM_SIZE - 1];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        bytes[0x90..0x94].copy_from_slice(&0xa0u32.to_le_bytes());
        bytes[0x94..0x98].copy_from_slice(&1u32.to_le_bytes());
        assert!(read_items(&bytes).is_err());
        bytes[0x90..0x94].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_items(&bytes).is_err());
        bytes[0x90..0x94].copy_from_slice(&0u32.to_le_bytes());
        bytes[0x94..0x98].copy_from_slice(&0u32.to_le_bytes());
        assert!(read_items(&bytes).is_err());
    }
}
