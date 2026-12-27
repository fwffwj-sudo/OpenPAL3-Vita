//! Penglai's "+1" warp pads are visual counterparts of ordinary NAV gates.
//! The trigger owns activation and persistence. A hidden floor must never
//! save its transient rendering visibility as an inactive gate.
use super::{AssetManager, ComRc, IEntity, IEntityExt, IStaticMeshComponent, SceNavTrigger};
use crate::openpal3::marker_light::{effect_image, light_mesh};
use radiance::{
    components::mesh::{Geometry, StaticMeshComponent},
    math::{Transform, Vec3},
    scene::CoreEntity,
};
use std::f32::consts::TAU;

impl super::ScnScene {
    pub(crate) fn portal_entry_rotation(&self, layer: usize, at: &Vec3) -> Option<f32> {
        use std::f32::consts::FRAC_PI_4;
        let gates = self.nav_triggers.borrow();
        for (index, root) in &self.portals.borrow().pads {
            let gate = &gates[*index];
            if !gate.active || usize::from(gate.layer) != layer {
                continue;
            }
            // Both landings from the censer are within 40 cells of pad 7.
            // The two radii do not overlap. Leave the other chambers alone.
            let center = root.transform().borrow().position();
            if (at.x - center.x).hypot(at.z - center.z) <= 40. * 12. {
                return match gate.id {
                    6 => Some(3. * FRAC_PI_4),
                    7 => Some(-FRAC_PI_4),
                    _ => None,
                };
            }
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Portals {
    // The three lower pads share textures. This cache dies with the scene.
    model: Option<Vec<Geometry>>,
    pads: Vec<(usize, ComRc<IEntity>)>,
    phase: f32,
}

impl Portals {
    pub(super) fn is_empty(&self) -> bool {
        self.pads.is_empty()
    }

    pub(super) fn create(
        &mut self,
        assets: &AssetManager,
        gate_index: usize,
        object_id: u16,
        position: Vec3,
    ) -> Option<ComRc<IEntity>> {
        let model = self.model.get_or_insert_with(|| build_model(assets));
        if model.is_empty() {
            return None;
        }
        let root = CoreEntity::create(format!("PAL3_PORTAL_{object_id}"), false);
        // All four SCN pivots lie inside their own trigger. They include
        // the authored 2–3 unit lift above the local NAV floor.
        root.transform().borrow_mut().set_position(&position);
        let mesh =
            StaticMeshComponent::new(root.clone(), model.clone(), assets.component_factory());
        root.add_component(IStaticMeshComponent::uuid(), ComRc::from_object(mesh));
        self.pads.push((gate_index, root.clone()));
        Some(root)
    }

    pub(super) fn update(&mut self, gates: &[SceNavTrigger], layer: Option<usize>, dt: f32) {
        if dt.is_finite() {
            self.phase = (self.phase + dt.clamp(0., 0.15) * TAU / 8.).rem_euclid(TAU);
        }
        for (index, root) in &self.pads {
            let gate = &gates[*index];
            let visible = gate.active && layer == Some(usize::from(gate.layer));
            root.set_visible(visible);
            if visible {
                root.transform()
                    .borrow_mut()
                    .clear_rotation()
                    .rotate_axis_angle_local(&Vec3::UP, self.phase);
                // Scene components run after the ordinary entity transform pass.
                root.update_world_transform(&Transform::new());
            }
        }
    }
}

fn build_model(assets: &AssetManager) -> Vec<Geometry> {
    let Some(ring) = effect_image(assets, "trans") else {
        log::warn!("PAL3 portal effect trans.dds unavailable, keeping NAV gates active");
        return vec![];
    };
    // A full-size ring spans about four 12-unit cells. The effect texture
    // is yellow on black and has no opaque background in the additive pass.
    const R: f32 = 25.;
    let mut model = vec![light_mesh(
        "pal3-portal-ring",
        ring,
        &[[[-R, 0., -R], [R, 0., -R], [R, 0., R], [-R, 0., R]]],
    )];

    // Thin crossed planes keep light visible from all headings. No camera
    // facing billboard or save crystal is attached to a warp pad.
    for (name, key, radius, width, height, parts) in [
        ("flare5", "pal3-portal-gold", 6., 9., 33., 4),
        ("flareblue", "pal3-portal-blue", 13., 3., 26., 3),
    ] {
        let Some(mut light) = effect_image(assets, name) else {
            continue;
        };
        for p in light.pixels_mut() {
            if name == "flare5" {
                let i = p[0];
                p.0 = [i / 4, i / 5, i / 36, 255];
            } else {
                p.0 = [p[0] / 10, p[1] / 8, p[2] / 5, 255];
            }
        }
        let mut rays = Vec::with_capacity(parts * 2);
        for i in 0..parts {
            let (x, z) = (TAU * i as f32 / parts as f32).sin_cos();
            let h = height - (i % 3) as f32 * 2.;
            for (dx, dz) in [(width, 0.), (0., width)] {
                let at = |r: f32, y: f32, d: f32| [x * r + dx * d, y, z * r + dz * d];
                rays.push([
                    at(radius + 6., h, -1.),
                    at(radius + 6., h, 1.),
                    at(radius, 0., 1.),
                    at(radius, 0., -1.),
                ]);
            }
        }
        model.push(light_mesh(key, light, &rays));
    }
    model
}
