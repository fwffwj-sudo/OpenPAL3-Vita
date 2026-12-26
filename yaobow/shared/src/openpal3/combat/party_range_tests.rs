//! Per-target range and post-revive checks from tools/pal3_party_range.py.
use super::*;
use crate::openpal3::combat::arena::party_range::at_rest;

type Position = [u32; 6];
type Snapshot = (i32, i32, i32, u8, u32, u8);
type Packet = (
    u32,
    usize,
    u32,
    String,
    [usize; 5],
    Vec<usize>,
    Vec<usize>,
    [Snapshot; 7],
    i32,
    u32,
    u32,
    Vec<usize>,
    Vec<usize>,
);

#[derive(Deserialize)]
struct RangeOracle {
    geometry: Vec<(Position, bool)>,
    poses: Vec<[Position; 3]>,
    packets: Vec<Packet>,
}

fn oracle() -> RangeOracle {
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_RANGE_ORACLE").unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn inside(bits: Position) -> bool {
    let [x, y, z, a, b, c] = bits.map(f32::from_bits);
    at_rest([x, y, z], [a, b, c]).unwrap()
}

#[test]
#[ignore = "needs PAL3_PARTY_RANGE_ORACLE from pal3_party_range.py"]
fn pc_party_range_geometry_matches_x87() {
    let rows = oracle().geometry;
    assert_eq!(rows.len(), 11_348);
    let mut accepted = 0;
    for (position, expected) in rows {
        assert_eq!(
            inside(position),
            expected,
            "{:?}",
            position.map(f32::from_bits)
        );
        accepted += usize::from(expected);
    }
    assert_eq!(accepted, 5137);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_RANGE_ORACLE from pal3_party_range.py"]
fn pc_party_range_every_skill_and_item_matches_x86() {
    let data = retail_stats();
    let input = oracle();
    assert_eq!((input.poses.len(), input.packets.len()), (12, 2452));
    let mut ids = BTreeSet::new();
    let mut totals = [0usize; 4];
    for (
        id,
        pose,
        seed,
        mode,
        [op, source, primary, other, side],
        checks,
        hits,
        actors,
        gold,
        draws,
        rng,
        revivals,
        returns,
    ) in input.packets
    {
        let ctx = format!("ID {id} pose {pose} seed {seed} {mode} {checks:?}");
        ids.insert(id);
        let mut b = state(false);
        for i in [9, 10] {
            b.actor_mut_for_test(i).poison_immune = true;
        }
        match mode.as_str() {
            key if key.starts_with("dead") => {
                target(&mut b, primary, 2);
                match key {
                    "dead" => {}
                    "dead_hidden" => target(&mut b, primary, 1),
                    "dead_ward" => {
                        b.apply_party_condition(primary, 22, true);
                    }
                    "dead_unmarked" => b.actor_mut_for_test(primary).death_condition = false,
                    "dead_removed" => target(&mut b, primary, 3),
                    "dead_escaping" => target(&mut b, primary, 4),
                    "dead_positive" => b.actor_mut_for_test(primary).vitals.current.hp = 4444,
                    _ => panic!("{ctx}"),
                }
            }
            "ward" => {
                b.apply_party_condition(primary, 22, true);
            }
            "base" => {}
            _ => panic!("{ctx}"),
        }
        stock(&mut b, &data, GU, Some(3));
        b.formation_slots[source] = Some(6);
        b.rng = CombatRng::new(seed);
        let mut rest = [true; ACTOR_SLOTS];
        for (slot, position) in [source, primary, other].into_iter().zip(input.poses[pose]) {
            rest[slot] = inside(position);
        }
        let group = side % 2 == 0;
        let targets = if group {
            SpellTargets::Group(std::array::from_fn(|i| i == primary || i == other))
        } else {
            SpellTargets::Single(primary)
        };
        // Independently sample the admission roll on this state, then
        // restore the seed for the packet. 0x4f1556 follows successful rolls.
        let passed = op == 0x104 && !group && b.party_skill_hits(source, primary, id);
        b.rng = CombatRng::new(seed);
        let result = match op {
            0x104 | 0x105 => {
                b.resolve_party_spell_packet(source, data.magic(id).unwrap(), targets, rest, false)
            }
            0x106 => Ok(b.resolve_attack_item(source, data.item(id).unwrap(), targets, rest)),
            0x10d => {
                let caster = b.actor_mut_for_test(source);
                caster.magic_sword = true;
                caster.magic_sword_charge = Some(MagicSwordCharge {
                    spell_id: id,
                    gain_per_marker: 1,
                    charge: 200.,
                });
                b.resolve_party_sword(source, data.magic(id).unwrap(), targets, 0)
            }
            0x10e => {
                let row = data.combined_actions().iter().find(|r| r.id == id).unwrap();
                b.resolve_party_combined(source, row, targets)
            }
            _ => panic!("{ctx}"),
        }
        .unwrap_or_else(|error| panic!("{ctx} {error:?}"));
        let successful: Vec<_> = result
            .targets
            .iter()
            .filter(|hit| !hit.missed)
            .map(|hit| hit.target)
            .collect();
        assert_eq!(successful, hits, "{ctx}");
        let expected_checks = match op {
            0x105 if group => vec![other, primary],
            0x105 | 0x106 if !group => vec![primary],
            // The skill roll precedes motion. A failed roll skips 0x50a700.
            0x104 if passed => vec![primary],
            _ => Vec::new(),
        };
        assert_eq!(checks, expected_checks, "{ctx}");
        let requested: Vec<_> = (0..ACTOR_SLOTS)
            .filter(|&i| b.revival_requests[i])
            .collect();
        let moving: Vec<_> = requested.iter().copied().filter(|&i| !rest[i]).collect();
        assert_eq!(requested, revivals, "{ctx}");
        assert_eq!(moving, returns, "{ctx}");
        let actual = [0, 1, 2, 3, 4, 9, 10].map(|i| {
            let actor = b.actor(i).unwrap();
            let (hp, enabled, flags) = party_cast_tests::snapshot(actor);
            let v = actor.vitals.current;
            (
                hp,
                v.qi,
                v.mp,
                enabled,
                flags,
                u8::from(actor.leech_turns.is_some()),
            )
        });
        assert_eq!(actual, actors, "{ctx}");
        assert_eq!(
            (b.money(), b.rng.draws(), b.rng.state()),
            (gold, draws, rng),
            "{ctx}"
        );
        totals[0] += checks.len();
        totals[1] += hits.len();
        totals[2] += revivals.len();
        totals[3] += returns.len();
    }
    assert_eq!(ids.len(), 152);
    assert_eq!(totals, [1744, 2747, 150, 75]);
}
