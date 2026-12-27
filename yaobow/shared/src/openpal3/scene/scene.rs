#[path = "layer.rs"]
mod layer;
#[path = "field_click.rs"]
mod field_click;
pub(crate) use field_click::ClickTarget;
#[path = "flowers.rs"]
mod flowers;
#[path = "flytrap.rs"]
mod flytrap;
#[path = "well.rs"]
mod well;
#[path = "flying_rocks.rs"]
mod flying_rocks;
#[path = "interaction_grid.rs"]
mod interaction_grid;
#[path = "crates.rs"]
mod crates;
#[path = "portals.rs"]
mod portals;
#[cfg(test)]
#[path = "portal_tests.rs"]
mod portal_tests;
#[path = "barriers.rs"]
mod barriers;

use super::{
    collision::OrientedBox,
    cvd_entity,
    mechanism::{
        ActionPhase, Activation, ApproachInteraction, ChestPhase, ChestReward, Mechanism,
        SwitchInteraction, SwitchPhase, TransportPhase,
    },
};
use crate::openpal3::asset_manager::AssetManager;
use crate::openpal3::combat::{lifecycle::contact, timeline::Opening};
use crate::openpal3::comdef::IRoleController;
use crate::openpal3::loaders::nav_loader::{NavFile, NavMap, NavMapPoint};
use crate::openpal3::loaders::scn_loader::{ScnFile, ScnNode, ScnRole};
use crate::openpal3::scene::{RoleAnimationRepeatMode, RoleController, RoleState};
use crate::openpal3::states::persistent_state::PersistentState;
use crosscom::ComRc;
use radiance::comdef::{
    IComponentImpl, IEntity, IEntityExt, IScene, ISceneExt, IStaticMeshComponent,
};
use radiance::components::mesh::StaticMeshComponent;
use radiance::math::Vec3;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[path = "encounter.rs"]
mod encounter;
use encounter::EncounterPursuit;

// The longest M23/5 mooring spans ten 12-unit NAV cells diagonally.
// Include the shore markers used to board from either side of the island.
const DOCK_REACH: f32 = 144.;
const PICKUP_REACH: f32 = 108.;

fn horizontal_facing_cosine(forward: &Vec3, direction: &Vec3) -> f32 {
    let length = forward.x.hypot(forward.z) * direction.x.hypot(direction.z);
    if length > f32::EPSILON {
        (forward.x * direction.x + forward.z * direction.z) / length
    } else {
        0.
    }
}

pub struct ScnScene {
    scene: ComRc<IScene>,
    asset_mgr: Rc<AssetManager>,
    cpk_name: String,
    scn_name: String,
    scn_file: ScnFile,
    nav: Nav,
    nav_triggers: RefCell<Vec<SceNavTrigger>>,
    last_nav_event: Cell<Option<(usize, u32)>>,
    aabb_triggers: RefCell<Vec<SceAabbTrigger>>,
    item_triggers: RefCell<Vec<SceItemTrigger>>,
    ladder_triggers: RefCell<Vec<LadderTrigger>>,
    mechanisms: RefCell<Vec<Mechanism>>,
    object_motion: RefCell<BTreeMap<i32, super::object_motion::ObjectMotion>>,
    pressure_plates: OnceCell<Vec<(u16, MechanismFloor)>>,
    last_pressure_plate: Cell<Option<u16>>,
    platform_camera: Cell<Option<(u16, Vec3)>>,
    flowers: flowers::FlowerState,
    flytraps: flytrap::Flytraps,
    well_lifts: well::WellLifts,
    flying_rocks: flying_rocks::FlyingRocks,
    pointer_pickup_layers: BTreeMap<u16, usize>,
    save_points: Vec<(u16, usize, Vec3)>,
    save_markers: RefCell<Vec<crate::openpal3::save_marker::SaveMarker>>,
    portals: RefCell<portals::Portals>,
    mechanism_procs: RefCell<Vec<u32>>,
    pickup_rewards: RefCell<Vec<(i32, i32)>>,
    chest_rewards: RefCell<Vec<ChestReward>>,
    broken_chest_models: RefCell<HashSet<u16>>,
    mechanism_script_running: Cell<bool>,
    encounter_contact: Cell<Option<u8>>,
    encounter_pursuits: RefCell<BTreeMap<u8, EncounterPursuit>>,
    saved_encounter_roles: RefCell<BTreeMap<u8, ComRc<IRoleController>>>,
    encounter_sight: OnceCell<Vec<OnceCell<Vec<u8>>>>,
    mechanism_player: RefCell<Option<(ComRc<IEntity>, usize)>>,
    party_count: Cell<usize>,
    mechanism_notices: RefCell<Vec<String>>,
    mechanism_sounds: RefCell<Vec<String>>,
    hazard_bounds: RefCell<BTreeMap<u16, (Vec3, Vec3)>>,
    loading_cursor: Cell<Option<usize>>,
    #[cfg(target_os = "vita")]
    deferred_ground: RefCell<Option<crate::openpal3::loaders::pol::DeferredGroundPol>>,
    bee: OnceCell<Option<RefCell<super::bee::BeeGuide>>>,
    mouse: OnceCell<Option<RefCell<super::treasure_mouse::TreasureMouse>>>,
}

enum PickupWalk {
    Moving,
    Arrived,
    Blocked,
}

ComObject_ScnSceneComponent!(super::ScnScene);

impl IComponentImpl for ScnScene {
    fn on_loading(&self) {
        if self.loading_cursor.get().is_none() {
            self.load_objects();
            self.load_roles();
        }
    }

    fn on_unloading(&self) {
        self.saved_encounter_roles.borrow_mut().clear();
    }

    fn on_updating(&self, delta_sec: f32) {
        let mut markers = self.save_markers.borrow_mut();
        let mut portals = self.portals.borrow_mut();
        if markers.is_empty() && portals.is_empty() {
            return;
        }
        let player = self.mechanism_player.borrow();
        let layer = player.as_ref().map(|(entity, fallback)| {
            RoleController::get_role_controller(entity.clone())
                .map_or(*fallback, |c| c.inner::<RoleController>().nav_layer())
        });
        for marker in markers.iter_mut() {
            marker.update(layer, delta_sec);
        }
        if !portals.is_empty() {
            portals.update(&self.nav_triggers.borrow(), layer, delta_sec);
        }
    }
}

impl ScnScene {
    pub fn new(
        scene: ComRc<IScene>,
        asset_mgr: &Rc<AssetManager>,
        cpk_name: &str,
        scn_name: &str,
        scn_file: ScnFile,
        nav_file: NavFile,
    ) -> Self {
        let mechanisms = if asset_mgr.game() == crate::GameType::PAL3 {
            scn_file
                .nodes
                .iter()
                .filter_map(Mechanism::from_node)
                .collect()
        } else {
            vec![]
        };
        let mut nav = Nav::new(nav_file, asset_mgr.game() == crate::GameType::PAL3);
        // Type 44 defines a launch region on its own NAV layer, in any field.
        if nav.native {
            nav.jump_areas.extend(scn_file.nodes.iter().filter_map(|node| {
                (node.node_type == ScnNodeTypes::FIELD_JUMP_AREA && node.active != 0)
                    .then_some((
                        usize::from(node.nav_layer),
                        node.nav_trigger_coord_min,
                        node.nav_trigger_coord_max,
                    ))
            }));
        }
        // A picked item approaches on the actor's NAV. Some SCNs name a
        // floor with no usable ground near the model. Resolve those rare
        // exceptions once, without changing F selection or saved positions.
        let pointer_pickup_layers = mechanisms.iter()
            .filter(|m| matches!(m.kind, 24 | 41))
            .filter_map(|m| {
                nav.pickup_layer_override(usize::from(m.layer), &m.position)
                    .map(|layer| (m.id, layer))
            })
            .collect();
        // Resolve fixed type 42 anchors once for the renderer, hit tests
        // and save permission. M11/2 packs a flag above the layer byte,
        // M08/1b has zero instead of the floor height. A blocked centre
        // can still support the stone; the surrounding disc is walkable.
        let save_points = scn_file.nodes.iter()
            .filter(|n| n.node_type == 42 && n.active != 0)
            .filter_map(|n| {
                let mut point = n.position;
                let mut layer = usize::from(n.nav_layer);
                if nav.native {
                    layer &= 0xff;
                    let floor = nav.point_at(layer, &point)?;
                    if floor.height.is_finite()
                        && (point.y == 0. || (floor.height - point.y).abs() <= 45.)
                    {
                        point.y = floor.height;
                    }
                }
                Some((n.index, layer, point))
            })
            .collect();
        Self {
            scene,
            asset_mgr: asset_mgr.clone(),
            cpk_name: cpk_name.to_string(),
            scn_name: scn_name.to_string(),
            scn_file,
            nav,
            nav_triggers: RefCell::new(vec![]),
            last_nav_event: Cell::new(None),
            aabb_triggers: RefCell::new(vec![]),
            item_triggers: RefCell::new(vec![]),
            ladder_triggers: RefCell::new(vec![]),
            mechanisms: RefCell::new(mechanisms),
            object_motion: RefCell::default(),
            pressure_plates: OnceCell::new(),
            last_pressure_plate: Cell::new(None),
            platform_camera: Cell::new(None),
            flowers: flowers::FlowerState::default(),
            flytraps: flytrap::Flytraps::default(),
            well_lifts: well::WellLifts::default(),
            flying_rocks: flying_rocks::FlyingRocks::default(),
            pointer_pickup_layers,
            save_points,
            save_markers: RefCell::default(),
            portals: RefCell::default(),
            mechanism_procs: RefCell::new(vec![]),
            pickup_rewards: RefCell::new(vec![]),
            chest_rewards: RefCell::new(vec![]),
            broken_chest_models: RefCell::new(HashSet::new()),
            mechanism_script_running: Cell::new(false),
            encounter_contact: Cell::new(None),
            encounter_pursuits: RefCell::new(BTreeMap::new()),
            saved_encounter_roles: RefCell::default(),
            encounter_sight: OnceCell::new(),
            mechanism_player: RefCell::new(None),
            party_count: Cell::new(1),
            mechanism_notices: RefCell::new(vec![]),
            mechanism_sounds: RefCell::new(vec![]),
            hazard_bounds: RefCell::new(BTreeMap::new()),
            loading_cursor: Cell::new(None),
            #[cfg(target_os = "vita")]
            deferred_ground: RefCell::new(None),
            bee: OnceCell::new(),
            mouse: OnceCell::new(),
        }
    }

    pub(crate) fn defer_loading(&self) {
        self.loading_cursor.set(Some(0));
        #[cfg(target_os = "vita")]
        self.scene.inner::<radiance::scene::CoreScene>().set_visible(false);
    }

    pub(crate) fn advance_loading(&self) -> f32 {
        let mut cursor = self
            .loading_cursor
            .get()
            .expect("scene loading not deferred");
        #[cfg(target_os = "vita")]
        if cursor == 0 {
            let mut ground = self.deferred_ground.borrow_mut();
            if ground.is_none() {
                if let Some(prepared) = self.asset_mgr.cached_ground(
                    &self.cpk_name, &self.scn_file.scn_base_name, self.scn_file.is_night,
                ) {
                    self.scene.add_entity(prepared.create_entity());
                    self.loading_cursor.set(Some(1));
                    return 0.8;
                }
                log::info!("vita: opening ground for {}/{}", self.cpk_name, self.scn_name);
                *ground = self.asset_mgr.open_deferred_ground(
                    &self.cpk_name,
                    &self.scn_file.scn_base_name,
                    self.scn_file.is_night,
                );
                if ground.is_some() {
                    return 0.;
                }
            }
            if let Some(loader) = ground.as_mut() {
                let progress =
                    loader.advance(&*self.asset_mgr.component_factory(), self.asset_mgr.vfs());
                if progress < 1. {
                    return 0.8 * progress;
                }
                let (prepared, cacheable) = ground.take().unwrap().finish(&*self.asset_mgr.component_factory());
                self.scene.add_entity(prepared.create_entity());
                if cacheable {
                    self.asset_mgr.cache_ground(
                        &self.cpk_name, &self.scn_file.scn_base_name, self.scn_file.is_night, prepared,
                    );
                }
            }
            self.loading_cursor.set(Some(1));
            return 0.8;
        }
        let objects_end = 2 + self.scn_file.nodes.len();
        let players_end = objects_end + self.player_slots();
        let total = players_end + self.scn_file.roles.len();
        let start = Instant::now();
        // Native progress callbacks present at most once per 50ms. Yield at
        // those intervals and at phase boundaries, never to fill an animation.
        let boundary = if cursor == 0 {
            1
        } else if cursor < objects_end {
            objects_end
        } else {
            total
        };
        while cursor < boundary {
            let entity = if cursor == 0 {
                self.load_ground()
            } else if cursor == 1 {
                self.load_background()
            } else if cursor < objects_end {
                self.load_object(&self.scn_file.nodes[cursor - 2])
            } else if cursor < players_end {
                Some(self.load_player((cursor - objects_end) as i32))
            } else {
                self.load_role(&self.scn_file.roles[cursor - players_end])
            };
            if let Some(entity) = entity {
                self.scene.add_entity(entity);
            }
            cursor += 1;
            if start.elapsed() >= Duration::from_millis(50) {
                break;
            }
        }
        self.loading_cursor.set(Some(cursor));
        #[cfg(target_os = "vita")]
        if cursor == objects_end {
            log::info!(
                "vita: loaded scene background and {} object records for {}/{}",
                self.scn_file.nodes.len(),
                self.cpk_name,
                self.scn_name
            );
        }
        if cursor == total {
            #[cfg(target_os = "vita")]
            {
                self.scene.inner::<radiance::scene::CoreScene>().set_visible(true);
                log::info!(
                    "vita: loaded scene players and {} role records for {}/{}",
                    self.scn_file.roles.len(),
                    self.cpk_name,
                    self.scn_name
                );
            }
            1.
        } else if cursor < objects_end {
            // The main POL is the native 0..80% phase. Placed objects and
            // trigger setup occupy 80..85%; actors occupy the final 15%.
            0.8 + 0.05 * (cursor - 1) as f32 / (1 + self.scn_file.nodes.len()) as f32
        } else {
            0.85 + 0.15 * (cursor - objects_end) as f32 / (total - objects_end) as f32
        }
    }

    // Q04/1501 and /1502 explicitly reveal these actors by story stage.
    // A dialogue procedure supplies an interaction, not initial visibility.
    fn penglai_entry_actor(&self, role: &ScnRole) -> bool {
        self.nav.native && self.name().eq_ignore_ascii_case("Q04")
            && role.flag_0x54 as u8 == 0
            && ((self.sub_name().eq_ignore_ascii_case("Q04") && (13..=25).contains(&role.index))
                || (self.sub_name().eq_ignore_ascii_case("N01") && matches!(role.index, 17 | 18)))
    }

    pub(crate) fn bind_current_roles(&self, state: &mut PersistentState) {
        use crate::openpal3::states::scene_roles::SceneRoles;
        if self.asset_mgr.game() == crate::GameType::PAL3 {
            state.bind_current_roles(
                SceneRoles::bind(self.scene.root_entities(), &self.scn_file.roles),
                self.nav.layer_count(),
            );
            // Earlier saves can contain both the casualties and the later
            // residents. Clear only the entry-controlled roles before the
            // named SCE runs again. Preserve player and cutscene poses.
            if self.name().eq_ignore_ascii_case("Q04") {
                for source in self.scn_file.roles.iter().filter(|r| self.penglai_entry_actor(r)) {
                    if let Some(entity) = self.get_role_entity(i32::from(source.index))
                        && let Some(role) = RoleController::get_role_controller(entity)
                        && role.inner::<RoleController>().is_active()
                    {
                        role.inner::<RoleController>().set_active(false);
                    }
                }
            }
            let stage = state.get_global(i16::MIN);
            // Beta 77 and earlier could save the dismissed B21 after
            // Q04/431 +4957. Repair only the free-roam stages in N03.
            if self.name().eq_ignore_ascii_case("Q04")
                && self.sub_name().eq_ignore_ascii_case("N03")
                && matches!(stage, Some(21400 | 21401 | 21500))
                && let Some(entity) = self.get_role_entity(13)
                && let Some(role) = RoleController::get_role_controller(entity)
            {
                let actor = role.inner::<RoleController>();
                if actor.model_name().eq_ignore_ascii_case("b21") {
                    actor.set_script_active(false);
                }
            }
            // Older saves captured an open party because TeamClose was ignored.
            // Only repair free-roam stages immediately following a verified close.
            let closed = (self.name().eq_ignore_ascii_case("Q02")
                && self.sub_name().eq_ignore_ascii_case("q02")
                && matches!(stage, Some(20201 | 20300)))
                || (self.name().eq_ignore_ascii_case("M03")
                    && self.sub_name() == "1"
                    && stage == Some(20500));
            if closed && matches!(state.role_controlled(), 0 | 1) {
                let companion = 1 - state.role_controlled();
                if state.party().contains(companion)
                    && let Some(entity) = self.get_role_entity(companion)
                    && let Some(role) = RoleController::get_role_controller(entity)
                {
                    role.inner::<RoleController>().set_active(false);
                }
            }
            // Both keepers start hidden. Q01/1508 activates just one on entry
            // and on load. Beta 63 saves can have both standing at this desk.
            if self.name().eq_ignore_ascii_case("Q01")
                && self.sub_name().eq_ignore_ascii_case("xn01")
            {
                for keeper in self.scn_file.roles.iter().filter(|role| {
                    matches!(role.sce_proc_id, 1415 | 1801) && role.flag_0x54 as u8 == 0
                }) {
                    if let Some(entity) = self.get_role_entity(i32::from(keeper.index))
                        && let Some(role) = RoleController::get_role_controller(entity)
                    {
                        role.inner::<RoleController>().set_active(false);
                    }
                }
            }
        }
    }

    pub(crate) fn snapshot_encounters(&self, state: &mut PersistentState) {
        let roles = self.saved_encounter_roles.borrow();
        if !roles.is_empty() {
            state.record_scene_encounters(
                self.name(),
                self.sub_name(),
                roles.iter().map(|(&id, controller)| {
                    (id, controller.inner::<RoleController>().is_active())
                }),
            );
        }
    }

    pub fn snapshot_mechanisms(&self, state: &mut PersistentState) {
        self.snapshot_encounters(state);
        state.set_mechanism_states(
            self.name(),
            self.sub_name(),
            self.mechanisms
                .borrow()
                .iter()
                .map(|m| {
                    let mut saved = m.saved_state();
                    self.reset_censer_pose(m.id, &mut saved);
                    (m.id, saved)
                })
                .collect(),
        );
        let mut root_visibility: BTreeMap<_, _> = self.scene.root_entities().into_iter()
            .filter_map(|entity| {
                let id = entity.name().strip_prefix("OBJECT_")?.parse::<u16>().ok()?;
                Some((id, entity.visible()))
            })
            .collect();
        if self.nav.native {
            // ObjectActive also controls invisible NAV regions. They have no
            // render entity to snapshot, e.g. the exit after the M20 boss.
            for area in self.aabb_triggers.borrow().iter().filter(|t| t.sce_proc_id != 0) {
                root_visibility.insert(area.id, area.active);
            }
            for gate in self.nav_triggers.borrow().iter() {
                if gate.node_type == ScnNodeTypes::WELL_LIFT
                    || (Self::walk_event_kind(self.nav.native, gate.node_type) && gate.sce_proc_id != 0)
                {
                    root_visibility.insert(gate.id, gate.active);
                }
            }
        }
        state.set_object_visibility(
            self.name(),
            self.sub_name(),
            self.scn_file
                .nodes
                .iter()
                .filter_map(|node| {
                    root_visibility.get(&node.index).map(|&visible| (node.index, visible))
                })
                .collect(),
        );
    }

    pub fn restore_mechanisms(&self, state: &PersistentState) {
        self.restore_mechanisms_except(state, &[]);
    }

