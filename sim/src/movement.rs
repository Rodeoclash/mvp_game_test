//! Character movement: one player, one tick, against obstacles that stand still.

use std::f32::consts::{FRAC_1_SQRT_2, PI};

use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::prelude::{Capsule, Pose, QueryPipeline, Vector};

use crate::config::{Config, SKIN};
use crate::plan::{Frame, Input};
use crate::state::Player;

/// Free depth a step must have to be climbed.
const MIN_STEP_WIDTH: f32 = 0.2;
/// Upward travel lost to a collision before it counts as hitting a ceiling.
const CEILING_TOLERANCE: f32 = 1e-4;
/// More than the controller looks beyond the movement and the step height: the
/// step width, the skin, and 5 cm in search of the ground.
const LOOKAHEAD: f32 = 0.5;

/// Moves characters through a level.
pub struct Mover {
    controller: KinematicCharacterController,
    /// The player's shape shrunk by `SKIN` on every side.
    capsule: Capsule,
    /// From the feet to the centre of the capsule.
    feet_to_center: Vector,
    dt: f32,
    /// Horizontal, outside and in a burst frame.
    strides: [f32; 2],
    /// What they are multiplied by with a zone up.
    watch_move_factor: f32,
    jump_velocity: f32,
    gravity: f32,
    step_height: f32,
}

impl Mover {
    pub fn new(config: &Config) -> Mover {
        let max_slope = config.max_slope_deg * (PI / 180.0);
        let half_height = config.player_height / 2.0;
        Mover {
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
            strides: [false, true].map(|is_burst| config.stride(is_burst)),
            watch_move_factor: config.watch_move_factor,
            jump_velocity: config.jump_velocity,
            gravity: config.gravity,
            step_height: config.step_height,
        }
    }

    /// A distance from the player's body beyond which nothing can influence its
    /// next tick, whatever the input.
    pub fn reach(&self, player: &Player) -> f32 {
        let vertical = player.vel_y.abs().max(self.jump_velocity) + self.gravity * self.dt;
        self.strides[1] + vertical * self.dt + self.step_height + LOOKAHEAD
    }

    /// Advances `player` by one tick of input, which has turned it already. Returns
    /// how far it moved.
    pub fn step(&self, obstacles: &QueryPipeline, player: &mut Player, input: Input) -> Vector {
        let Input {
            frame,
            is_burst,
            is_watching,
        } = input;
        let mut stride = self.strides[usize::from(is_burst)];
        if is_watching {
            stride *= self.watch_move_factor;
        }
        if player.grounded {
            player.vel_y = if frame.jump { self.jump_velocity } else { 0.0 };
        }
        player.vel_y -= self.gravity * self.dt;

        let desired = wish_direction(player.yaw, frame) * stride
            + Vector::new(0.0, player.vel_y * self.dt, 0.0);
        let feet = Vector::from(player.pos);
        let movement = self.controller.move_shape(
            self.dt,
            obstacles,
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
        movement.translation
    }
}

/// Horizontal unit vector the input asks to move along, or zero.
pub fn wish_direction(yaw: i32, frame: Frame) -> Vector {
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
