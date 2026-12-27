use std::{
    cell::{Cell, Ref, RefCell, RefMut},
    rc::{Rc, Weak},
};

use crosscom::ComRc;

use crate::{
    comdef::{IAnimatedMeshComponentImpl, IComponentImpl, IEntity, IEntityExt},
    math::{Mat44, Vec2, Vec3},
    rendering::{ComponentFactory, RenderingComponent, VertexBuffer, VertexComponents},
};

use super::{
    Geometry, TexCoord,
    event::{AnimationEvent, AnimationEventManager},
    morph_target::MorphTarget,
};

type VertexSampler = dyn Fn(f32, bool, usize, &mut VertexBuffer);
pub type AttachmentSampler = dyn Fn(&str, f32) -> Option<Mat44>;

/// Immutable source frames only. Playback state, event cursors, alpha and
/// render buffers remain per entity. The caller can keep a weak cache.
#[derive(Default)]
pub struct MorphClip {
    pub targets: Vec<MorphTarget>,
    /// Only baked actors opt in. Procedural samplers can escape keyframe bounds.
    pub deferred_bounds: Option<([f32; 3], [f32; 3])>,
    pub hold_time: f32,
    pub events: Vec<AnimationEvent>,
    pub model_bounds: Option<(Vec3, Vec3)>,
    pub attachments: Option<Rc<AttachmentSampler>>,
}

impl std::ops::Deref for MorphClip {
    type Target = [MorphTarget];

    fn deref(&self) -> &Self::Target {
        &self.targets
    }
}

#[cfg(any(vitagl, test))]
pub(crate) struct PendingMorph {
    pub clip: Rc<MorphClip>,
    pub time: f32,
    pub index: usize,
}

#[cfg(any(vitagl, test))]
impl PendingMorph {
    pub fn apply(&self, buffer: RefMut<VertexBuffer>) {
        AnimatedMeshComponent::write_pose(&self.clip, self.time, self.index, buffer);
    }
}

#[cfg(any(vitagl, test))]
#[path = "frame_poses.rs"]
pub(crate) mod frame_poses;

pub struct AnimatedMeshComponent {
    entity: ComRc<IEntity>,
    component_factory: Rc<dyn ComponentFactory>,
    props: RefCell<AnimatedMeshComponentProps>,
    animation_events: RefCell<AnimationEventManager>,
    frame_delta: Cell<fn(f32) -> f32>,
    playback_id: std::cell::Cell<u64>,
    alpha_override: Cell<Option<f32>>,
    rendering: RefCell<Weak<RenderingComponent>>,
    rendered_time: Cell<f32>,
}

#[derive(PartialEq, Copy, Clone)]
pub enum MorphAnimationState {
    NotStarted,
    Playing,
    Holding,
    Finished,
}

struct AnimatedMeshComponentProps {
    morph_targets: Rc<MorphClip>,
    model_bounds: Option<(Vec3, Vec3)>,
    morph_animation_state: MorphAnimationState,
    last_time: f32,
    hold_time: f32,
    hold: bool,
    hold_enabled: bool,
    loop_playback: bool,
    vertex_sampler: Option<Rc<VertexSampler>>,
    attachment_sampler: Option<Rc<AttachmentSampler>>,
}

ComObject_AnimatedMeshComponent!(super::AnimatedMeshComponent);

impl AnimatedMeshComponent {
    pub fn new(entity: ComRc<IEntity>, component_factory: Rc<dyn ComponentFactory>) -> Self {
        Self {
            entity,
            component_factory,
            animation_events: RefCell::new(AnimationEventManager::new()),
            frame_delta: Cell::new(std::convert::identity),
            playback_id: std::cell::Cell::new(0),
            alpha_override: Cell::new(None),
            rendering: RefCell::new(Weak::new()),
            rendered_time: Cell::new(0.),
            props: RefCell::new(AnimatedMeshComponentProps {
                morph_targets: Rc::default(),
                model_bounds: None,
                morph_animation_state: MorphAnimationState::NotStarted,
                last_time: 0.,
                hold_time: 0.,
                hold: false,
                hold_enabled: true,
                loop_playback: false,
                vertex_sampler: None,
                attachment_sampler: None,
            }),
        }
    }

