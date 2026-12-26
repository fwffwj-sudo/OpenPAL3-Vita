//! Layer boundaries join two walk grids with different origins.
use super::*;

impl ScnScene {
    pub(crate) fn layer_landing(&self, layer: usize, from: Vec3, direction: Vec3) -> Option<Vec3> {
        if !self.test_nav_layer_trigger(layer, &from) {
            return None;
        }
        let other = (layer + 1) % 2;
        let speed = direction.x.hypot(direction.z);
        if self.nav.native && (!speed.is_finite() || speed < 0.5 || !from.y.is_finite()) {
            return None;
        }

        // Preserve the original approach when it leads onto a usable floor.
        // In M03, M20 and M22 the first cell on the other grid can instead
        // belong to a path far below. Never retain the old layer's Y.
        let mut probe = from;
        let mut direct = None;
        for _ in 0..50 {
            if let Some(point) = self.nav.point_at(other, &probe)
                && point.distance_to_border != 0
            {
                if !self.nav.native {
                    return Some(probe);
                }
                probe.y = point.height;
                if self.layer_exit_open(other, from, probe) {
                    direct = Some(self.finish_strip_entry(other, from, probe, direction));
                }
                break;
            }
            probe = Vec3::add(&probe, &direction);
        }
        if !self.nav.native {
            return None;
        }
        let to = direct.or_else(|| {
            self.paired_strip(other, from, direction.x / speed, direction.z / speed)
        })?;
        let torso = Vec3::new(0., 24., 0.);
        let a = Vec3::add(&from, &torso);
        let b = Vec3::add(&to, &torso);
        if [layer, other].into_iter().any(|l| {
            self.walk_gates(l).iter().any(|gate| gate.blocks_walk(&a, &b))
        }) {
            return None;
        }
        Some(to)
    }

    // On offset grids a projection can stop on a one-cell lip before
    // the return strip (M22/4). The next step then immediately switches
    // back. Finish stepping onto the strip with the landing latch held,
    // but only if the normal walk can reach it without crossing an event.
    fn finish_strip_entry(&self, layer: usize, from: Vec3, at: Vec3, dir: Vec3) -> Vec3 {
        if self.test_nav_layer_trigger(layer, &at) || self.test_nav_trigger(layer, &at).is_some() {
            return at;
        }
        let step = 12. / dir.x.abs().max(dir.z.abs());
        let next = Vec3::new(at.x + dir.x * step, at.y, at.z + dir.z * step);
        if !self.test_nav_layer_trigger(layer, &next) {
            return at;
        }
        let to = self.walk_player(layer, at, next);
        if self.test_nav_layer_trigger(layer, &to)
            && self.test_nav_trigger(layer, &to).is_none()
            && self.layer_exit_open(layer, from, to)
        {
            to
        } else {
            at
        }
    }

    fn layer_exit_open(&self, layer: usize, from: Vec3, to: Vec3) -> bool {
        if !to.y.is_finite() || (f64::from(to.y + 1.) - f64::from(from.y + 1.)).abs() > 45. {
            return false;
        }
        let Some((x, z)) = self.nav.cell_at(layer, &to) else { return false };
        [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().any(|(i, j)| {
            self.nav.get(layer, x + i, z + j).is_some_and(|p| {
                p.distance_to_border != 0 && (p.height - to.y).abs() <= 45.
            })
        })
    }

    // M11/1 includes a diagonal seam up to seven cells wide. If a straight
    // step misses, only an authored strip in front may join the two grids.
    // Allow one cell of lateral error and a half-cell diagonal for corner entry.
    fn paired_strip(&self, other: usize, from: Vec3, dx: f32, dz: f32) -> Option<Vec3> {
        const REACH: f32 = 7. * 12. + 9.;
        let strips = self.nav.nav_file.maps.get(other)?.layer_triggers.as_ref()?;
        let (cx, cz) = self.nav.cell_at(other, &from)?;
        let mut best = None;
        let mut score = f32::INFINITY;
        for strip in strips {
            let (x1, z1) = strip.nav_coord_min;
            let (x2, z2) = strip.nav_coord_max;
            if (x1, z1, x2, z2) == (0, 0, 0, 0) {
                continue;
            }
            for z in z1.max(cz - 8)..=z2.min(cz + 8) {
                for x in x1.max(cx - 8)..=x2.min(cx + 8) {
                    let Some(to) = self.walk_cell_center(other, (x, z)) else { continue };
                    let v = Vec3::sub(&to, &from);
                    let forward = v.x * dx + v.z * dz;
                    let side = v.x * dz - v.z * dx;
                    let dist2 = v.x * v.x + v.z * v.z;
                    if forward <= 0. || side.abs() > forward || side.abs() > 12.
                        || dist2 > REACH * REACH
                    {
                        continue;
                    }
                    let cost = dist2 + 3. * side * side;
                    if cost < score && self.layer_exit_open(other, from, to) {
                        best = Some(to);
                        score = cost;
                    }
                }
            }
        }
        best
    }
}
