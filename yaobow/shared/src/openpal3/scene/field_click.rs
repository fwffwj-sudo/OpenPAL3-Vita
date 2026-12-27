//! Field picking uses the same logical screen coordinates as ImGui. A pick
//! identifies the object, never just the procedure of the nearest neighbour.
use super::*;
use radiance::math::Mat44;
use std::{cmp::Reverse, collections::{BinaryHeap, HashMap}};

#[derive(Clone, Copy, Debug)]
pub(crate) enum ClickTarget {
    Ground(Vec3),
    Role(i32, i32),
    Object(u16),
    Item(u16, u32),
    Ladder(u16),
    Area(u16),
}

impl ScnScene {
    // The route planner can query reach, but still has to walk up and
    // press the button. Do not let the test interact through a wall.
    #[cfg(test)]
    pub(crate) fn journey_in_reach(
        &self, layer: usize, from: Vec3, target: ClickTarget, anchor: Vec3,
    ) -> bool {
        if let ClickTarget::Object(id) = target
            && self.mechanisms.borrow().iter().any(|m|
                m.id == id && matches!(m.kind, 23 | 24 | 26 | 41))
        {
            return (from.x - anchor.x).hypot(from.z - anchor.z) < 95.
                && self.pal3_f_target(layer, &from) == Some(id);
        }
        self.click_reachable(layer, from, target, anchor)
    }

    fn click_object(m: &Mechanism) -> bool {
        (matches!(m.kind, 11 | 12 | 24 | 26 | 41) || m.can_interact_with_gate()
            || m.can_use_switch() || m.can_board())
            && m.active && m.state.remaining != 0 && !m.pickup_claimed()
            && m.state.chest.as_ref().is_none_or(|c| matches!(c.phase, ChestPhase::Closed))
    }

    pub(crate) fn click_position(&self, layer: usize, target: ClickTarget) -> Option<Vec3> {
        let entity = match target {
            ClickTarget::Ground(p) => return Some(p),
            ClickTarget::Area(id) => {
                let areas = self.aabb_triggers.borrow();
                let t = areas.iter().find(|t| t.id == id && t.layer == layer
                    && t.active && t.sce_proc_id != 0)?;
                return Some(Vec3::lerp(&t.aabb_coord1, &t.aabb_coord2, 0.5));
            }
            ClickTarget::Ladder(id) => {
                let ladders = self.ladder_triggers.borrow();
                let t = ladders.iter().find(|t| t.active && t.id == id)?;
                let e = self.get_root_object(id.into()).filter(|e| e.visible())?;
                if t.sce_proc_id != 0 {
                    // The model may straddle layers. Check height again when
                    // the player has approached the chosen scripted ladder.
                    return Some(e.transform().borrow().position());
                }
                let [(a, first), (b, last)] = self.ladder_cells(t)?;
                let start = self.walk_cell_center(a, first)?;
                let end = self.walk_cell_center(b, last)?;
                return if layer == a { Some(start) } else if layer == b { Some(end) } else { None };
            }
            ClickTarget::Role(id, proc_id) => {
                let e = self.get_role_entity(id)?;
                let rc = RoleController::get_role_controller(e.clone())?;
                let role = rc.inner::<RoleController>();
                if role.nav_layer() != layer || !role.is_active() || role.proc_id() != proc_id {
                    return None;
                }
                e
            }
            ClickTarget::Object(id) => {
                self.mechanisms.borrow().iter().find(|m|
                    m.id == id && self.pointer_layer(m) == layer && Self::click_object(m))?;
                self.get_root_object(id.into())?
            }
            ClickTarget::Item(id, proc_id) => {
                self.item_triggers.borrow().iter().find(|t|
                    t.id == id && t.layer == layer && t.sce_proc_id == proc_id)?;
                self.get_root_object(id.into())?
            }
        };
        entity.visible().then(|| entity.transform().borrow().position())
    }

