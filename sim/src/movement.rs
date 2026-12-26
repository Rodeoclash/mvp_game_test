//! Character movement: one player, one tick, against the static level.

use std::f32::consts::{FRAC_1_SQRT_2, PI};

use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy};
use rapier3d::prelude::{Capsule, ColliderSet, Pose, QueryFilter, QueryPipeline};
use rapier3d::prelude::{RigidBodySet, Vector};

use crate::angle::{PITCH_RANGE, YAW_RANGE};
use crate::cast::CapsuleCasts;
use crate::config::{Config, SKIN};
use crate::plan::Frame;
use crate::state::Player;

/// Free depth a step must have to be climbed.
const MIN_STEP_WIDTH: f32 = 0.2;
/// Upward travel lost to a collision before it counts as hitting a ceiling.
const CEILING_TOLERANCE: f32 = 1e-4;

/// Moves characters through a level that never changes.
pub struct Mover {
    colliders: ColliderSet,
    /// Leaves are collider indices, as `QueryPipeline` expects.
    bvh: Bvh,
    /// Always empty: queries need a body set, but level colliders have no body.
    bodies: RigidBodySet,
    controller: KinematicCharacterController,
    /// The player's shape shrunk by `SKIN` on every side.
    capsule: Capsule,
    /// From the feet to the centre of the capsule.
    feet_to_center: Vector,
    dt: f32,
    move_speed: f32,
    jump_velocity: f32,
    gravity: f32,
}

impl Mover {
    pub fn new(config: &Config, colliders: ColliderSet) -> Mover {
        let bvh = Bvh::from_iter(
            BvhBuildStrategy::Binned,
            colliders.iter().map(|(handle, collider)| {
                let (index, _generation) = handle.into_raw_parts();
                (index as usize, collider.compute_aabb())
            }),
        );
        let max_slope = config.max_slope_deg * (PI / 180.0);
        let half_height = config.player_height / 2.0;
        Mover {
            colliders,
            bvh,
            bodies: RigidBodySet::new(),
            controller: KinematicCharacterController {
                up: Vector::Y,
                offset: CharacterLength::Absolute(SKIN),
                slide: true,
                autostep: Some(CharacterAutostep {
                    max_height: CharacterLength::Absolute(config.step_height),
                    min_width: CharacterLength::Absolute(MIN_STEP_WIDTH),
                    include_dynamic_bodies: false,
                }),
                max_slope_climb_angle: max_slope,
                min_slope_slide_angle: max_slope,
                snap_to_ground: Some(CharacterLength::Absolute(config.step_height)),
                ..KinematicCharacterController::default()
            },
            capsule: Capsule::new_y(
                half_height - config.player_radius,
                config.player_radius - SKIN,
            ),
            feet_to_center: Vector::new(0.0, half_height, 0.0),
            dt: config.dt,
            move_speed: config.move_speed,
            jump_velocity: config.jump_velocity,
            gravity: config.gravity,
        }
    }

    /// Advances `player` by one tick of input.
    pub fn step(&self, player: &mut Player, frame: Frame) {
        player.yaw = (player.yaw + i32::from(frame.yaw_delta)).rem_euclid(YAW_RANGE.end() + 1);
        player.pitch = (player.pitch + i32::from(frame.pitch_delta))
            .clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());

        if player.grounded {
            player.vel_y = if frame.jump { self.jump_velocity } else { 0.0 };
        }
        player.vel_y -= self.gravity * self.dt;

        let velocity = wish_direction(player.yaw, frame) * self.move_speed
            + Vector::new(0.0, player.vel_y, 0.0);
        let desired = velocity * self.dt;
        let feet = Vector::from(player.pos);
        let movement = self.controller.move_shape(
            self.dt,
            &self.level(),
            &self.capsule,
            &Pose::from_translation(feet + self.feet_to_center),
            desired,
            |_| {},
        );

        player.pos = (feet + movement.translation).into();
        player.grounded = movement.grounded;
        let landed = player.grounded && player.vel_y < 0.0;
        let hit_ceiling =
            player.vel_y > 0.0 && movement.translation.y < desired.y - CEILING_TOLERANCE;
        if landed || hit_ceiling {
            player.vel_y = 0.0;
        }
    }

    fn level(&self) -> QueryPipeline<'_> {
        QueryPipeline {
            dispatcher: &CapsuleCasts,
            bvh: &self.bvh,
            bodies: &self.bodies,
            colliders: &self.colliders,
            filter: QueryFilter::default(),
        }
    }
}

/// Horizontal unit vector the input asks to move along, or zero.
fn wish_direction(yaw: i32, frame: Frame) -> Vector {
    let angle = yaw as f32 * (PI / 18000.0);
    let (sin, cos) = (libm::sinf(angle), libm::cosf(angle));
    let forward = Vector::new(-sin, 0.0, -cos);
    let right = Vector::new(cos, 0.0, -sin);
    let wish = forward * f32::from(frame.forward) + right * f32::from(frame.strafe);
    if frame.forward != 0 && frame.strafe != 0 {
        wish * FRAC_1_SQRT_2
    } else {
        wish
    }
}
