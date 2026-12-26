//! PAL3's gold selector is a small textured CVD with a vertical local Z axis.
use super::super::arena::BattleArena;
use super::*;
use crate::openpal3::{asset_manager::AssetManager, scene::RoleController};
use crate::scripting::sce::project_world_point;
use common::store_ext::StoreExt2;
use imgui::MouseButton;
use radiance::{
    comdef::{IEntityExt, ISceneExt},
    math::Mat44,
};

pub(super) struct Pointer(fileformats::pal3::cvd::CvdMesh);

impl Pointer {
    fn load(a: &AssetManager) -> Option<Self> {
        let raw = a
            .vfs()
            .read_to_end("/basedata/basedata/ui/combat/pointer/pointer.cvd")
            .ok()?;
        let file = fileformats::pal3::cvd::read_cvd(&mut raw.as_slice()).ok()?;
        let mesh = file.models.into_iter().find_map(|node| node.model)?.mesh;
        let frame = mesh.frames.first()?;
        let material = mesh.materials.first()?;
        if !material.texture_name.eq_ignore_ascii_case("01.tga")
            || material
                .triangles
                .iter()
                .any(|t| t.indices.iter().any(|&i| usize::from(i) >= frame.len()))
        {
            return None;
        }
        Some(Self(mesh))
    }

    fn paint(&self, ui: &Ui, id: imgui::TextureId, [x, y]: [f32; 2], [sx, sy]: [f32; 2]) {
        let (sin, cos) = (ui.time() as f32 * 2.1).sin_cos();
        let frame = &self.0.frames[0];
        let draw = ui.get_background_draw_list();
        for t in &self.0.materials[0].triangles {
            let vertices = t.indices.map(|i| &frame[usize::from(i)]);
            let [a, b, c] = vertices.map(|v| {
                let [u, v, z] = v.position;
                [
                    x + (u * cos - v * sin) * sx * 1.55,
                    y - ((z + 5.7) * 1.32 + (u * sin + v * cos) * 0.34) * sy,
                ]
            });
            if (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) <= 0. {
                continue;
            }
            let [p, q, r] = vertices.map(|v| [v.tex_coord.u, v.tex_coord.v]);
            let light = if vertices[0].position[2] < 0. {
                0.73
            } else {
                1.
            };
            draw.add_image_quad(id, a, b, c, c)
                .uv(p, q, r, r)
                .col([light, light, 1., 1.])
                .build();
        }
    }
}

pub(in crate::openpal3::combat) fn head(
    ui: &Ui,
    arena: &BattleArena,
    slot: usize,
) -> Option<([f32; 2], [f32; 2])> {
    let actor = arena.actor(slot)?;
    if !actor.visible() {
        return None;
    }
    let camera = arena.scene.camera();
    let matrix = Mat44::multiplied(
        camera.projection_matrix(),
        &Mat44::inversed(&camera.transform().matrix()),
    );
    let mut pos = actor.world_transform().position();
    let feet = project_world_point(&matrix, pos, ui.io().display_size)?;
    let height = RoleController::get_role_controller(actor)
        .and_then(|role| role.inner::<RoleController>().collision_bounds())
        .map_or(75., |(_, max)| max.y);
    pos.y += height + 4.;
    let top = project_world_point(&matrix, pos, ui.io().display_size)?;
    Some((top, feet))
}