    pub(crate) fn restore_mechanisms_except(&self, state: &PersistentState, skip: &[u16]) {
        self.last_pressure_plate.set(None);
        self.last_nav_event.set(None);
        self.platform_camera.set(None);
        self.flytraps.reset();
        self.well_lifts.reset();
        self.flying_rocks.reset();
        self.restore_flowers(state, skip);
        self.mechanism_procs.borrow_mut().clear();
        self.pickup_rewards.borrow_mut().clear();
        self.chest_rewards.borrow_mut().clear();
        self.broken_chest_models.borrow_mut().clear();
        self.mechanism_notices.borrow_mut().clear();
        self.mechanism_sounds.borrow_mut().clear();
        self.nav.enabled_groups.borrow_mut().clear();
        self.nav.floors.borrow_mut().clear();
        let saved = state.mechanism_states(self.name(), self.sub_name());
        for mechanism in self.mechanisms.borrow_mut().iter_mut() {
            if mechanism.kind == 17 {
                // Restore the position, never the old SCE 90 task.
                self.object_motion
                    .borrow_mut()
                    .remove(&i32::from(mechanism.id));
                mechanism.state.height = mechanism.position.y;
            }
            if let Some(state) = saved
                .and_then(|s| s.get(&mechanism.id))
                .filter(|_| !skip.contains(&mechanism.id))
            {
                mechanism.restore(state);
                // Repair legacy saves before rebuilding the model and its NAV footprint.
                self.reset_censer_pose(mechanism.id, &mut mechanism.state);
            } else if mechanism.kind == 22 {
                if let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == mechanism.id) {
                    let link = &node.b14a;
                    if link.len() >= 33 && link[0] != 0 && link[32] != 255 {
                        let end = link[..32].iter().position(|b| *b == 0).unwrap_or(32);
                        let sub_scene = String::from_utf8_lossy(&link[..end]);
                        if state
                            .mechanism_states(self.name(), &sub_scene)
                            .and_then(|states| states.get(&(link[32] as u16)))
                            .is_some_and(|s| s.switched != 0)
                        {
                            mechanism.restore_raised();
                        }
                    }
                }
            }
            if mechanism.kind == 31 && !mechanism.active && self.name().eq_ignore_ascii_case("m09")
            {
                self.nav.enabled_groups.borrow_mut().insert(2);
            }
            self.apply_mechanism_pose(mechanism, mechanism.pose_at_end());
        }
        if let Some(visibility) = state.object_visibility(self.name(), self.sub_name()) {
            for (&id, &visible) in visibility {
                if skip.contains(&id) {
                    continue;
                }
                self.set_mechanism_active(id, visible);
                if let Some(entity) = self.get_root_object(id as i32) {
                    entity.set_visible(visible);
                }
            }
        }
        // 424261 / 42bb04 recheck inventory even when an older scene record
        // marked the antique visible. Ordinary stackable pickups are unaffected.
        if self.asset_mgr.game() == crate::GameType::PAL3 {
            for node in self.scn_file.nodes.iter().filter(|n| {
                n.node_type == 24
                    && n.ladder_nav_coord1.1 == 1
                    && (saved.is_some_and(|records| records.contains_key(&n.index))
                        || state
                            .object_visibility(self.name(), self.sub_name())
                            .is_some_and(|records| records.contains_key(&n.index)))
                    && !skip.contains(&n.index)
                    && state.inventory().quantity(n.ladder_nav_coord1.0 as u32) > 0
            }) {
                self.set_mechanism_active(node.index, false);
            }
        }
        // 0x538ee5 restores the separate role list even when SCE 158
        // skips an object with the same numeric ID.
        let roles = self.saved_encounter_roles.borrow();
        if !roles.is_empty()
            && let Some(saved) = state.scene_encounters(self.name(), self.sub_name())
        {
            for (&id, controller) in roles.iter() {
                let role = controller.inner::<RoleController>();
                if let Some(&active) = saved.get(&id)
                    && role.is_active() != active
                {
                    role.set_active(active);
                }
            }
        }
        self.sync_platform_objects();
    }

    fn mechanism_end_time(mechanism: &Mechanism, entity: &ComRc<IEntity>) -> f32 {
        let duration = cvd_entity::animation_duration(entity);
        // PAL3 resets these clips to -1 after the over event. gbengine
        // 100115f3 samples duration * 0.99f. The completion test still
        // uses the full duration, including on ticks before this reset.
        match mechanism.kind {
            19 | 23 | 29 => duration * 0.99,
            _ => duration,
        }
    }

    fn apply_mechanism_pose(&self, mechanism: &Mechanism, end: bool) {
        if mechanism.kind == 12 {
            self.apply_barrier_pose(mechanism);
            return;
        }
        if mechanism.kind == 11 {
            if let Some(entity) = self.get_root_object(mechanism.id.into()) {
                self.apply_crate_pose(mechanism, &entity);
            }
            return;
        }
        // M24/506 starts the vertical hammers. Until then they seal
        // the corridor. Once moving, their 3D hitboxes take over.
        if mechanism.kind == 30 || (mechanism.kind == 28 && mechanism.mode() == 1) {
            self.nav.set_box_active(mechanism.id, mechanism.active && mechanism.state.switched == 0);
        }
        if mechanism.kind == 23 && let Some(pass) = mechanism.state.floor_passable {
            self.nav.set_box_active(mechanism.id, mechanism.active && !pass);
        }
        if matches!(mechanism.kind, 26 | 41) {
            self.nav.set_box_active(
                mechanism.id,
                mechanism.active && !mechanism.pickup_claimed(),
            );
        }
        if mechanism
            .state
            .chest
            .as_ref()
            .is_some_and(|c| c.attempts >= 3)
            && self.broken_chest_models.borrow_mut().insert(mechanism.id)
        {
            self.replace_broken_chest(mechanism);
        }
        if mechanism.kind == 31
            && self.name().eq_ignore_ascii_case("m09")
            && mechanism.state.native.as_ref().is_some_and(|s| s.completed)
        {
            self.nav.enabled_groups.borrow_mut().insert(2);
        }
        if let Some(entity) = self.get_root_object(mechanism.id as i32) {
            if matches!(mechanism.kind, 17 | 33) {
                let mut position = mechanism.position;
                position.y = mechanism.state.height;
                entity.transform().borrow_mut().set_position(&position);
                entity.set_visible(mechanism.active);
            } else if matches!(mechanism.kind, 24 | 41) {
                entity.set_visible(mechanism.active && !mechanism.pickup_claimed());
                if mechanism.kind == 41 {
                    cvd_entity::set_animation_time(
                        &entity,
                        mechanism.animation_time().unwrap_or(0.),
                    );
                }
            } else if let Some(chest) = &mechanism.state.chest {
                let time = match chest.phase {
                    ChestPhase::Opening { elapsed, .. } => elapsed as f32,
                    ChestPhase::Opened => cvd_entity::animation_duration(&entity),
                    _ => 0.,
                };
                cvd_entity::set_animation_time(&entity, time);
            } else if mechanism.kind == 5 {
                if let (Some(path), Some(state)) = (mechanism.path(), mechanism.transport()) {
                    let position = if mechanism.mode() == 1 {
                        state.position
                    } else {
                        path.point(state.distance).0
                    };
                    entity.transform().borrow_mut().set_position(&position);
                    let rotation = self
                        .scn_file
                        .nodes
                        .iter()
                        .find(|n| n.index == mechanism.id)
                        .map(|n| n.rotation)
                        .unwrap_or(0.);
                    self.update_mechanism_floor(mechanism, &entity, rotation);
                }
            } else if let Some(action) = &mechanism.state.action {
                entity
                    .transform()
                    .borrow_mut()
                    .set_position(&action.position);
                let time = mechanism.animation_time().unwrap_or_else(|| {
                    if action.animation_complete {
                        Self::mechanism_end_time(mechanism, &entity)
                    } else {
                        0.
                    }
                });
                cvd_entity::set_animation_time(&entity, time);
                if matches!(mechanism.kind, 29 | 34)
                    || (mechanism.kind == 19 && action.animation_complete)
                {
                    let rotation = self
                        .scn_file
                        .nodes
                        .iter()
                        .find(|n| n.index == mechanism.id)
                        .map(|n| n.rotation)
                        .unwrap_or(0.);
                    self.update_mechanism_floor(mechanism, &entity, rotation);
                    if mechanism.kind == 29
                        && matches!(action.phase, ActionPhase::Moving | ActionPhase::Complete)
                    {
                        if let Some((player, layer)) = self.mechanism_player.borrow().as_ref() {
                            let mut position = player.transform().borrow().position();
                            let native_plate =
                                self.pressure_plate_at(*layer, &position) == Some(mechanism.id);
                            if native_plate
                                || self.nav.floor_at(*layer, &position) == Some(mechanism.id)
                            {
                                position.y =
                                    mechanism.state.height + if native_plate { 25. } else { 24. };
                                player.transform().borrow_mut().set_position(&position);
                            }
                        }
                    }
                }
            } else if let Some(hazard) = &mechanism.state.hazard {
                let rotation = self
                    .scn_file
                    .nodes
                    .iter()
                    .find(|n| n.index == mechanism.id)
                    .map(|n| n.rotation)
                    .unwrap_or(0.);
                let mut position = mechanism.position;
                position.y = mechanism.state.height;
                entity
                    .transform()
                    .borrow_mut()
                    .set_position(&position)
                    .clear_rotation()
                    .rotate_axis_angle_local(&Vec3::UP, rotation.to_radians())
                    .rotate_axis_angle_local(&Vec3::new(0., 0., 1.), hazard.swing.to_radians());
            } else if let Some(native) = &mechanism.state.native {
                let transform = entity.transform();
                let mut transform = transform.borrow_mut();
                let mut position = mechanism.position;
                position.y = mechanism.state.height;
                transform
                    .set_position(&position)
                    .clear_rotation()
                    .rotate_axis_angle_local(&Vec3::UP, native.rotation.to_radians());
                entity.set_visible(native.active);
                drop(transform);
                if mechanism.kind == 7 {
                    self.update_mechanism_floor(mechanism, &entity, native.rotation);
                }
            } else if mechanism.kind == 22 {
                let transform = entity.transform();
                let mut transform = transform.borrow_mut();
                let mut position = transform.position();
                position.y = mechanism.state.height;
                transform.set_position(&position);
                drop(transform);
                let rotation = self
                    .scn_file
                    .nodes
                    .iter()
                    .find(|n| n.index == mechanism.id)
                    .map(|n| n.rotation)
                    .unwrap_or(0.);
                self.update_mechanism_floor(mechanism, &entity, rotation);
            } else if mechanism
                .state
                .interaction
                .as_ref()
                .is_none_or(|i| matches!(i.phase, SwitchPhase::Animating))
            {
                let time = mechanism.animation_time().unwrap_or_else(|| {
                    if end {
                        Self::mechanism_end_time(mechanism, &entity)
                    } else {
                        0.
                    }
                });
                cvd_entity::set_animation_time(&entity, time);
            }
        }
    }

    fn update_mechanism_floor(
        &self,
        mechanism: &Mechanism,
        entity: &ComRc<IEntity>,
        rotation: f32,
    ) {
        let mut floors = self.nav.floors.borrow_mut();
        let position = entity.transform().borrow().position();
        if let Some(floor) = floors.get_mut(&mechanism.id) {
            floor.position = position;
            floor.layer = mechanism.layer as usize;
            floor.rotation = rotation.to_radians();
            floor.enabled = mechanism.provides_floor();
            floor.passable = mechanism.state.floor_passable.unwrap_or(true);
        } else if let Some((min, max)) =
            Self::mechanism_bounds(entity).or_else(|| cvd_entity::model_bounds(entity))
        {
            if let Some(block) = self.nav.cell_size(mechanism.layer as usize) {
                let center = Vec3::scalar_mul(0.5, &Vec3::add(&min, &max));
                let mut size = Vec3::sub(&max, &min);
                // Native 0x42a0d3/0x42a12a: long/cross-axis footprint adjustments.
                let (extend, inset) = if mechanism.kind == 7 {
                    (4.5, 2.5)
                } else {
                    (1.5, 1.5)
                };
                if mechanism.kind == 19 {
                    // Native 0x42a17c handles these CVD bridges in fixed local axes.
                    size.x -= 3.5 * block.0;
                    size.z += 1.5 * block.1;
                } else if mechanism.kind == 29 {
                    size.x -= 1.5 * block.0;
                    size.z -= 1.5 * block.1;
                } else if size.x > size.z {
                    size.x += extend * block.0;
                    size.z -= inset * block.1;
                } else {
                    size.x -= inset * block.0;
                    size.z += extend * block.1;
                }
                let half = Vec3::scalar_mul(0.5, &size);
                floors.insert(
                    mechanism.id,
                    MechanismFloor {
                        kind: mechanism.kind,
                        layer: mechanism.layer as usize,
                        position,
                        rotation: rotation.to_radians(),
                        min: Vec3::sub(&center, &half),
                        max: Vec3::add(&center, &half),
                        enabled: mechanism.provides_floor(),
                        passable: mechanism.state.floor_passable.unwrap_or(true),
                    },
                );
            }
        }
    }

    fn sync_platform_objects(&self) {
        let mut mechanisms = self.mechanisms.borrow_mut();
        let carried: Vec<_> = mechanisms
            .iter()
            .filter(|m| m.kind == 22)
            .filter_map(|m| {
                let node = self.scn_file.nodes.iter().find(|n| n.index == m.id)?;
                let id = node.ladder_nav_coord2.0 as u16;
                (id != m.id).then_some((id, m.state.height, m.layer))
            })
            .collect();
        for (id, height, layer) in carried {
            if let Some(entity) = self.get_root_object(id as i32) {
                let mut position = entity.transform().borrow().position();
                position.y = height;
                entity.transform().borrow_mut().set_position(&position);
                if let Some(mechanism) = mechanisms.iter_mut().find(|m| m.id == id) {
                    mechanism.layer = layer;
                    mechanism.state.layer = Some(layer);
                }
            }
        }
    }

    fn mechanism_bounds(entity: &ComRc<IEntity>) -> Option<(Vec3, Vec3)> {
        let component = entity.get_component(IStaticMeshComponent::uuid())?;
        let mesh = component.query_interface::<IStaticMeshComponent>()?;
        if let Some(bounds) = mesh.inner::<StaticMeshComponent>().model_bounds() {
            return Some(bounds);
        }
        let mut min = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut max = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut found = false;
        for geometry in mesh.inner::<StaticMeshComponent>().get_geometries().iter() {
            if let Some((a, b)) = geometry.vertices.aabb_min_max() {
                min = Vec3::new(min.x.min(a[0]), min.y.min(a[1]), min.z.min(a[2]));
                max = Vec3::new(max.x.max(b[0]), max.y.max(b[1]), max.z.max(b[2]));
                found = true;
            }
        }
        found.then_some((min, max))
    }

    // 42ae27: type 25's first parameter distinguishes physical
    // obstacles from scenery (e.g. the two states of the M15 wall).
    fn dungeon_obstacle(&self, node: &ScnNode) -> bool {
        node.node_type == 25 && node.ladder_nav_coord1.0 == 0 && self.scene_type() == 2
            && node.name.starts_with('_') && node.name.to_ascii_lowercase().ends_with(".pol")
    }

    pub fn set_mechanism_active(&self, id: u16, active: bool) {
        if self.nav.native && self.scn_file.nodes.iter()
            .any(|n| n.index == id && (n.node_type == 13 || self.dungeon_obstacle(n)))
        {
            self.nav.set_box_active(id, active);
            if let Some(entity) = self.get_root_object(i32::from(id)) {
                entity.set_visible(active);
            }
        }
        if self.nav.native && let Some(area) = self.aabb_triggers.borrow_mut().iter_mut()
            .find(|area| area.id == id)
        {
            area.active = active;
        }
        if self.nav.native
            && let Some(gate) = self.nav_triggers.borrow_mut().iter_mut()
                .find(|g| g.id == id && (matches!(g.node_type, ScnNodeTypes::FLYTRAP | ScnNodeTypes::WELL_LIFT)
                    || (Self::walk_event_kind(self.nav.native, g.node_type) && g.sce_proc_id != 0)))
        {
            if !active && self.last_nav_event.get() == Some((usize::from(gate.layer), gate.sce_proc_id)) {
                self.last_nav_event.set(None);
            }
            gate.active = active;
            if let Some(entity) = self.get_root_object(i32::from(id)) {
                entity.set_visible(active);
            }
        }
        if self.nav.native && let Some(ladder) = self.ladder_triggers.borrow_mut().iter_mut().find(|l| l.id == id) {
            ladder.active = active;
            // Object visibility is also the persisted switch for a ladder.
            if let Some(entity) = self.get_root_object(i32::from(id)) {
                entity.set_visible(active);
            }
        }
        if let Some(mechanism) = self.mechanisms.borrow_mut().iter_mut().find(|m| m.id == id) {
            mechanism.set_active(active);
            if !active
                && self
                    .platform_camera
                    .get()
                    .is_some_and(|(owner, _)| owner == id)
            {
                self.platform_camera.set(None);
            }
            self.apply_mechanism_pose(mechanism, mechanism.pose_at_end());
        }
    }

    pub(crate) fn platform_camera_target(&self) -> Option<Vec3> {
        self.platform_camera.get().map(|(_, target)| target)
    }

    fn queue_switch_sound(&self, mechanism: &Mechanism) {
        // 425c48 (linked) and 4292d9 (manual) play with the CVD reset.
        if let Some(sound) = mechanism.switch_sound()
            && self
                .get_root_object(mechanism.id.into())
                .is_some_and(|entity| cvd_entity::animation_duration(&entity) > 0.)
        {
            self.mechanism_sounds.borrow_mut().push(sound.into());
        }
    }

    pub fn trigger_mechanism(&self, id: u16) {
        let mut mechanisms = self.mechanisms.borrow_mut();
        if let Some(mechanism) = mechanisms.iter_mut().find(|m| m.id == id) {
            if mechanism.activate(true) == Activation::Started {
                if mechanism.active && mechanism.kind == 22 {
                    if let Some(height) = mechanism.state.motion {
                        let mut target = mechanism.position;
                        // 425a18 replaces the current Y only for an ascent.
                        target.y = if mechanism.state.raised {
                            mechanism.state.height
                        } else {
                            height
                        };
                        self.platform_camera.set(Some((id, target)));
                    }
                }
                self.queue_switch_sound(mechanism);
                if matches!(mechanism.kind, 19 | 22 | 34) {
                    self.mechanism_sounds
                        .borrow_mut()
                        .push(mechanism.action_sound(false).into());
                }
                if mechanism.kind == 19 {
                    if let Some((player, _)) = self.mechanism_player.borrow().as_ref() {
                        let position = player.transform().borrow().position();
                        let target =
                            Vec3::new(mechanism.position.x, position.y, mechanism.position.z);
                        if Vec3::sub(&target, &position).norm2() > 0.000025 {
                            player.transform().borrow_mut().look_at(&target);
                        }
                    }
                }
                if let Some(proc_id) = mechanism.activation_proc() {
                    self.mechanism_procs.borrow_mut().push(proc_id);
                }
                self.apply_mechanism_pose(mechanism, false);
            }
        } else if self.scn_file.nodes.iter().any(|node| {
            node.index == id && node.node_type == 17 && node.ladder_nav_coord1.0 != 0
                && node.name.to_ascii_lowercase().ends_with(".cvd")
        }) && let Some(entity) = self.get_root_object(id as i32)
            && cvd_entity::animation_duration(&entity) > 0.
        {
            cvd_entity::start_scene_animation(&entity);
            entity.set_visible(true);
            log::info!("PAL3 scene animation Trigger({id}) in {}/{}", self.name(), self.sub_name());
        } else {
            log::warn!(
                "Unsupported PAL3 native Trigger({}) in {}/{}",
                id,
                self.name(),
                self.sub_name()
            );
        }
    }

    pub(crate) fn open_scripted_door(&self, id: u16) -> Option<f32> {
        if !self.scn_file.nodes.iter().any(|node| node.index == id && node.node_type == 14) {
            return None;
        }
        let entity = self.get_root_object(i32::from(id))?;
        let duration = cvd_entity::animation_duration(&entity);
        if duration.is_finite() && duration > 0. {
            cvd_entity::start_scene_animation(&entity);
            Some(duration)
        } else {
            None
        }
    }

    pub fn set_mechanism_player(&self, player: Option<(ComRc<IEntity>, usize)>) {
        *self.mechanism_player.borrow_mut() = player;
    }

    pub fn set_mechanism_party_count(&self, count: usize) {
        self.party_count.set(count);
    }

    pub fn take_mechanism_notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.mechanism_notices.borrow_mut())
    }

    pub fn take_mechanism_sounds(&self) -> Vec<String> {
        std::mem::take(&mut *self.mechanism_sounds.borrow_mut())
    }

    pub(crate) fn carrying_player(&self) -> bool {
        self.well_lifts.active() || self.flying_rocks.active() || self.flytraps.active() || self.flower_ride_active()
            || self.mechanisms.borrow().iter().any(|m| {
                m.active && m.transport().is_some_and(|t| t.rider.is_some() || t.approach.is_some())
            })
    }

    pub fn mechanism_input_locked(&self) -> bool {
        self.well_lifts.active() || self.flying_rocks.active() || self.flytraps.active() || self.flower_ride_active()
            || self.mechanisms.borrow().iter().any(|m| {
                // 42c1c0 immediately releases waits on inactive objects.
                if !m.active {
                    return false;
                }
                m.action_locked()
                    || m.state.interaction.is_some()
                    || m.pickup()
                        .is_some_and(|p| p.interaction.is_some() || p.waiting_for_script)
                    || m.state.chest.as_ref().is_some_and(|c| {
                        !matches!(c.phase, ChestPhase::Closed | ChestPhase::Opened)
                    })
                    || m.transport().is_some_and(|p| {
                        !matches!(p.phase, TransportPhase::Start | TransportPhase::End)
                            && p.rider.is_some()
                            || p.approach.is_some()
                    })
            })
    }

    fn capture_platform_rider(&self, mechanism: &mut Mechanism) {
        let Some(platform) = &mut mechanism.state.platform else {
            return;
        };
        if !platform.boarding_pending {
            return;
        }
        platform.boarding_pending = false;
        let player = self.mechanism_player.borrow();
        let Some((player, layer)) = player.as_ref() else {
            return;
        };
        if self
            .nav
            .floor_at(*layer, &player.transform().borrow().position())
            == Some(mechanism.id)
        {
            platform.rider = Some(player.name());
        }
    }

    fn mechanism_role(&self, name: &str) -> Option<ComRc<IEntity>> {
        self.scene.find_named(name, true)
    }

    pub fn take_mechanism_procs(&self) -> Vec<u32> {
        std::mem::take(&mut *self.mechanism_procs.borrow_mut())
    }

    // 0x533831 -> 0x420a90 dispatches event 10 to the one object
    // covering the hull center. A type-41 pickup uses its rotated model
    // footprint, independently of the four water probes at the corners.
    pub(crate) fn collect_floating_chests(&self, hull: Vec3) -> usize {
        let Some((x, z)) = self.nav.cell_at(0, &hull) else {
            return 0;
        };
        let cells = self.nav.box_cells.borrow();
        let Some(&id) = cells.get(&(0, x, z)).and_then(|ids| ids.last()) else {
            return 0;
        };
        drop(cells);
        let mut mechanisms = self.mechanisms.borrow_mut();
        let Some(m) = mechanisms.iter_mut().find(|m| m.id == id) else {
            return 0;
        };
        if m.kind != 41 || !m.active || m.pickup_claimed() {
            return 0;
        }
        self.claim_pickup(m);
        self.apply_mechanism_pose(m, false);
        1
    }

    pub fn take_pickup_rewards(&self) -> Vec<(i32, i32)> {
        std::mem::take(&mut *self.pickup_rewards.borrow_mut())
    }

    pub fn take_chest_rewards(&self) -> Vec<ChestReward> {
        std::mem::take(&mut *self.chest_rewards.borrow_mut())
    }

    pub fn set_mechanism_script_running(&self, running: bool) {
        self.mechanism_script_running.set(running);
    }

    pub fn switch_state(&self, id: u16) -> u8 {
        self.mechanisms
            .borrow()
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.state.switched)
            .or_else(|| {
                self.scn_file
                    .nodes
                    .iter()
                    .find(|n| n.index == id)
                    .map(|n| n.switch_state)
            })
            .unwrap_or(0)
    }

    /// Outer Option marks a consumed interaction, even when no script is called.
    pub fn interact_mechanism(&self, layer: usize, position: &Vec3) -> Option<Option<u32>> {
        self.interact_with_mechanism(layer, position, None)
    }

    // 420cd0 chooses the nearest eligible actor before the radius check.
    // A larger, farther model must not win when the nearer one fails reach.
    pub(super) fn pal3_f_target(&self, layer: usize, position: &Vec3) -> Option<u16> {
        let facing = self.mechanism_player.borrow().as_ref().map(|(player, _)| {
            let transform = player.transform();
            let transform = transform.borrow();
            let matrix = transform.matrix();
            Vec3::new(-matrix[0][2], 0., -matrix[2][2])
        });
        let mechanisms = self.mechanisms.borrow();
        let mut nearest = None;
        let mut best = f32::INFINITY;
        for obj in mechanisms.iter().filter(|m| {
            // Opened chests still win selection. 425f40 rejects their
            // interaction without falling through to the next object.
            matches!(m.kind, 11 | 12 | 23 | 24 | 26 | 41)
                && m.accepts_f
                && m.active
                && !m.pickup_claimed()
                && m.state.remaining != 0
                && m.layer as usize == layer
        }) {
            let Some(entity) = self.get_root_object(obj.id.into()).filter(|e| e.visible()) else {
                continue;
            };
            let mut delta = Vec3::sub(&entity.transform().borrow().position(), position);
            delta.y = 0.;
            let d2 = delta.norm2();
            if d2 >= best
                || d2 > 435. * 435.
                || (d2 >= 96. * 96.
                    && !facing.is_some_and(|f| horizontal_facing_cosine(&f, &delta) > 0.87))
            {
                continue;
            }
            nearest = Some((obj.id, entity));
            best = d2;
        }
        let (id, entity) = nearest?;
        Self::in_interaction_range(&entity, best).then_some(id)
    }

    fn in_interaction_range(entity: &ComRc<IEntity>, distance_squared: f32) -> bool {
        let (width, depth) = Self::interaction_size(entity);
        let radius = width.hypot(depth) * 0.5;
        distance_squared <= 435. * 435. && distance_squared - radius * radius < 10000.
    }

    fn object_bounds(entity: &ComRc<IEntity>) -> Option<(Vec3, Vec3)> {
        cvd_entity::model_bounds(entity).or_else(|| Self::mechanism_bounds(entity))
    }

    fn interaction_size(entity: &ComRc<IEntity>) -> (f32, f32) {
        cvd_entity::source_size(entity).unwrap_or_else(|| {
            Self::object_bounds(entity)
                .map_or((0., 0.), |(min, max)| (max.x - min.x, max.z - min.z))
        })
    }

    // 425aa3 and 42f1be use the unrotated size of the oriented box.
    fn interaction_radius(entity: &ComRc<IEntity>) -> f32 {
        let (width, depth) = Self::interaction_size(entity);
        width.max(depth) * 0.5
    }

    fn object_radius(entity: &ComRc<IEntity>) -> f32 {
        Self::object_bounds(entity).map_or(0., |(min, max)| {
            let (min, max) = radiance::math::transform_aabb(
                [min.x, min.y, min.z],
                [max.x, max.y, max.z],
                entity.transform().borrow().matrix(),
            );
            (max[0] - min[0]).max(max[2] - min[2]) * 0.5
        })
    }

    fn chest_front(mechanism: &Mechanism, entity: &ComRc<IEntity>, center: Vec3) -> (Vec3, f32) {
        let (width, _) = Self::interaction_size(entity);
        let radius = width * 0.5 + 24.;
        let (sin, cos) = mechanism.rotation().to_radians().sin_cos();
        (Vec3::new(center.x - cos * radius, center.y, center.z + sin * radius), radius)
    }

    fn pointer_layer(&self, m: &Mechanism) -> usize {
        self.pointer_pickup_layers.get(&m.id).copied().unwrap_or(usize::from(m.layer))
    }

    fn interact_with_mechanism(
        &self,
        layer: usize,
        position: &Vec3,
        selected: Option<u16>,
    ) -> Option<Option<u32>> {
        if self.mechanism_input_locked() {
            return Some(None);
        }
        let native_f = self.asset_mgr.game() == crate::GameType::PAL3;
        // A pointer has already picked and approached one object. Keep its ID
        // through the normal pickup/chest jobs instead of reranking neighbours.
        let choice = if native_f {
            selected.or_else(|| self.pal3_f_target(layer, position))
        } else {
            None
        };
        let mut blocked_pickup = false;
        let reach = 200.;
        let mut mechanisms = self.mechanisms.borrow_mut();
        let mut candidates: Vec<_> = mechanisms
            .iter_mut()
            .filter_map(|mechanism| {
                let target_layer = if selected.is_some() {
                    self.pointer_layer(mechanism)
                } else {
                    usize::from(mechanism.layer)
                };
                if selected.is_some_and(|id| id != mechanism.id)
                    || !(matches!(mechanism.kind, 5 | 11 | 12 | 23 | 24 | 26 | 29 | 41)
                        || mechanism.can_interact_with_gate())
                    || target_layer != layer
                {
                    return None;
                }
                let object = self.get_root_object(mechanism.id as i32);
                let visible = object
                    .as_ref()
                    .map_or(mechanism.active, |entity| entity.visible());
                let anchor = object.map_or(mechanism.position, |entity| {
                    entity.transform().borrow().position()
                });
                let distance = Vec3::sub(position, &anchor).norm2();
                if native_f && (matches!(mechanism.kind, 11 | 12 | 23 | 24 | 26 | 41)
                    || (selected.is_none() && choice.is_some()))
                {
                    return (choice == Some(mechanism.id)).then_some((mechanism, distance));
                }
                let limit = if mechanism.kind == 31 { 100. } else { reach };
                (visible && distance < limit * limit).then_some((mechanism, distance))
            })
            .collect();
        // Only rerank loot. Keep the authored priority of switches and other mechanisms.
        let mut nearest_loot: Vec<_> = candidates
            .iter()
            .enumerate()
            .filter_map(|(index, (m, dist))| matches!(m.kind, 24 | 41).then_some((index, *dist)))
            .collect();
        nearest_loot.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut loot_order = nearest_loot.into_iter().map(|(index, _)| index);
        let order: Vec<_> = candidates.iter().enumerate().map(|(index, (m, _))| {
            if matches!(m.kind, 24 | 41) { loot_order.next().unwrap() } else { index }
        }).collect();
        for index in order {
            let mechanism = &mut *candidates[index].0;
            if mechanism.kind == 12 {
                self.begin_barrier(mechanism, *position);
                return Some(None);
            }
            if mechanism.kind == 11 {
                self.begin_crate_push(mechanism, *position);
                return Some(None);
            }
            if mechanism.kind == 31 {
                if mechanism.activate(true) == Activation::Started {
                    self.apply_mechanism_pose(mechanism, false);
                    log::info!("PAL3 opened gate {} in {}/{}", mechanism.id, self.name(), self.sub_name());
                    return Some(None);
                }
                continue;
            }
            mechanism.active = true;
            if mechanism.kind == 29 {
                if self.asset_mgr.game() == crate::GameType::PAL3
                    && self
                        .get_root_object(mechanism.id.into())
                        .is_some_and(|entity| cvd_entity::model_bounds(&entity).is_some())
                {
                    continue;
                }
                if mechanism.activate(false) != Activation::Interact {
                    continue;
                }
                if self.party_count.get() < mechanism.plate_requirement() {
                    self.mechanism_notices.borrow_mut().push("重量不够".into());
                    return Some(None);
                }
                let target = mechanism.state.action.as_ref().unwrap().position;
                if (position.x - target.x).hypot(position.z - target.z) > 36. {
                    continue;
                }
                let Some((player, _)) = self.mechanism_player.borrow().as_ref().cloned() else {
                    continue;
                };
                mechanism.begin_plate(player.name());
                return Some(mechanism.activation_proc());
            }
            if matches!(mechanism.kind, 24 | 41) {
                if mechanism.pickup_claimed() || mechanism.state.remaining == 0 {
                    continue;
                }
                let Some((player, _)) = self.mechanism_player.borrow().as_ref().cloned() else {
                    continue;
                };
                if let Some(proc_id) = mechanism.activation_proc().filter(|_| mechanism.kind == 24)
                {
                    mechanism.pickup_mut().unwrap().waiting_for_script = true;
                    #[cfg(target_os = "vita")]
                    log::info!("vita: pickup {} triggered script {proc_id}", mechanism.id);
                    return Some(Some(proc_id));
                }
                if native_f {
                    return self.begin_direct_pickup(mechanism, player.name(), *position);
                }
                let mut target = self.mechanism_approach_target(mechanism, position);
                target.y = self
                    .get_root_object(mechanism.id as i32)
                    .map_or(mechanism.position.y, |entity| {
                        entity.transform().borrow().position().y
                    });
                let Some(mut waypoints) = self.nav.pickup_route(layer, position, target) else {
                    blocked_pickup = true;
                    if selected.is_some() {
                        self.mechanism_notices.borrow_mut().push("走不到这件物品旁边。".into());
                    }
                    #[cfg(target_os = "vita")]
                    log::warn!("vita: no reachable stand position for pickup {}/{} #{}", self.name(), self.sub_name(), mechanism.id);
                    continue;
                };
                let target = waypoints.pop_back().unwrap_or(target);
                let pickup = mechanism.pickup_mut().unwrap();
                pickup.approach_waypoints = waypoints;
                pickup.interaction = Some(ApproachInteraction {
                    player: player.name(),
                    target,
                    direct_from: None,
                });
                #[cfg(target_os = "vita")]
                log::info!("vita: approaching pickup {}", mechanism.id);
                return Some(mechanism.activation_proc());
            }
            if mechanism.kind == 26 {
                if mechanism.state.remaining == 0
                    || !matches!(
                        mechanism.state.chest.as_ref().unwrap().phase,
                        ChestPhase::Closed
                    )
                {
                    continue;
                }
                let Some((player, _)) = self.mechanism_player.borrow().as_ref().cloned() else {
                    continue;
                };
                if Self::chest_role(&player.name()).is_none() {
                    continue;
                }
                let target = if native_f {
                    let entity = self.get_root_object(mechanism.id.into())?;
                    let center = entity.transform().borrow().position();
                    let (front, radius) = Self::chest_front(mechanism, &entity, center);
                    if Vec3::sub(&center, position).norm2() >= 600. * 600.
                        || !self
                            .nav
                            .chest_line_clear(layer, *position, front, mechanism.id)
                    {
                        self.mechanism_notices
                            .borrow_mut()
                            .push("走不到宝箱前。".into());
                        return Some(None);
                    }
                    if (position.x - center.x).hypot(position.z - center.z) < radius {
                        if position.x != center.x || position.z != center.z {
                            player
                                .transform()
                                .borrow_mut()
                                .look_at(&Vec3::new(center.x, position.y, center.z));
                        }
                        if let Some(controller) =
                            RoleController::get_role_controller(player.clone())
                        {
                            controller
                                .inner::<RoleController>()
                                .try_play_anim("c10", RoleAnimationRepeatMode::Repeat(1));
                        }
                        mechanism.state.chest.as_mut().unwrap().phase = ChestPhase::Action {
                            player: player.name(),
                            started: false,
                        };
                        return Some(None);
                    }
                    front
                } else {
                    self.mechanism_approach_target(mechanism, position)
                };
                mechanism.state.chest.as_mut().unwrap().phase =
                    ChestPhase::Approach(ApproachInteraction {
                        player: player.name(),
                        target,
                        direct_from: native_f.then_some(*position),
                    });
                return Some(None);
            }
            if mechanism.kind == 5 {
                if !mechanism.can_board() {
                    continue;
                }
                let Some((player, _)) = self.mechanism_player.borrow().as_ref().cloned() else {
                    continue;
                };
                let target = self
                    .get_root_object(mechanism.id as i32)
                    .map(|e| e.transform().borrow().position())
                    .unwrap_or(mechanism.position);
                if target.y - position.y > 40. {
                    continue;
                }
                let mut incoming = Vec3::sub(position, &target);
                incoming.y = 0.;
                let length = incoming.norm();
                if length > 0. {
                    incoming = Vec3::scalar_mul(1. / length, &incoming);
                }
                let state = mechanism
                    .state
                    .platform
                    .as_mut()
                    .unwrap()
                    .transport
                    .as_mut()
                    .unwrap();
                state.incoming = incoming;
                state.approach = Some(ApproachInteraction {
                    player: player.name(),
                    target,
                    direct_from: None,
                });
                state.phase = TransportPhase::Boarding;
                if mechanism.state.remaining != u8::MAX {
                    mechanism.state.remaining -= 1;
                }
                return Some(None);
            }
            match mechanism.activate(false) {
                Activation::Ignored => continue,
                Activation::Script(proc_id) => return Some(Some(proc_id)),
                Activation::Started => {
                    self.apply_mechanism_pose(mechanism, false);
                    return Some(None);
                }
                Activation::Interact => {
                    let player = self.mechanism_player.borrow();
                    let Some((player, _)) = player.as_ref() else {
                        continue;
                    };
                    let entity = self.get_root_object(mechanism.id as i32)?;
                    let to = entity.transform().borrow().position();
                    let radius = if native_f {
                        Self::interaction_radius(&entity)
                    } else {
                        Self::object_radius(&entity)
                    };
                    let direction = Vec3::sub(&to, position);
                    let distance = if native_f { direction.x.hypot(direction.z) } else { direction.norm() };
                    // A large model can surround the player. A negative
                    // approach would push them backwards off the path
                    // (M17/6 #5 and M17/9 #3). Use it from here instead.
                    let target = if distance > radius {
                        Vec3::add(
                            position,
                            &Vec3::scalar_mul((distance - radius) / distance, &direction),
                        )
                    } else {
                        *position
                    };
                    let direct = native_f && mechanism.flower_switch;
                    if direct && distance - radius >= 600. {
                        return Some(None);
                    }
                    mechanism.state.interaction = Some(SwitchInteraction {
                        player: player.name(),
                        target: Vec3::new(target.x, position.y, target.z),
                        direct_from: direct.then_some(*position),
                        phase: SwitchPhase::Approach,
                    });
                    let remaining = Vec3::sub(&target, position);
                    let near = if direct {
                        direction.x.hypot(direction.z) < radius + 24.
                    } else {
                        remaining.x.hypot(remaining.z) < 24.
                    };
                    if near {
                        mechanism.begin_switch_action();
                        if mechanism.flower_switch {
                            // Near: 425df2 requests c10 before the fanout.
                            self.update_switch_interaction(mechanism, 0.);
                            self.set_flowers_closed(mechanism.state.switched != 0);
                        }
                    }
                    return Some(None);
                }
            }
        }
        blocked_pickup.then_some(None)
    }

    fn mechanism_approach_target(&self, mechanism: &Mechanism, position: &Vec3) -> Vec3 {
        let Some(entity) = self.get_root_object(mechanism.id as i32) else {
            return mechanism.position;
        };
        let to = entity.transform().borrow().position();
        let radius = Self::object_radius(&entity);
        let direction = Vec3::sub(&to, position);
        let distance = direction.norm();
        if distance > 0. {
            let target = Vec3::add(
                position,
                &Vec3::scalar_mul(
                    (distance - radius - if mechanism.kind == 26 { 6. } else { 0. }).max(0.)
                        / distance,
                    &direction,
                ),
            );
            Vec3::new(target.x, position.y, target.z)
        } else {
            *position
        }
    }

    pub fn update_mechanisms(&self, delta_sec: f32) -> Vec<u32> {
        self.update_mechanisms_with_roll(delta_sec, || rand::random::<u16>() & 0x7fff)
    }

    fn update_mechanisms_with_roll(
        &self,
        delta_sec: f32,
        mut chest_roll: impl FnMut() -> u16,
    ) -> Vec<u32> {
        if let Some(Some(bee)) = self.bee.get() {
            bee.borrow_mut().update(delta_sec);
        }
        let mut procs = self.take_mechanism_procs();
        self.advance_flytrap(delta_sec);
        self.advance_well_lift(delta_sec);
        self.advance_rocks(delta_sec);
        if let Some(pid) = self.advance_flower(delta_sec.max(0.)) {
            procs.push(pid);
        }
        let mut links = vec![];
        let count = self.mechanisms.borrow().len();
        for index in 0..count {
            let mut objects = self.mechanisms.borrow_mut();
            let mechanism = &mut objects[index];
            if mechanism.kind == 12 {
                if mechanism.action_locked() {
                    self.advance_barrier(mechanism, delta_sec.max(0.));
                }
                continue;
            }
            if mechanism.kind == 11 {
                if mechanism.active && mechanism.action_locked()
                    && self.advance_crate(mechanism, delta_sec.max(0.))
                {
                    if let Some(pid) = mechanism.crate_proc() {
                        procs.push(pid);
                    }
                    if mechanism.mode() == 2 {
                        let (id, state) = (mechanism.id, mechanism.state.switched);
                        self.link_crate_gates(&mut objects, id, state);
                    }
                }
                continue;
            }
            if mechanism.kind == 30 && mechanism.state.native.as_ref().is_none_or(|n| n.movement.is_none()) {
                continue;
            }
            if mechanism.kind == 17 {
                // SCE 90 advances through advance_object_motion.
                continue;
            }
            if mechanism.kind == 28 {
                let ground = self
                    .nav
                    .point_at(mechanism.layer as usize, &mechanism.position)
                    .map(|p| p.height);
                mechanism.update_hazard(delta_sec, ground);
                self.apply_mechanism_pose(mechanism, false);
                continue;
            }
            if mechanism.kind == 33 {
                if !mechanism.action_locked() || !mechanism.active {
                    continue;
                }
                let action = mechanism.state.action.as_ref().unwrap();
                let player = self
                    .mechanism_player
                    .borrow()
                    .as_ref()
                    .filter(|(player, layer)| {
                        Some(player.name()) == action.player
                            && *layer == usize::from(mechanism.layer)
                    })
                    .map(|(player, _)| player.clone());
                let Some(player) = player else {
                    // Do not drag a replacement role onto the plate or lose a use.
                    let action = mechanism.state.action.as_mut().unwrap();
                    action.phase = ActionPhase::Idle;
                    action.player = None;
                    action.position = mechanism.position;
                    mechanism.state.height = mechanism.position.y;
                    if mechanism.state.remaining != u8::MAX {
                        mechanism.state.remaining += 1;
                    }
                    self.last_pressure_plate.set(None);
                    self.apply_mechanism_pose(mechanism, false);
                    continue;
                };
                let layer = usize::from(mechanism.layer);
                if action.phase == ActionPhase::Approach {
                    let step = self.advance_object_approach(
                        &player,
                        layer,
                        action.origin,
                        action.position,
                        delta_sec.max(0.),
                    );
                    if !matches!(step, PickupWalk::Moving) {
                        Self::idle_mechanism_role(player.clone());
                        mechanism.finish_plate_approach();
                    }
                } else {
                    let complete = mechanism.update(delta_sec, 0.);
                    self.apply_mechanism_pose(mechanism, complete);
                    if complete {
                        if let Some(pid) = mechanism.completion_proc() {
                            procs.push(pid);
                        }
                        if mechanism.target != u16::MAX {
                            links.push((
                                mechanism.target,
                                mechanism.kind,
                                mechanism.state.switched,
                            ));
                        }
                    }
                }
                let position = player.transform().borrow().position();
                if self.pressure_plate_at(layer, &position) == Some(mechanism.id) {
                    Self::carry_role(&player, mechanism.state.height + 1., mechanism.layer);
                }
                continue;
            }
            if mechanism.kind == 29
                && mechanism
                    .state
                    .action
                    .as_ref()
                    .is_some_and(|a| a.phase == ActionPhase::Approach)
            {
                if !mechanism.active {
                    continue;
                }
                let action = mechanism.state.action.as_ref().unwrap();
                let player = action.player.as_ref().and_then(|name| {
                    self.mechanism_player
                        .borrow()
                        .as_ref()
                        .filter(|(player, _)| player.name() == *name)
                        .map(|(player, _)| player.clone())
                });
                if let Some(player) = player {
                    let step = if self.asset_mgr.game() == crate::GameType::PAL3
                        && self.pressure_plate_at(mechanism.layer as usize, &action.position)
                            == Some(mechanism.id)
                    {
                        self.advance_object_approach(
                            &player,
                            mechanism.layer as usize,
                            action.origin,
                            action.position,
                            delta_sec.max(0.),
                        )
                    } else {
                        self.walk_pickup_to(
                            &player,
                            mechanism.layer as usize,
                            &action.position,
                            delta_sec.max(0.),
                        )
                    };
                    let position = player.transform().borrow().position();
                    if self.pressure_plate_at(mechanism.layer as usize, &position)
                        == Some(mechanism.id)
                    {
                        Self::carry_role(&player, mechanism.state.height + 25., mechanism.layer);
                    }
                    match step {
                        PickupWalk::Moving => continue,
                        PickupWalk::Blocked => {
                            if let Some(controller) = RoleController::get_role_controller(player) {
                                controller.inner::<RoleController>().idle();
                            }
                            let action = mechanism.state.action.as_mut().unwrap();
                            action.phase = ActionPhase::Idle;
                            action.player = None;
                        }
                        PickupWalk::Arrived => {
                            if let Some(controller) = RoleController::get_role_controller(player) {
                                controller.inner::<RoleController>().idle();
                            }
                            mechanism.finish_plate_approach();
                            self.mechanism_sounds
                                .borrow_mut()
                                .push(mechanism.action_sound(true).into());
                        }
                    }
                } else {
                    let action = mechanism.state.action.as_mut().unwrap();
                    action.phase = ActionPhase::Idle;
                    action.player = None;
                }
                self.apply_mechanism_pose(mechanism, false);
                continue;
            }
            if matches!(mechanism.kind, 24 | 41) {
                self.update_pickup(mechanism, delta_sec.max(0.));
                self.apply_mechanism_pose(mechanism, false);
                continue;
            }
            if mechanism.kind == 26 {
                self.update_chest(mechanism, delta_sec.max(0.), &mut chest_roll);
                self.apply_mechanism_pose(mechanism, false);
                continue;
            }
            if mechanism.kind == 5 {
                self.update_transport(mechanism, delta_sec.max(0.));
                self.apply_mechanism_pose(mechanism, false);
                continue;
            }
            if mechanism.kind == 22 && !mechanism.active {
                continue;
            }
            if mechanism.kind == 22 && mechanism.finish_platform_wait(delta_sec) {
                // Each job 21 restores follow, even if another wait is active.
                self.platform_camera.set(None);
            }
            if mechanism.kind == 22 || mechanism.state.native.is_some() {
                self.apply_mechanism_pose(mechanism, mechanism.pose_at_end());
            }
            self.capture_platform_rider(mechanism);
            self.update_switch_interaction(mechanism, delta_sec.max(0.));
            let animating = mechanism.animation_time().is_some();
            // An action may enter Animating before its first time sample.
            let duration = if animating || mechanism.state.action.as_ref()
                .is_some_and(|a| a.phase == ActionPhase::Animating)
            {
                self.get_root_object(mechanism.id as i32)
                    .map(|e| cvd_entity::animation_duration(&e))
                    .unwrap_or(0.)
            } else {
                0.
            };
            let completed = mechanism.update(delta_sec, duration);
            if mechanism.kind == 29 && animating && mechanism.state.animation_time.is_none() {
                self.mechanism_sounds
                    .borrow_mut()
                    .push(mechanism.action_sound(false).into());
            }
            if mechanism.kind == 22
                || mechanism.state.native.is_some()
                || mechanism.state.action.is_some()
                || animating
            {
                self.apply_mechanism_pose(mechanism, completed);
            }
            if completed {
                if mechanism.flower_switch {
                    self.refresh_flower_switch();
                }
                if let Some(platform) = &mut mechanism.state.platform {
                    if let Some(name) = platform.rider.take() {
                        if let Some(player) = self.mechanism_role(&name) {
                            Self::carry_role(&player, mechanism.state.height, mechanism.layer);
                        }
                    }
                    platform.boarding_pending = false;
                }
                if let Some(interaction) = mechanism.state.interaction.take() {
                    if let Some(player) = self.mechanism_role(&interaction.player) {
                        if let Some(controller) = RoleController::get_role_controller(player) {
                            controller.inner::<RoleController>().idle();
                        }
                    }
                }
                if let Some(proc_id) = mechanism.completion_proc() {
                    procs.push(proc_id);
                }
                if mechanism.target != u16::MAX {
                    if matches!(mechanism.kind, 29 | 22 | 34) {
                        // 420150 traverses in SCN order. A following object
                        // receives this tick, an earlier object has to wait.
                        let target = mechanism.target;
                        drop(objects);
                        self.trigger_mechanism(target);
                        continue;
                    }
                    links.push((mechanism.target, mechanism.kind, mechanism.state.switched));
                }
            }
            if let Some(name) = mechanism
                .state
                .platform
                .as_ref()
                .and_then(|p| p.rider.as_ref())
            {
                if let Some(player) = self.mechanism_role(name) {
                    Self::carry_role(&player, mechanism.state.height, mechanism.layer);
                }
            }
        }
        self.sync_platform_objects();
        // Start links after releasing the state borrow; cycles advance at most once per tick.
        for (target, source_kind, switched) in links {
            if source_kind == 23 {
                let mut mechanisms = self.mechanisms.borrow_mut();
                if let Some(target) = mechanisms
                    .iter_mut()
                    .find(|m| m.id == target && m.kind == 5)
                {
                    target.set_transport_switch(switched);
                    self.apply_mechanism_pose(target, false);
                    continue;
                }
            }
            self.trigger_mechanism(target);
        }
        procs.extend(self.take_mechanism_procs());
        procs
    }

    pub fn update_hazard_damage(&self, delta_sec: f32, cooldown: &mut f32) -> Option<f32> {
        *cooldown += delta_sec.max(0.);
        if *cooldown <= 1.2 {
            return None;
        }
        let player = self.mechanism_player.borrow();
        let (player, layer) = player.as_ref()?;
        let bounds = RoleController::get_role_controller(player.clone())
            .and_then(|c| c.inner::<RoleController>().collision_bounds())
            .or_else(|| Self::mechanism_bounds(player))?;
        let actor = OrientedBox::from_bounds(
            bounds.0,
            bounds.1,
            player.transform().borrow().matrix(),
            0.6,
        );
        if self.hit_flying_rock(player, *layer, &actor) {
            *cooldown = 0.;
            return Some(0.05);
        }
        for mechanism in self.mechanisms.borrow().iter() {
            let Some(fraction) = mechanism.hazard_damage() else {
                continue;
            };
            let Some(entity) = self.get_root_object(mechanism.id as i32) else {
                continue;
            };
            let bounds = {
                let mut cache = self.hazard_bounds.borrow_mut();
                if let Some(&bounds) = cache.get(&mechanism.id) {
                    Some(bounds)
                } else {
                    let bounds = Self::mechanism_bounds(&entity);
                    if let Some(bounds) = bounds {
                        cache.insert(mechanism.id, bounds);
                    }
                    bounds
                }
            };
            let Some((min, max)) = bounds else { continue };
            let mut transform = entity.transform().borrow().clone();
            if let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == mechanism.id) {
                if node.pitch() != 0. {
                    // Native 0x429ee0: collision uses pitch even when drawing omits it.
                    transform
                        .clear_rotation()
                        .rotate_axis_angle_local(&Vec3::UP, node.rotation.to_radians())
                        .rotate_axis_angle_local(&Vec3::new(1., 0., 0.), node.pitch().to_radians())
                        .rotate_axis_angle_local(
                            &Vec3::new(0., 0., 1.),
                            mechanism
                                .state
                                .hazard
                                .as_ref()
                                .map(|h| h.swing)
                                .unwrap_or(0.)
                                .to_radians(),
                        );
                }
            }
            let hazard = OrientedBox::from_bounds(min, max, transform.matrix(), 1.);
            if actor.intersects(&hazard) {
                *cooldown = 0.;
                return Some(fraction);
            }
        }
        None
    }

    // 417ac0 -> 424c20 after the input-specific object selection. The PC
    // F and pointer paths have different layer checks before this point.
    fn begin_direct_pickup(
        &self,
        mechanism: &mut Mechanism,
        player: String,
        from: Vec3,
    ) -> Option<Option<u32>> {
        let target = self
            .get_root_object(mechanism.id.into())?
            .transform()
            .borrow()
            .position();
        let pickup = mechanism.pickup_mut()?;
        pickup.approach_waypoints.clear();
        pickup.interaction = Some(ApproachInteraction {
            player,
            target,
            direct_from: Some(from),
        });
        Some(mechanism.activation_proc())
    }

    fn update_pickup(&self, mechanism: &mut Mechanism, delta_sec: f32) {
        if mechanism.pickup_claimed() {
            return;
        }
        let duration = if mechanism.kind == 41 {
            self.get_root_object(mechanism.id as i32)
                .map(|entity| cvd_entity::animation_duration(&entity))
                .unwrap_or(0.)
        } else {
            0.
        };
        if mechanism.kind == 41
            && let Some(time) = mechanism.state.animation_time
        {
            let time = time + f64::from(delta_sec.max(0.) * 2.);
            mechanism.state.animation_time = Some(time.min(f64::from(duration)));
            if time >= f64::from(duration) {
                self.claim_pickup(mechanism);
            }
            return;
        }
        if mechanism.pickup().is_some_and(|p| p.waiting_for_script) {
            if !self.mechanism_script_running.get() {
                self.claim_pickup(mechanism);
            }
            return;
        }
        let interaction = mechanism.pickup().and_then(|p| p.interaction.clone());
        let Some(interaction) = interaction else {
            return;
        };
        let actor = self
            .mechanism_player
            .borrow()
            .as_ref()
            .filter(|(player, _)| player.name() == interaction.player)
            .and_then(|(_, layer)| {
                self.mechanism_role(&interaction.player)
                    .map(|role| (role, *layer))
            });
        let Some((player, player_layer)) = actor else {
            let pickup = mechanism.pickup_mut().unwrap();
            pickup.interaction = None;
            pickup.approach_waypoints.clear();
            return;
        };
        if let Some(from) = interaction.direct_from {
            // 411f60 uses the actor's NAV. A PC pointer can select a pickup
            // on another layer, for example M08/1a #37. F still checks layers.
            let step = self.advance_object_approach(
                &player,
                player_layer,
                from,
                interaction.target,
                delta_sec,
            );
            if matches!(step, PickupWalk::Moving) {
                return;
            }
            let pos = player.transform().borrow().position();
            Self::idle_mechanism_role(player);
            // A blocked step ends the walk. Job 19 checks the remaining
            // horizontal gap to the item's transformed bounds (42e6a0).
            let radius = self
                .get_root_object(mechanism.id.into())
                .map_or(0., |entity| Self::interaction_radius(&entity));
            let gap = (pos.x - interaction.target.x).hypot(pos.z - interaction.target.z) - radius;
            if gap > PICKUP_REACH {
                mechanism.pickup_mut().unwrap().interaction = None;
                self.mechanism_notices
                    .borrow_mut()
                    .push("走不到这件物品旁边。".into());
                return;
            }
            self.finish_pickup_approach(mechanism, duration);
            return;
        }
        if let Some(playback) = mechanism.pickup().and_then(|p| p.pose_playback) {
            if let Some(controller) = RoleController::get_role_controller(player) {
                let controller = controller.inner::<RoleController>();
                if controller.playback_id() == playback && controller.state() == RoleState::PlayingAnimation {
                    return;
                }
                controller.idle();
            }
            self.finish_pickup_approach(mechanism, duration);
            return;
        }
        let waypoint = mechanism
            .pickup()
            .and_then(|pickup| pickup.approach_waypoints.front().copied())
            .unwrap_or(interaction.target);
        match self.walk_pickup_to(
            &player,
            mechanism.layer as usize,
            &waypoint,
            delta_sec,
        ) {
            PickupWalk::Moving => {}
            PickupWalk::Blocked => {
                let pickup = mechanism.pickup_mut().unwrap();
                pickup.interaction = None;
                pickup.approach_waypoints.clear();
                #[cfg(target_os = "vita")]
                log::warn!("vita: path to pickup {} is blocked", mechanism.id);
                if let Some(controller) = RoleController::get_role_controller(player) {
                    controller.inner::<RoleController>().idle();
                }
            }
            PickupWalk::Arrived => {
                if mechanism.pickup_mut().unwrap().approach_waypoints.pop_front().is_some() {
                    return;
                }
                if let Some(entity) = self.get_root_object(mechanism.id as i32) {
                    let item = entity.transform().borrow().position();
                    let from = player.transform().borrow().position();
                    if (item.x - from.x).hypot(item.z - from.z) > 0.01 {
                        player.transform().borrow_mut().look_at(&Vec3::new(item.x, from.y, item.z));
                    }
                }
                if let Some(controller) = RoleController::get_role_controller(player) {
                    let controller = controller.inner::<RoleController>();
                    if controller.try_play_anim("c07", RoleAnimationRepeatMode::Repeat(1)) {
                        mechanism.pickup_mut().unwrap().pose_playback = Some(controller.playback_id());
                        return;
                    }
                    controller.idle();
                }
                self.finish_pickup_approach(mechanism, duration);
            }
        }
    }

    fn finish_pickup_approach(&self, mechanism: &mut Mechanism, duration: f32) {
        if mechanism.kind == 41 {
            self.mechanism_sounds.borrow_mut().push(mechanism.action_sound(false).into());
            if duration > 0. {
                mechanism.state.animation_time = Some(0.);
                return;
            }
        }
        self.claim_pickup(mechanism);
    }

    fn claim_pickup(&self, mechanism: &mut Mechanism) {
        if mechanism.claim_pickup() {
            if let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == mechanism.id) {
                self.pickup_rewards.borrow_mut().push((
                    node.ladder_nav_coord1.0,
                    if mechanism.kind == 24 && !matches!(node.ladder_nav_coord1.1, 0 | 1) {
                        node.ladder_nav_coord1.1
                    } else {
                        node.ladder_nav_coord2.0
                    },
                ));
            }
        }
    }

    fn chest_role(name: &str) -> Option<usize> {
        name.strip_prefix("ROLE_")?
            .parse()
            .ok()
            .filter(|&id| id < 5)
    }

    fn update_chest(&self, mechanism: &mut Mechanism, delta_sec: f32, roll: impl FnOnce() -> u16) {
        let mut chest = mechanism.state.chest.take().unwrap();
        let phase = std::mem::replace(&mut chest.phase, ChestPhase::Closed);
        chest.phase = match phase {
            ChestPhase::Approach(interaction) => {
                if let Some(player) = self.controlled_mechanism_role(&interaction.player) {
                    let step = if let Some(from) = interaction.direct_from {
                        self.advance_object_approach(
                            &player,
                            mechanism.layer as usize,
                            from,
                            interaction.target,
                            delta_sec,
                        )
                    } else {
                        self.walk_pickup_to(
                            &player,
                            mechanism.layer as usize,
                            &interaction.target,
                            delta_sec,
                        )
                    };
                    match step {
                        PickupWalk::Moving => ChestPhase::Approach(interaction),
                        PickupWalk::Blocked if interaction.direct_from.is_none() => {
                            Self::idle_mechanism_role(player);
                            ChestPhase::Closed
                        }
                        // 42f6e7 ends job 2 on contact, including when the
                        // chest's own footprint covers the front cell.
                        PickupWalk::Blocked | PickupWalk::Arrived => {
                            Self::idle_mechanism_role(player.clone());
                            let position = player.transform().borrow().position();
                            let to = self
                                .get_root_object(mechanism.id as i32)
                                .map(|e| e.transform().borrow().position())
                                .unwrap_or(mechanism.position);
                            if position.x != to.x || position.z != to.z {
                                player
                                    .transform()
                                    .borrow_mut()
                                    .look_at(&Vec3::new(to.x, position.y, to.z));
                            }
                            // A direct walk starts c07 on the arrival tick.
                            let started = interaction.direct_from.is_some()
                                && RoleController::get_role_controller(player).is_some_and(
                                    |controller| {
                                        let controller = controller.inner::<RoleController>();
                                        controller.is_active()
                                            && controller.try_play_anim(
                                                "c07",
                                                RoleAnimationRepeatMode::Repeat(1),
                                            )
                                    },
                                );
                            ChestPhase::Action {
                                player: interaction.player,
                                started,
                            }
                        }
                    }
                } else {
                    ChestPhase::Closed
                }
            }
            ChestPhase::Action {
                player: name,
                started,
            } => {
                if let Some(player) = self.controlled_mechanism_role(&name) {
                    let playing = RoleController::get_role_controller(player.clone()).is_some_and(
                        |controller| {
                            let controller = controller.inner::<RoleController>();
                            if !controller.is_active() {
                                false
                            } else if !started {
                                controller.try_play_anim("c07", RoleAnimationRepeatMode::Repeat(1))
                            } else {
                                matches!(
                                    controller.state(),
                                    RoleState::PlayingAnimation | RoleState::AnimationHolding
                                )
                            }
                        },
                    );
                    if playing {
                        ChestPhase::Action {
                            player: name,
                            started: true,
                        }
                    } else {
                        Self::idle_mechanism_role(player);
                        let role = Self::chest_role(&name).unwrap();
                        let node = self
                            .scn_file
                            .nodes
                            .iter()
                            .find(|n| n.index == mechanism.id)
                            .unwrap();
                        let opened = chest.try_open((node.nav_layer >> 8) as usize, role, roll());
                        self.mechanism_sounds
                            .borrow_mut()
                            .push(mechanism.action_sound(opened).into());
                        if opened || chest.attempts >= 3 {
                            if !opened {
                                self.mechanism_notices
                                    .borrow_mut()
                                    .push("连续三次没有打开,宝箱被破坏了...".into());
                                self.mechanism_sounds
                                    .borrow_mut()
                                    .push(mechanism.action_sound(false).into());
                            }
                            ChestPhase::Opening {
                                role: role as i32,
                                elapsed: 0.,
                            }
                        } else {
                            self.mechanism_notices
                                .borrow_mut()
                                .push("没能打开宝箱".into());
                            ChestPhase::Closed
                        }
                    }
                } else {
                    if let Some(player) = self.mechanism_role(&name) {
                        Self::idle_mechanism_role(player);
                    }
                    ChestPhase::Closed
                }
            }
            ChestPhase::Opening { role, elapsed } => {
                let duration = self
                    .get_root_object(mechanism.id as i32)
                    .map(|e| cvd_entity::animation_duration(&e))
                    .unwrap_or(0.);
                let elapsed = elapsed + f64::from(delta_sec.max(0.) * 2.);
                if elapsed >= f64::from(duration) {
                    if chest.attempts < 3 {
                        if let Some(node) =
                            self.scn_file.nodes.iter().find(|n| n.index == mechanism.id)
                        {
                            self.pickup_rewards.borrow_mut().extend(
                                node.chest_items()
                                    .into_iter()
                                    .filter(|&id| id != 0)
                                    .map(|id| (id, 0)),
                            );
                        }
                    } else if role != 0 {
                        self.mechanism_sounds.borrow_mut().push("wa048".into());
                    }
                    self.chest_rewards.borrow_mut().push(chest.reward(role));
                    ChestPhase::Opened
                } else {
                    ChestPhase::Opening { role, elapsed }
                }
            }
            phase => phase,
        };
        mechanism.state.chest = Some(chest);
    }

    fn controlled_mechanism_role(&self, name: &str) -> Option<ComRc<IEntity>> {
        self.mechanism_player
            .borrow()
            .as_ref()
            .filter(|(player, _)| player.name() == name)
            .and_then(|_| self.mechanism_role(name))
    }

    fn idle_mechanism_role(player: ComRc<IEntity>) {
        if let Some(controller) = RoleController::get_role_controller(player) {
            controller.inner::<RoleController>().idle();
        }
    }

    fn replace_broken_chest(&self, mechanism: &Mechanism) {
        let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == mechanism.id) else {
            return;
        };
        let Some(digit) = node
            .name
            .len()
            .checked_sub(5)
            .and_then(|i| node.name.as_bytes().get(i))
            .filter(|b| b.is_ascii_digit())
        else {
            return;
        };
        let Some(entity) = self.asset_mgr.load_object_item_cvd(
            &format!("wz20_{}.cvd", char::from(*digit)),
            mechanism.id,
            mechanism.active,
        ) else {
            return;
        };
        Self::apply_position_rotation(
            entity.clone(),
            &node.position,
            node.rotation.to_radians(),
            node.rendered_pitch().to_radians(),
        );
        cvd_entity::configure_scene_materials(
            &entity,
            &self.scene.lighting(),
            &self.cpk_name,
            self.scn_file.is_night,
        );
        self.scene.remove_entities_by_name(&entity.name());
        self.scene.add_entity(entity);
    }

    fn update_transport(&self, mechanism: &mut Mechanism, delta_sec: f32) {
        let Some(path) = mechanism.path().cloned() else {
            return;
        };
        let Some(mut state) = mechanism.take_transport() else {
            return;
        };
        if let Some(name) = state.rider.as_ref() {
            let controlled = self
                .mechanism_player
                .borrow()
                .as_ref()
                .is_some_and(|(player, _)| player.name() == *name);
            if !controlled || self.mechanism_role(name).is_none() {
                state.rider = None;
                if state.phase == TransportPhase::Disembarking {
                    state.exit = None;
                    state.phase = if state.distance >= path.total() {
                        TransportPhase::End
                    } else {
                        TransportPhase::Start
                    };
                }
            }
        }
        match state.phase {
            TransportPhase::Start | TransportPhase::End => {}
            TransportPhase::Boarding => {
                let Some(approach) = state.approach.clone() else {
                    state.phase = TransportPhase::Start;
                    mechanism.put_transport(state);
                    return;
                };
                if self
                    .mechanism_player
                    .borrow()
                    .as_ref()
                    .is_none_or(|(player, _)| player.name() != approach.player)
                {
                    state.approach = None;
                    state.rider = None;
                    state.phase = if state.distance >= path.total() {
                        TransportPhase::End
                    } else {
                        TransportPhase::Start
                    };
                    mechanism.put_transport(state);
                    return;
                }
                let Some(player) = self.mechanism_role(&approach.player) else {
                    state.approach = None;
                    state.rider = None;
                    state.phase = if state.distance >= path.total() {
                        TransportPhase::End
                    } else {
                        TransportPhase::Start
                    };
                    mechanism.put_transport(state);
                    return;
                };
                if self.walk_role_to(
                    &player,
                    mechanism.layer as usize,
                    &approach.target,
                    delta_sec,
                ) {
                    state.rider = Some(approach.player);
                    state.approach = None;
                    if mechanism.mode() == 1 {
                        state.phase = TransportPhase::Select;
                    } else if state.distance >= path.total() {
                        state.phase = TransportPhase::Return;
                    } else {
                        state.phase = TransportPhase::Outbound;
                    }
                }
            }
            TransportPhase::Outbound | TransportPhase::Return => {
                let outbound = state.phase == TransportPhase::Outbound;
                let step = 100. * delta_sec;
                state.distance += if outbound { step } else { -step };
                let arrived = if outbound {
                    state.distance > path.total()
                } else {
                    state.distance < 0.
                };
                state.distance = state.distance.clamp(0., path.total());
                let (position, tangent) = path.point(state.distance);
                state.position = position;
                self.carry_transport_rider(&state, mechanism.layer, &position, &tangent, outbound);
                if arrived {
                    let travel = if outbound {
                        tangent
                    } else {
                        Vec3::scalar_mul(-1., &tangent)
                    };
                    let exit = Vec3::add(&position, &Vec3::scalar_mul(96., &travel));
                    if self.valid_transport_exit(mechanism.layer as usize, &exit) {
                        state.exit = Some(exit);
                        state.phase = TransportPhase::Disembarking;
                    } else if outbound {
                        state.phase = TransportPhase::Return;
                        state.distance = path.total();
                    } else {
                        state.phase = TransportPhase::Outbound;
                        state.distance = 0.;
                    }
                }
            }
            TransportPhase::Disembarking => {
                let Some(name) = state.rider.clone() else {
                    state.phase = if state.distance >= path.total() {
                        TransportPhase::End
                    } else {
                        TransportPhase::Start
                    };
                    mechanism.put_transport(state);
                    return;
                };
                let Some(player) = self.mechanism_role(&name) else {
                    state.rider = None;
                    state.exit = None;
                    state.phase = if state.distance >= path.total() {
                        TransportPhase::End
                    } else {
                        TransportPhase::Start
                    };
                    mechanism.put_transport(state);
                    return;
                };
                if self.walk_role_to(
                    &player,
                    mechanism.layer as usize,
                    &state.exit.unwrap(),
                    delta_sec,
                ) {
                    state.rider = None;
                    state.exit = None;
                    state.phase = if state.distance >= path.total() {
                        TransportPhase::End
                    } else {
                        TransportPhase::Start
                    };
                    if let Some(controller) = RoleController::get_role_controller(player) {
                        controller.inner::<RoleController>().idle();
                    }
                }
            }
            TransportPhase::Select => {
                let points = path.points();
                let index = state.waypoint.min(points.len() - 1);
                let direction = if index == 0 {
                    1
                } else if index + 1 == points.len() {
                    -1
                } else {
                    let toward = |next: usize| {
                        let mut value = Vec3::sub(&points[next], &points[index]);
                        value.y = 0.;
                        let length = value.norm();
                        if length > 0. {
                            Vec3::scalar_mul(1. / length, &value)
                        } else {
                            value
                        }
                    };
                    let previous = toward(index - 1);
                    let next = toward(index + 1);
                    let previous_dot =
                        previous.x * state.incoming.x + previous.z * state.incoming.z;
                    let next_dot = next.x * state.incoming.x + next.z * state.incoming.z;
                    if previous_dot > next_dot { -1 } else { 1 }
                };
                state.waypoint = index;
                state.start_segment(points, direction);
            }
            TransportPhase::Segment => {
                let points = path.points();
                let from = state.waypoint;
                let to = (from as isize + state.direction as isize) as usize;
                state.elapsed = (state.elapsed + delta_sec).min(state.duration);
                let fraction = if state.duration > 0. {
                    state.elapsed / state.duration
                } else {
                    1.
                };
                let position = Vec3::add(
                    &points[from],
                    &Vec3::scalar_mul(fraction, &Vec3::sub(&points[to], &points[from])),
                );
                state.position = position;
                let tangent = Vec3::sub(&points[to], &points[from]);
                self.carry_transport_rider(&state, mechanism.layer, &position, &tangent, true);
                if state.elapsed >= state.duration {
                    state.waypoint = to;
                    let end = to + 1 == points.len();
                    state.distance = if end { path.total() } else { 0. };
                    let exit = self.segment_exit(mechanism.layer as usize, position, tangent);
                    if exit.is_some() || end || to == 0 {
                        // A path with no bank even at its endpoint must stop
                        // on its own floor, never oscillate under input lock.
                        state.exit = Some(exit.unwrap_or(position));
                        state.phase = TransportPhase::Disembarking;
                    } else {
                        // An offshore turn is not a new boarding decision.
                        // Reusing the old approach vector here reverses the
                        // shuttle indefinitely between two adjacent knots.
                        state.start_segment(points, state.direction);
                    }
                }
            }
        }
        mechanism.put_transport(state);
    }

    fn carry_transport_rider(
        &self,
        state: &super::mechanism::TransportState,
        layer: u16,
        position: &Vec3,
        tangent: &Vec3,
        forward: bool,
    ) {
        let Some(name) = &state.rider else {
            return;
        };
        let Some(player) = self.mechanism_role(name) else {
            return;
        };
        Self::carry_role(&player, position.y, layer);
        player.transform().borrow_mut().set_position(position);
        let facing = if forward {
            *tangent
        } else {
            Vec3::scalar_mul(-1., tangent)
        };
        if facing.x != 0. || facing.z != 0. {
            player
                .transform()
                .borrow_mut()
                .look_at(&Vec3::add(position, &facing));
        }
    }

    fn segment_exit(&self, layer: usize, position: Vec3, tangent: Vec3) -> Option<Vec3> {
        let length = tangent.x.hypot(tangent.z);
        if length <= f32::EPSILON {
            return None;
        }
        let step = Vec3::scalar_mul(12. / length, &tangent);
        // Only advance along the incoming segment. A different island or
        // the return side of this corner can be closer than the right bank.
        for i in 1..=(DOCK_REACH / 12.) as u32 {
            let mut at = Vec3::add(&position, &Vec3::scalar_mul(i as f32, &step));
            let point = self.nav.point_at(layer, &at)?;
            if point.distance_to_border != 0 {
                at.y = point.height;
                return ((at.y - position.y).abs() <= 40.).then_some(at);
            }
        }
        None
    }

    fn valid_transport_exit(&self, layer: usize, position: &Vec3) -> bool {
        self.nav
            .point_at(layer, position)
            .is_some_and(|point| point.distance_to_border != 0)
    }

    fn walk_role_to(
        &self,
        player: &ComRc<IEntity>,
        layer: usize,
        target: &Vec3,
        delta_sec: f32,
    ) -> bool {
        let mut position = player.transform().borrow().position();
        let remain = Vec3::sub(target, &position);
        let distance = remain.x.hypot(remain.z);
        let step = 100. * delta_sec;
        if distance > 0. {
            let amount = step.min(distance);
            position.x += remain.x * amount / distance;
            position.z += remain.z * amount / distance;
            if let Some(point) = self.nav.point_at(layer, &position) {
                position.y = point.height;
            }
            let transform = player.transform();
            transform
                .borrow_mut()
                .look_at(target)
                .set_position(&position);
            if let Some(controller) = RoleController::get_role_controller(player.clone()) {
                controller.inner::<RoleController>().walk();
            }
        }
        distance <= step
    }

    fn walk_pickup_to(
        &self,
        player: &ComRc<IEntity>,
        layer: usize,
        target: &Vec3,
        delta_sec: f32,
    ) -> PickupWalk {
        if self.nav.nav_file.maps.get(layer).is_none() {
            return if self.walk_role_to(player, layer, target, delta_sec) {
                PickupWalk::Arrived
            } else {
                PickupWalk::Moving
            };
        }
        let position = player.transform().borrow().position();
        let remain = Vec3::sub(target, &position);
        let distance = remain.x.hypot(remain.z);
        if distance == 0. {
            return PickupWalk::Arrived;
        }
        let amount = (100. * delta_sec).min(distance);
        let mut next = Vec3::add(&position, &Vec3::scalar_mul(amount / distance, &remain));
        let Some(height) = self.nav.walkable_segment_height(layer, &position, &next) else {
            return PickupWalk::Blocked;
        };
        next.y = height;
        let transform = player.transform();
        transform
            .borrow_mut()
            .look_at(target)
            .set_position(&next);
        if let Some(controller) = RoleController::get_role_controller(player.clone()) {
            controller.inner::<RoleController>().walk();
        }
        if distance <= amount {
            PickupWalk::Arrived
        } else {
            PickupWalk::Moving
        }
    }

    fn carry_role(player: &ComRc<IEntity>, height: f32, layer: u16) {
        let transform = player.transform();
        let mut position = {
            let transform = transform.borrow();
            transform.position()
        };
        position.y = height;
        transform.borrow_mut().set_position(&position);
        if let Some(controller) = RoleController::get_role_controller(player.clone()) {
            controller
                .inner::<RoleController>()
                .set_nav_layer(layer as usize);
        }
    }

    fn update_switch_interaction(&self, mechanism: &mut Mechanism, delta_sec: f32) {
        let Some(interaction) = mechanism.state.interaction.as_ref() else {
            return;
        };
        let Some(player) = self.mechanism_role(&interaction.player) else {
            // Scene changes/removal must not leave the interaction lock latched.
            mechanism.state.interaction = None;
            return;
        };
        let controller = RoleController::get_role_controller(player.clone());
        match interaction.phase {
            SwitchPhase::Approach => {
                if let Some(from) = interaction.direct_from {
                    let step = self.advance_object_approach(
                        &player,
                        mechanism.layer.into(),
                        from,
                        interaction.target,
                        delta_sec,
                    );
                    if matches!(step, PickupWalk::Moving) {
                        return;
                    }
                    let pos = player.transform().borrow().position();
                    Self::idle_mechanism_role(player);
                    let radius = self
                        .get_root_object(mechanism.id.into())
                        .map_or(0., |e| Self::interaction_radius(&e));
                    let center = mechanism.position;
                    if (pos.x - center.x).hypot(pos.z - center.z) - radius > 108. {
                        mechanism.state.interaction = None;
                        self.mechanism_notices
                            .borrow_mut()
                            .push("走不到机关旁边。".into());
                        return;
                    }
                    // Far: 42925a flips on arrival, c10 runs next tick.
                    mechanism.begin_switch_action();
                    if mechanism.flower_switch {
                        self.set_flowers_closed(mechanism.state.switched != 0);
                    }
                    return;
                }
                let mut position = player.transform().borrow().position();
                let remain = Vec3::sub(&interaction.target, &position);
                let distance = (remain.x * remain.x + remain.z * remain.z).sqrt();
                // Original basedata/scene.txt: PWalkSpeed=100.
                let step = 100. * delta_sec;
                let mut arrived = distance <= step;
                if distance > 0. {
                    let step = step.min(distance);
                    let next = Vec3::new(
                        position.x + remain.x * step / distance,
                        position.y,
                        position.z + remain.z * step / distance,
                    );
                    let layer = usize::from(mechanism.layer);
                    if self.nav.native && layer < self.nav.layer_count() {
                        // Approach is already in interaction range. Stop at
                        // the last safe point if the model is over a void.
                        if let Some(p) = self.nav.switch_step(layer, position, next) {
                            position = p;
                        } else {
                            arrived = true;
                        }
                    } else {
                        position = next;
                        if let Some(point) = self.nav.point_at(layer, &position) {
                            position.y = point.height;
                        }
                    }
                    if let Some(controller) = &controller {
                        controller.inner::<RoleController>().walk();
                    }
                }
                let to = self
                    .get_root_object(mechanism.id as i32)
                    .map(|e| e.transform().borrow().position())
                    .unwrap_or(mechanism.position);
                let transform = player.transform();
                let mut transform = transform.borrow_mut();
                transform.set_position(&position);
                if to.x != position.x || to.z != position.z {
                    transform.look_at(&Vec3::new(to.x, position.y, to.z));
                }
                if arrived {
                    mechanism.begin_switch_action();
                    if mechanism.flower_switch {
                        self.set_flowers_closed(mechanism.state.switched != 0);
                    }
                }
            }
            SwitchPhase::Action { started } => {
                let position = player.transform().borrow().position();
                let to = self
                    .get_root_object(mechanism.id as i32)
                    .map(|e| e.transform().borrow().position())
                    .unwrap_or(mechanism.position);
                if to.x != position.x || to.z != position.z {
                    player
                        .transform()
                        .borrow_mut()
                        .look_at(&Vec3::new(to.x, position.y, to.z));
                }
                let playing = if let Some(controller) = &controller {
                    let controller = controller.inner::<RoleController>();
                    if !controller.is_active() {
                        false
                    } else if !started {
                        // Native action 11 (0x414e30) resolves to c10.
                        controller.try_play_anim("c10", RoleAnimationRepeatMode::Repeat(1))
                    } else {
                        matches!(
                            controller.state(),
                            RoleState::PlayingAnimation | RoleState::AnimationHolding
                        )
                    }
                } else {
                    false
                };
                if playing {
                    if let Some(interaction) = &mut mechanism.state.interaction {
                        interaction.phase = SwitchPhase::Action { started: true };
                    }
                } else {
                    mechanism.start_switch_animation();
                    self.queue_switch_sound(mechanism);
                }
            }
            SwitchPhase::Animating => {}
        }
    }

    pub fn name(&self) -> &str {
        &self.cpk_name
    }

    pub fn sub_name(&self) -> &str {
        &self.scn_name
    }

    pub(crate) fn prepare_bee(&self) -> bool {
        if self.asset_mgr.game() != crate::GameType::PAL3 {
            return false;
        }
        self.bee
            .get_or_init(|| {
                let bee = super::bee::BeeGuide::load(&self.asset_mgr)?;
                self.scene.add_entity(bee.entity.clone());
                Some(RefCell::new(bee))
            })
            .is_some()
    }

    pub(crate) fn launch_bee(&self, origin: Vec3, layer: i32, x: i32, z: i32) -> bool {
        let layer = (layer & 1) as usize;
        if layer >= self.nav.nav_file.maps.len() || !self.prepare_bee() {
            return false;
        }
        let min = self.nav_min_coord(layer);
        // Native 0x434b60 initializes opcode 154's grid unit independently of map extents.
        const GRID_UNIT: f32 = 12.;
        let target = Vec3::new(
            min.x + (x as f32 + 0.5) * GRID_UNIT,
            self.nav.get(layer, x, z).map_or(0., |point| point.height),
            min.z + (z as f32 + 0.5) * GRID_UNIT,
        );
        let Some(Some(bee)) = self.bee.get() else {
            return false;
        };
        bee.borrow_mut().launch(origin, target);
        true
    }

    pub(crate) fn scene_type(&self) -> u32 {
        self.scn_file.scene_type
    }

    pub(crate) fn save_points(&self, layer: usize) -> impl Iterator<Item = Vec3> + '_ {
        self.save_points.iter().filter_map(move |&(_, z, p)| (z == layer).then_some(p))
    }

    pub(crate) fn allows_saving(&self, layer: usize, position: Vec3) -> bool {
        !self.well_lifts.active() && !self.flying_rocks.active() && !self.flytraps.active()
            && !self.mechanisms.borrow().iter().any(|m| matches!(m.kind, 11 | 12) && m.action_locked())
            && (self.scene_type() != 2
            || self.save_points(layer).any(|point| Self::within_save_point(position, point)))
    }

    pub(crate) fn within_save_point(position: Vec3, point: Vec3) -> bool {
        let distance = Vec3::sub(&position, &point);
        distance.x * distance.x + distance.z * distance.z <= 50. * 50.
            && distance.y.abs() <= 45.
    }

    pub(super) fn treasure_mouse_target(&self) -> Option<(Vec3, usize)> {
        // Native 0x421ea0 chooses the first active type24 with parameter1 == 1.
        self.mechanisms
            .borrow()
            .iter()
            .find(|m| m.mouse_searchable())
            .map(|m| (m.position, m.layer as usize))
    }

    pub(crate) fn prepare_treasure_mouse(&self) -> bool {
        if self.asset_mgr.game() != crate::GameType::PAL3 {
            return false;
        }
        let Some((_, layer)) = self.treasure_mouse_target() else {
            return true;
        };
        if layer >= self.nav.nav_file.maps.len() {
            return false;
        }
        self.mouse
            .get_or_init(|| {
                let mouse = super::treasure_mouse::TreasureMouse::load(&self.asset_mgr)?;
                self.scene.add_entity(mouse.entity.clone());
                Some(RefCell::new(mouse))
            })
            .is_some()
    }

    pub(crate) fn launch_treasure_mouse(&self, leader: Vec3) {
        let Some((target, layer)) = self.treasure_mouse_target() else {
            self.mechanism_notices
                .borrow_mut()
                .push("没有找到宝物".into());
            return;
        };
        if !self.prepare_treasure_mouse() {
            return;
        }
        if let Some(Some(mouse)) = self.mouse.get() {
            let eye = self.scene.camera().transform().position();
            // Native 0x416490 -> 0x412230 snaps the rat to its navigation layer + 1.
            // The camera still targets the treasure's authored position.
            let draw_position = Vec3::new(
                target.x,
                self.get_height(layer, self.scene_coord_to_nav_coord(layer, &target)) + 1.,
                target.z,
            );
            mouse
                .borrow_mut()
                .launch(eye, leader, target, draw_position);
        }
    }

    pub(crate) fn treasure_mouse_active(&self) -> bool {
        self.mouse
            .get()
            .and_then(Option::as_ref)
            .is_some_and(|mouse| mouse.borrow().active())
    }

    pub(crate) fn update_treasure_mouse(&self, delta_sec: f32) {
        if let Some(Some(mouse)) = self.mouse.get() {
            if let Some(eye) = mouse.borrow_mut().update(delta_sec) {
                self.scene.camera_mut().transform_mut().set_position(&eye);
            }
        }
    }

    pub fn nav(&self) -> &Nav {
        &self.nav
    }

    pub(crate) fn rowing_map(&self) -> Option<&NavMap> {
        self.nav.nav_file.maps.first()
    }

    pub fn nav_min_coord(&self, layer: usize) -> Vec3 {
        self.nav.nav_file.maps[layer].min_coord
    }

    /// Fractional coordinates used by SCE movement and placement commands.
    /// Ordinary PAL3 ground queries use the fixed grid in Nav::cell_at.
    pub fn nav_block_size(&self, layer: usize) -> (f32, f32) {
        self.nav.block_sizes[layer]
    }

    pub fn get_distance_to_border_by_scene_coord(&self, layer: usize, coord: &Vec3) -> f32 {
        self.nav.point_at(layer, coord).map_or(0., |point| point.distance_to_border as f32)
    }

    fn walk_gates(&self, layer: usize) -> Vec<OrientedBox> {
        self.mechanisms.borrow().iter()
            .filter(|gate| gate.kind == 31 && gate.active && usize::from(gate.layer) == layer)
            .filter_map(|gate| {
                let entity = self.get_root_object(i32::from(gate.id))?;
                let (min, max) = Self::mechanism_bounds(&entity)?;
                Some(OrientedBox::from_bounds(min, max, entity.transform().borrow().matrix(), 1.))
            }).collect()
    }

    pub(crate) fn field_jump_landing(
        &self,
        layer: usize,
        from: Vec3,
        heading: Vec3,
    ) -> Option<Vec3> {
        if let Some(landing) = self.lift_landing(layer, from) {
            return Some(landing);
        }
        let (dx, dz) = self.nav.cell_size(layer)?;
        let landing = super::field_jump::find_landing(from, heading, dx.min(dz), |position| {
            let (x, z) = self.nav.cell_at(layer, position)?;
            if !self.nav.in_jump_area(layer, (x, z), 1) {
                return None;
            }
            let point = self.nav.get(layer, x, z)?;
            if point.distance_to_border != 0 {
                return Some((point, false));
            }
            // A blocked walkable cell (e.g. a chest) cannot create a jump.
            let flags = self.nav.nav_file.maps[layer].map[z as usize][x as usize].distance_to_border;
            if flags as u8 >= 2 || self.nav.blocked_by_box(layer, x, z, None) {
                return None;
            }
            Some((point, (flags >> 8) as u8 != 0))
        })?;
        let torso = Vec3::new(0., 24., 0.);
        let start = Vec3::add(&from, &torso);
        let end = Vec3::add(&landing, &torso);
        if self.walk_gates(layer).iter().any(|gate| gate.blocks_walk(&start, &end)) {
            return None;
        }
        Some(landing)
    }

    // An old save can be on the creek floor, over 120 units below both
    // banks in M02. Rank exits by 3D distance on this NAV layer. The
    // broader M20 basin needs a larger repair radius than a normal jump.
    pub(crate) fn restore_jump_bank(&self, layer: usize, from: Vec3) -> Option<Vec3> {
        let (dx, dz) = self.nav.cell_size(layer)?;
        let (x, z) = self.nav.cell_at(layer, &from)?;
        let raw = self.nav.nav_file.maps.get(layer)?.map.get(usize::try_from(z).ok()?)?
            .get(usize::try_from(x).ok()?)?;
        if !self.nav.is_jump_gap(layer, raw.distance_to_border)
            || self.nav.get(layer, x, z)?.distance_to_border != 0
        {
            return None;
        }
        let origin = self.nav_min_coord(layer);
        let mut best = None;
        let mut nearest = f32::INFINITY;
        const RADIUS: i32 = 24;
        for cell_z in z - RADIUS..=z + RADIUS {
            for cell_x in x - RADIUS..=x + RADIUS {
                let Some(point) = self.nav.get(layer, cell_x, cell_z) else { continue };
                if point.distance_to_border == 0 || !point.height.is_finite() {
                    continue;
                }
                let bank = Vec3::new(
                    origin.x + (cell_x as f32 + 0.5) * dx,
                    point.height,
                    origin.z + (cell_z as f32 + 0.5) * dz,
                );
                let distance = Vec3::sub(&bank, &from).norm2();
                if distance < nearest && [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().any(|(i, j)| {
                    self.nav.get(layer, cell_x + i, cell_z + j).is_some_and(|p| {
                        p.distance_to_border != 0 && (p.height - bank.y).abs() <= 45.
                    })
                }) {
                    nearest = distance;
                    best = Some(bank);
                }
            }
        }
        best
    }

    pub(crate) fn walk_player(&self, layer: usize, from: Vec3, to: Vec3) -> Vec3 {
        let Some((dx, dz)) = self.nav.cell_size(layer) else { return from };
        let direction = Vec3::sub(&to, &from);
        let distance = direction.x.hypot(direction.z);
        if !distance.is_finite() || distance == 0. {
            return from;
        }
        // 0x411e00 limits one PAL3 update, before the terrain/height tests.
        let (direction, distance) = if self.nav.native && distance > 18. {
            (Vec3::scalar_mul(18. / distance, &direction), 18.)
        } else {
            (direction, distance)
        };
        let steps = (distance / (dx.min(dz) * 0.25).max(1.)).ceil() as usize;
        let gates = self.walk_gates(layer);
        let start_trigger = self.test_nav_trigger(layer, &from);
        // A PAL3 step may span 18 units while a layer strip can be just
        // 12 units wide. Retain its first contact if the endpoint misses it.
        let stop_on_strip = self.nav.native && self.nav.layer_count() > 1
            && !self.test_nav_layer_trigger(layer, &from)
            && !self.test_nav_layer_trigger(layer, &Vec3::add(&from, &direction));
        let mut last = from;
        let torso = Vec3::new(0., 24., 0.);
        for i in 1..=steps {
            let mut candidate = Vec3::add(&from, &Vec3::scalar_mul(i as f32 / steps as f32, &direction));
            let Some(point) = self.nav.point_at(layer, &candidate)
                .filter(|p| p.distance_to_border != 0 && p.height.is_finite())
            else {
                return if self.nav.native { from } else { last };
            };
            candidate.y = point.height;
            if gates.iter().any(|gate| gate.blocks_walk(
                &Vec3::add(&last, &torso), &Vec3::add(&candidate, &torso),
            )) { break; }
            last = candidate;
            if stop_on_strip && self.test_nav_layer_trigger(layer, &candidate) {
                break;
            }
            if let Some(proc_id) = self.test_nav_trigger(layer, &candidate)
                && Some(proc_id) != start_trigger
            { break; }
        }
        // Keep the first trigger or the last safe point before a gate. Compare
        // only that endpoint with the step origin (0x4121c8), in actor Y space.
        if self.nav.native && (f64::from(last.y + 1.) - f64::from(from.y + 1.)).abs() > 45. {
            return from;
        }
        last
    }

    // The separate PAL3 trigger grid also uses 12-unit cells (0x423670, 0x41f6c0).
    pub(super) fn pressure_plate_at(&self, layer: usize, coord: &Vec3) -> Option<u16> {
        const STEP: f32 = 12.;
        let map = self.nav.nav_file.maps.get(layer)?;
        let (x, z) = self.nav.cell_at(layer, coord)?;
        if x < 0 || z < 0 || x >= map.width as i32 || z >= map.height as i32 {
            return None;
        }
        let plates = self.pressure_plates.get_or_init(|| {
            self.scn_file
                .nodes
                .iter()
                .filter_map(|node| {
                    // M15 stairways and M19 platforms are reached solely via
                    // the type 33 link. A zero procedure is valid here.
                    if !matches!(node.node_type, 29 | 33) {
                        return None;
                    }
                    let entity = self.get_root_object(node.index as i32)?;
                    let (min, max) = if node.node_type == 29 {
                        cvd_entity::model_bounds(&entity)?
                    } else {
                        Self::mechanism_bounds(&entity)?
                    };
                    // 0x42a0bf subtracts 1.5 cells from both full dimensions.
                    let inset = Vec3::new(STEP * 0.75, 0., STEP * 0.75);
                    Some((
                        node.index,
                        MechanismFloor {
                            kind: node.node_type,
                            layer: node.nav_layer as usize,
                            position: node.position,
                            rotation: node.rotation.to_radians(),
                            min: Vec3::add(&min, &inset),
                            max: Vec3::sub(&max, &inset),
                            enabled: false, // Only reuse the rasterizer, never change the floor.
                            passable: false,
                        },
                    ))
                })
                .collect()
        });
        plates.iter().rev().find_map(|(id, plate)| {
            (plate.layer == layer && plate.contains_cell(x, z, &map.min_coord, (STEP, STEP)))
                .then_some(*id)
        })
    }

    /// Entry starts an object task. Only update_mechanisms can deliver its SCE.
    pub(crate) fn enter_pressure_plate(&self, layer: usize, coord: &Vec3) -> bool {
        if self.asset_mgr.game() != crate::GameType::PAL3 {
            return false;
        }
        let current = self.pressure_plate_at(layer, coord);
        let previous = self.last_pressure_plate.replace(current);
        let Some(id) = current else { return false };
        let locked = self.mechanism_script_running.get() || self.mechanism_input_locked();
        let mut mechanisms = self.mechanisms.borrow_mut();
        let Some(plate) = mechanisms
            .iter_mut()
            .find(|m| m.id == id && matches!(m.kind, 29 | 33))
        else {
            return false;
        };
        if !plate.active || !self.get_root_object(id as i32).is_some_and(|e| e.visible()) {
            return false;
        }
        let Some((player, player_layer)) = self.mechanism_player.borrow().clone() else {
            return false;
        };
        if layer != player_layer {
            return false;
        }
        if plate.kind == 29 {
            // 426273 checks weight on contact even if it is the same cell.
            Self::carry_role(&player, plate.state.height + 25., plate.layer);
            if locked || plate.activate(false) != Activation::Interact {
                return false;
            }
            if self.party_count.get() < plate.plate_requirement() {
                // Each failed contact refreshes the notice, even on the same cell.
                self.mechanism_notices.borrow_mut().push("重量不够".into());
                return false;
            }
            let center = plate.state.action.as_ref().unwrap().position;
            if (coord.x - center.x).hypot(coord.z - center.z) > 36. {
                return false;
            }
            plate.begin_contact_plate(player.name(), *coord);
            Self::idle_mechanism_role(player);
            if let Some(pid) = plate.activation_proc() {
                self.mechanism_procs.borrow_mut().push(pid);
            }
            return true;
        }
        // 4212f3 returns the live object height for type 33, even once spent.
        // 4122aa adds one unit to the displayed role, without changing clearance.
        Self::carry_role(&player, plate.state.height + 1., plate.layer);
        if previous == current || locked || plate.state.remaining == 0 {
            return false;
        }
        plate.begin_contact_plate(player.name(), *coord);
        Self::idle_mechanism_role(player);
        true
    }

    // Native job 2 (42ee39, 42f5b5). Test the projection BEFORE moving.
    // A step may overshoot. The next update stops and snaps to the target.
    fn advance_object_approach(
        &self,
        player: &ComRc<IEntity>,
        layer: usize,
        origin: Vec3,
        target: Vec3,
        dt: f32,
    ) -> PickupWalk {
        let mut pos = player.transform().borrow().position();
        let (dx, dz) = (target.x - origin.x, target.z - origin.z);
        let length = dx.hypot(dz);
        if length < 12. {
            return PickupWalk::Arrived;
        }
        let projection = (dx * (pos.x - origin.x) + dz * (pos.z - origin.z)) / length;
        let arrived = projection - length > -0.1;
        let next = if arrived {
            target
        } else {
            let (x, z) = (target.x - pos.x, target.z - pos.z);
            // 413390 normalizes at extended precision, then stores f32 velocities.
            let scale = 100. / f64::from(x).hypot(f64::from(z));
            let vx = (f64::from(x) * scale) as f32;
            let vz = (f64::from(z) * scale) as f32;
            Vec3::new(dt.mul_add(vx, pos.x), pos.y, pos.z + dt * vz)
        };
        if let Some(map) = self.nav.nav_file.maps.get(layer) {
            let (x, z) = Nav::object_cell(&next, &map.min_coord);
            let Some(cell) = self
                .nav
                .get(layer, x, z)
                .filter(|p| p.distance_to_border > 0)
            else {
                return PickupWalk::Blocked;
            };
            pos.y = cell.height + 1.;
        }
        if !arrived {
            player
                .transform()
                .borrow_mut()
                .look_at(&Vec3::new(target.x, pos.y, target.z));
            if let Some(controller) = RoleController::get_role_controller(player.clone()) {
                controller.inner::<RoleController>().walk();
            }
        }
        pos.x = next.x;
        pos.z = next.z;
        player.transform().borrow_mut().set_position(&pos);
        if arrived {
            PickupWalk::Arrived
        } else {
            PickupWalk::Moving
        }
    }

    // In PAL3 the local doors/warps (1xx..9xx) and routes between maps
    // (2xxx) are entered on foot. Script placement and loading a save can
    // leave the player inside a return door, e.g. M02/102 and Q08/118.
    // Test the whole zone, not the individual cell. Keep 1xxx events live
    // on arrival: M23/2101 and M25/2101 intentionally start inside one.
    pub(crate) fn walk_trigger(&self, layer: usize, from: &Vec3, to: &Vec3) -> Option<u32> {
        let region = self.walk_region(layer, to);
        let entered = region.map(|r| r.sce_proc_id);
        if !self.nav.native {
            return entered;
        }
        // A story event may start on the very first stationary tick, but
        // must not be submitted every frame while the player stands inside
        // it. Otherwise M23/1001 keeps the VM busy after the conversation.
        let contact = entered.map(|id| (layer, id));
        let last = self.last_nav_event.replace(contact);
        let id = entered?;
        if (matches!(id, 100..=999 | 2000..=2999) || last == contact)
            && self.test_nav_trigger(layer, from) == Some(id)
        {
            return None;
        }
        if let Some(trigger) = region.filter(|t| t.once) {
            self.set_mechanism_active(trigger.id, false);
        }
        Some(id)
    }

    // Do not treat every node with a callback as a portal: many callbacks
    // belong to switches or actors. PAL3 also has walk-on trap floors (6),
    // an ice runout (35) and the flagged exit at the guild stairs (0x100).
    fn walk_event_kind(native: bool, kind: u16) -> bool {
        matches!(kind, 0 | 14) || (native && matches!(kind, 6 | 35 | 0x100))
    }

    pub fn test_nav_trigger(&self, layer: usize, coord: &Vec3) -> Option<u32> {
        self.walk_region(layer, coord).map(|r| r.sce_proc_id)
    }

    fn walk_region(&self, layer: usize, coord: &Vec3) -> Option<SceNavTrigger> {
        let nav_coord = self.nav.cell_at(layer, coord)?;

        // Each layer has its own NAV grid. The same cell numbers can describe
        // unrelated locations, such as the courtyard and a rooftop door.
        self.nav_triggers
            .borrow()
            .iter()
            .find(|trigger| {
                trigger.active
                    && Self::walk_event_kind(self.nav.native, trigger.node_type)
                    && trigger.layer as usize == layer
                    && trigger.sce_proc_id != 0
                    && Self::test_coord_in_bound(
                        nav_coord,
                        (trigger.nav_coord_min, trigger.nav_coord_max),
                    )
            })
            .copied()
    }

    fn test_coord_in_bound(coord: (i32, i32), boundary: ((i32, i32), (i32, i32))) -> bool {
        coord.0 >= boundary.0.0
            && coord.1 >= boundary.0.1
            && coord.0 <= boundary.1.0
            && coord.1 <= boundary.1.1
    }

    pub fn test_nav_layer_trigger(&self, layer: usize, coord: &Vec3) -> bool {
        if self.nav.layer_count() <= 1 || layer >= self.nav.layer_count() {
            return false;
        }
        if let Some(layer_triggers) = &self.nav.nav_file.maps[layer].layer_triggers {
            let nav_coord = if self.nav.native {
                let Some(cell) = self.nav.cell_at(layer, coord) else { return false };
                cell
            } else {
                self.nav.round_nav_coord(layer, self.scene_coord_to_nav_coord(layer, coord))
            };
            for trigger in layer_triggers {
                if self.nav.native && trigger.nav_coord_min == (0, 0) && trigger.nav_coord_max == (0, 0) {
                    continue;
                }
                if Self::test_coord_in_bound(nav_coord, (trigger.nav_coord_min, trigger.nav_coord_max)) {
                    return true;
                }
            }
        }

        false
    }

    // Virtual interaction boxes have no entity to hide or pick. Keep them
    // on their own layer and consume a single-use socket only at activation.
    fn area_in_reach(&self, t: &SceAabbTrigger, layer: usize, coord: &Vec3) -> bool {
        t.active && t.sce_proc_id != 0 && (!self.nav.native || t.layer == layer)
            && Self::test_sphere_aabb(coord, 50., &t.aabb_coord1, &t.aabb_coord2)
    }

    pub(crate) fn activate_area(
        &self, layer: usize, coord: &Vec3, selected: Option<u16>,
    ) -> Option<u32> {
        let mut areas = self.aabb_triggers.borrow_mut();
        let area = areas.iter_mut().find(|t| selected.is_none_or(|id| t.id == id)
            && self.area_in_reach(t, layer, coord))?;
        if area.once {
            area.active = false;
        }
        Some(area.sce_proc_id)
    }

    pub fn test_item_trigger(&self, coord: &Vec3) -> Option<u32> {
        const D: f32 = 100.;
        let player_layer = self
            .mechanism_player
            .borrow()
            .as_ref()
            .map(|(_, layer)| *layer);
        for trigger in &*self.item_triggers.borrow() {
            if trigger.sce_proc_id == 0 || player_layer.is_some_and(|layer| layer != trigger.layer)
            {
                continue;
            }
            let Some(entity) = self.get_root_object(trigger.id as i32) else {
                continue;
            };
            if !entity.visible() {
                continue;
            }
            let position = entity.transform().borrow().position();
            log::debug!(
                "Testing item trigger {:?} {:?} {}",
                &position,
                &coord,
                Vec3::sub(coord, &position).norm2(),
            );
            if Vec3::sub(coord, &position).norm2() < D * D {
                return Some(trigger.sce_proc_id);
            }
        }

        None
    }

    fn across_inn_desk(&self, proc_id: i32, offset: Vec3) -> bool {
        // On the customer side of the Xiaoyao Inn desk the centre of the
        // first walkable row is already ~110 units from the keeper. Allow
        // twelve NAV cells in front, but never reach around the side wall.
        const DESK_REACH: f32 = 144.;
        const DESK_HALF_WIDTH: f32 = 72.;
        let inn = self.asset_mgr.game() == crate::GameType::PAL3
            && self.name().eq_ignore_ascii_case("Q01")
            && (self.sub_name().eq_ignore_ascii_case("xn01")
                || self.sub_name().eq_ignore_ascii_case("xn01a"));
        inn && matches!(proc_id, 1415 | 1801)
            && offset.z > 0.
            && offset.x.abs() <= DESK_HALF_WIDTH
            && offset.y.abs() <= 45.
            && offset.norm2() <= DESK_REACH * DESK_REACH
    }

    pub fn test_role_trigger(&self, coord: &Vec3, exclude_role: i32) -> Option<u32> {
        const D: f32 = 100.;
        let excluded = format!("ROLE_{exclude_role}");
        let player = self.mechanism_player.borrow();
        let player_layer = player.as_ref().map(|(_, layer)| *layer);
        // At the centre of the desk a guest on the right is closer than
        // the keeper. Only give the keeper priority when facing the desk
        // (-Z) in the central three cells. Turning right picks the guest.
        let facing_desk = player.as_ref().is_some_and(|(entity, _)| {
            entity.transform().borrow().matrix()[2][2] >= std::f32::consts::FRAC_1_SQRT_2
        });
        self.scene
            .entities()
            .iter()
            .filter(|role| role.visible() && role.name() != excluded)
            .filter_map(|role| {
                let controller = RoleController::get_role_controller(role.clone())?;
                let controller = controller.inner::<RoleController>();
                let proc_id = controller.proc_id();
                let offset = Vec3::sub(coord, &role.transform().borrow().position());
                let distance = offset.norm2();
                let across_desk = self.across_inn_desk(proc_id, offset);
                let aimed = across_desk && facing_desk && offset.x.abs() <= 18.;
                (proc_id > 0
                    && player_layer.is_none_or(|layer| layer == controller.nav_layer())
                    && (distance < D * D || across_desk))
                    .then_some((aimed, distance, proc_id as u32))
            })
            .min_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)))
            .map(|(_, _, proc_id)| proc_id)
    }

    pub(crate) fn finish_encounter(&self, role: u8, escaped: bool) {
        self.encounter_pursuits.borrow_mut().remove(&role);
        if let Some(controller) = self
            .get_role_entity(i32::from(role))
            .and_then(RoleController::get_role_controller)
        {
            controller.inner::<RoleController>().set_active(false);
        }
        if escaped {
            self.mechanism_notices.borrow_mut().push("逃跑成功".into());
        }
    }

    // Ladder endpoints and layer strips are walk cells. SCE scale and cell
    // corner can both put the actor in the previous row of the live NAV.
    fn walk_cell_center(&self, layer: usize, (x, z): (i32, i32)) -> Option<Vec3> {
        let point = self.nav.get(layer, x, z)?;
        if point.distance_to_border == 0 || !point.height.is_finite() {
            return None;
        }
        let origin = self.nav_min_coord(layer);
        let (dx, dz) = self.nav.cell_size(layer)?;
        Some(Vec3::new(
            origin.x + (x as f32 + 0.5) * dx,
            point.height,
            origin.z + (z as f32 + 0.5) * dz,
        ))
    }

    fn ladder_cells(&self, ladder: &LadderTrigger) -> Option<[(usize, (i32, i32)); 2]> {
        let ends = ladder.ends();
        if !self.nav.native {
            return Some(ends);
        }
        // The two M08 views contain models from the other view. Their
        // copied NAV pairs point to unrelated ladders hundreds of units away.
        if self.name().eq_ignore_ascii_case("M08") && ladder.switch_layer {
            let [(a, (x, z)), (b, (u, v))] = ends;
            let low = self.nav.get(a, x, z)?.height;
            let high = self.nav.get(b, u, v)?.height;
            if ladder.position.y < low.min(high) - 45. || ladder.position.y > low.max(high) + 45. {
                return None;
            }
        }
        Some(ends)
    }

    // A legacy approach could put the actor just past the edge on the
    // model's interaction circle. Repair only this fingerprint on a spent
    // switch. Follow the radius inward, never choose a nearby island.
    pub(crate) fn restore_switch_stand(&self, layer: usize, pos: Vec3) -> Option<Vec3> {
        if !self.nav.native { return None; }
        let point = self.nav.point_at(layer, &pos)?;
        if point.distance_to_border != 0 || (point.height - pos.y).abs() > 1. {
            return None;
        }
        let gates = self.walk_gates(layer);
        for m in self.mechanisms.borrow().iter().filter(|m| {
            m.kind == 23 && m.active && m.mode() == 0 && !m.flower_switch
                && usize::from(m.layer) == layer && m.state.switched != 0
        }) {
            let Some(e) = self.get_root_object(m.id.into()) else { continue };
            let to = e.transform().borrow().position();
            let distance = (to.x - pos.x).hypot(to.z - pos.z);
            if distance < 24. || (Self::interaction_radius(&e) - distance).abs() > 0.5 {
                continue;
            }
            let torso = Vec3::new(0., 24., 0.);
            for step in 1..=16 {
                let probe = Vec3::lerp(&pos, &to, (step as f32 * 3. / distance).min(1.));
                let cell = self.nav.cell_at(layer, &probe)?;
                if self.nav.in_jump_area(layer, cell, 1) { break; }
                let Some(stand) = self.walk_cell_center(layer, cell) else { continue };
                if (stand.y - pos.y).abs() > 45. || self.test_nav_trigger(layer, &stand).is_some()
                    || self.test_nav_layer_trigger(layer, &stand)
                    || gates.iter().any(|g| g.blocks_walk(
                        &Vec3::add(&pos, &torso), &Vec3::add(&stand, &torso),
                    ))
                {
                    break;
                }
                return Some(stand);
            }
        }
        None
    }

    // Old saves may retain the previous layer's height, or zero. Once the
    // step limit is enforced even a flat first step then rolls back forever.
    // Resolve the restored floor only under the player, after moving objects
    // are restored. Never move across a wall, change layer or search for land.
    pub(crate) fn restore_field_height(&self, layer: usize, mut pos: Vec3) -> Option<Vec3> {
        if !self.nav.native {
            return None;
        }
        let point = self.nav.point_at(layer, &pos)?;
        if point.distance_to_border == 0
            || !point.height.is_finite()
            || (f64::from(point.height + 1.) - f64::from(pos.y + 1.)).abs() <= 45.
        {
            return None;
        }
        pos.y = point.height;
        Some(pos)
    }

    pub(crate) fn restore_ladder_landing(&self, layer: usize, pos: Vec3) -> Option<Vec3> {
        if self.get_distance_to_border_by_scene_coord(layer, &pos) != 0. {
            return None;
        }
        // Only repair the exact old teleport destination on a blocked cell.
        for ladder in self.ladder_triggers.borrow().iter().filter(|l| l.sce_proc_id == 0) {
            let Some(ends) = self.ladder_cells(ladder) else { continue };
            for (l, cell) in ends {
                if l == layer && let Some(center) = self.walk_cell_center(l, cell) {
                    let old = self.nav_coord_to_scene_coord(l, cell.0 as f32, cell.1 as f32);
                    if Vec3::sub(&pos, &old).norm2() < 0.01 {
                        return Some(center);
                    }
                }
            }
        }
        None
    }

    // Scripted ladders have no NAV endpoints. Their declared layer can
    // differ from the usable level (M08/1A), so use the model's vertical
    // span to reject unrelated floors above and below the same XZ.
    fn script_ladder_in_reach(&self, ladder: &LadderTrigger, coord: &Vec3) -> bool {
        let p = ladder.position;
        if (p.x - coord.x).hypot(p.z - coord.z) >= 100. {
            return false;
        }
        if !self.nav.native {
            return true;
        }
        let Some(entity) = self.get_root_object(i32::from(ladder.id)) else { return false };
        let Some((a, b)) = Self::object_bounds(&entity) else {
            return (p.y - coord.y).abs() <= 45.;
        };
        let (min, max) = radiance::math::transform_aabb(
            [a.x, a.y, a.z], [b.x, b.y, b.z], entity.transform().borrow().matrix(),
        );
        coord.y >= min[1] - 45. && coord.y <= max[1] + 45.
    }

    pub(crate) fn ladder_span(entry: Vec3, landing: Vec3) -> (Vec3, Vec3) {
        let mut mount = Vec3::lerp(&entry, &landing, 0.2);
        let mut dismount = Vec3::lerp(&entry, &landing, 0.8);
        mount.y = entry.y;
        dismount.y = landing.y;
        (mount, dismount)
    }

    pub fn test_ladder(&self, layer: usize, coord: &Vec3) -> Option<LadderTestResult> {
        self.ladder_at(layer, coord, None)
    }

    pub(crate) fn ladder_at(
        &self, layer: usize, coord: &Vec3, selected: Option<u16>,
    ) -> Option<LadderTestResult> {
        let here = self.nav.cell_at(layer, coord)?;
        // Pointer routes approach the actual entry. Circle also works from
        // nearby cells when the approach is clear.
        let reach = if selected.is_some() { 1 } else { 7 };
        let mut nearest = None;
        let mut best = f32::INFINITY;
        for ladder in &*self.ladder_triggers.borrow() {
            if !ladder.active || selected.is_some_and(|id| id != ladder.id) {
                continue;
            }
            if ladder.sce_proc_id != 0 {
                if self.script_ladder_in_reach(ladder, coord) {
                    return Some(LadderTestResult::SceProc(ladder.sce_proc_id));
                }
                continue;
            }

            let Some([a, b]) = self.ladder_cells(ladder) else { continue };
            for ((source, start), (target, end)) in [(a, b), (b, a)] {
                if layer != source || here.0.abs_diff(start.0).saturating_add(here.1.abs_diff(start.1)) > reach {
                    continue;
                }
                let Some(entry) = self.walk_cell_center(source, start) else { continue };
                let distance = Vec3::sub(coord, &entry).norm2();
                if distance >= best || (coord.y - entry.y).abs() > 45. {
                    continue;
                }
                let Some(landing) = self.walk_cell_center(target, end) else { continue };
                if self.nav.check_connectivity(layer, here, start) {
                    best = distance;
                    nearest = Some(LadderTestResult::Traverse { id: ladder.id, entry, landing, layer: target });
                }
            }
        }
        nearest
    }

    pub fn get_height(&self, layer: usize, nav_coord: (f32, f32)) -> f32 {
        let x = (nav_coord.0.floor() as usize)
            .clamp(0, self.nav.nav_file.maps[layer].width as usize - 1);
        let y = (nav_coord.1.floor() as usize)
            .clamp(0, self.nav.nav_file.maps[layer].height as usize - 1);
        self.nav.get(layer, x as i32, y as i32).unwrap().height
    }

    pub fn scene_coord_to_nav_coord(&self, layer: usize, coord: &Vec3) -> (f32, f32) {
        let min_coord = self.nav_min_coord(layer);
        let block_size = self.nav_block_size(layer);
        (
            (coord.x - min_coord.x) / block_size.0,
            (coord.z - min_coord.z) / block_size.1,
        )
    }

    pub fn nav_coord_to_scene_coord(&self, layer: usize, nav_x: f32, nav_z: f32) -> Vec3 {
        let min_coord = self.nav_min_coord(layer);
        let block_size = self.nav_block_size(layer);
        Vec3::new(
            nav_x * block_size.0 + min_coord.x,
            self.get_height(layer, (nav_x, nav_z)),
            nav_z * block_size.1 + min_coord.z,
        )
    }

    // Both M17/2056 exits use the same Shushan coordinates as BigMap/128
    // without first setting layer 1. Never reinterpret a blocked cell as
    // a different floor: only recover a point outside the entire source grid.
    pub(crate) fn player_script_layer(&self, layer: usize, x: i32, z: i32) -> usize {
        if self.nav.native && self.nav.layer_count() == 2 && layer < 2
            && self.nav.get(layer, x, z).is_none()
            && self.nav.get(1 - layer, x, z).is_some_and(|p| p.distance_to_border > 0)
        {
            return 1 - layer;
        }
        layer
    }

    // Script positions and paths use the script scale, but PAL3 tests
    // movement in 12-unit cells. Q01/172 and Q02/1003 can end in a wall.
    // Correct only a blocked neighbour of the exact requested, walkable cell.
    pub(crate) fn player_script_position(&self, layer: usize, x: f32, z: f32) -> Vec3 {
        let pos = self.nav_coord_to_scene_coord(layer, x, z);
        if !self.nav.native || x.fract() != 0. || z.fract() != 0. {
            return pos;
        }
        let Some((cx, cz)) = self.nav.cell_at(layer, &pos) else { return pos };
        let (tx, tz) = (x as i32, z as i32);
        if cx.abs_diff(tx) > 1 || cz.abs_diff(tz) > 1
            || !self.nav.get(layer, cx, cz).is_some_and(|p| p.distance_to_border == 0)
            || !self.nav.get(layer, tx, tz).is_some_and(|p| p.distance_to_border > 0)
        {
            return pos;
        }
        let origin = self.nav_min_coord(layer);
        Vec3::new(origin.x + (x + 0.5) * 12., pos.y, origin.z + (z + 0.5) * 12.)
    }

    // M17/500 and 501 walk to the scripted side of the lock before
    // checking the key. From the opposite side, stop at the closed door.
    pub(crate) fn crosses_scripted_lock(
        &self,
        layer: usize,
        proc_id: u32,
        from: Vec3,
        to: Vec3,
    ) -> bool {
        if !self.nav.native || proc_id == 0 {
            return false;
        }
        let cells = self.nav.box_cells.borrow();
        if cells.is_empty() {
            return false;
        }
        // Also handle fast-forward, which can finish the walk in one tick.
        let steps = ((to.x - from.x).hypot(to.z - from.z) / 3.).ceil() as u32;
        (1..=steps).any(|i| {
            let p = Vec3::lerp(&from, &to, i as f32 / steps as f32);
            let Some((x, z)) = self.nav.cell_at(layer, &p) else {
                return false;
            };
            cells.get(&(layer, x, z)).is_some_and(|ids| {
                ids.iter().any(|id| {
                    !self.nav.hidden_boxes.borrow().contains(id)
                        && self.scn_file.nodes.iter().any(|n| {
                            n.index == *id
                                && n.node_type == 23
                                && n.ladder_nav_coord1.0 == 1
                                && n.sce_proc_id == proc_id
                        })
                })
            })
        })
    }

    // Resolve only walk commands that end on a clearance-one edge. Never
    // reinterpret a blocked RoleSetPos, door or plate as a walk target.
    pub(crate) fn player_walk_target(&self, layer: usize, x: f32, z: f32) -> Vec3 {
        let pos = self.player_script_position(layer, x, z);
        if !self.nav.native || x.fract() != 0. || z.fract() != 0.
            || !self.nav.point_at(layer, &pos).is_some_and(|p| p.distance_to_border == 0)
        {
            return pos;
        }
        let Some((u, v)) = self.nav.cell_at(layer, &pos) else { return pos };
        let map = &self.nav.nav_file.maps[layer].map;
        let raw = |a: i32, b: i32| map.get(b as usize).and_then(|row| row.get(a as usize));
        let (tx, tz) = (x as i32, z as i32);
        let (Some(target), Some(projected)) = (raw(tx, tz), raw(u, v)) else { return pos };
        if u.abs_diff(tx) > 1 || v.abs_diff(tz) > 1
            || self.test_nav_trigger(layer, &pos).is_some() || self.test_nav_layer_trigger(layer, &pos)
            || self.nav.blocked_by_box(layer, tx, tz, None)
            || self.nav.blocked_by_box(layer, u, v, None)
        {
            return pos;
        }
        let group = target.distance_to_border >> 8;
        let (a, b) = if projected.distance_to_border == 1 && target.distance_to_border == 1 {
            // Q06/1002 at the vendor. Only the street to the west is open.
            (u, v)
        } else if projected.distance_to_border == 0 && (projected.height - target.height).abs() > 45.
            && target.distance_to_border as u8 == 1 && group > 1 && u != tx && v != tz
            && !self.nav.enabled_groups.borrow().contains(&(group as u8))
            && !self.nav.in_jump_area(layer, (tx, tz), 1)
        {
            // Q08/1009 requests (74,153) on the upper terrace. The scene
            // scale puts (73,152) over the void, 64 units lower. Stay on
            // the authored ledge and require a single same-group exit.
            (tx, tz)
        } else {
            return pos;
        };
        let mut exits = [(a - 1, b), (a + 1, b), (a, b - 1), (a, b + 1)]
            .into_iter().filter_map(|cell| self.walk_cell_center(layer, cell));
        let Some(stand) = exits.next() else { return pos };
        if group != 0 && !self.nav.cell_at(layer, &stand).and_then(|(x,z)| raw(x,z))
            .is_some_and(|p| p.distance_to_border >> 8 == group && p.distance_to_border as u8 >= 2)
        {
            return pos;
        }
        let torso = Vec3::new(0., 24., 0.);
        if exits.next().is_some() || (stand.y - pos.y).abs() > 45.
            || self.test_nav_trigger(layer, &stand).is_some()
            || self.test_nav_layer_trigger(layer, &stand)
            || self.pressure_plate_at(layer, &stand).is_some()
            || self.walk_gates(layer).iter().any(|gate| gate.blocks_walk(
                &Vec3::add(&pos, &torso), &Vec3::add(&stand, &torso),
            ))
        {
            return pos;
        }
        stand
    }

    // A save immediately after Q02/1003, Q06/1002 or Q08/1009 can contain the
    // uncorrected RolePathTo endpoint. Require the exact XYZ on this layer.
    pub(crate) fn restore_script_landing(&self, layer: usize, pos: Vec3) -> Option<Vec3> {
        if !self.nav.native || self.nav.point_at(layer, &pos)?.distance_to_border != 0 {
            return None;
        }
        let (x, z) = self.scene_coord_to_nav_coord(layer, &pos);
        let (x, z) = (x.round(), z.round());
        let original = self.nav_coord_to_scene_coord(layer, x, z);
        if Vec3::sub(&pos, &original).norm2() > 0.0001 {
            return None;
        }
        let corrected = self.player_walk_target(layer, x, z);
        let torso = Vec3::new(0., 24., 0.);
        if self.nav.point_at(layer, &corrected)?.distance_to_border == 0
            || self.walk_gates(layer).iter().any(|gate| gate.blocks_walk(
                &Vec3::add(&pos, &torso), &Vec3::add(&corrected, &torso),
            ))
        {
            return None;
        }
        Some(corrected)
    }

    pub(crate) fn move_object(&self, id: i32, delta: Vec3, duration: f32) {
        let Some(entity) = self.get_root_object(id) else { return };
        self.object_motion.borrow_mut().entry(id)
            .or_insert_with(|| super::object_motion::ObjectMotion::new(entity, false))
            .start(delta, duration);
    }

    pub(crate) fn advance_object_motion(&self, dt: f32, fast: bool) {
        self.object_motion.borrow_mut().retain(|id, motion| {
            let keep = motion.advance(dt, fast);
            // 437a69 marks M11 stones for position restore. 42f56e copies
            // their current Y on every step, even before the motion ends.
            if let Some(stone) = self
                .mechanisms
                .borrow_mut()
                .iter_mut()
                .find(|m| m.kind == 17 && i32::from(m.id) == *id)
            {
                stone.state.height = motion.height();
            }
            keep
        });
    }

    pub fn get_object(&self, id: i32) -> Option<ComRc<IEntity>> {
        self.scene.find_named(&format!("OBJECT_{id}"), true)
    }

    pub fn get_root_object(&self, id: i32) -> Option<ComRc<IEntity>> {
        self.scene.find_named(&format!("OBJECT_{id}"), false)
    }

    pub fn get_role_entity(&self, id: i32) -> Option<ComRc<IEntity>> {
        self.scene.find_named(&format!("ROLE_{id}"), true)
    }

    pub fn role_entities(&self) -> Vec<ComRc<IEntity>> {
        self.scene.entities_with_prefix("ROLE_")
    }

    pub(crate) fn load_huaying_actor(&self) -> Option<ComRc<IEntity>> {
        self.get_role_entity(5).or_else(|| {
            let actor = self.asset_mgr.load_role("109", "C01", "ROLE_5".into(), false)?;
            self.scene.add_entity(actor.clone());
            Some(actor)
        })
    }

    pub(crate) fn restore_huaying_first_meeting(&self) {
        let Some(actor) = self.load_huaying_actor() else {
            log::warn!("Cannot restore the PAL3 Huaying story actor");
            return;
        };
        // Final HY_FLY and RoleSetFace in Q05 procedure 1001, before control returns to Xuejian.
        let position = Vec3::new(-18.04, 0., -17.79);
        let facing = Vec3::add(&position, &Vec3::new(1., 0., -1.));
        actor.transform().borrow_mut().set_position(&position).look_at(&facing);
        if let Some(controller) = RoleController::get_role_controller(actor) {
            controller.inner::<RoleController>().set_active(true);
        }
        log::info!("PAL3 Huaying first meeting restored in {}/{}", self.name(), self.sub_name());
    }

    /// Advance ambient NPC patrols by `delta_sec`. Only roles that were given a
    /// patrol path at load time (non-scripted townsfolk) move; scripted roles
    /// are untouched. Movement is ground-snapped via the role's nav layer.
    pub(crate) fn step_patrols(&self, delta_sec: f32, encounters_enabled: bool) {
        // Default walk speed when the role record carries no per-role speed
        // (0x150 is zero for most patrol roles).
        const DEFAULT_PATROL_SPEED: f32 = 60.;
        for entity in self.role_entities() {
            let rc = match RoleController::get_role_controller(entity.clone()) {
                Some(rc) => rc,
                None => continue,
            };
            let controller = rc.inner::<RoleController>();
            if !controller.is_active() {
                continue;
            }
            if encounters_enabled && entity.name().strip_prefix("ROLE_")
                .and_then(|value| value.parse::<u8>().ok())
                .is_some_and(|id| self.scn_file.roles.iter().any(|role|
                    role.index == id && role.encounter_palette().is_some()))
            {
                continue;
            }
            let target = match controller.patrol_target() {
                Some(t) => t,
                None => continue,
            };
            let layer = controller.nav_layer();
            let position = entity.transform().borrow().position();
            let to = Vec3::new(target.x - position.x, 0., target.z - position.z);
            let dist = (to.x * to.x + to.z * to.z).sqrt();
            let speed = {
                let s = controller.patrol_speed();
                if s > f32::EPSILON {
                    s
                } else {
                    DEFAULT_PATROL_SPEED
                }
            };
            let step = speed * delta_sec;

            if dist <= step.max(1.0) {
                controller.advance_patrol();
                continue;
            }

            let dir = Vec3::new(to.x / dist, 0., to.z / dist);
            let mut new_position = Vec3::add(&position, &Vec3::scalar_mul(step, &dir));
            let nav_coord = self.scene_coord_to_nav_coord(layer, &new_position);
            new_position.y = self.get_height(layer, nav_coord);

            let look_at = Vec3::new(target.x, new_position.y, target.z);
            entity
                .transform()
                .borrow_mut()
                .look_at(&look_at)
                .set_position(&new_position);
            controller.walk();
        }
    }

    fn test_sphere_aabb(s: &Vec3, r: f32, aabb1: &Vec3, aabb2: &Vec3) -> bool {
        macro_rules! dist_sqr {
            ($s: expr_2021, $min: expr_2021, $max: expr_2021) => {
                if $s < $min {
                    ($min - $s) * ($min - $s)
                } else if $s > $max {
                    ($s - $max) * ($s - $max)
                } else {
                    0.
                }
            };
        }

        let x = [aabb1.x.min(aabb2.x), aabb1.x.max(aabb2.x)];
        let y = [aabb1.y.min(aabb2.y), aabb1.y.max(aabb2.y)];
        let z = [aabb1.z.min(aabb2.z), aabb1.z.max(aabb2.z)];

        let dist =
            dist_sqr!(s.x, x[0], x[1]) + dist_sqr!(s.y, y[0], y[1]) + dist_sqr!(s.z, z[0], z[1]);

        dist < r * r
    }

    #[cfg(test)]
    pub(crate) fn load_objects_for_test(&self) {
        self.load_objects();
    }

    fn load_objects(&self) {
        let mut entities: Vec<_> = self.load_ground().into_iter().collect();
        entities.extend(self.load_background());
        entities.extend(
            self.scn_file
                .nodes
                .iter()
                .filter_map(|obj| self.load_object(obj)),
        );
        for entity in entities {
            self.scene.add_entity(entity);
        }
    }

    fn load_background(&self) -> Option<ComRc<IEntity>> {
        // Native 0x41ffa3 loads <base>/<base>.cvd in addition to the POL,
        // always from the base folder (even when the POL has a night variant).
        let background = self.asset_mgr.load_scn_cvd(
            &self.cpk_name,
            &self.scn_file.scn_base_name,
            &(self.scn_file.scn_base_name.clone() + ".cvd"),
            false,
            u16::MAX,
        )?;
        background.set_name("BACKGROUND_CVD".into());
        cvd_entity::configure_background_playback(&background);
        cvd_entity::configure_scene_materials(
            &background,
            &self.scene.lighting(),
            &self.cpk_name,
            self.scn_file.is_night,
        );
        Some(background)
    }

    fn load_ground(&self) -> Option<ComRc<IEntity>> {
        let ground_pol_name = self.scn_file.scn_base_name.clone() + ".pol";

        let scn_object = self.asset_mgr.load_scn_pol(
            &self.cpk_name,
            &self.scn_file.scn_base_name,
            &ground_pol_name,
            self.scn_file.is_night,
            std::u16::MAX,
        );

        if let Some(scn_object) = &scn_object {
            Self::apply_position_rotation(scn_object.clone(), &Vec3::new(0., 0., 0.), 0., 0.);
        }
        scn_object
    }

    fn load_object(&self, obj: &ScnNode) -> Option<ComRc<IEntity>> {
        let mut entity: Option<ComRc<IEntity>> = None;
        if obj.nav_trigger_coord_min.0 != 0
            || obj.nav_trigger_coord_min.1 != 0
            || obj.nav_trigger_coord_max.0 != 0
            || obj.nav_trigger_coord_max.1 != 0
        {
            if self.nav.native && obj.node_type == ScnNodeTypes::WELL_LIFT {
                self.well_lifts.present.set(true);
            }
            let mut gates = self.nav_triggers.borrow_mut();
            let gate_index = gates.len();
            gates.push(SceNavTrigger {
                id: obj.index,
                active: !self.nav.native || obj.active != 0,
                // One-shot walk-on mechanisms (M22/4) spend their use on
                // entry. Story zones such as M17/1001 and Q16/1302 have
                // script preconditions and must stay live on an early visit.
                once: self.nav.native && obj.remaining_triggers == 1
                    && !matches!(obj.sce_proc_id, 1000..=1999),
                nav_coord_max: obj.nav_trigger_coord_max,
                nav_coord_min: obj.nav_trigger_coord_min,
                node_type: obj.node_type,
                layer: obj.nav_layer,
                sce_proc_id: obj.sce_proc_id,
            });
            // Register the original gate even if its optional art is missing.
            // Three distinct lower pads share proc 118, so key by gate, not proc.
            if self.nav.native && obj.node_type == 0 && obj.name == "+1"
                && obj.sce_proc_id != 0 && self.cpk_name.eq_ignore_ascii_case("m06")
            {
                return self.portals.borrow_mut().create(
                    &self.asset_mgr, gate_index, obj.index, obj.position,
                );
            }
        }

        if self.nav.native && obj.node_type == 42 {
            let &(_, layer, point) = self.save_points.iter().find(|(id, _, _)| *id == obj.index)?;
            if self.save_markers.borrow().iter().any(|m| m.matches(layer, point)) {
                return None;
            }
            let marker = crate::openpal3::save_marker::SaveMarker::create(
                &self.asset_mgr, layer, point, obj.index,
            )?;
            let root = marker.root.clone();
            self.save_markers.borrow_mut().push(marker);
            return Some(root);
        }

        let visible = obj.node_type != 17 && obj.node_type != 25;
        if (obj.node_type != 37 || self.nav.native) && obj.node_type != 43 && !obj.name.is_empty() {
            if obj.name.as_bytes()[0] as char == '_' {
                match self.asset_mgr.load_scn_pol(
                    &self.cpk_name,
                    &self.scn_file.scn_base_name,
                    self.flower_model(obj),
                    self.scn_file.is_night,
                    obj.index,
                ) {
                    Some(p) => {
                        entity = Some(p);
                    }
                    _ => {
                        match self.asset_mgr.load_scn_cvd(
                            &self.cpk_name,
                            &self.scn_file.scn_base_name,
                            &obj.name,
                            self.scn_file.is_night,
                            obj.index,
                        ) {
                            Some(c) => {
                                entity = Some(c);
                            }
                            _ => {
                                log::error!("Cannot load object: {}", obj.name);
                            }
                        }
                    }
                }
            } else if obj.name.to_lowercase().ends_with(".pol") {
                entity = Some(
                    self.asset_mgr
                        .load_object_item_pol(&obj.name, obj.index, visible)
                        .unwrap(),
                );
            } else if obj.name.to_lowercase().ends_with(".cvd") {
                entity = Some(
                    self.asset_mgr
                        .load_object_item_cvd(&obj.name, obj.index, visible)
                        .unwrap(),
                );
            } else if obj.name.as_bytes()[0] as char == '+' {
                entity = self.build_scene_effect(obj);
            } else {
                entity = Some(
                    self.asset_mgr
                        .load_object_item_pol(&obj.name, obj.index, visible)
                        .unwrap(),
                );
            }
        }

        match obj.node_type {
            ScnNodeTypes::LADDER | ScnNodeTypes::LADDER2 => {
                self.ladder_triggers.borrow_mut().push(LadderTrigger {
                    id: obj.index,
                    active: !self.nav.native || obj.active != 0,
                    // In type 40 the object can be anchored on the upper
                    // floor. The two NAV pairs still refer to layers 0 and 1.
                    layer: if self.nav.native && obj.node_type == ScnNodeTypes::LADDER2 {
                        0
                    } else {
                        obj.nav_layer as usize
                    },
                    position: obj.position,
                    nav_coord1: obj.ladder_nav_coord1,
                    nav_coord2: obj.ladder_nav_coord2,
                    switch_layer: obj.ladder_switch_layer != obj.nav_layer as i32
                        || obj.node_type == ScnNodeTypes::LADDER2,
                    sce_proc_id: obj.sce_proc_id,
                })
            }
            ScnNodeTypes::ITEM_TRIGGER2 | ScnNodeTypes::ITEM_TRIGGER3 if self.nav.native => {}
            ScnNodeTypes::ITEM_TRIGGER
            | ScnNodeTypes::ITEM_TRIGGER2
            | ScnNodeTypes::ITEM_TRIGGER3 => {
                self.item_triggers.borrow_mut().push(SceItemTrigger {
                    id: obj.index,
                    layer: self.nav.interaction_layer(obj.nav_layer as usize, &obj.position),
                    sce_proc_id: obj.sce_proc_id,
                });
            }
            ScnNodeTypes::TRIGGER_SOURCE if self.asset_mgr.game() != crate::GameType::PAL3 => {
                self.item_triggers.borrow_mut().push(SceItemTrigger {
                    id: obj.index,
                    layer: obj.nav_layer as usize,
                    sce_proc_id: obj.sce_proc_id,
                });
            }
            ScnNodeTypes::TRIGGER_TARGET => {}
            ScnNodeTypes::AABB_TRIGGER => {
                self.aabb_triggers.borrow_mut().push(SceAabbTrigger {
                    id: obj.index,
                    layer: usize::from(obj.nav_layer),
                    active: !self.nav.native || obj.active != 0,
                    once: self.nav.native && obj.remaining_triggers == 1,
                    aabb_coord2: obj.aabb_trigger_coord2,
                    aabb_coord1: obj.aabb_trigger_coord1,
                    sce_proc_id: obj.sce_proc_id,
                });
            }
            _ => {}
        }

        if let Some(p) = &entity {
            Self::apply_position_rotation(
                p.clone(),
                &obj.position,
                obj.rotation.to_radians(),
                obj.rendered_pitch().to_radians(),
            );
            cvd_entity::configure_scene_playback(p, obj.node_type, obj.ladder_nav_coord1.1);
            if self.nav.native && obj.node_type == 11
                && let Some(m) = self.mechanisms.borrow().iter().find(|m| m.id == obj.index)
            {
                self.apply_crate_pose(m, p);
            }
            if self.nav.native && obj.node_type == ScnNodeTypes::FLYTRAP {
                self.flytraps.present.set(true);
                p.set_visible(obj.active != 0);
            }
            if self.nav.native && matches!(obj.node_type, 37 | 38) {
                self.register_flower(obj, p);
            }
            if self.nav.native
                && (self.dungeon_obstacle(obj) || matches!(obj.node_type, 12 | 13 | 26 | 30 | 41)
                    || (matches!(obj.node_type, 23 | 28) && obj.ladder_nav_coord1.0 == 1))
                && let Some(bounds) = Self::object_bounds(p)
            {
                self.nav.register_box(obj, p, bounds);
                if obj.node_type == 13 {
                    self.flying_rocks.register(obj, p, bounds);
                }
            }
            if self.asset_mgr.game() == crate::GameType::PAL3
                && obj.node_type == 17
                && obj.ladder_nav_coord2.0 == 1
            {
                p.set_visible(obj.active != 0);
                self.object_motion.borrow_mut().insert(
                    i32::from(obj.index), super::object_motion::ObjectMotion::new(p.clone(), true),
                );
            }
            cvd_entity::configure_scene_materials(
                p,
                &self.scene.lighting(),
                &self.cpk_name,
                self.scn_file.is_night,
            );
            if self.nav.native
                && (matches!(
                    obj.node_type,
                    5 | 7 | 8 | 11 | 12 | 13 | 15 | 16 | 19 | 22 | 23 | 24 | 26 | 28 | 29 | 30 | 31 | 33 | 34 | 40 | 41
                ) || self.dungeon_obstacle(obj)
                    || (Self::walk_event_kind(self.nav.native, obj.node_type) && obj.sce_proc_id != 0))
            {
                p.set_visible(obj.active != 0);
            }
        }
        entity
    }

    /// Build a PAL3 scene "effect" entity for a `+`-prefixed node.
    ///
    /// These nodes mark `EffectScn` effects (candles, oil lamps, torches,
    /// fires). The visual-effect class is node_type 17 ("+3"); the effect
    /// variant is selected by `dw184[3]` (record offset 0x190). We build
    /// the static holder mesh (where the effect has one) plus an animated
    /// additive flame billboard.
    fn build_scene_effect(
        &self,
        obj: &crate::openpal3::loaders::scn_loader::ScnNode,
    ) -> Option<ComRc<IEntity>> {
        if self.nav.native && obj.node_type == 12 && obj.name == "+0" {
            return self.asset_mgr.load_snow_barrier(obj.index);
        }
        if obj.node_type != 17 {
            return None;
        }
        let effect_id = obj.dw184.get(3).copied().unwrap_or(0);
        self.asset_mgr.load_scene_effect(effect_id, obj.index)
    }

    fn apply_position_rotation(entity: ComRc<IEntity>, position: &Vec3, rotation: f32, pitch: f32) {
        entity
            .transform()
            .borrow_mut()
            .set_position(position)
            .rotate_axis_angle_local(&Vec3::UP, rotation)
            .rotate_axis_angle_local(&Vec3::new(1., 0., 0.), pitch);
    }

    fn map_role_id(role_id: i32) -> i32 {
        match role_id {
            0 => 101,
            1 => 104,
            2 => 105,
            3 => 107,
            4 => 102,
            5 => 109,
            // 11 => 110,
            x => x,
        }
    }

    fn player_slots(&self) -> usize {
        if self.asset_mgr.game() == crate::GameType::PAL3 { 5 } else { 6 }
    }

    fn load_roles(&self) {
        for i in 0..self.player_slots() {
            self.scene.add_entity(self.load_player(i as i32));
        }
        let entities: Vec<_> = self
            .scn_file
            .roles
            .iter()
            .filter_map(|role| self.load_role(role))
            .collect();
        for entity in entities {
            self.scene.add_entity(entity);
        }
    }

    fn load_player(&self, i: i32) -> ComRc<IEntity> {
        let entity_name = format!("ROLE_{}", i);
        let model_name = Self::map_role_id(i).to_string();
        let entity = self
            .asset_mgr
            .load_role(&model_name, "C01", entity_name, false)
            .unwrap();
        entity
    }

    fn load_role(&self, role: &ScnRole) -> Option<ComRc<IEntity>> {
        if let Some(entity) = self.asset_mgr.load_role(
            &role.name,
            &role.action_name,
            format!("ROLE_{}", role.index),
            false,
        ) {
            let entity = entity;
            let layer = (role.nav_layer as usize).min(self.nav.layer_count().saturating_sub(1));
            let nav_coord = self
                .scene_coord_to_nav_coord(layer, &Vec3::new(role.position_x, 0., role.position_z));
            let height = if self.asset_mgr.game() == crate::GameType::PAL3
                && self.name().eq_ignore_ascii_case("Q01")
                && self.sub_name().eq_ignore_ascii_case("yn01")
                && role.index == 13
                && role.name == "247"
                && role.action_name.eq_ignore_ascii_case("z5")
            {
                // The blocked NAV cells under the chairs store the lower floor.
                // This NPC is authored on the raised walkway beside the counter.
                9.3
            } else {
                self.get_height(layer, nav_coord)
            };
            let pal3 = self.asset_mgr.game() == crate::GameType::PAL3;
            let encounter = pal3 && role.encounter_palette().is_some();
            {
                let transform = entity.transform();
                let mut pose = transform.borrow_mut();
                pose.set_position(&Vec3::new(role.position_x, height, role.position_z));
                if pal3 {
                    // 0x417040 -> 0x416620 sets every field role's forward
                    // to (sin θ, 0, cos θ), i.e. the negative third column.
                    // Keep the signed residual at 90° for contact tests.
                    let [x, _, z] = contact::map_forward(role.facing);
                    let mut matrix = *pose.matrix();
                    matrix[0][0] = -z;
                    matrix[2][0] = x;
                    matrix[0][2] = -x;
                    matrix[2][2] = -z;
                    pose.set_matrix(matrix);
                } else {
                    let facing = std::f32::consts::PI - role.facing.to_radians();
                    pose.rotate_axis_angle_local(&Vec3::UP, facing);
                }
            }

            let role_controller = entity.get_component(IRoleController::uuid()).unwrap();
            let role_controller = role_controller
                .query_interface::<IRoleController>()
                .unwrap();
            {
                let rc = role_controller.inner::<RoleController>();
                rc.set_nav_layer(layer);
                // Only non-scripted ambient NPCs auto-patrol, so they don't
                // fight SCE RoleMoveTo/RolePathTo. Mark them active so their
                // walk animation loops (driven by RoleController::on_updating).
                if role.sce_proc_id == 0 && role.patrol_path.len() >= 2 {
                    rc.set_patrol(
                        role.patrol_path.clone(),
                        if self.asset_mgr.game() == crate::GameType::PAL3 {
                            role.patrol_mode()
                        } else {
                            role.path_mode
                        },
                        role.move_speed as f32,
                    );
                    rc.set_active(true);
                }
            }
            if role.sce_proc_id != 0 {
                {
                    let rc = role_controller.inner::<RoleController>();
                    rc.set_active(!self.penglai_entry_actor(role));
                    rc.set_proc_id(role.sce_proc_id as i32);
                };
            }
            if encounter {
                // 0x4171f0 takes the low byte even for a patrol or script role.
                role_controller
                    .inner::<RoleController>()
                    .set_active(role.flag_0x54 as u8 != 0);
            }
            // 0x539207 checks SCN bytes +1 and +0x81. The low byte of
            // path_mode counts enemies and can be nonzero on saved roles.
            if self.asset_mgr.game() == crate::GameType::PAL3
                && role.b1 == 2
                && role.path_mode & 0xff00 == 0
            {
                self.saved_encounter_roles.borrow_mut().insert(role.index, role_controller);
            }

            Some(entity)
        } else {
            None
        }
    }
}

