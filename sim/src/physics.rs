//! One tick of a ball that flies, bounces and rolls through the level, computed
//! by Rapier's rigid-body dynamics.
//!
//! A tick is a pure function of the ball before it. Rapier keeps contacts,
//! impulses, islands, and sleep from step to step, which would make a grenade
//! move differently after its state was encoded and decoded. So every tick gets a
//! new world, with copies of the level's colliders that are within reach, and
//! nothing but the ball leaves it.

use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::prelude::{
    ActiveHooks, ColliderBuilder, ContactModificationContext, IntegrationParameters, PhysicsHooks,
    PhysicsWorld, RigidBodyBuilder, SpringCoefficients, Vector,
};

use crate::config::Config;
use crate::level::{GRENADE_RULE, Level};

/// Into how many passes Rapier may split a tick in which the ball hits something.
/// It stops at the surface and loses the rest of that pass, so more of them make
/// it lose less time.
const CCD_PASSES: usize = 4;
/// Metres to look for colliders beyond the farthest that the ball can get.
const LOOKAHEAD: f32 = 0.1;
/// Natural frequency of the contacts, in hertz. By default they are soft, for
/// stacks of bodies, and a fast ball sinks through the surface.
const STIFFNESS: f32 = 1000.0;
/// A ball that meets a surface slower than this, in metres per second, does not
/// bounce. Rapier only lets contacts bounce when they are new, and here all of them
/// are new in every tick, so a rolling ball would hop.
const BOUNCE_SPEED: f32 = 1.0;

struct NoHops;

impl PhysicsHooks for NoHops {
    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        let bodies = context.bodies;
        let ball = context.rigid_body1.or(context.rigid_body2);
        if let (Some(ball), Some(contacts)) = (ball, context.rigid_mut()) {
            // The only body in the world. The side of the normal does not matter:
            // who leaves a surface does not bounce off it.
            if bodies[ball].linvel().dot(*contacts.normal).abs() < BOUNCE_SPEED {
                *contacts.restitution = 0.0;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub pos: Vector,
    pub vel: Vector,
    /// Radians per second around each axis.
    pub angvel: Vector,
}

/// Moves `ball` by one tick. Returns the unit normal, away from the level, of the
/// most level surface that carried or stopped it, if it touched any.
pub fn step(ball: &mut Ball, config: &Config, level: &Level) -> Option<Vector> {
    let parameters = IntegrationParameters {
        dt: config.dt,
        min_ccd_dt: config.dt / 100.0,
        max_ccd_substeps: CCD_PASSES,
        // Within a pass, contacts are pinned to the ball and turn with it. A ball that
        // rolls turns by radians per tick, so that more iterations lose track of the
        // surface and let it sink in. For one body, a single one is exact.
        num_solver_iterations: 1,
        static_contact_softness: SpringCoefficients::new(STIFFNESS, 10.0),
        // Contacts are worked out anew in every pass of a tick, too.
        contact_recycling: false,
        ..IntegrationParameters::default()
    };
    let speed = ball.vel.length().min(parameters.max_linear_velocity());
    let reach = (speed + config.gravity * config.dt) * config.dt;
    let reach = Vector::splat(reach + config.grenade_body_radius + LOOKAHEAD);

    let mut world = PhysicsWorld {
        gravity: Vector::new(0.0, -config.gravity, 0.0),
        integration_parameters: parameters,
        ..PhysicsWorld::default()
    };
    for collider in level.within(&Aabb::new(ball.pos - reach, ball.pos + reach)) {
        world.colliders.insert(collider.clone());
    }
    let (body, shape) = world.insert(
        RigidBodyBuilder::dynamic()
            .translation(ball.pos)
            .linvel(ball.vel)
            .angvel(ball.angvel)
            .angular_damping(config.grenade_roll_damping)
            // A ball of 5 cm that rolls faster than 2.4 m/s turns faster than Rapier
            // lets a body turn by default.
            .allow_fast_rotation(true)
            .can_sleep(false),
        ColliderBuilder::ball(config.grenade_body_radius)
            .restitution(config.grenade_restitution)
            .restitution_combine_rule(GRENADE_RULE)
            .friction(config.grenade_friction)
            .friction_combine_rule(GRENADE_RULE)
            .active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS),
    );
    world.step_with_events(&NoHops, &());

    let body = &world.bodies[body];
    *ball = Ball {
        pos: body.translation(),
        vel: body.linvel(),
        angvel: body.angvel(),
    };
    world
        .narrow_phase
        .contact_pairs_with(shape)
        .filter_map(|pair| {
            let (impulse, normal) = pair.max_impulse();
            let away = if pair.collider1 == shape {
                -normal
            } else {
                normal
            };
            (impulse > 0.0).then_some(away)
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
}