pub(in crate::openpal3::combat) fn hovered(
    ui: &Ui,
    arena: &BattleArena,
    targets: impl Iterator<Item = usize>,
) -> Option<usize> {
    if ui.io().want_capture_mouse {
        return None;
    }
    let [mx, my] = ui.io().mouse_pos;
    targets
        .filter_map(|slot| {
            let ([x, y], [fx, fy]) = head(ui, arena, slot)?;
            let radius = ((fy - y).abs() * 0.40).clamp(23., 64.);
            let dy = my.clamp(y.min(fy) - 26., fy.max(y));
            let distance = (mx - (x + fx) * 0.5).hypot(my - dy);
            (distance <= radius).then_some((slot, distance + (my - (y + fy) * 0.5).abs() * 0.08))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|v| v.0)
}

impl BattleUi {
    pub(in crate::openpal3::combat) fn actor_marker(
        &self,
        ui: &Ui,
        commands: &BattleCommands,
        arena: &BattleArena,
        slot: usize,
    ) {
        let Some(actor) = commands.battle().actor(slot) else {
            return;
        };
        if actor.vitals.removed || !actor.vitals.enabled || actor.vitals.current.hp <= 0 {
            return;
        }
        let Some(([mut x, mut y], feet)) = head(ui, arena, slot) else {
            return;
        };
        let hp = actor.vitals.current.hp;
        let max = actor.vitals.maximum.hp;
        let Some(assets) = self.assets.as_deref() else {
            return;
        };
        let [w, h] = ui.io().display_size;
        if !(0. ..w).contains(&x) || !(0. ..h).contains(&y) {
            return;
        }
        let scale = (w / 1280.).min(h / 768.);
        // AI and the spell book mark the acting party member above the head,
        // offset toward the front of the stance. Keep selection reticles
        // and their hit tests unchanged outside this page.
        let marker_scale = match self.selection {
            Selection::Tactics(_) | Selection::PartyAction { skill: false }
                if self.source == Some(slot) =>
            {
                let height = (feet[1] - y).abs().min(200. * scale);
                x = (x - height * 0.14).max(20. * scale);
                if matches!(self.selection, Selection::Tactics(_)) {
                    y = (y - height * 0.10).max(56. * scale);
                    [scale * 1.75; 2]
                } else {
                    y = (y - height * 0.03).max(40. * scale);
                    [scale * 1.5, scale * 1.12]
                }
            }
            _ => [scale; 2],
        };
        let pointer = self.pointer.get_or_init(|| Pointer::load(assets));
        if let (Some(model), Some(tile)) = (pointer, native::tile(assets, "pointer/01")) {
            model.paint(ui, tile.id, [x, y], marker_scale);
        }
        let _font = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
            .map(|f| ui.push_font(f));
        let text = format!("{hp}/{max}");
        let [tw, th] = ui.calc_text_size(&text);
        let gap = 13. * marker_scale[0] + 2.;
        ui.get_background_draw_list().add_text(
            [
                if x + gap + tw <= w {
                    x + gap
                } else {
                    (x - gap - tw).max(0.)
                },
                (y - marker_scale[1] * 23. - th * 0.65).max(0.),
            ],
            [1.; 4],
            text,
        );
    }

    pub(in crate::openpal3::combat) fn target_markers(
        &mut self,
        ui: &Ui,
        commands: &BattleCommands,
        arena: &BattleArena,
        acting: Option<usize>,
        pad: &super::super::trial::TrialInput,
    ) {
        if !self.assets.as_ref().is_some_and(|a| a.ui_art().is_some()) {
            return;
        }
        let source = self.source.or(acting);
        if let Some(s) = source {
            self.actor_marker(ui, commands, arena, s);
        }
        let (Some(source), Selection::AttackTarget) = (self.source, self.selection) else {
            self.target_press = None;
            self.focused_target = None;
            return;
        };
        if self.pending.is_some() {
            self.target_press = None;
            return;
        }
        let targets = Self::attack_targets(commands, source);
        let over = hovered(ui, arena, targets.iter().copied());
        let pressed = ui.is_mouse_clicked(MouseButton::Left);
        if pad.target_step == 0 && (pressed || ui.io().mouse_delta != [0., 0.]) && over.is_some() {
            self.focused_target = over;
        }
        if pressed {
            self.target_press = over;
        }
        if ui.is_mouse_released(MouseButton::Left)
            && let Some(slot) = self.target_press.take()
            && over == Some(slot)
            && self.choose_target(commands, slot)
        {
            return;
        }
        if let Some(target) = self.focused_target.filter(|t| targets.contains(t)) {
            self.actor_marker(ui, commands, arena, target);
        }
    }
}