struct ScnNodeTypes;
impl ScnNodeTypes {
    pub const LADDER: u16 = 15;
    pub const ITEM_TRIGGER2: u16 = 11;
    pub const ITEM_TRIGGER: u16 = 16;
    pub const AABB_TRIGGER: u16 = 20;
    pub const TRIGGER_TARGET: u16 = 22;
    pub const TRIGGER_SOURCE: u16 = 23;
    pub const FLYTRAP: u16 = 32;
    pub const WELL_LIFT: u16 = 39;
    pub const ITEM_TRIGGER3: u16 = 33;

    // Elevators
    pub const LADDER2: u16 = 40;
    pub const FIELD_JUMP_AREA: u16 = 44;
}

pub struct Nav {
    nav_file: NavFile,
    block_sizes: Vec<(f32, f32)>,
    native: bool,
    jump_areas: Vec<(usize, (i32, i32), (i32, i32))>,
    enabled_groups: RefCell<HashSet<u8>>,
    floors: RefCell<BTreeMap<u16, MechanismFloor>>,
    flowers: RefCell<BTreeMap<u16, flowers::Flower>>,
    // A removed container must not unblock a cell occupied by another box.
    box_cells: RefCell<BTreeMap<(usize, i32, i32), Vec<u16>>>,
    hidden_boxes: RefCell<HashSet<u16>>,
    crate_tops: RefCell<BTreeMap<(usize, i32, i32), Vec<(u16, f32)>>>,
}