    fn props_mut(&self) -> RefMut<'_, AnimatedMeshComponentProps> {
        self.props.borrow_mut()
    }

    fn props(&self) -> Ref<'_, AnimatedMeshComponentProps> {
        self.props.borrow()
    }

    pub fn morph_animation_length(&self) -> Option<f32> {
        self.props()
            .morph_targets
            .last()
            .and_then(|m| Some(m.timestamp))
    }

    pub fn model_bounds(&self) -> Option<(Vec3, Vec3)> {
        self.props().model_bounds
    }

    pub fn set_attachment_sampler(&self, sampler: Rc<AttachmentSampler>) {
        self.props_mut().attachment_sampler = Some(sampler);
    }

    pub fn attachment_transform(&self, name: &str) -> Option<Mat44> {
        let sampler = self.props().attachment_sampler.clone()?;
        sampler(name, self.rendered_time.get())
    }

    pub fn supports_alpha_override(&self) -> bool {
        self.props().morph_targets.first().is_some_and(|target| {
            target.geometries.iter().all(|geometry| {
                self.component_factory
                    .supports_alpha_override(&geometry.material)
            })
        })
    }

    pub fn set_alpha_override(&self, alpha: Option<f32>) -> bool {
        if alpha.is_some_and(|value| !value.is_finite() || !self.supports_alpha_override()) {
            return false;
        }
        if let Some(rendering) = self.rendering.borrow().upgrade() {
            for (index, object) in rendering.render_objects().iter().enumerate() {
                if !object.as_dyn().set_alpha_override(alpha) {
                    for previous in &rendering.render_objects()[..index] {
                        previous
                            .as_dyn()
                            .set_alpha_override(self.alpha_override.get());
                    }
                    return false;
                }
            }
        }
        self.alpha_override.set(alpha);
        true
    }

    pub fn set_animation_events(&self, events: Vec<AnimationEvent>) {
        let mut manager = self.animation_events.borrow_mut();
        manager.set_events(events);
        manager.restart();
    }

    /// Borrow the key table without touching renderer event latches or observers.
    pub fn animation_events(&self) -> std::cell::Ref<'_, [AnimationEvent]> {
        std::cell::Ref::map(self.animation_events.borrow(), |manager| manager.events())
    }

    pub fn set_capture_animation_events(&self, enabled: bool) {
        self.animation_events
            .borrow_mut()
            .set_capture_events(enabled);
    }

    pub fn take_animation_events(&self) -> Vec<AnimationEvent> {
        self.animation_events.borrow_mut().take_events()
    }

    pub fn playback_id(&self) -> u64 {
        self.playback_id.get()
    }

    pub fn set_model_bounds(&self, bounds: (Vec3, Vec3)) {
        self.props_mut().model_bounds = Some(bounds);
    }

    /// Share the animation clock with procedural deformation, without baking
    /// intermediate poses into morph targets.
    pub fn set_vertex_sampler(&self, sampler: Rc<VertexSampler>) {
        self.props_mut().vertex_sampler = Some(sampler);
    }

    pub fn add_morph_last_time(&self, time: f32) {
        self.props_mut().last_time += time;
    }

    /// Convert a scene update interval into playback time for this mesh.
    pub fn set_frame_delta(&self, frame_delta: fn(f32) -> f32) {
        self.frame_delta.set(frame_delta);
    }

    pub fn reset_morph_last_time(&self) {
        self.props_mut().last_time = 0.;
    }

    pub fn set_morph_hold(&self) {
        self.props_mut().hold = true;
    }

    pub fn reset_morph_hold(&self) {
        self.props_mut().hold = false;
    }

    /// Arm or disarm the mid-animation "hold" pause. The MV3 "hold" action
    /// marker is an SCE-controlled pause point: the animation freezes there
    /// until `SceCommandRoleEndAction` resumes it (see
    /// `openpal3::scene::role_controller`). Only the SCE `RoleShowAction`
    /// "hold" mode (`-2`) should honour it — looping/repeating actions (idle,
    /// walk, run) must play straight through, otherwise they visibly stutter
    /// at the marker every cycle. Defaults to enabled for backwards
    /// compatibility with callers that don't set a play mode.
    pub fn set_hold_enabled(&self, enabled: bool) {
        self.props_mut().hold_enabled = enabled;
    }

    /// Mark playback as looping. A looping animation *wraps* at its end rather
    /// than *ending* on its final pose, so the exact last keyframe must NOT be
    /// presented as a held frame: many MV3 loop clips (e.g. several characters'
    /// run cycles) have a final keyframe that is a distinct pose from frame 0
    /// (a non-closed loop seam). Presenting it for one frame before wrapping to
    /// frame 0 makes the actor visibly flash a wrong pose every cycle. When
    /// looping, `on_updating` wraps without that final-frame render. Non-loop
    /// playback (one-shot / `RoleShowAction` hold `-2`) keeps presenting the
    /// final frame so an action settles on its true end pose. Defaults to off.
    pub fn set_loop_playback(&self, looping: bool) {
        self.props_mut().loop_playback = looping;
    }

    pub fn is_to_hold(&self) -> bool {
        self.props().hold_enabled
            && !self.props().hold
            && self.props().hold_time > 0.
            && self.props().last_time > self.props().hold_time
    }

    pub fn is_to_end(&self) -> bool {
        self.props().last_time > self.morph_animation_length().unwrap()
    }

    pub fn set_morph_targets(&self, morph_targets: Vec<MorphTarget>, hold_time: f32) {
        self.install_frames(Rc::new(MorphClip {
            targets: morph_targets,
            hold_time,
            ..Default::default()
        }));
        self.load_initial_geometries();
    }

    pub fn set_shared_clip(&self, clip: Rc<MorphClip>) {
        self.prepare_shared_clip(clip);
        self.load_initial_geometries();
    }

    /// For a newly created, detached animation only. Its entity keeps its
    /// current mesh until on_loading binds this clip for actual playback.
    pub fn prepare_shared_clip(&self, clip: Rc<MorphClip>) {
        self.props_mut().model_bounds = clip.model_bounds;
        self.props_mut().attachment_sampler = clip.attachments.clone();
        self.set_animation_events(clip.events.clone());
        self.install_frames(clip);
    }

    fn install_frames(&self, clip: Rc<MorphClip>) {
        let hold_time = clip.hold_time;
        self.props_mut().morph_targets = clip;
        self.props_mut().morph_animation_state = MorphAnimationState::Playing;
        self.props_mut().hold_time = hold_time;
        self.reset_morph_last_time();
        self.animation_events.borrow_mut().restart();
        self.playback_id.set(self.playback_id.get().wrapping_add(1));
    }

    fn load_initial_geometries(&self) {
        if self.props().morph_targets.is_empty() {
            return;
        }

        self.load_geometries(&self.props().morph_targets[0].geometries);
    }

    /// Resolve the keyframe pair and blend factor for `anim_timestamp`.
    ///
    /// `anim_timestamp` is clamped to `[0, animation_length]` so the final
    /// keyframe can be addressed at full weight. When the timestamp lands on
    /// or past the last keyframe, this returns `(last, last, 0.0)`, i.e. the
    /// last frame rendered exactly (no underflow, no wrap-around
    /// extrapolation). Returns `None` only when there are no morph targets.
    fn resolve_frame(
        morph_targets: &[MorphTarget],
        anim_timestamp: f32,
    ) -> Option<(usize, usize, f32)> {
        resolve_frame_at(morph_targets.iter().map(|t| t.timestamp), anim_timestamp)
    }

    pub fn update_morph_target(
        &self,
        anim_timestamp: f32,
        g_index: usize,
        vertex_buffer: RefMut<VertexBuffer>,
    ) {
        Self::write_pose(&self.props().morph_targets, anim_timestamp, g_index, vertex_buffer);
    }

    fn write_pose(
        frames: &[MorphTarget],
        anim_timestamp: f32,
        g_index: usize,
        mut vertex_buffer: RefMut<VertexBuffer>,
    ) {
        let Some((i, next, percentile)) = Self::resolve_frame(frames, anim_timestamp) else {
            return;
        };
        let target = &frames[i].geometries;
        let next_target = &frames[next].geometries;

        // for (t, nt) in target.iter().zip(next_target) {
        let t = target.get(g_index);
        let nt = next_target.get(g_index);
        if t.is_none() || nt.is_none() {
            return;
        }

        let t = t.unwrap();
        let nt = nt.unwrap();

        #[cfg(any(vitagl, test))]
        if vertex_buffer.interpolate_xyz_uv(&t.vertices, &nt.vertices, percentile) {
            return;
        }
        for i in 0..vertex_buffer.count() {
            let position = t.vertices.position(i).unwrap();
            let next_position = nt.vertices.position(i).unwrap();
            let tex_coord = t.vertices.tex_coord(i);
            let normal = t.vertices.normal(i).cloned();
            let next_normal = nt.vertices.normal(i).cloned();

            vertex_buffer.set_component(i, VertexComponents::POSITION, |p: &mut Vec3| {
                p.x = position.x * (1. - percentile) + next_position.x * percentile;
                p.y = position.y * (1. - percentile) + next_position.y * percentile;
                p.z = position.z * (1. - percentile) + next_position.z * percentile;
            });

            // Morph the per-vertex normal alongside the position so dynamically
            // lit actors (`actor_lit`) re-shade as the mesh deforms. Without
            // this the normals stay frozen at the loaded pose and the lit side
            // of the actor never follows the animation. The interpolated normal
            // need not be unit-length here — `actor_lit.vert` normalizes it.
            if let (Some(n), Some(nn)) = (normal, next_normal) {
                vertex_buffer.set_component(i, VertexComponents::NORMAL, |out: &mut Vec3| {
                    out.x = n.x * (1. - percentile) + nn.x * percentile;
                    out.y = n.y * (1. - percentile) + nn.y * percentile;
                    out.z = n.z * (1. - percentile) + nn.z * percentile;
                });
            }

            if let Some(tex_coord) = tex_coord {
                vertex_buffer.set_component(i, VertexComponents::TEXCOORD, |t: &mut Vec2| {
                    t.x = tex_coord.x;
                    t.y = tex_coord.y;
                });
            }
        }
        // }
    }

    pub fn blend_morph_target(&self, anim_timestamp: f32) -> Vec<Geometry> {
        let props = self.props();
        let (frame_index, next_frame_index, percentile) =
            match Self::resolve_frame(&props.morph_targets, anim_timestamp) {
                Some(v) => v,
                None => return vec![],
            };

        let target = &props.morph_targets.get(frame_index).unwrap().geometries;
        let next_target = &props
            .morph_targets
            .get(next_frame_index)
            .unwrap()
            .geometries;

        let mut blended = vec![];
        for (t, nt) in target.iter().zip(next_target) {
            let mut vertices = vec![];
            let mut normals = vec![];
            let mut texcoord_vec = vec![];
            let mut texcoord2_vec = vec![];

            for i in 0..t.vertices.count() {
                let position = t.vertices.position(i).unwrap();
                let next_position = nt.vertices.position(i).unwrap();
                vertices.push(Self::blend_vec3(position, next_position, percentile));

                let normal = t.vertices.normal(i);
                if let Some(normal) = normal {
                    let next_normal = nt.vertices.normal(i).unwrap();
                    normals.push(Self::blend_vec3(normal, next_normal, percentile));
                }

                let tex_coord = t.vertices.tex_coord(i);
                if let Some(tex_coord) = tex_coord {
                    texcoord_vec.push(TexCoord::new(tex_coord.x, tex_coord.y));
                }

                let tex_coord2 = t.vertices.tex_coord2(i);
                if let Some(tex_coord) = tex_coord2 {
                    texcoord2_vec.push(TexCoord::new(tex_coord.x, tex_coord.y));
                }
            }

            let mut texcoords = vec![];
            if texcoord_vec.len() > 0 {
                texcoords.push(texcoord_vec);
            }

            if texcoord2_vec.len() > 0 {
                texcoords.push(texcoord2_vec);
            }

            let normals = if normals.len() > 0 {
                Some(normals.as_ref())
            } else {
                None
            };

            let geometry = Geometry::new(
                &vertices,
                normals,
                &texcoords,
                t.indices.clone(),
                t.material.clone(),
            );
            blended.push(geometry);
        }

        blended
    }

    fn blend_vec3(v1: &Vec3, v2: &Vec3, v2_p: f32) -> Vec3 {
        Vec3::new(
            v1.x * (1. - v2_p) + v2.x * v2_p,
            v1.y * (1. - v2_p) + v2.y * v2_p,
            v1.z * (1. - v2_p) + v2.z * v2_p,
        )
    }

    fn _blend_vec2(v1: &Vec2, v2: &Vec2, v2_p: f32) -> Vec2 {
        Vec2::new(
            v1.x * (1. - v2_p) + v2.x * v2_p,
            v1.y * (1. - v2_p) + v2.y * v2_p,
        )
    }

    fn load_geometries(&self, geometries: &[Geometry]) {
        self.rendered_time.set(0.);
        let mut objects = vec![];
        for geometry in geometries {
            let ro = self.component_factory.create_render_object(
                geometry.vertices.clone(),
                geometry.indices.clone(),
                &geometry.material,
                true,
            );
            if !ro.as_dyn().set_alpha_override(self.alpha_override.get()) {
                log::warn!("Animated mesh backend rejected model alpha");
            }

            objects.push(ro);
        }

        let component = Rc::new(self.component_factory.create_rendering_component(objects));
        self.rendering.replace(Rc::downgrade(&component));
        self.entity.set_rendering_component(Some(component));
    }

    fn render(&self, timestamp: f32) {
        self.rendered_time.set(timestamp);
        self.animation_events.borrow_mut().tick_to(timestamp);
        let Some(rc) = self.entity.get_rendering_component() else {
            return;
        };
        // A controller can switch clips during the entity update. The new
        // component loads immediately, but the previous mesh still gets its
        // last callback before the queued replacement is committed.
        if self.rendering.borrow().as_ptr() != Rc::as_ptr(&rc) {
            return;
        }
        let objects = rc.render_objects();
        let sampler = self.props().vertex_sampler.clone();
        let looping = self.props().loop_playback;

        for i in 0..objects.len() {
            // The current clock, events and attachment sampler already advanced.
            // Keep only the newest pose until this object actually passes culling.
            #[cfg(vitagl)]
            if sampler.is_none()
                && let Some(ro) = objects[i].as_vitagl()
                && let Some(bounds) = self.props().morph_targets.deferred_bounds
            {
                ro.queue_pose(PendingMorph {
                    clip: self.props().morph_targets.clone(),
                    time: timestamp,
                    index: i,
                }, bounds);
                continue;
            }
            let ro = objects[i].as_dyn();
            ro.update_vertices(&|mut vb: RefMut<VertexBuffer>| {
                if let Some(sampler) = &sampler {
                    sampler(timestamp, looping, i, &mut vb);
                } else {
                    self.update_morph_target(timestamp, i, vb);
                }
            });
        }
    }
}