    pub(crate) fn pick_field(
        &self, layer: usize, leader: i32, tap: [f32; 2], size: [f32; 2],
    ) -> Option<ClickTarget> {
        let [w, h] = size;
        if !(0. ..w).contains(&tap[0]) || !(0. ..h).contains(&tap[1]) {
            return None;
        }
        let camera = self.scene.camera();
        let pose = camera.transform().matrix();
        let proj = camera.projection_matrix();
        let vp = Mat44::multiplied(proj, &Mat44::inversed(pose));
        let mut best = None;
        let mut score = (f32::INFINITY, f32::INFINITY);
        let mut hit = |p: Vec3, radius: f32, z: usize, target| {
            let Some([x, y]) = crate::scripting::sce::project_world_point(&vp, p, size) else {
                return;
            };
            let depth = vp[3][0] * p.x + vp[3][1] * p.y + vp[3][2] * p.z + vp[3][3];
            let distance = (tap[0] - x).hypot(tap[1] - y);
            if distance <= radius && (distance, depth) < score
                && (camera.near_clip()..=camera.far_clip()).contains(&depth)
            {
                score = (distance, depth);
                best = Some((z, target));
            }
        };
        for role in self.role_entities() {
            if !role.visible() { continue; }
            let Some(id) = role.name().strip_prefix("ROLE_").and_then(|s| s.parse::<i32>().ok())
                else { continue };
            if id == leader { continue; }
            let Some(rc) = RoleController::get_role_controller(role.clone()) else { continue };
            let ctrl = rc.inner::<RoleController>();
            if !ctrl.is_active() || ctrl.proc_id() <= 0 { continue; }
            let feet = role.transform().borrow().position();
            let height = ctrl.collision_bounds().map_or(70., |(min, max)| (max.y - min.y).clamp(40., 110.));
            for part in 0..=5 {
                let mut p = feet;
                p.y += height * part as f32 / 5.;
                hit(p, (h * 0.032).clamp(10., 24.), ctrl.nav_layer(), ClickTarget::Role(id, ctrl.proc_id()));
            }
        }
        let mut object = |id: u16, z, target| {
            let Some(e) = self.get_root_object(id.into()).filter(|e| e.visible()) else { return };
            let transform = e.transform();
            let transform = transform.borrow();
            let mut center = transform.position();
            if let Some((a, b)) = Self::object_bounds(&e) {
                let (a, b) = radiance::math::transform_aabb(
                    [a.x, a.y, a.z], [b.x, b.y, b.z], transform.matrix(),
                );
                center = Vec3::new((a[0]+b[0])*0.5, (a[1]+b[1])*0.5, (a[2]+b[2])*0.5);
                if matches!(target, ClickTarget::Ladder(_)) {
                    let steps = ((b[1] - a[1]) / 16.).ceil().clamp(1., 48.) as usize;
                    for part in 0..=steps {
                        let y = a[1] + (b[1] - a[1]) * part as f32 / steps as f32;
                        hit(Vec3::new(center.x, y, center.z), (h * 0.035).clamp(12., 24.), z, target);
                    }
                }
            }
            hit(center, (h * 0.045).clamp(16., 32.), z, target);
            hit(transform.position(), 10., z, target);
        };
        for m in self.mechanisms.borrow().iter().filter(|m| Self::click_object(m)) {
            object(m.id, self.pointer_layer(m), ClickTarget::Object(m.id));
        }
        for t in self.item_triggers.borrow().iter().filter(|t| t.sce_proc_id != 0) {
            object(t.id, t.layer, ClickTarget::Item(t.id, t.sce_proc_id));
        }
        for t in self.ladder_triggers.borrow().iter().filter(|t| t.active) {
            let target = ClickTarget::Ladder(t.id);
            if self.click_position(layer, target).is_some() {
                object(t.id, layer, target);
            }
        }
        // The model origin and even its local bounding box can be far
        // below the upper rungs (M15/a). Include the actual climbing span.
        for t in self.ladder_triggers.borrow().iter().filter(|t| t.active && t.sce_proc_id == 0) {
            let Some([(a, start), (b, end)]) = self.ladder_cells(t) else { continue };
            if layer != a && layer != b { continue; }
            let Some(entry) = self.walk_cell_center(a, start) else { continue };
            let Some(landing) = self.walk_cell_center(b, end) else { continue };
            if !self.get_root_object(t.id.into()).is_some_and(|e| e.visible()) { continue; }
            let (lo, hi) = Self::ladder_span(entry, landing);
            let steps = (Vec3::sub(&lo, &hi).norm() / 16.).ceil().clamp(1., 48.) as usize;
            let target = ClickTarget::Ladder(t.id);
            let radius = (h * 0.035).clamp(12., 24.);
            for part in 0..=steps {
                hit(Vec3::lerp(&lo, &hi, part as f32 / steps as f32), radius, layer, target);
            }
            for y in [lo.y, hi.y] {
                hit(Vec3::new(t.position.x, y, t.position.z), radius, layer, target);
            }
        }
        for t in self.aabb_triggers.borrow().iter().filter(|t| {
            t.active && t.layer == layer && t.sce_proc_id != 0
        }) {
            let center = Vec3::lerp(&t.aabb_coord1, &t.aabb_coord2, 0.5);
            let radius = (h * 0.04).clamp(12., 24.);
            let target = ClickTarget::Area(t.id);
            hit(center, radius, layer, target);
            for x in [t.aabb_coord1.x, t.aabb_coord2.x] {
                for z in [t.aabb_coord1.z, t.aabb_coord2.z] {
                    let corner = Vec3::new(x, center.y, z);
                    hit(Vec3::lerp(&center, &corner, 0.6), radius, layer, target);
                }
            }
        }
        if let Some((z, target)) = best {
            return (z == layer).then_some(target);
        }

        // Mat44::inversed only inverts rigid transforms. Construct the view
        // ray from the projection scale, then rotate it into world space.
        let u = (2. * tap[0] / w - 1.) / proj[0][0];
        let v = (1. - 2. * tap[1] / h) / proj[1][1];
        let axis = |i: usize| pose[i][0] * u + pose[i][1] * v - pose[i][2];
        let ray = Vec3::new(axis(0), axis(1), axis(2));
        let eye = camera.transform().position();
        if !ray.norm().is_finite() || ray.y >= -0.001 { return None; }
        let at = |depth| Vec3::add(&eye, &Vec3::scalar_mul(depth, &ray));
        let mut depth = camera.near_clip();
        let step = (4. / ray.norm()).max(0.5);
        // Resolve the frontmost walkable NAV surface, including other layers
        // so a click on a bridge never targets the path underneath it.
        while depth < camera.far_clip().min(4096.) {
            let sample = at(depth);
            let mut nearest = None;
            for z in 0..self.nav.layer_count() {
                let Some(point) = self.nav.point_at(z, &sample) else { continue };
                let t = (point.height - eye.y) / ray.y;
                if point.distance_to_border > 0 && t.is_finite() && (t - depth).abs() <= step
                    && self.nav.cell_at(z, &at(t)) == self.nav.cell_at(z, &sample)
                    && nearest.is_none_or(|(prev, _)| t < prev)
                {
                    nearest = Some((t, z));
                }
            }
            if let Some((t, z)) = nearest {
                return (z == layer).then(|| ClickTarget::Ground(at(t)));
            }
            depth += step;
        }
        None
    }