#[derive(Clone, Copy)]
struct MechanismFloor {
    kind: u16,
    layer: usize,
    position: Vec3,
    rotation: f32,
    min: Vec3,
    max: Vec3,
    enabled: bool,
    passable: bool,
}

impl Nav {
    /// Ground, footprint and trigger cells are 12 units apart in PAL3, even
    /// when the map extents used by fractional SCE coordinates disagree.
    fn cell_size(&self, layer: usize) -> Option<(f32, f32)> {
        let &size = self.block_sizes.get(layer)?;
        Some(if self.native { (12., 12.) } else { size })
    }

    pub(crate) fn cell_at(&self, layer: usize, position: &Vec3) -> Option<(i32, i32)> {
        let origin = self.nav_file.maps.get(layer)?.min_coord;
        let (dx, dz) = self.cell_size(layer)?;
        if !position.x.is_finite() || !position.z.is_finite() {
            return None;
        }
        let index = |value: f32, min: f32, step: f32| {
            if self.native {
                // PAL3 0x414350 / 0x421440 truncate towards zero. Rounding the
                // subtraction to f32 first can put a point in the next row.
                ((f64::from(value) - f64::from(min)) / f64::from(step)) as i32
            } else {
                ((value - min) / step).floor() as i32
            }
        };
        Some((index(position.x, origin.x, dx), index(position.z, origin.z, dz)))
    }