impl IComponentImpl for AnimatedMeshComponent {
    fn on_loading(&self) -> crosscom::Void {
        self.load_initial_geometries();
    }

    fn on_unloading(&self) {}

    fn on_updating(&self, delta_sec: f32) -> crosscom::Void {
        let last_time = self.props().last_time;
        let anim_state = self.props().morph_animation_state;

        if self.props().morph_targets.is_empty() {
            return;
        }

        if anim_state == MorphAnimationState::Playing {
            if self.is_to_end() {
                let length = self.morph_animation_length().unwrap();
                if self.props().loop_playback {
                    {
                        let mut events = self.animation_events.borrow_mut();
                        events.tick_to(length);
                        events.reset();
                    }
                    // Looping playback (idle/walk/run) wraps *continuously*
                    // instead of ending: carry the phase overshoot past the
                    // loop point and keep playing. This avoids the
                    // `Finished -> replay` round-trip, which (a) restarted the
                    // clip at frame 0 with a one-frame hold/snap at the seam and
                    // (b) flipped `RoleState` to `AnimationFinished`, making the
                    // free-roam mover re-trigger `run()` every cycle and reset
                    // the run animation — the visible per-loop hitch. Staying in
                    // `Playing` keeps `RoleState` stable so no re-trigger fires.
                    let wrapped = (last_time - length).max(0.0);
                    self.props_mut().last_time = wrapped;
                    self.reset_morph_hold();
                    self.render(wrapped);
                    return;
                }

                // Non-looping clip (one-shot / hold): present the exact final
                // keyframe before finishing so the action settles on its true
                // end pose. Without this it stops one tick short (the pose is
                // only ever approached as `percentile -> 1`). `resolve_frame`
                // clamps to the animation length, so rendering at it is safe.
                self.render(length);
                self.props_mut().morph_animation_state = MorphAnimationState::Finished;
                self.reset_morph_last_time();
                self.reset_morph_hold();
                return;
            } else if self.is_to_hold() {
                self.props_mut().morph_animation_state = MorphAnimationState::Holding;
                self.set_morph_hold();
            } else {
                self.add_morph_last_time((self.frame_delta.get())(delta_sec));
            }

            self.render(last_time);
        } else if anim_state == MorphAnimationState::Holding {
            self.render(last_time);
        }
    }
}