    pub(super) fn click_reachable(
        &self, layer: usize, from: Vec3, target: ClickTarget, anchor: Vec3,
    ) -> bool {
        if let ClickTarget::Area(id) = target {
            return self.aabb_triggers.borrow().iter()
                .any(|t| t.id == id && self.area_in_reach(t, layer, &from));
        }
        if let ClickTarget::Ladder(id) = target {
            return self.ladder_at(layer, &from, Some(id)).is_some();
        }
        let offset = Vec3::sub(&from, &anchor);
        if let ClickTarget::Role(_, proc_id) = target
            && self.across_inn_desk(proc_id, offset)
        {
            return true;
        }
        let horizontal = offset.x.hypot(offset.z);
        // A switch's model origin can be below its floor (M17/2). The
        // action uses horizontal range on the same NAV layer, like Circle.
        // Platforms must be at a boardable height before the route stops.
        let kind = if let ClickTarget::Object(id) = target {
            let objects = self.mechanisms.borrow();
            let Some(m) = objects.iter().find(|m| m.id == id) else { return false };
            if m.kind == 12 {
                // Some of Longkui's targets extend past the usual stop
                // radius (M24/5 #35). Test the same model envelope as F.
                return horizontal <= 435. && self.get_root_object(id.into()).is_some_and(|e| {
                    Self::in_interaction_range(&e, horizontal * horizontal)
                        && self.barrier_reachable(m, from)
                });
            }
            // The M16 flower spans an otherwise unwalkable centre. Stay
            // within the native switch envelope and immediate-use range.
            if m.flower_switch {
                return self.get_root_object(id.into()).is_some_and(|obj| {
                    Self::in_interaction_range(&obj, horizontal * horizontal)
                        && horizontal < Self::interaction_radius(&obj) + 24.
                });
            }
            // Reboarding spans the gap the platform just crossed. It is
            // the ride job that moves the player across, never ground A*.
            if m.kind == 5 {
                let reach = if m.mode() == 1 { DOCK_REACH } else { 100. };
                return m.can_board() && (-40. ..=72.).contains(&offset.y)
                    && horizontal <= reach;
            }
            Some(m.kind)
        } else { None };
        // Job 19 checks horizontal distance, including items on shelves
        // or just beyond the walk grid. Never bridge an actual break in
        // the path, pass through a closed gate or operate a distant chest.
        let pickup = matches!(kind, Some(24 | 41));
        if pickup {
            if horizontal > PICKUP_REACH { return false; }
            let torso = Vec3::new(0., 24., 0.);
            let start = Vec3::add(&from, &torso);
            let end = Vec3::new(anchor.x, start.y, anchor.z);
            if self.walk_gates(layer).iter().any(|g| g.blocks_walk(&start, &end)) {
                return false;
            }
        } else if horizontal >= 100. {
            return false;
        }
        match kind {
            Some(23 | 24 | 41) => {}
            _ if offset.norm2() >= 10000. || offset.y.abs() > 72. => return false,
            _ => {}
        }
        // An object can occupy the last cells (e.g. a box or table). Do not
        // reach across a blocked strip into a second walkable region.
        let mut blocked = false;
        let ignore = if let ClickTarget::Object(id) = target { Some(id) } else { None };
        let steps = (horizontal / 4.).ceil().max(1.) as usize;
        for n in 1..=steps {
            let p = Vec3::lerp(&from, &anchor, n as f32 / steps as f32);
            let Some((x, z)) = self.nav.cell_at(layer, &p) else { return false };
            if self.nav.get_except(layer, x, z, ignore).is_none_or(|c| c.distance_to_border == 0) {
                if pickup && self.nav.in_jump_area(layer, (x, z), 1) { return false; }
                blocked = true;
            } else if blocked {
                return false;
            }
        }
        pickup || !blocked || horizontal <= 64.
    }

