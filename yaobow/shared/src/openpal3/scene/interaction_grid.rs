//! PAL3 object-grid rasterization, box occupancy and chest sight lines.
use super::{ComRc, IEntity, IEntityExt, MechanismFloor, Nav, ScnNode, Vec3};

// Adapted from OpenPAL3 99ff2c94, openpal3/scene/script_path.rs.
// 4300a0 computes slope and intercept separately. A half-cell tie such as
// M24/3 #9 at (122, 94) can change which side of a plate is occupied.
// Bounded coordinates fit exact fixed-point arithmetic with 80 fractional bits;
// each original x87 operation rounds to a 64-bit significand, not f64's 53 bits.
fn polygon_edge_hit(a: (i32, i32), b: (i32, i32), x: i32) -> i32 {
    const UNIT: i128 = 1 << 80;
    let numerator = i128::from(b.1 - a.1) * UNIT;
    let denominator = i128::from(b.0 - a.0);
    let truncated = numerator / denominator;
    let shift = (128 - truncated.unsigned_abs().leading_zeros()).saturating_sub(64);
    let step = 1_i128 << shift;
    let slope = rounded_quotient(numerator, denominator * step) * step;
    let intercept =
        extended_round(i128::from(a.1) * UNIT - extended_round(i128::from(a.0) * slope));
    let projected = extended_round(intercept + extended_round(i128::from(x) * slope));
    (extended_round(projected + UNIT / 2) / UNIT) as i32
}

fn extended_round(value: i128) -> i128 {
    let shift = (128 - value.unsigned_abs().leading_zeros()).saturating_sub(64);
    let step = 1_i128 << shift;
    rounded_quotient(value, step) * step
}

fn rounded_quotient(numerator: i128, denominator: i128) -> i128 {
    let n = numerator.abs();
    let d = denominator.abs();
    let quotient = n / d;
    let remainder = n % d;
    let rounded =
        quotient + i128::from(remainder * 2 > d || remainder * 2 == d && quotient & 1 != 0);
    if numerator.signum() == denominator.signum() {
        rounded
    } else {
        -rounded
    }
}

impl MechanismFloor {
    fn corners(&self, origin: &Vec3, block: (f32, f32)) -> [(i32, i32); 4] {
        let (sin, cos) = self.rotation.sin_cos();
        [
            (self.min.x, self.min.z),
            (self.max.x, self.min.z),
            (self.max.x, self.max.z),
            (self.min.x, self.max.z),
        ]
        .map(|(local_x, local_z)| {
            (
                ((self.position.x + cos * local_x + sin * local_z - origin.x) / block.0) as i32,
                ((self.position.z - sin * local_x + cos * local_z - origin.z) / block.1) as i32,
            )
        })
    }

    pub(super) fn contains_cell(&self, x: i32, z: i32, origin: &Vec3, block: (f32, f32)) -> bool {
        Self::span(&self.corners(origin, block), x).is_some_and(|span| span.contains(&z))
    }

    // 42fec0 expands the scan range before 42ff40 computes each span.
    // On a three-cell-wide crate the right edge is therefore sampled too.
    fn expanded_span(min: i32, max: i32) -> std::ops::Range<i32> {
        if max.saturating_sub(min) < 4 {
            let center = (min as f32 + max as f32) * 0.5;
            (center - 2.5) as i32..(center + 2.5) as i32
        } else {
            min..max
        }
    }

    fn x_span(corners: &[(i32, i32); 4]) -> std::ops::Range<i32> {
        Self::expanded_span(
            corners.iter().map(|p| p.0).min().unwrap(),
            corners.iter().map(|p| p.0).max().unwrap(),
        )
    }

    fn span(corners: &[(i32, i32); 4], x: i32) -> Option<std::ops::Range<i32>> {
        if corners
            .iter()
            .any(|&(u, v)| !(-60000..=60000).contains(&u) || !(-60000..=60000).contains(&v))
        {
            return None;
        }
        if !Self::x_span(corners).contains(&x) {
            return None;
        }
        let mut hits = [0; 4];
        let mut count = 0;
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            if a.0 == b.0 {
                if x == a.0 {
                    hits[0] = a.1;
                    hits[1] = b.1;
                    count = 2;
                    break;
                }
            } else if x > a.0.min(b.0) && x <= a.0.max(b.0) {
                let hit = polygon_edge_hit(a, b, x);
                if hit >= a.1.min(b.1) && hit <= a.1.max(b.1) {
                    hits[count] = hit;
                    count += 1;
                }
            }
        }
        if count != 2 {
            return None;
        }
        Some(Self::expanded_span(
            hits[0].min(hits[1]),
            hits[0].max(hits[1]),
        ))
    }
}