impl IAnimatedMeshComponentImpl for AnimatedMeshComponent {
    fn play(&self, replay: bool) -> () {
        if replay {
            self.reset_morph_last_time();
            self.reset_morph_hold();
            self.animation_events.borrow_mut().restart();
            self.playback_id.set(self.playback_id.get().wrapping_add(1));
        }
        self.props_mut().morph_animation_state = MorphAnimationState::Playing;
    }
}

impl AnimatedMeshComponent {
    /// Inherent counterpart to the formerly-IDL `morph_animation_state`.
    /// Access from a `ComRc<IAnimatedMeshComponent>` via
    /// [`IAnimatedMeshComponentExt`].
    pub fn morph_animation_state(&self) -> MorphAnimationState {
        self.props().morph_animation_state
    }
}

pub trait IAnimatedMeshComponentExt {
    fn morph_animation_state(&self) -> MorphAnimationState;
    fn set_hold_enabled(&self, enabled: bool);
    fn set_loop_playback(&self, looping: bool);
}

impl IAnimatedMeshComponentExt for ComRc<crate::comdef::IAnimatedMeshComponent> {
    fn morph_animation_state(&self) -> MorphAnimationState {
        self.inner::<AnimatedMeshComponent>()
            .morph_animation_state()
    }

    fn set_hold_enabled(&self, enabled: bool) {
        self.inner::<AnimatedMeshComponent>()
            .set_hold_enabled(enabled);
    }