    fn floor_in_cell(&self, layer: usize, x: i32, z: i32) -> Option<(u16, MechanismFloor)> {
        let map = self.nav_file.maps.get(layer)?;
        let block = self.cell_size(layer)?;
        if x < 0 || z < 0 || x >= map.width as i32 || z >= map.height as i32 {
            return None;
        }
        // Use one footprint for boarding, passage and height. Do not merge
        // the pass bit of one object with the height of another.
        self.floors.borrow().iter().rev().find_map(|(&id, floor)| {
            (floor.enabled
                && floor.layer == layer
                && floor.contains_cell(x, z, &map.min_coord, block))
            .then(|| (id, *floor))
        })
    }

    fn floor_at(&self, layer: usize, position: &Vec3) -> Option<u16> {
        let (x, z) = self.cell_at(layer, position)?;
        self.floor_in_cell(layer, x, z).map(|(id, _)| id)
    }

    fn point_at(&self, layer: usize, position: &Vec3) -> Option<NavMapPoint> {
        let (x, z) = self.cell_at(layer, position)?;
        self.get(layer, x, z)
    }

    fn pickup_layer_override(&self, layer: usize, anchor: &Vec3) -> Option<usize> {
        if !self.native || (self.layer_count() == 1 && layer == 0) { return None; }
        // Inventory job 19 can collect from 108 units away when a table
        // stops the last step. Use 3D proximity only to disambiguate floors.
        let has_stand = |l| {
            let Some((x, z)) = self.cell_at(l, anchor) else { return false };
            let min = self.nav_file.maps[l].min_coord;
            let within = |u: i32, v: i32| {
                let Some(cell) = self.get(l, u, v) else { return false };
                if cell.distance_to_border == 0 { return false; }
                let p = Vec3::new(
                    min.x + u as f32 * 12. + 6.,
                    cell.height,
                    min.z + v as f32 * 12. + 6.,
                );
                Vec3::sub(&p, anchor).norm2() <= PICKUP_REACH * PICKUP_REACH
            };
            within(x, z) || (x - 9..=x + 9).any(|u| (z - 9..=z + 9).any(|v| within(u, v)))
        };
        if has_stand(layer) { return None; }
        (0..self.layer_count()).find(|&l| l != layer && has_stand(l))
    }

