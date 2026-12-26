//! PAL3 72. Sprite projection and sheet layout adapted from upstream
//! Yaobow 99ff2c94, scripting/sce/emote.rs. The Cube executable has six
//! independent UI slots, polled by address, even when a slot is reused.
use std::collections::HashMap;

use common::store_ext::StoreExt2;
use crosscom::ComRc;
use imgui::Ui;
use radiance::{
    comdef::{IEntity, IEntityExt, IScene, ISceneExt, ISceneManager},
    math::{Mat44, Vec3},
    radiance::UiManager,
};
use radiance_scripting::{
    UiManagerImmediateExt, comdef::services::ISprite, services::sprite::SpriteUploader,
};

use crate::{
    GameType,
    openpal3::{
        asset_manager::AssetManager, directors::SceneManagerExtensions, scene::RoleController,
    },
};

use super::{SceCommand, SceState};

#[derive(Clone, Copy)]
struct MarkSpec {
    size: [i32; 2],
    frames: u8,
    cycles: u8,
}

impl MarkSpec {
    fn for_id(id: i32) -> Option<Self> {
        // 0x44E69B. Mark 12 has zero frames in PAL3 (M03/1001 +2741).
        let (width, height, frames) = match id {
            1 => (38, 54, 6),
            2 => (25, 57, 10),
            3 => (31, 43, 10),
            4 => (82, 51, 3),
            5 => (54, 32, 2),
            6 => (31, 41, 4),
            7 => (16, 111, 7),
            8 => (64, 46, 3),
            9 => (54, 32, 2),
            10 => (49, 40, 8),
            11 => (70, 42, 6),
            12 => (0, 0, 0),
            _ => return None,
        };
        Some(Self {
            size: [width, height],
            frames,
            cycles: if matches!(id, 2 | 3 | 7 | 10) { 1 } else { 3 },
        })
    }

    fn top_left(self, [x, y]: [f32; 2], width: f32, height: f32) -> [f32; 2] {
        let [w, h] = self.size;
        [
            (x * width).trunc() - (w / 2) as f32,
            (y * height).trunc() - h as f32,
        ]
    }

    fn uv(self, frame: u8, width: i32, height: i32) -> Option<[f32; 4]> {
        let [w, h] = self.size;
        if width < w * i32::from(self.frames) || height < h {
            return None;
        }
        let x = i32::from(frame) * w;
        // D3D samples the sheet's bottom strip; the image decoder returns top-down pixels.
        Some([
            x as f32 / width as f32,
            (height - h) as f32 / height as f32,
            (x + w) as f32 / width as f32,
            1.,
        ])
    }
}

#[derive(Default)]
struct MarkClock {
    frame: u8,
    cycles: u8,
    elapsed: f32,
}

impl MarkClock {
    fn advance(&mut self, spec: MarkSpec, dt: f32) -> bool {
        if self.cycles >= spec.cycles {
            return false;
        }
        // 0x43A402 increments the cycle counter on every empty-sheet tick.
        if spec.frames == 0 {
            self.cycles += 1;
            return true;
        }
        // 0x43A424 compares the x87 sum before rounding it for storage.
        // A 0.2f32 tick is slightly longer than 1/5 second.
        let next = f64::from(self.elapsed) + f64::from(dt);
        self.elapsed = next as f32;
        if next > 0.2 {
            self.elapsed = 0.;
            self.frame += 1;
            if self.frame == spec.frames {
                self.cycles += 1;
                self.frame = if self.cycles == spec.cycles {
                    spec.frames - 1
                } else {
                    0
                };
            }
        }
        true
    }
}

struct ActiveMark {
    id: i32,
    spec: MarkSpec,
    clock: MarkClock,
    scene: ComRc<IScene>,
    role: ComRc<IEntity>,
}

#[derive(Default)]
pub(super) struct EmotionMarks {
    slots: [Option<ActiveMark>; 6],
    pub(super) uploader: std::cell::OnceCell<SpriteUploader>,
    sprites: HashMap<i32, Option<ComRc<ISprite>>>,
}

impl EmotionMarks {
    fn start(&mut self, scene: ComRc<IScene>, role: ComRc<IEntity>, id: i32) -> Option<usize> {
        let spec = MarkSpec::for_id(id)?;
        // 0x44FF20 falls back to the first slot if all six are busy.
        let slot = self.slots.iter().position(Option::is_none).unwrap_or(0);
        self.slots[slot] = Some(ActiveMark {
            id,
            spec,
            clock: MarkClock::default(),
            scene,
            role,
        });
        Some(slot)
    }