    fn set_loop_playback(&self, looping: bool) {
        self.inner::<AnimatedMeshComponent>()
            .set_loop_playback(looping);
    }
}

/// Pure keyframe-resolution math shared by `update_morph_target` and
/// `blend_morph_target`. Takes the keyframe timestamps (assumed ascending,
/// first == 0) and a play head, and returns `(frame_index, next_frame_index,
/// percentile)`. The play head is clamped to `[0, last_timestamp]`; at/after
/// the last keyframe it returns `(last, last, 0.0)` so the final pose renders
/// exactly instead of being skipped or extrapolated.
fn resolve_frame_at(
    timestamps: impl IntoIterator<Item = f32>,
    anim_timestamp: f32,
) -> Option<(usize, usize, f32)> {
    // Avoid allocating a timestamp vector per mesh per frame.
    let mut times = timestamps.into_iter();
    let mut left = times.next()?;
    let mut index = 0;
    let time = anim_timestamp.max(0.);
    for right in times {
        if right > time {
            let span = right - left;
            let blend = if span > 0. { ((time - left) / span).clamp(0., 1.) } else { 0. };
            return Some((index, index + 1, blend));
        }
        left = right;
        index += 1;
    }
    Some((index, 0, 0.))
}

#[cfg(test)]
mod tests {
    use super::resolve_frame_at;

