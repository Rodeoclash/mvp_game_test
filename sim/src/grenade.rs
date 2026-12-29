//! Grenades: the throw, the flight, and the blast. How they bounce and roll is in
//! [`crate::physics`].

use std::f32::consts::PI;
use std::iter;

use rapier3d::prelude::Vector;

use crate::angle::PITCH_RANGE;
use crate::combat::body_center;
use crate::config::Config;
use crate::level::Level;
use crate::physics::{self, Ball};
use crate::state::{FUSE_RANGE, Grenade, Player, State};
use crate::trace::{Event, EventKind};
use crate::zone::{eye, view_direction};

/// A grenade that touches a walkable surface comes to rest when it is slower than
/// this, in metres per second, and its own surface turns slower than this, too.
const REST_SPEED: f32 = 0.3;
/// Metres above the grenade from which its blast spreads, so that nothing low
/// and flat next to it is a shelter.
const BLAST_RISE: f32 = 0.3;

/// The pitch in centidegrees at which a grenade leaves someone who looks at `pitch`:
/// along the view up to the horizon, and more steeply than that above it.
fn launch_pitch(pitch: i32, config: &Config) -> i32 {
    if pitch <= 0 {
        return pitch;
    }
    let steeper = libm::roundf(pitch as f32 * config.grenade_pitch_scale);
    (steeper as i32).min(*PITCH_RANGE.end())
}

/// The pitch to look at for a grenade that leaves at `launch`, as near as a view can
/// get.
pub fn view_pitch(launch: i32, config: &Config) -> i32 {
    if launch <= 0 {
        return launch;
    }
    libm::roundf(launch as f32 / config.grenade_pitch_scale) as i32
}

/// The grenade that `thrower` throws, as it leaves the eye.
fn thrown(owner: u8, thrower: &Player, config: &Config) -> Grenade {
    let direction = view_direction(&Player {
        pitch: launch_pitch(thrower.pitch, config),
        ..*thrower
    });
    // Rapier applies all of a tick's gravity before it moves a body. Half a tick of it
    // on top puts every position on the parabola.
    let lead = Vector::Y * (config.gravity * config.dt / 2.0);
    Grenade {
        owner,
        pos: eye(thrower, config).into(),
        vel: (direction * config.grenade_speed + lead).into(),
        angvel: [0.0; 3],
        fuse: config.grenade_fuse_ticks.into(),
        at_rest: false,
        wait: config.grenade_cooldown_slices + 1,
    }
}

/// Throws the grenade of the player at `index`, if there is one, from where it stands
/// and looks. The dead have none, nor do those whose last one is not forgotten yet.
pub fn throw(index: usize, state: &mut State, config: &Config) {
    if state.can_throw(index) {
        let grenade = thrown(index as u8, &state.players[index], config);
        state.grenades.push(grenade);
    }
}

/// Moves a grenade by one tick, unless it is at rest.
fn fly(grenade: &mut Grenade, config: &Config, level: &Level) {
    if grenade.at_rest {
        return;
    }
    let mut ball = Ball {
        pos: grenade.pos.into(),
        vel: grenade.vel.into(),
        angvel: grenade.angvel.into(),
    };
    let normal = physics::step(&mut ball, config, level);
    let walkable = libm::cosf(config.max_slope_deg * (PI / 180.0));
    if normal.is_some_and(|normal| normal.y >= walkable)
        && ball.vel.length() < REST_SPEED
        && ball.angvel.length() * config.grenade_body_radius < REST_SPEED
    {
        ball.vel = Vector::ZERO;
        ball.angvel = Vector::ZERO;
        grenade.at_rest = true;
    }
    grenade.pos = ball.pos.into();
    grenade.vel = ball.vel.into();
    grenade.angvel = ball.angvel.into();
}

/// Where a live grenade is after each tick that is left until its blast.
fn flight(mut grenade: Grenade, config: &Config, level: &Level) -> impl Iterator<Item = [f32; 3]> {
    iter::from_fn(move || {
        grenade.is_live().then(|| {
            fly(&mut grenade, config, level);
            grenade.fuse -= 1;
            grenade.pos
        })
    })
}

/// Where a grenade that `thrower` throws is after each tick up to its
/// blast.
pub fn path(thrower: &Player, config: &Config, level: &Level) -> impl Iterator<Item = [f32; 3]> {
    // Whose it is does not change where it goes.
    flight(thrown(0, thrower, config), config, level)
}

/// The blast that a live grenade is going to make.
pub fn blast_of(grenade: &Grenade, config: &Config, level: &Level) -> Blast {
    let end = flight(*grenade, config, level).last();
    Blast::at(end.unwrap_or(grenade.pos), level)
}