    pub(super) fn advance(&mut self, scene: Option<ComRc<IScene>>, dt: f32) {
        for slot in &mut self.slots {
            if let Some(mark) = slot
                && (!scene
                    .as_ref()
                    .is_some_and(|s| std::ptr::eq(&*mark.scene, &**s))
                    || !mark.clock.advance(mark.spec, dt))
            {
                *slot = None;
            }
        }
    }

    pub(super) fn draw(&mut self, scene: &ComRc<IScene>, ui: &UiManager, assets: &AssetManager) {
        let Some(uploader) = self.uploader.get() else {
            return;
        };
        for mark in self.slots.iter().flatten() {
            if mark.spec.frames == 0
                || !std::ptr::eq(&*mark.scene, &**scene)
                || !mark.role.visible()
            {
                continue;
            }
            let Some(anchor) = mark.anchor() else {
                continue;
            };
            let camera = scene.camera();
            let view_projection = Mat44::multiplied(
                camera.projection_matrix(),
                &Mat44::inversed(camera.transform().matrix()),
            );
            let Some([x, y]) = project_mark(&view_projection, anchor) else {
                continue;
            };
            let sprite = self.sprites.entry(mark.id).or_insert_with(|| {
                let path = format!("/basedata/basedata/ui/emote/em_{:02}.tga", mark.id);
                let bytes = assets.vfs().read_to_end(path).ok()?;
                let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga)
                    .ok()?
                    .to_rgba8();
                let (w, h) = image.dimensions();
                uploader.upload(image.into_raw(), w, h)
            });
            let Some(sprite) = sprite else { continue };
            let Some([u0, v0, u1, v1]) =
                mark.spec
                    .uv(mark.clock.frame, sprite.width(), sprite.height())
            else {
                continue;
            };
            let [w, h] = mark.spec.size;
            ui.with_ui_host(|host| {
                let [x, y] = mark.spec.top_left(
                    [x, y],
                    host.display_size_x() as f32,
                    host.display_size_y() as f32,
                );
                host.image_rect(
                    sprite.com_id(),
                    x,
                    y,
                    x + w as f32,
                    y + h as f32,
                    u0,
                    v0,
                    u1,
                    v1,
                );
            });
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
impl SceState {
    pub(crate) fn emote_progress(&self) -> Vec<(usize, ComRc<IEntity>, i32, u8)> {
        self.emotes
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, mark)| {
                let mark = mark.as_ref()?;
                Some((slot, mark.role.clone(), mark.id, mark.clock.frame))
            })
            .collect()
    }
}

impl ActiveMark {
    fn anchor(&self) -> Option<Vec3> {
        let controller = RoleController::get_role_controller(self.role.clone())?;
        let (min, max) = controller.inner::<RoleController>().collision_bounds()?;
        let mut anchor = self.role.world_transform().position();
        anchor.y += max.y - min.y;
        if self.id == 7 {
            anchor.y -= 20.;
        }
        Some(anchor)
    }
}

fn project_mark(m: &Mat44, p: Vec3) -> Option<[f32; 2]> {
    let clip = |r: usize| m[r][0] * p.x + m[r][1] * p.y + m[r][2] * p.z + m[r][3];
    let w = clip(3);
    let x = clip(0) / w;
    let y = clip(1) / w;
    (w.is_finite() && w > 0. && x.is_finite() && y.is_finite())
        .then_some([(1. + x) * 0.5, (1. - y) * 0.5])
}

#[derive(Clone, Debug)]
pub(super) struct SceCommandRoleEmote {
    role: i32,
    id: i32,
    slot: Option<usize>,
}

impl SceCommandRoleEmote {
    pub(super) fn new(role: i32, id: i32) -> Self {
        Self {
            role,
            id,
            slot: None,
        }
    }
}