    const TS: [f32; 4] = [0.0, 0.1, 0.2, 0.3];

    #[test]
    fn empty_returns_none() {
        assert!(resolve_frame_at(std::iter::empty::<f32>(), 0.0).is_none());
    }

    #[test]
    fn start_uses_first_segment() {
        let (f, n, p) = resolve_frame_at(TS, 0.0).unwrap();
        assert_eq!((f, n), (0, 1));
        assert!((p - 0.0).abs() < 1e-6);
    }

    #[test]
    fn midpoint_interpolates() {
        let (f, n, p) = resolve_frame_at(TS, 0.15).unwrap();
        assert_eq!((f, n), (1, 2));
        assert!((p - 0.5).abs() < 1e-6);
    }

    #[test]
    fn last_segment_before_end() {
        let (f, n, p) = resolve_frame_at(TS, 0.29).unwrap();
        assert_eq!((f, n), (2, 3));
        assert!(p > 0.85 && p < 1.0);
    }

    // The regression this fix targets: at the final timestamp the last
    // keyframe must be addressable at full weight (percentile 0 on the last
    // frame), not skipped or extrapolated past.
    #[test]
    fn exact_end_shows_last_frame() {
        let (f, n, p) = resolve_frame_at(TS, 0.3).unwrap();
        assert_eq!(f, 3, "play head at length must resolve to the last frame");
        assert_eq!(n, 0, "next wraps but percentile pins to the last frame");
        assert!((p - 0.0).abs() < 1e-6);
    }

    #[test]
    fn past_end_is_clamped_to_last_frame() {
        let (f, _n, p) = resolve_frame_at(TS, 99.0).unwrap();
        assert_eq!(f, 3);
        assert!((p - 0.0).abs() < 1e-6);
    }

    #[test]
    fn negative_clamps_to_start() {
        let (f, n, p) = resolve_frame_at(TS, -5.0).unwrap();
        assert_eq!((f, n), (0, 1));
        assert!((p - 0.0).abs() < 1e-6);
    }

    #[test]
    fn single_frame_holds() {
        let (f, n, p) = resolve_frame_at([0.0], 0.0).unwrap();
        assert_eq!((f, n), (0, 0));
        assert!((p - 0.0).abs() < 1e-6);
    }
}