/// A grenade going off.
#[derive(Clone, Copy)]
pub struct Blast {
    pub pos: Vector,
    /// Whoever has a clear line from here is not sheltered.
    origin: Vector,
}

impl Blast {
    pub fn at(pos: [f32; 3], level: &Level) -> Blast {
        let pos = Vector::from(pos);
        // Under a low ceiling, half-way up to it.
        let rise = level
            .cast_ray(pos, Vector::Y, 2.0 * BLAST_RISE)
            .map_or(BLAST_RISE, |ceiling| ceiling / 2.0);
        Blast {
            pos,
            origin: pos + Vector::Y * rise,
        }
    }

    /// What it takes from a player whose feet are at `feet`, whatever health is
    /// left. The distance that counts is to the nearest point between feet and
    /// head.
    pub fn damage(&self, feet: Vector, config: &Config, level: &Level) -> u32 {
        let height = (self.pos.y - feet.y).clamp(0.0, config.player_height);
        let distance = self.pos.distance(feet + Vector::Y * height);
        let share = 1.0 - distance / config.grenade_radius;
        if share <= 0.0 {
            return 0;
        }
        let to_center = body_center(feet, config) - self.origin;
        if level.cast_ray(self.origin, to_center, 1.0).is_some() {
            return 0;
        }
        libm::roundf(config.grenade_damage as f32 * share) as u32
    }
}

/// Moves every grenade by one tick, counts its fuse down, and sets off those
/// whose fuse has run out.
pub fn advance(state: &mut State, events: &mut Vec<Event>, config: &Config, level: &Level) {
    let mut blasts = Vec::new();
    for grenade in &mut state.grenades {
        if grenade.is_live() {
            fly(grenade, config, level);
            if grenade.fuse == 1 {
                blasts.push((grenade.owner, Blast::at(grenade.pos, level)));
            }
        }
        grenade.fuse = (grenade.fuse - 1).max(*FUSE_RANGE.start());
    }
    if !blasts.is_empty() {
        set_off(&blasts, &mut state.players, events, config, level);
    }
}

/// Ends the slice: forgets the grenades whose owners may throw in the next one. One
/// that has not gone off is never forgotten.
pub fn end_slice(grenades: &mut Vec<Grenade>) {
    for grenade in grenades.iter_mut() {
        grenade.wait = grenade.wait.saturating_sub(1);
    }
    grenades.retain(|grenade| grenade.wait > 0 || grenade.is_live());
}

/// Applies the blasts of one tick, all at once: what they take from a player
/// adds up. If that kills, the frag is for the blast that took the most, or among
/// equals for the grenade thrown first, which is that of the lower player index
/// if they were thrown in the same tick.
fn set_off(
    blasts: &[(u8, Blast)],
    players: &mut [Player],
    events: &mut Vec<Event>,
    config: &Config,
    level: &Level,
) {
    // By blast, then by player.
    let damages: Vec<Vec<u32>> = blasts
        .iter()
        .map(|(_, blast)| {
            let damage = |player: &Player| {
                if player.is_alive() {
                    blast.damage(player.pos.into(), config, level)
                } else {
                    0
                }
            };
            players.iter().map(damage).collect()
        })
        .collect();

    let mut killers = vec![None; players.len()];
    for victim in 0..players.len() {
        let (mut total, mut most, mut hardest) = (0u32, 0, None);
        for (blast, damages) in damages.iter().enumerate() {
            total = total.saturating_add(damages[victim]);
            if damages[victim] > most {
                (most, hardest) = (damages[victim], Some(blast));
            }
        }
        let health = &mut players[victim].health;
        *health = health.saturating_sub(total);
        let Some(hardest) = hardest.filter(|_| *health == 0) else {
            continue;
        };
        killers[victim] = Some(hardest);
        let owner = usize::from(blasts[hardest].0);
        let frags = &mut players[owner].frags;
        *frags = frags.saturating_add(if owner == victim { -1 } else { 1 });
    }

    for (index, ((owner, blast), damages)) in blasts.iter().zip(&damages).enumerate() {
        let event = |kind| Event {
            owner: *owner,
            point: blast.pos.into(),
            kind,
        };
        events.push(event(EventKind::Blast));
        for (victim, damage) in damages.iter().enumerate() {
            if *damage > 0 {
                events.push(event(EventKind::BlastHit {
                    victim: victim as u8,
                    damage: *damage,
                    killed: killers[victim] == Some(index),
                }));
            }
        }
    }
}
