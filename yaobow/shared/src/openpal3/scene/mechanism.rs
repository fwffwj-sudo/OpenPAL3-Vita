//! Clean-room PAL3 mechanism rules, traced in the supplied original executable.
//! SCE 124: 0x438350; SCE 126: 0x438390; dispatcher: 0x424c20.
//! Type 23: 0x425b25..0x425c86, completion/link: 0x429396..0x42953d.
//! Type 22: 0x4259d9..0x425a88, motion: 0x428a66..0x428ba7 (30 units/s).
//! Types 7/8: 0x4251a4, 0x427edd; type 31: 0x4263c6, 0x42971c.
//! Type 5 path motion: 0x41f120/0x427444..0x427cda; type 41: 0x426b7e/0x429917.
//! Plates/hazards: 0x426273/0x429547; linked CVD/movers: 0x42594a/0x42652b.
//! Type 24 pickups: 0x425e36/0x4289e8; type 26 chests: 0x425f40/0x428bac.
//! Boarding: 0x42b450/0x42b510; manual switch action: 0x425c89/0x42924b.
//! Type 33: 0x426476, 0x42f49d; type 22 waiting: 0x428aba/0x428b58.
//! The scene dispatches sound requests, linked actions and camera targets.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

use crate::openpal3::loaders::scn_loader::ScnNode;
use crate::openpal3::scene::path::Polyline;
use radiance::math::Vec3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechanismState {
    pub remaining: u8,
    pub switched: u8,
    pub height: f32,
    pub raised: bool,
    // PAL3 +0xd1 is independent of activity, footprint and the lift's phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_passable: Option<bool>,
    pub motion: Option<f32>,
    // gbEngine accumulates the scaled f32 delta in a double clock. Older
    // serialized f32 values are still ordinary JSON numbers.
    pub animation_time: Option<f64>,
    #[serde(default)]
    pub native: Option<NativeState>,
    #[serde(default)]
    pub layer: Option<u16>,
    #[serde(default)]
    pub platform: Option<PlatformState>,
    #[serde(default)]
    pub interaction: Option<SwitchInteraction>,
    #[serde(default)]
    pub action: Option<MechanismAction>,
    #[serde(default)]
    pub hazard: Option<HazardState>,
    #[serde(default)]
    pub chest: Option<ChestState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChestState {
    pub attempts: u8,
    pub phase: ChestPhase,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChestPhase {
    Closed,
    Approach(ApproachInteraction),
    Action {
        player: String,
        #[serde(skip)]
        started: bool,
    },
    Opening {
        role: i32,
        elapsed: f64,
    },
    Opened,
}

#[derive(Debug, PartialEq)]
pub struct ChestReward {
    pub role: i32,
    pub experience: i32,
    pub favor: i32,
}

impl ChestState {
    pub fn try_open(&mut self, color: usize, role: usize, roll: u16) -> bool {
        // Original 0x428ccb..0x428cf4 indexes the packed SCN color, not the model name.
        const THRESHOLDS: [[u16; 5]; 5] = [
            [50, 50, 50, 80, 30],
            [50, 50, 30, 50, 80],
            [80, 30, 50, 50, 50],
            [30, 50, 80, 50, 50],
            [50, 80, 50, 30, 50],
        ];
        let opened = roll % 100 <= THRESHOLDS[color][role];
        if !opened {
            self.attempts = self.attempts.saturating_add(1).min(3);
        }
        opened
    }

    pub fn reward(&self, role: i32) -> ChestReward {
        ChestReward {
            role,
            experience: [55, 33, 11]
                .get(self.attempts as usize)
                .copied()
                .unwrap_or(0),
            favor: if self.attempts >= 3 && role != 0 {
                -2
            } else {
                0
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HazardState {
    pub elapsed: f32,
    pub swing: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionPhase {
    Idle,
    Approach,
    Animating,
    Moving,
    Complete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechanismAction {
    pub phase: ActionPhase,
    pub player: Option<String>,
    pub position: Vec3,
    pub(super) origin: Vec3,
    pub(super) target: Vec3,
    pub(super) elapsed: f32,
    pub animation_complete: bool,
}

impl MechanismAction {
    pub(super) fn idle(position: Vec3) -> Self {
        Self {
            phase: ActionPhase::Idle,
            player: None,
            position,
            origin: position,
            target: position,
            elapsed: 0.,
            animation_complete: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PickupState {
    pub claimed: bool,
    pub interaction: Option<ApproachInteraction>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub approach_waypoints: VecDeque<Vec3>,
    #[serde(skip)]
    pub waiting_for_script: bool,
    #[serde(skip)]
    pub pose_playback: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApproachInteraction {
    pub player: String,
    pub target: Vec3,
    // Direct PAL3 object walks retain the original line for the stop test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_from: Option<Vec3>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransportState {
    pub phase: TransportPhase,
    pub distance: f32,
    pub rider: Option<String>,
    pub approach: Option<ApproachInteraction>,
    pub exit: Option<Vec3>,
    pub waypoint: usize,
    pub direction: i8,
    pub elapsed: f32,
    pub duration: f32,
    pub incoming: Vec3,
    pub position: Vec3,
}

impl TransportState {
    pub(super) fn start_segment(&mut self, points: &[Vec3], direction: i8) {
        let next = (self.waypoint as isize + direction as isize) as usize;
        self.direction = direction;
        self.elapsed = 0.;
        self.duration = Vec3::sub(&points[next], &points[self.waypoint]).norm() / 90.;
        self.phase = TransportPhase::Segment;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TransportPhase {
    Start,
    End,
    Boarding,
    Outbound,
    Return,
    Disembarking,
    Select,
    Segment,
}

// Every arrival enqueues its own two-second wait and follow command.
// A second scripted ride can start while the first timer is running.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct PlatformWait {
    elapsed: f32,
    pending: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformState {
    pub rider: Option<String>,
    pub boarding_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_wait: Option<PlatformWait>,
    #[serde(default)]
    pub pickup: Option<PickupState>,
    #[serde(default)]
    pub transport: Option<TransportState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchInteraction {
    pub player: String,
    pub target: Vec3,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_from: Option<Vec3>,
    pub phase: SwitchPhase,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SwitchPhase {
    Approach,
    Action {
        #[serde(skip)]
        started: bool,
    },
    Animating,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeState {
    pub active: bool,
    pub rotation: f32,
    pub rotation_target: Option<f32>,
    pub movement: Option<Movement>,
    pub completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Movement {
    from: f32,
    to: f32,
    elapsed: f32,
    duration: f32,
}

impl Movement {
    fn new(from: f32, to: f32, duration: f32) -> Self {
        Self {
            from,
            to,
            elapsed: 0.,
            duration,
        }
    }

    fn update(&mut self, delta_sec: f32) -> (f32, bool) {
        self.elapsed = (self.elapsed + delta_sec).min(self.duration);
        let fraction = if self.duration > 0. {
            self.elapsed / self.duration
        } else {
            1.
        };
        // Native action type 1, 0x42f4d2: half-cosine easing.
        let weight = (1. - (std::f32::consts::PI * fraction).cos()) * 0.5;
        (
            self.from * (1. - weight) + self.to * weight,
            self.elapsed >= self.duration,
        )
    }
}

pub struct Mechanism {
    pub id: u16,
    pub kind: u16,
    pub active: bool,
    pub(super) accepts_f: bool,
    pub(super) flower_switch: bool,
    pub layer: u16,
    pub position: radiance::math::Vec3,
    pub state: MechanismState,
    pub target: u16,
    proc_id: u32,
    mode: i32,
    persistent_switch: bool,
    initial_floor_passable: Option<bool>,
    target_height: f32,
    path: Option<Polyline>,
    rotation: f32,
    amplitude: f32,
    sound: String,
}

#[derive(Debug, PartialEq)]
pub enum Activation {
    Ignored,
    Script(u32),
    Started,
    Interact,
}

impl Mechanism {
    pub fn from_node(node: &ScnNode) -> Option<Self> {
        // Only the 28 M11 stones use type 17, parameter 3 = 2.
        // They need a saved height but have no interactable trigger.
        match node.node_type {
            17 if node.ladder_nav_coord2.0 == 2 => {}
            5 | 7 | 8 | 11 | 12 | 19 | 22 | 23 | 24 | 26 | 28 | 29 | 30 | 31 | 33 | 34 | 41 => {}
            _ => return None,
        }
        if node.node_type == 26 && node.nav_layer >> 8 >= 5 {
            return None;
        }
        // 420cd0 reads one byte. Packed high bytes also occur on 24/41.
        let layer = if matches!(node.node_type, 23 | 24 | 26 | 41) {
            node.nav_layer & 0xff
        } else {
            node.nav_layer
        };
        let path = (node.node_type == 5)
            .then(|| Polyline::new(&node.path_waypoints))
            .flatten();
        if node.node_type == 5 && path.is_none() {
            log::warn!("PAL3 path transport {} has no valid path", node.index);
            return None;
        }
        if node.node_type == 23 && !matches!(node.ladder_nav_coord2.0, 0 | 1) {
            log::warn!(
                "PAL3 switch {} has an unsupported special effect parameter",
                node.index
            );
        }
        // 0x42ad40 initializes the runtime flag after copying the SCN record.
        let initial_floor_passable = match node.node_type {
            22 | 34 if node.name == "+3" => Some(node.w24 >> 8 != 0),
            22 => Some(node.ladder_nav_coord2.1 as u8 != 0),
            23 if node.ladder_nav_coord1.0 == 1 => Some(node.switch_state != 0),
            34 => Some(true),
            _ => None,
        };
        Some(Self {
            id: node.index,
            initial_floor_passable,
            kind: node.node_type,
            active: node.active != 0,
            layer,
            position: node.position,
            state: MechanismState {
                remaining: node.remaining_triggers,
                switched: node.switch_state,
                height: node.position.y,
                raised: false,
                floor_passable: initial_floor_passable,
                motion: None,
                animation_time: None,
                native: matches!(node.node_type, 7 | 8 | 30 | 31).then_some(NativeState {
                    active: node.active != 0,
                    rotation: node.rotation,
                    rotation_target: None,
                    movement: None,
                    completed: false,
                }),
                layer: Some(layer),
                platform: matches!(node.node_type, 5 | 22 | 24 | 41).then_some(PlatformState {
                    rider: None,
                    boarding_pending: false,
                    follow_wait: None,
                    pickup: matches!(node.node_type, 24 | 41).then_some(PickupState {
                        claimed: false,
                        interaction: None,
                        approach_waypoints: VecDeque::new(),
                        waiting_for_script: false,
                        pose_playback: None,
                    }),
                    transport: (node.node_type == 5).then_some(TransportState {
                        phase: TransportPhase::Start,
                        distance: 0.,
                        rider: None,
                        approach: None,
                        exit: None,
                        waypoint: 0,
                        direction: 1,
                        elapsed: 0.,
                        duration: 0.,
                        incoming: Vec3::new(0., 0., 1.),
                        position: node
                            .path_waypoints
                            .first()
                            .copied()
                            .unwrap_or(node.position),
                    }),
                }),
                interaction: None,
                action: matches!(node.node_type, 11 | 19 | 29 | 33 | 34)
                    .then(|| MechanismAction::idle(node.position)),
                hazard: (node.node_type == 28).then_some(HazardState {
                    elapsed: 0.,
                    swing: 0.,
                }),
                chest: (node.node_type == 26).then_some(ChestState {
                    attempts: 0,
                    phase: ChestPhase::Closed,
                }),
            },
            target: node.w148,
            proc_id: node.sce_proc_id,
            accepts_f: node.w24 & 2 != 0,
            flower_switch: node.node_type == 23 && node.ladder_nav_coord2.0 == 1,
            mode: if matches!(node.node_type, 5 | 11 | 12 | 28) {
                node.ladder_nav_coord1.0
            } else {
                node.ladder_nav_coord1.1
            },
            persistent_switch: node.ladder_nav_coord1.0 != 0,
            target_height: node.ladder_nav_coord1.0 as f32,
            path,
            rotation: node.rotation,
            amplitude: node.ladder_nav_coord1.1 as f32,
            sound: {
                let bytes: Vec<_> = node
                    .dw184
                    .iter()
                    .skip(1)
                    .take(4)
                    .flat_map(|v| v.to_le_bytes())
                    .take_while(|&b| b != 0)
                    .collect();
                String::from_utf8_lossy(&bytes).into_owned()
            },
        })
    }

    pub fn restore(&mut self, state: &MechanismState) {
        let initial_native = self.state.native.clone();
        let initial_platform = self.state.platform.clone();
        let initial_action = self.state.action.clone();
        let initial_hazard = self.state.hazard.clone();
        let initial_chest = self.state.chest.clone();
        self.state = state.clone();
        // A legacy save may be loaded over a different runtime pass state.
        // A raised lift has already reached its first stop.
        if self.state.floor_passable.is_none() {
            self.state.floor_passable = match self.kind {
                22 if self.state.raised => Some(true),
                // Legacy saves only retained the switch byte. A manual
                // gate being operated has not finished its CVD yet.
                23 if self.persistent_switch => Some((self.state.switched != 0)
                    ^ self.state.interaction.as_ref().is_some_and(|i| {
                        matches!(i.phase, SwitchPhase::Action { .. } | SwitchPhase::Animating)
                    })),
                _ => self.initial_floor_passable,
            };
        }
        if self.state.native.is_none() {
            self.state.native = initial_native;
        }
        if let Some(native) = &self.state.native {
            self.active = native.active;
        }
        if self.state.platform.is_none() {
            self.state.platform = initial_platform;
        }
        if self.state.action.is_none() {
            self.state.action = initial_action;
            // Older PAL3 saves only stored the final height of a spent plate.
            if self.kind == 33 && self.state.remaining == 0 {
                if let Some(action) = self.state.action.as_mut() {
                    action.position.y = self.state.height;
                    action.phase = ActionPhase::Complete;
                }
            }
        }
        if self.state.hazard.is_none() {
            self.state.hazard = initial_hazard;
        }
        if self.state.chest.is_none() {
            self.state.chest = initial_chest;
        }
        if matches!(self.kind, 24 | 41)
            && self
                .state
                .platform
                .as_ref()
                .is_none_or(|state| state.pickup.is_none())
        {
            self.state.platform = Some(PlatformState {
                rider: None,
                boarding_pending: false,
                follow_wait: None,
                pickup: Some(PickupState {
                    claimed: false,
                    interaction: None,
                    approach_waypoints: VecDeque::new(),
                    waiting_for_script: false,
                    pose_playback: None,
                }),
                transport: None,
            });
        }
        if self.kind == 5
            && self
                .state
                .platform
                .as_ref()
                .is_none_or(|state| state.transport.is_none())
        {
            self.state.platform = Some(PlatformState {
                rider: None,
                boarding_pending: false,
                follow_wait: None,
                pickup: None,
                transport: Some(TransportState {
                    phase: TransportPhase::Start,
                    distance: 0.,
                    rider: None,
                    approach: None,
                    exit: None,
                    waypoint: 0,
                    direction: 1,
                    elapsed: 0.,
                    duration: 0.,
                    incoming: Vec3::new(0., 0., 1.),
                    position: self
                        .path
                        .as_ref()
                        .map(Polyline::first)
                        .unwrap_or(self.position),
                }),
            });
        }
        if self.pickup_claimed() {
            self.active = false;
        }
        self.layer = self.state.layer.unwrap_or_else(|| {
            if self.kind == 22 && self.mode != 0 {
                u16::from(self.state.raised)
            } else {
                self.layer
            }
        });
        if matches!(self.kind, 23 | 24 | 26 | 41) {
            self.layer &= 0xff;
        }
        self.state.layer = Some(self.layer);
        if let Some(SwitchInteraction {
            phase: SwitchPhase::Action { started },
            ..
        }) = &mut self.state.interaction
        {
            *started = false;
        }
    }

    pub fn restore_raised(&mut self) {
        self.state.height = self.target_height;
        self.state.raised = true;
        self.state.floor_passable = Some(true);
        if self.mode != 0 {
            self.layer = 1;
            self.state.layer = Some(1);
        }
    }

    pub fn activate(&mut self, scripted: bool) -> Activation {
        // Explicit Trigger ignores visibility/active, but not the use counter.
        if self.state.remaining == 0 || (!scripted && !self.active) {
            return Activation::Ignored;
        }
        if matches!(self.kind, 5 | 11 | 12 | 17 | 24 | 26 | 30 | 33 | 41) {
            return Activation::Ignored;
        }
        if self.kind == 28 {
            if !scripted || self.mode != 1 {
                return Activation::Ignored;
            }
            self.state.switched = u8::from(self.state.switched == 0);
            return Activation::Started;
        }
        if let Some(action) = &mut self.state.action {
            if action.phase != ActionPhase::Idle {
                return Activation::Ignored;
            }
            if self.kind == 29 {
                return if scripted {
                    Activation::Ignored
                } else {
                    Activation::Interact
                };
            }
            if !scripted {
                return Activation::Ignored;
            }
            action.elapsed = 0.;
            if self.kind == 19 {
                action.phase = ActionPhase::Animating;
                self.state.animation_time = Some(0.);
            } else {
                action.phase = ActionPhase::Moving;
                action.origin = action.position;
                // 0x426570 uses the authored value directly in x87 sin/cos,
                // unlike the degree-to-radian conversion in the model transform.
                let distance = if self.target_height > 0. {
                    self.target_height
                } else {
                    120.
                };
                let (sin, cos) = (self.rotation as f64).sin_cos();
                // Native spills sin, but keeps the Z product extended through translation.
                action.target = Vec3::new(
                    action.position.x + (cos * distance as f64) as f32,
                    action.position.y,
                    (action.position.z as f64 + sin as f32 as f64 * distance as f64) as f32,
                );
                if self.state.remaining != u8::MAX {
                    self.state.remaining -= 1;
                }
            }
            return Activation::Started;
        }
        if self.kind == 23 {
            if self.state.animation_time.is_some() || self.state.interaction.is_some() {
                return Activation::Ignored;
            }
            if !scripted {
                return self.manual_switch_action();
            } else if self.mode == 0 {
                return Activation::Ignored;
            }
            self.start_switch_animation();
        } else if matches!(self.kind, 7 | 8 | 31) {
            let native = self.state.native.as_mut().unwrap();
            if !scripted || native.rotation_target.is_some() || native.completed {
                return Activation::Ignored;
            }
            if self.kind == 31 {
                // Retriggers still call the proc. Deactivation after the first
                // movement prevents subsequent native queued moves from running.
                if native.movement.is_none() {
                    native.movement = Some(Movement::new(
                        self.state.height,
                        self.target_height,
                        (self.target_height - self.state.height).abs() * 0.25,
                    ));
                }
            } else {
                native.rotation_target = Some(native.rotation + 90.);
            }
        } else {
            if !scripted || self.state.motion.is_some() {
                return Activation::Ignored;
            }
            self.state.motion = Some(if self.state.raised {
                self.position.y
            } else {
                self.target_height
            });
            if let Some(platform) = &mut self.state.platform {
                platform.boarding_pending = true;
                platform.rider = None;
            }
        }
        if self.kind != 31 && self.state.remaining != u8::MAX {
            self.state.remaining -= 1;
        }
        Activation::Started
    }

    pub fn begin_switch_action(&mut self) {
        self.state.switched = u8::from(self.state.switched == 0);
        if self.state.remaining != u8::MAX {
            self.state.remaining -= 1;
        }
        if let Some(interaction) = &mut self.state.interaction {
            interaction.phase = SwitchPhase::Action { started: false };
        }
    }

    pub(super) fn set_crate_gate(&mut self, open: bool, height: f32) -> bool {
        if self.kind != 30 || self.state.switched == u8::from(open) {
            return false;
        }
        let Some(native) = self.state.native.as_mut() else { return false };
        // 42c030 releases the passage before the stone has finished sinking.
        self.state.switched = u8::from(open);
        let to = self.position.y - if open { (height - 2.).max(0.) } else { 0. };
        native.movement = Some(Movement::new(self.state.height, to, 2.));
        true
    }

    pub(super) fn crate_proc(&self) -> Option<u32> {
        (self.kind == 11 && self.proc_id != 0).then_some(self.proc_id)
    }

    pub fn start_switch_animation(&mut self) {
        self.state.animation_time = Some(0.);
        if let Some(interaction) = &mut self.state.interaction {
            interaction.phase = SwitchPhase::Animating;
        } else {
            self.state.switched = u8::from(self.state.switched == 0);
            // 424c20: a script or linked switch opens a door immediately.
            if self.persistent_switch {
                self.state.floor_passable = Some(self.state.switched != 0);
            }
        }
    }

    pub fn animation_time(&self) -> Option<f32> {
        self.state.animation_time.map(|t| t as f32)
    }

    pub fn pose_at_end(&self) -> bool {
        if let Some(action) = &self.state.action {
            return action.animation_complete;
        }
        self.state.remaining == 0 || (self.persistent_switch && self.state.switched != 0)
    }

    pub fn plate_requirement(&self) -> usize {
        self.target_height.max(0.) as usize
    }

    pub fn begin_plate(&mut self, player: String) {
        let action = self.state.action.as_mut().unwrap();
        action.player = Some(player);
        action.phase = ActionPhase::Approach;
    }

    // PAL3 426476 queues approach, a two-second move, the SCE, then the link.
    // The entry consumes the use, even though no procedure runs yet.
    pub fn begin_contact_plate(&mut self, player: String, from: Vec3) {
        self.begin_plate(player);
        let action = self.state.action.as_mut().unwrap();
        action.origin = from;
        if self.kind == 33 && self.state.remaining != u8::MAX {
            self.state.remaining -= 1;
        }
    }

    pub fn finish_plate_approach(&mut self) {
        let action = self.state.action.as_mut().unwrap();
        if self.kind == 33 {
            action.origin = action.position;
            action.target = action.position;
            action.target.y -= 5.;
            action.elapsed = 0.;
            action.phase = ActionPhase::Moving;
            return;
        }
        action.player = None;
        action.phase = ActionPhase::Animating;
        self.state.animation_time = Some(0.);
    }

    pub fn action_locked(&self) -> bool {
        if !self.active {
            return false;
        }
        if self.kind == 12 {
            return self.state.interaction.is_some();
        }
        if self.kind == 23 {
            // 425bfe waits on the switch even when activated by a linked
            // plate, with no manual role interaction.
            return self.state.animation_time.is_some();
        }
        if self.kind == 22 {
            return self.state.motion.is_some()
                || self
                    .state
                    .platform
                    .as_ref()
                    .is_some_and(|p| p.follow_wait.is_some());
        }
        self.kind != 34
            && self.state.action.as_ref().is_some_and(|action| {
                matches!(
                    action.phase,
                    ActionPhase::Approach | ActionPhase::Animating | ActionPhase::Moving
                )
            })
    }

    pub fn finish_platform_wait(&mut self, delta_sec: f32) -> bool {
        let Some(platform) = self.state.platform.as_mut() else {
            return false;
        };
        let Some(wait) = platform.follow_wait.as_mut() else {
            return false;
        };
        let next = f64::from(wait.elapsed) + f64::from(delta_sec.max(0.));
        if next < 2. {
            wait.elapsed = next as f32;
            return false;
        }
        if wait.pending > 1 {
            wait.pending -= 1;
            wait.elapsed = 0.;
        } else {
            platform.follow_wait = None;
        }
        true
    }

    pub(super) fn switch_sound(&self) -> Option<&str> {
        // 42c660[23 - 3] selects 42c5f1. Type 23 has no fallback sample.
        (self.kind == 23 && !self.sound.is_empty()).then_some(&self.sound)
    }

    pub fn action_sound(&self, variant: bool) -> &str {
        if !self.sound.is_empty() {
            return &self.sound;
        }
        match self.kind {
            19 => "Wg001",
            26 if variant => "wg011",
            26 => "wa004",
            41 => "wg011",
            29 if variant => "We026",
            _ => "Wg005",
        }
    }

    pub fn update_hazard(&mut self, delta_sec: f32, ground: Option<f32>) {
        if !self.active {
            return;
        }
        let Some(hazard) = &mut self.state.hazard else {
            return;
        };
        hazard.elapsed += delta_sec.max(0.);
        if self.mode == 0 {
            hazard.swing = hazard.elapsed.sin() * 24.;
        } else if self.state.switched != 0 {
            self.state.height =
                self.position.y + (hazard.elapsed.sin() + 1.) * self.amplitude * 0.5;
            if let Some(ground) = ground {
                self.state.height = self.state.height.max(ground);
            }
        }
    }

    pub fn hazard_damage(&self) -> Option<f32> {
        (self.active && self.kind == 28 && (self.mode != 1 || self.state.switched != 0))
            .then_some(if self.mode == 1 { 0.15 } else { 0.1 })
    }

    /// Returns true once when a mechanism completes, allowing its link/proc to run.
    pub fn update(&mut self, delta_sec: f32, animation_duration: f32) -> bool {
        let delta_sec = delta_sec.max(0.);
        if let Some(action) = &mut self.state.action {
            if !self.active {
                return false;
            }
            match action.phase {
                ActionPhase::Animating => {
                    let time = self.state.animation_time.get_or_insert(0.);
                    *time += f64::from(delta_sec * 2.);
                    if *time >= f64::from(animation_duration) {
                        self.state.animation_time = None;
                        action.animation_complete = true;
                        if self.kind == 19 {
                            action.phase = ActionPhase::Complete;
                        } else {
                            action.phase = ActionPhase::Moving;
                            action.origin = action.position;
                            action.target = action.position;
                            action.target.y -= 7.;
                            action.elapsed = 0.;
                        }
                    }
                }
                ActionPhase::Moving => {
                    let duration = match self.kind {
                        29 => 2.5,
                        33 => 2.,
                        _ => 4.,
                    };
                    // 42f49d stores a rounded copy, but compares the x87 sum.
                    let sum = f64::from(action.elapsed) + f64::from(delta_sec);
                    let complete = sum >= f64::from(duration);
                    action.elapsed = (sum as f32).min(duration);
                    action.position = super::object_motion::interpolate(
                        action.origin,
                        action.target,
                        action.elapsed / duration,
                    );
                    self.state.height = action.position.y;
                    if complete {
                        action.position = action.target;
                        self.state.height = action.position.y;
                        action.player = None;
                        action.phase =
                            if self.kind == 29 || (self.kind == 33 && self.state.remaining == 0) {
                                ActionPhase::Complete
                            } else {
                                ActionPhase::Idle
                            };
                        return true;
                    }
                }
                _ => {}
            }
            return false;
        }
        if let Some(native) = &mut self.state.native {
            if !self.active {
                return false;
            }
            if let Some(target) = native.rotation_target {
                native.rotation = (native.rotation + delta_sec * 30.).min(target);
                if native.rotation >= target {
                    native.rotation_target = None;
                    return true;
                }
            }
            if let Some(movement) = &mut native.movement {
                let (height, complete) = movement.update(delta_sec);
                self.state.height = height;
                if complete {
                    native.movement = None;
                    if self.kind == 30 {
                        return false;
                    }
                    native.completed = true;
                    native.active = false;
                    self.active = false;
                    return true;
                }
            }
            return false;
        }
        if let Some(time) = &mut self.state.animation_time {
            *time += f64::from(delta_sec * 2.);
            if *time >= f64::from(animation_duration) {
                self.state.animation_time = None;
                // 426eb0: manual doors admit the player only at clip end.
                if self.kind == 23 && self.persistent_switch {
                    self.state.floor_passable = Some(self.state.switched != 0);
                }
                return true;
            }
        }
        if let Some(target) = self.state.motion {
            if !self.active {
                return false;
            }
            // 428a71/428b15 compare the unrounded x87 result first.
            let step = f64::from(delta_sec.max(0.)) * 30.;
            let next = f64::from(self.state.height) + if self.state.raised { -step } else { step };
            self.state.height = next as f32;
            let arrived = if self.state.raised {
                next <= f64::from(target)
            } else {
                next >= f64::from(target)
            };
            if arrived {
                self.state.height = target;
                self.state.raised = !self.state.raised;
                // Both arrival branches of 0x426eb0 set the flag, including descent.
                if self.kind == 22 {
                    self.state.floor_passable = Some(true);
                }
                self.state.motion = None;
                if let Some(platform) = self.state.platform.as_mut() {
                    let wait = platform
                        .follow_wait
                        .get_or_insert_with(PlatformWait::default);
                    wait.pending = wait.pending.saturating_add(1);
                }
                if self.mode != 0 {
                    self.layer = u16::from(self.state.raised);
                    self.state.layer = Some(self.layer);
                }
                return true;
            }
        }
        false
    }

    pub fn completion_proc(&self) -> Option<u32> {
        // Mode 2 already dispatches its script on interaction. That script
        // runs Trigger(124) to animate the lock. Dispatching it again at
        // animation end pulls the player back through the open door.
        let on_end = matches!(self.kind, 22 | 33) || (self.kind == 23 && self.mode != 2);
        (on_end && self.proc_id != 0).then_some(self.proc_id)
    }

    pub fn activation_proc(&self) -> Option<u32> {
        (matches!(self.kind, 24 | 29 | 31 | 41) && self.proc_id != 0).then_some(self.proc_id)
    }

    fn manual_switch_action(&self) -> Activation {
        match self.mode {
            0 => Activation::Interact,
            2 if self.proc_id != 0 => Activation::Script(self.proc_id),
            _ => Activation::Ignored,
        }
    }

    pub(super) fn can_use_switch(&self) -> bool {
        self.kind == 23 && self.accepts_f && self.active && self.state.remaining != 0
            && self.state.animation_time.is_none() && self.state.interaction.is_none()
            && self.manual_switch_action() != Activation::Ignored
    }

    pub(super) fn can_board(&self) -> bool {
        self.kind == 5 && self.active && self.state.remaining != 0 && self.state.switched != 0
            && self.transport().is_some_and(|state| {
                matches!(state.phase, TransportPhase::Start | TransportPhase::End)
            })
    }

    pub(super) fn can_interact_with_gate(&self) -> bool {
        self.kind == 31 && self.active && self.proc_id == 0 && self.state.remaining == 1
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
        if let Some(native) = &mut self.state.native {
            native.active = active;
        }
    }

    pub fn provides_floor(&self) -> bool {
        self.active
            && (self.kind == 5
                && self.transport().is_some_and(|s| {
                    matches!(s.phase, TransportPhase::Start | TransportPhase::End)
                })
                || self.kind == 22
                || self.kind == 29
                || self.kind == 19
                    && self
                        .state
                        .action
                        .as_ref()
                        .is_some_and(|a| a.animation_complete)
                || self.kind == 34
                    && self
                        .state
                        .action
                        .as_ref()
                        .is_some_and(|a| a.phase == ActionPhase::Idle)
                || self.kind == 7
                    && self
                        .state
                        .native
                        .as_ref()
                        .is_some_and(|s| s.rotation_target.is_none()))
    }

    pub fn saved_state(&self) -> MechanismState {
        let mut state = self.state.clone();
        // 42f56e copies the new position to the SCN record only for the last use.
        if self.kind == 33
            && state.remaining != 0
            && state
                .action
                .as_ref()
                .is_some_and(|a| a.phase == ActionPhase::Idle)
        {
            state.height = self.position.y;
            if let Some(action) = &mut state.action {
                action.position = self.position;
            }
        }
        state
    }

    pub fn path(&self) -> Option<&Polyline> {
        self.path.as_ref()
    }

    pub(super) fn rotation(&self) -> f32 {
        self.rotation
    }

    pub fn mode(&self) -> i32 {
        self.mode
    }

    pub fn claim_pickup(&mut self) -> bool {
        let Some(pickup) = self
            .state
            .platform
            .as_mut()
            .and_then(|state| state.pickup.as_mut())
        else {
            return false;
        };
        if pickup.claimed {
            return false;
        }
        pickup.claimed = true;
        pickup.interaction = None;
        pickup.approach_waypoints.clear();
        pickup.waiting_for_script = false;
        pickup.pose_playback = None;
        self.active = false;
        true
    }

    pub(super) fn mouse_searchable(&self) -> bool {
        self.kind == 24 && self.active && self.mode == 1 && !self.pickup_claimed()
    }

    pub fn pickup_claimed(&self) -> bool {
        self.state
            .platform
            .as_ref()
            .and_then(|state| state.pickup.as_ref())
            .is_some_and(|p| p.claimed)
    }

    pub fn set_transport_switch(&mut self, switched: u8) {
        self.state.switched = switched;
        if switched == 0 {
            return;
        }
        let Some(path) = &self.path else {
            return;
        };
        let Some(state) = self
            .state
            .platform
            .as_mut()
            .and_then(|state| state.transport.as_mut())
        else {
            return;
        };
        state.rider = None;
        state.approach = None;
        state.exit = None;
        match state.phase {
            TransportPhase::Start => {
                state.distance = 0.;
                state.phase = TransportPhase::Outbound;
            }
            _ => {
                state.distance = path.total();
                state.phase = TransportPhase::Return;
            }
        }
    }

    pub fn pickup(&self) -> Option<&PickupState> {
        self.state.platform.as_ref()?.pickup.as_ref()
    }

    pub fn pickup_mut(&mut self) -> Option<&mut PickupState> {
        self.state.platform.as_mut()?.pickup.as_mut()
    }

    pub fn transport(&self) -> Option<&TransportState> {
        self.state.platform.as_ref()?.transport.as_ref()
    }

    pub fn take_transport(&mut self) -> Option<TransportState> {
        self.state.platform.as_mut()?.transport.take()
    }

    pub fn put_transport(&mut self, state: TransportState) {
        if let Some(platform) = &mut self.state.platform {
            platform.transport = Some(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mechanism(kind: u16) -> Mechanism {
        Mechanism {
            id: 8,
            kind,
            active: true,
            layer: 0,
            position: radiance::math::Vec3::new(0., 10., 0.),
            state: MechanismState {
                remaining: 1,
                switched: 0,
                height: 10.,
                raised: false,
                floor_passable: None,
                motion: None,
                animation_time: None,
                native: None,
                layer: Some(0),
                platform: None,
                interaction: None,
                action: None,
                hazard: None,
                chest: None,
            },
            target: 3,
            accepts_f: false,
            flower_switch: false,
            proc_id: 500,
            mode: 1,
            persistent_switch: true,
            initial_floor_passable: None,
            target_height: 40.,
            path: None,
            rotation: 0.,
            amplitude: 0.,
            sound: String::new(),
        }
    }

    #[test]
    fn switch_script_mode_defers_toggle_until_explicit_trigger() {
        let mut switch = mechanism(23);
        switch.mode = 2;
        assert_eq!(switch.activate(false), Activation::Script(500));
        assert_eq!(switch.state.remaining, 1);
        assert_eq!(switch.state.switched, 0);
        assert_eq!(switch.activate(true), Activation::Started);
        assert_eq!(switch.state.switched, 1);
        assert_eq!(switch.state.remaining, 0);
        assert!(!switch.update(0.2, 1.));
        assert!(switch.update(0.3, 1.));
        assert_eq!(switch.completion_proc(), None);
        assert!(!switch.update(1., 1.));
        assert_eq!(switch.activate(true), Activation::Ignored);
    }

    #[test]
    fn unlimited_switch_rejects_reentry_but_can_toggle_again() {
        let mut switch = mechanism(23);
        switch.state.remaining = 255;
        switch.mode = 0;
        switch.proc_id = 504;
        assert_eq!(switch.completion_proc(), Some(504));
        switch.mode = 1;
        assert_eq!(switch.completion_proc(), Some(504));
        assert_eq!(switch.activate(false), Activation::Ignored);
        assert_eq!(switch.activate(true), Activation::Started);
        assert_eq!(switch.activate(true), Activation::Ignored);
        assert_eq!(switch.state.switched, 1);
        assert!(switch.update(1., 1.));
        assert_eq!(switch.activate(true), Activation::Started);
        assert_eq!(switch.state.switched, 0);
        assert_eq!(switch.state.remaining, 255);
    }

    #[test]
    fn inactive_platform_accepts_script_but_only_moves_when_active() {
        let mut platform = mechanism(22);
        platform.active = false;
        platform.state.remaining = 255;
        assert_eq!(platform.activate(false), Activation::Ignored);
        assert_eq!(platform.activate(true), Activation::Started);
        assert!(!platform.action_locked());
        assert!(!platform.update(2., 0.));
        assert_eq!(platform.state.height, 10.);
        platform.set_active(true);
        assert!(platform.action_locked());
        assert!(!platform.update(0.5, 0.));
        assert_eq!(platform.state.height, 25.);
        assert!(platform.update(1., 0.));
        assert_eq!(platform.state.height, 40.);
        assert_eq!(platform.activate(true), Activation::Started);
        assert!(platform.update(2., 0.));
        assert_eq!(platform.state.height, 10.);
    }

    #[test]
    fn restored_motion_completes_once_and_retains_nonpersistent_switch_flag() {
        let mut platform = mechanism(22);
        platform.activate(true);
        platform.update(0.5, 0.);
        let mut restored = mechanism(22);
        restored.restore(&platform.saved_state());
        assert!(restored.update(0.5, 0.));
        assert!(!restored.update(1., 0.));
        assert!(restored.state.raised);

        let mut switch = mechanism(23);
        switch.persistent_switch = false;
        switch.state.remaining = 255;
        switch.activate(true);
        switch.update(1., 1.);
        let mut restored = mechanism(23);
        restored.persistent_switch = false;
        restored.restore(&switch.saved_state());
        assert_eq!(restored.state.switched, 1);
        assert!(!restored.pose_at_end());
    }

    fn native_mechanism(kind: u16) -> Mechanism {
        let mut mechanism = mechanism(kind);
        mechanism.state.native = Some(NativeState {
            active: true,
            rotation: 180.,
            rotation_target: None,
            movement: None,
            completed: false,
        });
        mechanism
    }

    #[test]
    fn plate_model_animation_is_blocking_and_inactive_actions_do_not_advance() {
        let mut plate = mechanism(29);
        plate.state.action = Some(MechanismAction {
            phase: ActionPhase::Idle,
            player: None,
            position: plate.position,
            origin: plate.position,
            target: plate.position,
            elapsed: 0.,
            animation_complete: false,
        });
        assert_eq!(plate.activate(true), Activation::Ignored);
        assert_eq!(plate.activate(false), Activation::Interact);
        plate.begin_plate("ROLE_0".into());
        plate.finish_plate_approach();
        plate.set_active(false);
        assert!(!plate.update(10., 2.));
        assert_eq!(plate.animation_time(), Some(0.));
        plate.set_active(true);
        assert!(!plate.update(0.5, 2.));
        assert_eq!(plate.state.height, 10.);
        assert_eq!(plate.animation_time(), Some(1.));
        assert!(!plate.update(0.5, 2.));
        assert_eq!(plate.state.height, 10.);
        assert!(!plate.update(1.25, 2.));
        assert!((plate.state.height - 6.5).abs() < 0.0001);
        assert!(plate.update(1.25, 2.));
        assert_eq!(plate.state.height, 3.);
        assert!(!plate.action_locked());
        assert_eq!(plate.activate(false), Activation::Ignored);
        assert_eq!(plate.state.remaining, 1);
    }

    #[test]
    fn quarter_turn_uses_native_speed_and_only_consumes_accepted_events() {
        for kind in [7, 8] {
            let mut rotating = native_mechanism(kind);
            assert_eq!(rotating.activate(false), Activation::Ignored);
            assert_eq!(rotating.activate(true), Activation::Started);
            assert_eq!(rotating.state.remaining, 0);
            assert_eq!(rotating.state.switched, 0);
            assert_eq!(rotating.activate(true), Activation::Ignored);
            assert!(!rotating.update(1., 0.));
            assert_eq!(rotating.state.native.as_ref().unwrap().rotation, 210.);
            assert!(rotating.update(5., 0.));
            assert_eq!(rotating.state.native.as_ref().unwrap().rotation, 270.);
            assert!(!rotating.update(5., 0.));
        }
    }

    #[test]
    fn unlimited_quarter_turn_restores_inflight_target_and_respects_object_active() {
        let mut rotating = native_mechanism(7);
        rotating.state.remaining = 255;
        rotating.activate(true);
        rotating.update(1., 0.);
        let mut restored = native_mechanism(7);
        restored.restore(&rotating.saved_state());
        restored.set_active(false);
        assert!(!restored.update(10., 0.));
        assert_eq!(restored.state.native.as_ref().unwrap().rotation, 210.);
        restored.set_active(true);
        assert!(restored.update(2., 0.));
        assert!(restored.provides_floor());
        assert_eq!(restored.activate(true), Activation::Started);
        assert!(!restored.provides_floor());
        assert!(restored.update(3., 0.));
        assert_eq!(restored.state.native.as_ref().unwrap().rotation, 360.);
        assert_eq!(restored.state.remaining, 255);
    }

    #[test]
    fn gate_eases_to_absolute_height_then_deactivates_without_toggling_or_spending() {
        let mut gate = native_mechanism(31);
        assert_eq!(gate.activate(true), Activation::Started);
        assert_eq!(gate.activation_proc(), Some(500));
        assert_eq!(gate.completion_proc(), None);
        assert_eq!(gate.state.remaining, 1);
        let duration = (40. - 10.) * 0.25;
        assert!(!gate.update(duration * 0.25, 0.));
        let expected = 10. + 30. * (1. - std::f32::consts::FRAC_1_SQRT_2) * 0.5;
        assert!((gate.state.height - expected).abs() < 0.0001);
        assert!(gate.update(duration, 0.));
        assert_eq!(gate.state.height, 40.);
        assert_eq!(gate.state.switched, 0);
        assert!(!gate.active);
        assert_eq!(gate.activate(true), Activation::Ignored);
        assert!(!gate.update(10., 0.));

        let mut gate = native_mechanism(31);
        gate.target_height = 10.;
        gate.activate(true);
        assert!(gate.update(0., 0.));
        assert_eq!(gate.state.height, 10.);
    }
}