impl Nav {
    // 42ad40 -> 42a010. Type 26 uses the model as-is. Types 13, 28, 30 and 41 add
    // 1.5 cells to both full dimensions. Type 23 doors add 2.5 cells.
    pub(super) fn register_box(
        &self,
        node: &ScnNode,
        entity: &ComRc<IEntity>,
        (min, max): (Vec3, Vec3),
    ) {
        let layer = usize::from(node.nav_layer & 0xff);
        let Some(map) = self.nav_file.maps.get(layer) else {
            return;
        };
        let extra = match node.node_type {
            13 | 28 | 30 | 41 => 9.,
            23 => 15.,
            _ => 0.,
        };
        // Shipped chests/containers have |pitch| <= 5 degrees. 42a678
        // selects their top face. Project its four corners after both
        // rotations, including the height term (M05/1 #8, pitch -2).
        let transform = entity.transform();
        let transform = transform.borrow();
        let matrix = transform.matrix();
        let corners = [
            (min.x - extra, min.z - extra),
            (max.x + extra, min.z - extra),
            (max.x + extra, max.z + extra),
            (min.x - extra, max.z + extra),
        ]
        .map(|(x, z)| {
            let coord = |row: usize| {
                (f64::from(x) * f64::from(matrix[row][0])
                    + f64::from(max.y) * f64::from(matrix[row][1])
                    + f64::from(z) * f64::from(matrix[row][2])
                    + f64::from(matrix[row][3])) as f32
            };
            Self::object_cell(&Vec3::new(coord(0), 0., coord(2)), &map.min_coord)
        });
        let columns = MechanismFloor::x_span(&corners);
        let mut cells = self.box_cells.borrow_mut();
        for x in columns.start.max(0)..columns.end.min(map.width as i32) {
            if let Some(span) = MechanismFloor::span(&corners, x) {
                for z in span.start.max(0)..span.end.min(map.height as i32) {
                    cells.entry((layer, x, z)).or_default().push(node.index);
                }
            }
        }
        self.set_box_active(node.index, node.active != 0
            && (!matches!(node.node_type, 23 | 28) || node.switch_state == 0));
    }

    pub(super) fn set_box_active(&self, id: u16, active: bool) {
        if active {
            self.hidden_boxes.borrow_mut().remove(&id);
        } else {
            self.hidden_boxes.borrow_mut().insert(id);
        }
    }

    #[cfg(test)]
    pub(in crate::openpal3::scene) fn box_at(&self, layer: usize, x: i32, z: i32) -> bool {
        self.blocked_by_box(layer, x, z, None)
    }

    pub(super) fn blocked_by_box(&self, layer: usize, x: i32, z: i32, ignore: Option<u16>) -> bool {
        self.box_cells
            .borrow()
            .get(&(layer, x, z))
            .is_some_and(|ids| {
                let hidden = self.hidden_boxes.borrow();
                ids.iter()
                    .any(|&id| Some(id) != ignore && !hidden.contains(&id))
            })
    }

    // 42acb1 subtracts the grid origin and divides before truncating. A
    // rounded f32 subtraction moves points just below a boundary into it.
    pub(super) fn object_cell(p: &Vec3, origin: &Vec3) -> (i32, i32) {
        let index = |value, base| ((f64::from(value) - f64::from(base)) / 12.) as i32;
        (index(p.x, origin.x), index(p.z, origin.z))
    }

    // 421a90 visits both endpoints and takes the diagonal on a tie.
    pub(super) fn chest_line_clear(&self, layer: usize, from: Vec3, to: Vec3, chest: u16) -> bool {
        let Some(map) = self.nav_file.maps.get(layer) else {
            return true;
        };
        let (mut x, mut z) = Self::object_cell(&from, &map.min_coord);
        let (tx, tz) = Self::object_cell(&to, &map.min_coord);
        // 4211ac excludes only this object during the line test.
        let clear = |x, z| {
            self.get_except(layer, x, z, Some(chest))
                .is_some_and(|p| p.distance_to_border > 0)
        };
        if !clear(x, z) || !clear(tx, tz) {
            return false;
        }
        let (dx, dz) = ((tx - x).abs(), (tz - z).abs());
        let (sx, sz) = ((tx - x).signum(), (tz - z).signum());
        let mut error = 2 * dx.min(dz) - dx.max(dz);
        for _ in 0..dx.max(dz) {
            if error >= 0 {
                if dx >= dz {
                    z += sz;
                } else {
                    x += sx;
                }
                error -= 2 * dx.max(dz);
            }
            if dx >= dz {
                x += sx;
            } else {
                z += sz;
            }
            error += 2 * dx.min(dz);
            if !clear(x, z) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_plate_half_cell_uses_native_intercept_rounding() {
        // M24/3 #9: 4300a0 on the long edge through (127,91) and
        // (117,98). Dividing only once would include (122,94).
        let corners = [(113, 92), (123, 85), (127, 91), (117, 98)];
        assert_eq!(MechanismFloor::span(&corners, 122), Some(86..94));
        assert_eq!(
            (113..=127)
                .filter_map(|x| MechanismFloor::span(&corners, x))
                .map(|r| r.len())
                .sum::<usize>(),
            92
        );
    }

    #[test]
    fn narrow_box_scans_its_right_edge_without_filling_empty_columns() {
        let narrow = [(10, 20), (13, 20), (13, 25), (10, 25)];
        assert_eq!(MechanismFloor::span(&narrow, 9), None);
        assert_eq!(MechanismFloor::span(&narrow, 13), Some(20..25));
        assert_eq!(MechanismFloor::span(&narrow, 14), None);
        let wide = [(10, 20), (14, 20), (14, 25), (10, 25)];
        assert_eq!(MechanismFloor::span(&wide, 14), None);
        let invalid = [(i32::MAX, 0), (i32::MIN, 0), (10, 20), (10, 25)];
        assert_eq!(MechanismFloor::span(&invalid, 10), None);
    }
}