    fn interaction_layer(&self, layer: usize, anchor: &Vec3) -> usize {
        // The west campsite in all three Shushan variants is outside
        // layer 0's entire grid. Keep any in-bounds placement, including
        // a blocked cell: furniture may be directly above another floor.
        if !self.native || self.point_at(layer, anchor).is_some() {
            return layer;
        }
        (0..self.layer_count()).find(|&other| {
            self.point_at(other, anchor).is_some_and(|cell| {
                cell.distance_to_border != 0 && (cell.height - anchor.y).abs() <= 45.
            })
        }).unwrap_or(layer)
    }

    fn switch_step(&self, layer: usize, from: Vec3, mut to: Vec3) -> Option<Vec3> {
        let steps = ((to.x - from.x).hypot(to.z - from.z) / 3.).ceil().max(1.) as usize;
        let mut height = from.y;
        for i in 1..=steps {
            let p = Vec3::lerp(&from, &to, i as f32 / steps as f32);
            let cell = self.point_at(layer, &p)?;
            if cell.distance_to_border == 0 || !cell.height.is_finite()
                || (cell.height - height).abs() > 45.
            {
                return None;
            }
            height = cell.height;
        }
        to.y = height;
        Some(to)
    }

    fn walkable_segment_height(&self, layer: usize, from: &Vec3, to: &Vec3) -> Option<f32> {
        let block = self.cell_size(layer)?;
        let sample_step = (block.0.min(block.1) * 0.5).max(1.);
        let dx = to.x - from.x;
        let dz = to.z - from.z;
        let samples = (dx.hypot(dz) / sample_step).ceil().max(1.) as usize;
        let mut height = from.y;
        for sample in 1..=samples {
            let t = sample as f32 / samples as f32;
            let point = self.point_at(layer, &Vec3::new(from.x + dx * t, height, from.z + dz * t))?;
            if point.distance_to_border == 0 {
                return None;
            }
            height = point.height;
        }
        Some(height)
    }