    pub(crate) fn activate_click(&self, layer: usize, from: Vec3, target: ClickTarget) -> Option<u32> {
        let anchor = self.click_position(layer, target)?;
        if !self.click_reachable(layer, from, target, anchor) { return None; }
        match target {
            ClickTarget::Role(_, proc_id) => Some(proc_id as u32),
            ClickTarget::Item(_, proc_id) => Some(proc_id),
            ClickTarget::Area(id) => self.activate_area(layer, &from, Some(id)),
            ClickTarget::Object(id) => self.interact_with_mechanism(layer, &from, Some(id)).flatten(),
            ClickTarget::Ground(_) | ClickTarget::Ladder(_) => None,
        }
    }

    pub(crate) fn click_jump(&self, layer: usize, from: Vec3, dest: Vec3) -> Option<Vec3> {
        let delta = Vec3::sub(&dest, &from);
        // Search one jump and up to another jump's length of run-out.
        // A click on this bank must never trigger the pad's angled fallback.
        let distance = delta.x.hypot(delta.z);
        if !(24. ..=336.).contains(&distance) {
            return None;
        }
        let landing = self.field_jump_landing(layer, from, delta)?;
        if self.nav.walkable_segment_height(layer, &from, &dest).is_some()
            || self.nav.walkable_segment_height(layer, &landing, &dest).is_none()
        {
            return None;
        }
        let offset = Vec3::sub(&landing, &from);
        let miss = (offset.x * delta.z - offset.z * delta.x).abs() / distance;
        // Allow a near-edge tap to settle a little farther onto the bank.
        // For a deeper tap, only continue along the actual crossing.
        let close = Vec3::sub(&landing, &dest).norm() <= 24.;
        let beyond = distance > offset.x.hypot(offset.z) && miss <= 12.;
        (close || beyond).then_some(landing)
    }