impl SceCommand for SceCommandRoleEmote {
    fn initialize(&mut self, scenes: ComRc<ISceneManager>, state: &mut SceState) {
        // 0x437210 passes the low word to 0x434BD0. A missing role returns
        // before slot allocation and cannot delay the following instruction.
        if state.asset_mgr().game() != GameType::PAL3 || state.fast_forward() {
            return;
        }
        let role = match self.role as u16 {
            u16::MAX => -1,
            id => i32::from(id),
        };
        if let Some(scene) = scenes.scene()
            && let Some(entity) = scenes.get_resolved_role(state, role)
        {
            self.slot = state.emotes.start(scene, entity, self.id);
            let sound = match self.id {
                1 => "we06",
                11 => "we05",
                _ => return,
            };
            super::commands::SceCommandPlaySound::new(sound.into(), 1).initialize(scenes, state);
        }
    }

    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, state: &mut SceState, _: f32) -> bool {
        // 0x44AB00 checks the slot's visible bit. 0x4AF760 does no work.
        self.slot.is_none_or(|i| state.emotes.slots[i].is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use radiance::scene::{CoreEntity, CoreScene};

    #[test]
    fn native_emote_removal_ticks() {
        // 0x44E980 checks completion before the child 0x43A3E0 advances.
        for (hz, frames) in [(5, 1), (30, 6), (60, 12)] {
            for (id, advances) in (1..=12).zip([18, 10, 10, 9, 6, 12, 7, 9, 6, 8, 18, 0]) {
                let spec = MarkSpec::for_id(id).unwrap();
                let mut clock = MarkClock::default();
                let removal = if id == 12 { 5 } else { 2 + advances * frames };
                for tick in 2..=removal {
                    assert_eq!(
                        clock.advance(spec, 1. / hz as f32),
                        tick != removal,
                        "mark {id}, {hz} Hz, tick {tick}"
                    );
                }
            }
        }
    }

    #[test]
    fn six_wait_slots_reuse_first_on_overflow_and_clear_on_scene_exit() {
        let scene = CoreScene::create();
        let role = CoreEntity::create("role".into(), true);
        let mut marks = EmotionMarks::default();
        for (id, index) in (1..=7).zip([0, 1, 2, 3, 4, 5, 0]) {
            assert_eq!(marks.start(scene.clone(), role.clone(), id), Some(index));
        }
        assert_eq!(marks.slots[0].as_ref().unwrap().id, 7);
        marks.advance(Some(CoreScene::create()), 0.);
        assert!(marks.slots.iter().all(Option::is_none));
    }

    #[test]
    fn projection_keeps_marks_above_the_anchor_and_rejects_points_behind_camera() {
        let mut matrix = Mat44::new_identity();
        matrix[3][2] = -1.;
        matrix[3][3] = 0.;
        assert_eq!(
            project_mark(&matrix, Vec3::new(0.5, 0.5, -1.)),
            Some([0.75, 0.25])
        );
        assert!(project_mark(&matrix, Vec3::new(0., 0., 1.)).is_none());
    }

    #[test]
    fn q01_mark_rects_with_captured_pc_camera_and_anchors() {
        // Cube PAL3 1.04, 1280x768 with fixfov. This checks projection
        // separately from scene placement and the current desktop lens.
        let aspect = 1280. / 768.;
        let scale = aspect * 0.75;
        let fov = 2. * ((24.05_f32.to_radians() * 0.5).tan() * scale).atan();
        let mut camera = radiance::scene::Camera::new();
        camera.set_aspect(aspect);
        camera.set_fov43(fov / scale);
        camera
            .transform_mut()
            .set_position(&Vec3::new(308.31, 229.44, 468.61))
            .look_at(&Vec3::new(-47.227875, 0.007278, -73.881874));
        let matrix = Mat44::multiplied(
            camera.projection_matrix(),
            &Mat44::inversed(camera.transform().matrix()),
        );
        let spec = MarkSpec::for_id(2).unwrap();
        for (anchor, expected) in [
            (Vec3::new(-15.162888, 77.596237, -27.490524), [633., 112.]),
            (Vec3::new(-15.162888, 77.161865, -27.490524), [633., 114.]),
            (Vec3::new(80.837112, 68.194626, 32.509476), [855., 274.]),
        ] {
            let point = project_mark(&matrix, anchor).unwrap();
            assert_eq!(spec.top_left(point, 1280., 768.), expected);
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH"]
    fn shipped_pal3_emote_sheets() {
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        for id in 1..=11 {
            let spec = MarkSpec::for_id(id).unwrap();
            let bytes = vfs
                .read_to_end(format!("/basedata/basedata/ui/emote/em_{id:02}.tga"))
                .unwrap();
            let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Tga)
                .unwrap()
                .to_rgba8();
            let (w, h) = image.dimensions();
            let uv = spec.uv(spec.frames - 1, w as i32, h as i32).unwrap();
            assert!(uv[2] <= 1.);
            let top = h - spec.size[1] as u32;
            let alpha = |y0, y1| {
                (y0..y1)
                    .flat_map(|y| (0..w).map(move |x| (x, y)))
                    .map(|p| u32::from(image[p][3]))
                    .sum::<u32>()
            };
            assert!(
                alpha(top, h) > alpha(0, top),
                "mark {id} is not bottom-packed"
            );
        }
    }
}