    fn pickup_route(&self, layer: usize, from: &Vec3, target: Vec3) -> Option<VecDeque<Vec3>> {
        let Some(map) = self.nav_file.maps.get(layer) else {
            return Some(VecDeque::new());
        };
        const VERTICAL_REACH: f32 = 72.;
        let within_height = |height: f32| (target.y - height).abs() <= VERTICAL_REACH;
        if self.walkable_segment_height(layer, from, &target).is_some_and(within_height) {
            return Some(VecDeque::new());
        }

        let (step_x, step_z) = self.cell_size(layer)?;
        let walkable = |(x, z)| self.get(layer, x, z).filter(|point| point.distance_to_border > 0);
        let center = |(x, z), height| {
            Vec3::new(
                map.min_coord.x + (x as f32 + 0.5) * step_x,
                height,
                map.min_coord.z + (z as f32 + 0.5) * step_z,
            )
        };
        let start = self.cell_at(layer, from)?;
        let goal = self.cell_at(layer, &target)?;
        let start_height = walkable(start)?.height;
        let exact_goal = walkable(goal).is_some_and(|point| within_height(point.height));
        // Some items are tucked behind the edge of the authored walkable area.
        // Allow a nearby stand position for those items only.
        let ground_reach = (3. * step_x.max(step_z)).clamp(30., 45.);
        let mut nearest = None;
        let mut nearest_distance = f32::INFINITY;
        let mut parents = BTreeMap::from([(start, (start, start_height))]);
        let mut queue = VecDeque::from([(start, start_height, 0)]);
        while let Some((cell, height, steps)) = queue.pop_front() {
            if exact_goal && cell == goal {
                nearest = Some(cell);
                break;
            }
            if !exact_goal && within_height(height) {
                let stand = center(cell, height);
                let distance = (stand.x - target.x).hypot(stand.z - target.z);
                // Props placed on tables or other furniture can sit farther past
                // the NAV edge than items laid directly on the floor.
                let reach = if target.y - height > 16. { 64. } else { ground_reach };
                if distance <= reach && distance < nearest_distance {
                    nearest = Some(cell);
                    nearest_distance = distance;
                }
            }
            if steps == 48 {
                continue;
            }
            // Cardinal steps avoid clipping the corners of blocked cells.
            let (x, z) = cell;
            for next in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                if parents.contains_key(&next) {
                    continue;
                }
                if let Some(point) = walkable(next) {
                    parents.insert(next, (cell, point.height));
                    queue.push_back((next, point.height, steps + 1));
                }
            }
        }
        let mut cell = nearest?;
        let mut route = VecDeque::new();
        if exact_goal {
            route.push_front(target);
        }
        loop {
            let (parent, height) = parents[&cell];
            route.push_front(center(cell, height));
            if cell == start {
                break;
            }
            cell = parent;
        }
        Some(route)
    }

    pub fn new(nav_file: NavFile, native: bool) -> Self {
        let mut block_sizes = vec![];
        for i in 0..nav_file.maps.len() {
            let area = Vec3::sub(&nav_file.maps[i].max_coord, &nav_file.maps[i].min_coord);
            let width = nav_file.maps[i].width + 1;
            let height = nav_file.maps[i].height + 1;
            block_sizes.push((area.x / width as f32, area.z / height as f32))
        }
        Self {
            nav_file,
            block_sizes,
            native,
            jump_areas: Vec::new(),
            enabled_groups: RefCell::new(HashSet::new()),
            floors: RefCell::new(BTreeMap::new()),
            flowers: RefCell::default(),
            box_cells: RefCell::default(),
            hidden_boxes: RefCell::default(),
            crate_tops: RefCell::default(),
        }
    }

    pub fn round_nav_coord(&self, layer: usize, nav_coord: (f32, f32)) -> (i32, i32) {
        let nav_coord_floor = (
            (nav_coord.0.floor() as i32).clamp(0, self.nav_file.maps[layer].width as i32 - 1),
            (nav_coord.1.floor() as i32).clamp(0, self.nav_file.maps[layer].height as i32 - 1),
        );

        nav_coord_floor
    }

    pub fn layer_count(&self) -> usize {
        self.nav_file.maps.len()
    }

    pub fn get_map_size(&self, layer: usize) -> (usize, usize) {
        (
            self.nav_file.maps[layer].width as usize,
            self.nav_file.maps[layer].height as usize,
        )
    }

    fn in_jump_area(&self, layer: usize, cell: (i32, i32), padding: i32) -> bool {
        self.jump_areas.iter().any(|&(area_layer, min, max)| {
            area_layer == layer && super::field_jump::contains_cell(cell, min, max, padding)
        })
    }

    fn is_jump_gap(&self, layer: usize, flags: u32) -> bool {
        (flags as u8) < 2 && (flags >> 8) as u8 == 1 && self.jump_areas.iter().any(|a| a.0 == layer)
    }

    pub fn get(&self, layer: usize, nav_coord_x: i32, nav_coord_z: i32) -> Option<NavMapPoint> {
        self.get_except(layer, nav_coord_x, nav_coord_z, None)
    }

    fn get_except(
        &self,
        layer: usize,
        nav_coord_x: i32,
        nav_coord_z: i32,
        ignore: Option<u16>,
    ) -> Option<NavMapPoint> {
        let mut point = self.support(layer, nav_coord_x, nav_coord_z, ignore)?;
        if self.native && self.blocked_by_box(layer, nav_coord_x, nav_coord_z, ignore) {
            point.distance_to_border = 0;
        }
        Some(point)
    }

    fn support(
        &self,
        layer: usize,
        nav_coord_x: i32,
        nav_coord_z: i32,
        ignore: Option<u16>,
    ) -> Option<NavMapPoint> {
        let map = self.nav_file.maps.get(layer)?;
        if nav_coord_x < 0
            || nav_coord_z < 0
            || nav_coord_x as u32 >= map.width
            || nav_coord_z as u32 >= map.height
        {
            None
        } else {
            let mut point = map.map[nav_coord_z as usize][nav_coord_x as usize];
            if self.native {
                // Native NAV cells contain separate clearance/group bytes (0x4214eb).
                let clearance = point.distance_to_border as u8;
                let group = (point.distance_to_border >> 8) as u8;
                let floor = self.floor_in_cell(layer, nav_coord_x, nav_coord_z)
                    .map(|(_, floor)| floor);
                // 0x421020 uses terrain OR the platform's own pass bit. Keep
                // the legacy fallback only on layers without jump regions.
                // A ravine continues beyond its launch rectangles. Both
                // stick movement and A* must reject even its outer edges.
                let group_open = if group == 1 {
                    !floor.is_some_and(|f| matches!(f.kind, 22 | 34))
                        && !self.is_jump_gap(layer, point.distance_to_border)
                } else {
                    self.enabled_groups.borrow().contains(&group)
                };
                point.distance_to_border =
                    if clearance >= 2 || group_open || floor.is_some_and(|f| f.passable) {
                        clearance.max(2) as u32
                    } else {
                        0
                    };
                if let Some(floor) = floor {
                    // 0x421230 samples even a non-passable platform. The raw
                    // clearance selects whether terrain can support the actor.
                    point.height = match floor.kind {
                        22 | 34 if clearance >= 2 => point.height.max(floor.position.y),
                        29 => floor.position.y + 24.,
                        _ => floor.position.y,
                    };
                }
                self.apply_flower_floor(layer, nav_coord_x, nav_coord_z, &mut point);
                if let Some(entries) = self.crate_tops.borrow().get(&(layer, nav_coord_x, nav_coord_z))
                    && let Some(&(_, height)) = entries.iter().filter(|(id, _)| Some(*id) != ignore)
                        .max_by_key(|(id, _)| id)
                {
                    point.distance_to_border = point.distance_to_border.max(2);
                    point.height = height;
                }
            }
            Some(point)
        }
    }

    pub fn check_connectivity(
        &self,
        layer: usize,
        nav_coord_src: (i32, i32),
        nav_coord_dest: (i32, i32),
    ) -> bool {
        let mut visited = HashSet::new();
        self.check_connectivity_internal(layer, nav_coord_src, nav_coord_dest, &mut visited, 6)
    }

    pub fn print_map(&self) {
        for layer in 0..self.nav_file.maps.len() {
            for j in 0..self.nav_file.maps[layer].height {
                for i in 0..self.nav_file.maps[layer].width {
                    print!(
                        "{} ",
                        self.nav_file.maps[layer].map[j as usize][i as usize].distance_to_border
                    );
                }

                println!();
            }
            println!("==========");
        }
    }

    fn check_connectivity_internal(
        &self,
        layer: usize,
        nav_coord_src: (i32, i32),
        nav_coord_dest: (i32, i32),
        visited: &mut HashSet<(i32, i32)>,
        remaining_steps: i32,
    ) -> bool {
        if nav_coord_src == nav_coord_dest {
            return true;
        }

        if remaining_steps < 0 {
            return false;
        }

        visited.insert(nav_coord_src);

        // Obviously we can optimize this
        let directions = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        for d in &directions {
            let target_coord = (nav_coord_src.0 + d.0, nav_coord_src.1 + d.1);
            if visited.contains(&target_coord) {
                continue;
            }

            if let Some(point) = self.get(layer, target_coord.0, target_coord.1) {
                if point.distance_to_border != 0
                    && self.check_connectivity_internal(
                        layer,
                        target_coord,
                        nav_coord_dest,
                        visited,
                        remaining_steps - 1,
                    )
                {
                    return true;
                }
            }
        }

        visited.remove(&nav_coord_src);
        false
    }
}