    // Bounded A* on the current live PAL3 grid. Only waypoints are planned
    // here. Every actual step still goes through walk_player and field events.
    pub(crate) fn click_route(
        &self, layer: usize, from: Vec3, target: ClickTarget, dest: Vec3,
    ) -> Option<VecDeque<Vec3>> {
        // A chest opens from its authored front. Keep searching around it
        // when the nearest stand position has no clear approach to that side.
        let chest = if let ClickTarget::Object(id) = target
            && let Some(m) = self.mechanisms.borrow().iter().find(|m| m.id == id && m.kind == 26)
        {
            let entity = self.get_root_object(id.into())?;
            Some((id, Self::chest_front(m, &entity, dest).0))
        } else {
            None
        };
        let start = self.nav.cell_at(layer, &from)?;
        let goal = self.nav.cell_at(layer, &dest)?;
        let origin = self.nav_min_coord(layer);
        let (dx, dz) = self.nav.cell_size(layer)?;
        let point = |(x, z)| {
            let cell = self.nav.get(layer, x, z)?;
            (cell.distance_to_border > 0 && cell.height.is_finite()).then_some(Vec3::new(
                origin.x + (x as f32 + 0.5) * dx, cell.height, origin.z + (z as f32 + 0.5) * dz,
            ))
        };
        let mut parents = HashMap::from([(start, (start, 0))]);
        let mut queue = BinaryHeap::from([Reverse((0, 0, start))]);
        while let Some(Reverse((_, cost, cell))) = queue.pop() {
            if parents[&cell].1 != cost { continue; }
            let pos = if cell == start { from } else { point(cell)? };
            let ground = matches!(target, ClickTarget::Ground(_));
            let arrived = if ground {
                cell == goal || self.click_jump(layer, pos, dest).is_some()
            } else {
                self.click_reachable(layer, pos, target, dest)
                    && chest.is_none_or(|(id, front)| self.nav.chest_line_clear(layer, pos, front, id))
            };
            if arrived {
                let mut route = VecDeque::new();
                if ground && cell == goal { route.push_front(dest); }
                // Retain turns and the first cell centre. Stopping at every
                // 12-unit boundary makes even a straight run stutter at 30 Hz.
                let mut cursor = cell;
                let mut previous = None;
                while cursor != start {
                    let parent = parents[&cursor].0;
                    let direction = (cursor.0 - parent.0, cursor.1 - parent.1);
                    if previous != Some(direction) || parent == start {
                        route.push_front(point(cursor)?);
                    }
                    previous = Some(direction);
                    cursor = parent;
                }
                return Some(route);
            }
            if parents.len() >= 4096 { break; }
            let (x, z) = cell;
            for (i, j) in [(1,0),(-1,0),(0,1),(0,-1),(1,1),(-1,1),(1,-1),(-1,-1)] {
                let next = (x+i, z+j);
                let diagonal = i != 0 && j != 0;
                let g = cost + if diagonal { 14 } else { 10 };
                if parents.get(&next).is_some_and(|&(_, old)| old <= g) { continue; }
                let Some(p) = point(next) else { continue };
                if (p.y - pos.y).abs() > 45. || (diagonal &&
                    (point((x+i,z)).is_none() || point((x,z+j)).is_none()))
                {
                    continue;
                }
                let (a, b) = ((goal.0-next.0).abs(), (goal.1-next.1).abs());
                let estimate = 10 * a.max(b) + 4 * a.min(b);
                parents.insert(next, (cell, g));
                queue.push(Reverse((g + estimate, g, next)));
            }
        }
        None
    }
}
