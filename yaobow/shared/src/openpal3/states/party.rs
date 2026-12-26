use serde::{Deserialize, Serialize};

const ROLE_COUNT: usize = 5;
// PAL3 0x485cd0 writes the five outer positions and the center (6).
const FORMATION_SLOTS: u8 = 6;

// New game 0x40bdbf..0x40bde4. Six per-role switches precede the slot
// number in the PC record. They move with the role, independently of its slot.
type FormationFlags = [[bool; 6]; ROLE_COUNT];

fn initial_flags() -> FormationFlags {
    [[false, false, false, false, false, true]; ROLE_COUNT]
}

fn has_initial_flags(flags: &FormationFlags) -> bool {
    *flags == initial_flags()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartyState {
    members: [bool; ROLE_COUNT],
    formation_slots: [u8; ROLE_COUNT],
    #[serde(default = "initial_flags", skip_serializing_if = "has_initial_flags")]
    formation_flags: FormationFlags,
}

impl Default for PartyState {
    fn default() -> Self {
        // Native new-game initialization at PAL3unpacked.exe 0x4092da.
        Self {
            members: [true, false, false, false, false],
            formation_slots: [3, 5, 1, 2, 4],
            formation_flags: initial_flags(),
        }
    }
}

impl PartyState {
    pub fn contains(&self, role_id: i32) -> bool {
        self.members.get(role_id as usize).copied().unwrap_or(false)
    }

    pub fn members(&self) -> impl Iterator<Item = i32> + '_ {
        self.members
            .iter()
            .enumerate()
            .filter_map(|(role, &member)| member.then_some(role as i32))
    }

    pub fn formation_slot(&self, role_id: i32) -> Option<u8> {
        self.formation_slots.get(role_id as usize).copied()
    }

    /// PC character record order (+0x578..+0x57d), including absent roles.
    pub fn formation_flags(&self, role_id: i32) -> Option<[bool; 6]> {
        self.formation_flags.get(role_id as usize).copied()
    }

    /// 0x485cd0 skips absent roles. The six menu indices correspond to
    /// record offsets [1, 3, 2, 4, 5, 0]. This method takes record order.
    pub fn set_formation_flags(&mut self, role_id: i32, flags: [bool; 6]) -> bool {
        if !self.contains(role_id) {
            return false;
        }
        self.formation_flags[role_id as usize] = flags;
        true
    }

    /// 0x4ed800 writes the final positions together. A battle shuffle can
    /// use the sixth position and can move a fallen member.
    pub(crate) fn apply_battle_formation(&mut self, slots: [Option<u8>; ROLE_COUNT]) -> bool {
        let mut next = self.formation_slots;
        for (role, slot) in slots.into_iter().enumerate() {
            if let Some(slot) = slot {
                if !self.members[role] || !(1..=6).contains(&slot) {
                    return false;
                }
                next[role] = slot;
            }
        }
        for (role, slot) in slots.into_iter().enumerate() {
            if let Some(slot) = slot
                && self
                    .members()
                    .any(|id| id as usize != role && next[id as usize] == slot)
            {
                return false;
            }
        }
        self.formation_slots = next;
        true
    }

    pub fn place_member(&mut self, role_id: i32, slot: u8) -> bool {
        if !self.contains(role_id) || !(1..=FORMATION_SLOTS).contains(&slot) {
            return false;
        }
        let role = role_id as usize;
        if self.formation_slots[role] == slot {
            return true;
        }
        let other = self.members().find(|&other| {
            other != role_id && self.formation_slots[other as usize] == slot
        });
        if let Some(other) = other {
            self.formation_slots[other as usize] = self.formation_slots[role];
        }
        self.formation_slots[role] = slot;
        true
    }

    pub fn set_in_team(&mut self, role_id: i32, joined: bool) -> bool {
        let role = role_id as usize;
        if role >= ROLE_COUNT {
            return false;
        }

        // InTeam (0x4351a0) only allocates a slot on an absent -> present edge.
        if joined && !self.members[role] {
            for slot in 1..=FORMATION_SLOTS {
                let occupied = self
                    .members
                    .iter()
                    .enumerate()
                    .any(|(other, &member)| member && self.formation_slots[other] == slot);
                if !occupied {
                    self.formation_slots[role] = slot;
                    break;
                }
            }
        }
        self.members[role] = joined;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formation_switches_only_update_active_roles_and_do_not_move_them() {
        for mask in 0..32 {
            for bits in 0..64 {
                let mut party = PartyState::default();
                for role in 0..5 {
                    assert!(party.set_in_team(role, mask & (1 << role) != 0));
                }
                let before = party.clone();
                for role in 0..5 {
                    let row = std::array::from_fn(|bit| (bits + role) & (1 << bit) != 0);
                    let present = before.contains(role);
                    assert_eq!(party.set_formation_flags(role, row), present);
                    let expected = if present { row } else { initial_flags()[role as usize] };
                    assert_eq!(party.formation_flags(role), Some(expected));
                }
                assert_eq!(party.members, before.members);
                assert_eq!(party.formation_slots, before.formation_slots);
            }
        }
    }

    #[test]
    fn all_six_slot_lineups_preserve_every_other_role_on_join_and_leave() {
        // One base-seven digit per role: absent, or one of six active slots.
        // Keep the initial slot of an absent role, even if someone else uses it.
        let mut checked = 0;
        'lineup: for mut code in 0..7_usize.pow(ROLE_COUNT as u32) {
            let mut party = PartyState::default();
            let mut occupied = 0u8;
            for role in 0..ROLE_COUNT {
                let slot = (code % 7) as u8;
                code /= 7;
                party.members[role] = slot != 0;
                if slot != 0 {
                    let bit = 1 << (slot - 1);
                    if occupied & bit != 0 {
                        continue 'lineup;
                    }
                    occupied |= bit;
                    party.formation_slots[role] = slot;
                }
            }
            let first_free = occupied.trailing_ones() as u8 + 1;
            for role in 0..ROLE_COUNT {
                for joined in [false, true] {
                    let mut members = party.members;
                    let mut slots = party.formation_slots;
                    if joined && !members[role] {
                        slots[role] = first_free;
                    }
                    members[role] = joined;
                    let mut result = party.clone();
                    assert!(result.set_in_team(role as i32, joined));
                    assert_eq!(result.members, members);
                    assert_eq!(result.formation_slots, slots);
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 40_510);
    }

    #[test]
    fn final_battle_positions_apply_as_a_set_including_the_center() {
        let mut party = PartyState::default();
        party.set_in_team(1, true);
        party.set_in_team(2, true);
        let original = party.formation_slots;
        for invalid in [
            [Some(6), Some(0), None, None, None],
            [Some(6), Some(7), None, None, None],
            [Some(6), Some(6), None, None, None],
            [Some(6), Some(2), None, None, None],
            [Some(6), None, None, Some(3), None],
        ] {
            assert!(!party.apply_battle_formation(invalid));
            assert_eq!(party.formation_slots, original);
        }
        assert!(party.clone().place_member(0, 6));
        assert!(party.apply_battle_formation([Some(1), Some(6), Some(3), None, None]));
        assert_eq!(party.formation_slots, [1, 6, 3, 2, 4]);
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0, 1, 2]);
    }

    #[test]
    fn joining_allocates_first_free_slot_without_reordering_members() {
        let mut party = PartyState::default();
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0]);

        for role in [4, 2, 1, 3] {
            assert!(party.set_in_team(role, true));
        }
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
        assert_eq!(party.formation_slots, [3, 4, 2, 5, 1]);
        assert!(party.set_in_team(4, true));
        assert_eq!(party.formation_slot(4), Some(1));
    }

    #[test]
    fn leaving_retains_slot_but_rejoining_allocates_it_again() {
        let mut party = PartyState::default();
        party.set_in_team(1, true);
        party.set_in_team(1, false);
        assert!(!party.contains(1));
        assert_eq!(party.formation_slot(1), Some(1));

        party.set_in_team(2, true);
        party.set_in_team(1, true);
        assert_eq!(party.formation_slot(2), Some(1));
        assert_eq!(party.formation_slot(1), Some(2));

        for role in [0, 1, 2] {
            party.set_in_team(role, false);
        }
        assert_eq!(party.members().count(), 0);
    }

    #[test]
    fn invalid_role_ids_do_not_change_membership_or_slots() {
        let mut party = PartyState::default();
        for role in [-1, 5, 6, i32::MIN, i32::MAX] {
            assert!(!party.set_in_team(role, true));
            assert!(!party.contains(role));
            assert_eq!(party.formation_slot(role), None);
            assert_eq!(party.formation_flags(role), None);
            assert!(!party.set_formation_flags(role, [true; 6]));
        }
        assert_eq!(party.members().collect::<Vec<_>>(), vec![0]);
        assert_eq!(party.formation_slots, [3, 5, 1, 2, 4]);
    }
}