#[derive(Clone, Copy)]
pub struct SceNavTrigger {
    id: u16,
    active: bool,
    once: bool,
    nav_coord_min: (i32, i32),
    nav_coord_max: (i32, i32),
    node_type: u16,
    layer: u16,
    sce_proc_id: u32,
}

pub struct SceAabbTrigger {
    id: u16,
    layer: usize,
    active: bool,
    once: bool,
    aabb_coord1: Vec3,
    aabb_coord2: Vec3,
    sce_proc_id: u32,
}

pub struct SceItemTrigger {
    id: u16,
    layer: usize,
    sce_proc_id: u32,
}

pub struct LadderTrigger {
    id: u16,
    active: bool,
    layer: usize,
    position: Vec3,
    nav_coord1: (i32, i32),
    nav_coord2: (i32, i32),
    switch_layer: bool,
    sce_proc_id: u32,
}

impl LadderTrigger {
    fn ends(&self) -> [(usize, (i32, i32)); 2] {
        let other = if self.switch_layer { self.layer ^ 1 } else { self.layer };
        [(self.layer, self.nav_coord1), (other, self.nav_coord2)]
    }
}

#[allow(dead_code)]
pub struct TriggerTarget {}

pub enum LadderTestResult {
    SceProc(u32),
    Traverse { id: u16, entry: Vec3, landing: Vec3, layer: usize },
}

#[cfg(test)]
#[path = "mechanism_tests/loot_oracle.rs"]
mod loot_oracle;

#[cfg(test)]
#[path = "jump_tests.rs"]
mod jump_tests;

#[cfg(test)]
#[path = "ladder_tests.rs"]
mod ladder_tests;

#[cfg(test)]
#[path = "passage_tests.rs"]
mod passage_tests;
