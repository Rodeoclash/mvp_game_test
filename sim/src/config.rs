//! Match constants, passed in as JSON by the host.

use std::f32::consts::PI;
use std::ops::RangeInclusive;

use serde::Deserialize;

use crate::error::SimError;

const TICK_RATES: RangeInclusive<u32> = 1..=240;

/// Gap in metres kept between a player's collision capsule and the level. The
/// capsule is the player size shrunk by this much on every side, so that capsule
/// plus gap is the configured size.
pub const SKIN: f32 = 0.02;

/// Rapier works to 5 mm, so anything smaller could slip into the level.
const MIN_BODY_RADIUS: f32 = 0.01;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub action_seconds: f32,
    pub tick_rate: u32,
    pub turn_rate_deg_per_s: f32,
    pub move_speed: f32,
    /// What `move_speed` and the turn rate are multiplied by in a burst frame.
    pub burst_factor: f32,
    pub jump_velocity: f32,
    pub gravity: f32,
    pub arena_scale: f32,
    pub player_radius: f32,
    pub player_height: f32,
    pub step_height: f32,
    pub max_slope_deg: f32,
    /// From the feet to the eye, which sees and shoots.
    pub eye_height: f32,
    /// Angle across the whole view.
    pub fov_deg: f32,
    pub zone_min_radius: f32,
    pub zone_max_radius: f32,
    /// What walking speed is multiplied by while a zone is up.
    pub watch_move_factor: f32,
    /// For how long the smallest zone has to be on the same target in the centre of the
    /// view before it fires at it, right in front of a shooter who stands, if no time were
    /// given to it. The next four add to it.
    pub aim_base_ticks: u16,
    /// For the largest zone.
    pub aim_zone_radius_ticks: u16,
    /// For a target at the edge of the view.
    pub aim_off_centre_ticks: u16,
    /// For every 10 m to the anchor.
    pub aim_distance_ticks: u16,
    /// For a shooter who moves at `move_speed`.
    pub aim_self_speed_ticks: u16,
    /// Taken off for a zone that a whole slice is given to.
    pub aim_commit_ticks: u16,
    pub fire_interval_ticks: u16,
    pub bullet_speed: f32,
    pub bullet_damage: u32,
    pub player_health: u32,
    /// At which a grenade leaves the thrower's eye.
    pub grenade_speed: f32,
    /// What the pitch of a view above the horizon is multiplied by for a throw.
    pub grenade_pitch_scale: f32,
    /// Of the ball that a grenade is.
    pub grenade_body_radius: f32,
    /// Share of its speed into a surface with which a grenade leaves it again.
    pub grenade_restitution: f32,
    /// Coulomb friction between a grenade and the level.
    pub grenade_friction: f32,
    /// How fast a grenade loses its spin, per second. Friction then slows a rolling
    /// grenade down, which nothing else does.
    pub grenade_roll_damping: f32,
    /// A blast does nothing at this distance from the grenade and beyond.
    pub grenade_radius: f32,
    /// At the grenade itself, falling evenly to none at the radius.
    pub grenade_damage: u32,
    /// From the tick of the throw to the blast.
    pub grenade_fuse_ticks: u16,
    /// Whole slices after the one of the throw in which its owner has no other.
    pub grenade_cooldown_slices: u8,
    /// How far a player has to get from where a slice began to leave a trail in it.
    pub trail_min_distance: f32,

    /// Derived: simulation ticks in one action slice.
    #[serde(skip)]
    pub ticks_per_slice: u16,
    /// Derived: seconds per tick.
    #[serde(skip)]
    pub dt: f32,
    /// Derived: longest view delta allowed in one tick, in centidegrees.
    #[serde(skip)]
    pub turn_cap: i64,
    /// Derived: the same in a burst frame.
    #[serde(skip)]
    pub burst_turn_cap: i64,
}

/// Metres to the anchor for which `aim_distance_ticks` are added.
const AIM_DISTANCE: f32 = 10.0;

/// What decides how long a zone takes to aim. By default for the best conditions.
#[derive(Clone, Copy, Debug, Default)]
pub struct Aiming {
    pub radius: f32,
    /// From the eye to the anchor.
    pub distance: f32,
    /// The ticks of the slice that are given to it.
    pub dedicated: u16,
    /// The length of the shooter's whole velocity, falling included.
    pub speed: f32,
    /// The angle in radians between the middle of the view and the target.
    pub off_centre: f32,
}

impl Config {
    pub fn parse(json: &[u8]) -> Result<Config, SimError> {
        let mut config: Config = serde_json::from_slice(json).map_err(|_| SimError::BadConfig)?;
        let positive = [
            config.action_seconds,
            config.turn_rate_deg_per_s,
            config.move_speed,
            config.jump_velocity,
            config.gravity,
            config.arena_scale,
            config.player_radius,
            config.player_height,
            config.step_height,
            config.max_slope_deg,
            config.eye_height,
            config.fov_deg,
            config.zone_min_radius,
            config.zone_max_radius,
            config.watch_move_factor,
            config.bullet_speed,
            config.grenade_speed,
            config.grenade_radius,
            config.grenade_body_radius,
        ];
        let not_negative = [
            config.grenade_restitution,
            config.grenade_friction,
            config.grenade_roll_damping,
            config.trail_min_distance,
        ];
        if !positive.iter().all(|value| value.is_finite() && *value > 0.0)
            || !not_negative.iter().all(|value| value.is_finite() && *value >= 0.0)
            || !TICK_RATES.contains(&config.tick_rate)
            || !(config.move_speed * config.burst_factor).is_finite()
            || config.burst_factor < 1.0
            || !config.grenade_pitch_scale.is_finite()
            || config.grenade_pitch_scale < 1.0
            || config.player_radius <= SKIN
            // Shrinking takes `SKIN` off the radius and off both ends, so the
            // capsule's segment is as long as that of the full-size player.
            || config.player_height < 2.0 * config.player_radius
            || config.max_slope_deg >= 90.0
            || config.eye_height > config.player_height
            || config.fov_deg >= 180.0
            || config.zone_max_radius <= config.zone_min_radius
            || config.watch_move_factor > 1.0
            || config.fire_interval_ticks == 0
            || config.bullet_damage == 0
            || config.player_health == 0
            || config.grenade_restitution > 1.0
            || config.grenade_body_radius < MIN_BODY_RADIUS
            || config.grenade_body_radius > config.player_radius
            || config.grenade_damage == 0
            || config.grenade_fuse_ticks == 0
            // One more has to fit into the state.
            || config.grenade_cooldown_slices == u8::MAX
        {
            return Err(SimError::BadConfig);
        }

        let tick_rate = f64::from(config.tick_rate);
        let ticks = (f64::from(config.action_seconds) * tick_rate).round();
        if !(1.0..=f64::from(u16::MAX)).contains(&ticks) {
            return Err(SimError::BadConfig);
        }
        config.ticks_per_slice = ticks as u16;
        config.dt = 1.0 / config.tick_rate as f32;
        let turn_rate = f64::from(config.turn_rate_deg_per_s) * 100.0;
        let burst_turn_rate = turn_rate * f64::from(config.burst_factor);
        config.turn_cap = (turn_rate / tick_rate).floor() as i64;
        config.burst_turn_cap = (burst_turn_rate / tick_rate).floor() as i64;
        Ok(config)
    }

    /// Longest view delta of the next frame of a player with `banked` ticks left.
    pub fn next_turn_cap(&self, banked: u16) -> i64 {
        if banked > 0 {
            self.burst_turn_cap
        } else {
            self.turn_cap
        }
    }

    /// How fast a player walks, in metres per second.
    pub fn speed(&self, is_burst: bool, is_watching: bool) -> f32 {
        let burst = if is_burst { self.burst_factor } else { 1.0 };
        let watching = if is_watching {
            self.watch_move_factor
        } else {
            1.0
        };
        self.move_speed * burst * watching
    }

    /// Metres that a player without a zone walks in one tick.
    pub fn stride(&self, is_burst: bool) -> f32 {
        self.speed(is_burst, false) * self.dt
    }

    /// Angle from the centre of the view to its edge, in radians.
    pub fn half_fov(&self) -> f32 {
        self.fov_deg * (PI / 360.0)
    }

    /// Where `radius` lies between the smallest zone, 0, and the largest, 1.
    pub fn zone_size(&self, radius: f32) -> f64 {
        let [radius, min, max] =
            [radius, self.zone_min_radius, self.zone_max_radius].map(f64::from);
        (radius - min) / (max - min)
    }

    /// For how many ticks a zone has to be on the same target before it fires at it, at
    /// least 1. Both what is added and what is taken off is rounded, half a tick up.
    pub fn aim_ticks(&self, aiming: Aiming) -> u16 {
        let Aiming {
            radius,
            distance,
            dedicated,
            speed,
            off_centre,
        } = aiming;
        let share = |value: f32, of: f32| f64::from(value) / f64::from(of);
        let ticks = f64::from(self.aim_base_ticks)
            + f64::from(self.aim_zone_radius_ticks) * self.zone_size(radius)
            + f64::from(self.aim_off_centre_ticks) * share(off_centre, self.half_fov()).min(1.0)
            + f64::from(self.aim_distance_ticks) * share(distance, AIM_DISTANCE)
            + f64::from(self.aim_self_speed_ticks) * share(speed, self.move_speed);
        let given = f64::from(dedicated) / f64::from(self.ticks_per_slice);
        let bonus = libm::round(f64::from(self.aim_commit_ticks) * given);
        (libm::round(ticks) - bonus).max(1.0) as u16
    }

    /// Whether a zone can be that large.
    pub fn is_zone_radius(&self, radius: f32) -> bool {
        (self.zone_min_radius..=self.zone_max_radius).contains(&radius)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::fixtures::{CONFIG, config_with};

    fn parse_with(key: &str, value: Value) -> Result<Config, SimError> {
        Config::parse(&config_with(key, value))
    }

    #[test]
    fn fixture_parses_with_derived_values() {
        let config = Config::parse(CONFIG).unwrap();
        assert_eq!(config.move_speed, 7.0);
        assert_eq!(config.ticks_per_slice, 60);
        assert_eq!(config.dt, 1.0 / 60.0);
        assert_eq!(config.turn_cap, 600);
        assert_eq!(config.burst_turn_cap, 900);
    }

    #[test]
    fn a_burst_is_never_slower_and_stays_finite() {
        let config = parse_with("burst_factor", json!(1.0)).unwrap();
        assert_eq!(config.burst_turn_cap, config.turn_cap);
        assert_eq!(config.stride(true), config.stride(false));
        for factor in [0.99, 0.0, -1.5, 3e38, 1e39] {
            assert_eq!(
                parse_with("burst_factor", json!(factor)),
                Err(SimError::BadConfig),
                "{factor}"
            );
        }
        // A third of 166.67 centidegrees more, rounded down on its own.
        let mut slow: Value = serde_json::from_slice(CONFIG).unwrap();
        slow["turn_rate_deg_per_s"] = json!(100.0);
        slow["burst_factor"] = json!(1.33);
        let config = Config::parse(slow.to_string().as_bytes()).unwrap();
        assert_eq!((config.turn_cap, config.burst_turn_cap), (166, 221));
    }

    #[test]
    fn derived_values_round_ticks_and_floor_the_turn_cap() {
        assert_eq!(
            parse_with("action_seconds", json!(0.99))
                .unwrap()
                .ticks_per_slice,
            59
        );
        assert_eq!(
            parse_with("turn_rate_deg_per_s", json!(100.0))
                .unwrap()
                .turn_cap,
            166
        );
    }

    #[test]
    fn invalid_json_is_rejected() {
        assert_eq!(Config::parse(b"{"), Err(SimError::BadConfig));
    }

    #[test]
    fn missing_key_is_rejected() {
        let mut config: Value = serde_json::from_slice(CONFIG).unwrap();
        config.as_object_mut().unwrap().remove("gravity");
        assert_eq!(
            Config::parse(config.to_string().as_bytes()),
            Err(SimError::BadConfig)
        );
    }

    #[test]
    fn unknown_key_is_rejected() {
        assert_eq!(parse_with("extra", json!(1)), Err(SimError::BadConfig));
        // Derived values are not inputs either.
        assert_eq!(parse_with("turn_cap", json!(1)), Err(SimError::BadConfig));
    }

    #[test]
    fn every_float_must_be_finite_and_positive() {
        for key in [
            "action_seconds",
            "turn_rate_deg_per_s",
            "move_speed",
            "jump_velocity",
            "gravity",
            "arena_scale",
            "player_radius",
            "player_height",
            "step_height",
            "max_slope_deg",
            "eye_height",
            "fov_deg",
            "zone_min_radius",
            "zone_max_radius",
            "watch_move_factor",
            "bullet_speed",
            "grenade_speed",
            "grenade_radius",
            "grenade_body_radius",
        ] {
            // 1e39 overflows f32 to infinity.
            for value in [0.0, -1.0, 1e39] {
                assert_eq!(
                    parse_with(key, json!(value)),
                    Err(SimError::BadConfig),
                    "{key} = {value}"
                );
            }
        }
    }

    #[test]
    fn weights_may_be_zero_but_not_negative() {
        for key in [
            "grenade_restitution",
            "grenade_friction",
            "grenade_roll_damping",
            "trail_min_distance",
        ] {
            assert!(parse_with(key, json!(0.0)).is_ok(), "{key}");
            for value in [-0.1, 1e39] {
                assert_eq!(
                    parse_with(key, json!(value)),
                    Err(SimError::BadConfig),
                    "{key} = {value}"
                );
            }
        }
    }

    #[test]
    fn counts_must_be_positive_integers() {
        for key in [
            "fire_interval_ticks",
            "bullet_damage",
            "player_health",
            "grenade_damage",
            "grenade_fuse_ticks",
        ] {
            assert!(parse_with(key, json!(1)).is_ok(), "{key}");
            for value in [json!(0), json!(-1), json!(1.5)] {
                assert_eq!(parse_with(key, value), Err(SimError::BadConfig), "{key}");
            }
        }
        // A throw never goes lower than the view.
        assert!(parse_with("grenade_pitch_scale", json!(1.0)).is_ok());
        for value in [json!(0.99), json!(-1.0), json!(1e39)] {
            assert!(parse_with("grenade_pitch_scale", value).is_err());
        }
        // Aiming may take no time.
        for key in [
            "aim_base_ticks",
            "aim_zone_radius_ticks",
            "aim_off_centre_ticks",
            "aim_distance_ticks",
            "aim_self_speed_ticks",
            "aim_commit_ticks",
        ] {
            assert!(parse_with(key, json!(0)).is_ok(), "{key}");
            for value in [json!(-1), json!(1.5), json!(65536)] {
                assert_eq!(parse_with(key, value), Err(SimError::BadConfig), "{key}");
            }
        }
        // A grenade may be back at once.
        assert!(parse_with("grenade_cooldown_slices", json!(0)).is_ok());
        for value in [json!(-1), json!(255)] {
            assert_eq!(
                parse_with("grenade_cooldown_slices", value),
                Err(SimError::BadConfig)
            );
        }
    }

    #[test]
    fn combat_values_have_upper_bounds() {
        for (key, highest, too_high) in [
            ("eye_height", 1.8, 1.81),
            ("fov_deg", 179.0, 180.0),
            ("zone_min_radius", 3.9, 4.0),
            ("watch_move_factor", 1.0, 1.01),
            ("grenade_restitution", 1.0, 1.01),
            ("grenade_body_radius", 0.4, 0.41),
        ] {
            assert!(parse_with(key, json!(highest)).is_ok(), "{key}");
            assert_eq!(
                parse_with(key, json!(too_high)),
                Err(SimError::BadConfig),
                "{key}"
            );
        }
    }

    #[test]
    fn zones_have_a_smallest_and_a_largest_radius() {
        let config = Config::parse(CONFIG).unwrap();
        for radius in [0.5, 2.25, 4.0] {
            assert!(config.is_zone_radius(radius), "{radius}");
        }
        for radius in [0.49, 4.01, -1.0, f32::NAN, f32::INFINITY] {
            assert!(!config.is_zone_radius(radius), "{radius}");
        }
    }

    #[test]
    fn aiming_takes_exactly_the_configured_ticks_at_the_extremes() {
        let mut json: Value = serde_json::from_slice(CONFIG).unwrap();
        for (key, ticks) in [
            ("aim_base_ticks", 15),
            ("aim_zone_radius_ticks", 10),
            ("aim_off_centre_ticks", 40),
            ("aim_distance_ticks", 4),
            ("aim_self_speed_ticks", 20),
            ("aim_commit_ticks", 12),
        ] {
            json[key] = json!(ticks);
        }
        let config = Config::parse(json.to_string().as_bytes()).unwrap();
        let edge = config.half_fov();
        for (radius, dedicated, off_centre, distance, speed, ticks) in [
            (0.5, 0, 0.0, 0.0, 0.0, 15),
            (4.0, 0, 0.0, 0.0, 0.0, 25),
            (0.5, 60, 0.0, 0.0, 0.0, 3),
            (0.5, 0, edge, 0.0, 0.0, 55),
            (0.5, 0, 0.0, 10.0, 0.0, 19),
            (0.5, 0, 0.0, 0.0, 7.0, 35),
            (4.0, 60, edge, 40.0, 7.0, 89),
            // In proportion between them, and rounded.
            (2.25, 0, 0.0, 0.0, 0.0, 20),
            (0.5, 30, 0.0, 0.0, 0.0, 9),
            (0.5, 2, 0.0, 0.0, 0.0, 15),
            (0.5, 3, 0.0, 0.0, 0.0, 14),
            (0.5, 0, edge / 4.0, 0.0, 0.0, 25),
            (0.5, 0, 0.0, 25.0, 3.5, 35),
            (0.5, 0, 0.0, 1.2, 0.0, 15),
            (0.5, 0, 0.0, 1.3, 0.0, 16),
            // Nothing goes past the edge of the view, but a burst past the speed.
            (0.5, 0, 2.0 * edge, 0.0, 10.5, 85),
        ] {
            let aiming = Aiming {
                radius,
                distance,
                dedicated,
                speed,
                off_centre,
            };
            assert_eq!(config.aim_ticks(aiming), ticks, "{aiming:?}");
        }
        // It never takes less than a tick.
        json["aim_base_ticks"] = json!(5);
        let config = Config::parse(json.to_string().as_bytes()).unwrap();
        let aiming = Aiming {
            radius: 0.5,
            dedicated: 60,
            ..Aiming::default()
        };
        assert_eq!(config.aim_ticks(aiming), 1);
    }

    #[test]
    fn tick_rate_is_bounded() {
        assert_eq!(parse_with("tick_rate", json!(0)), Err(SimError::BadConfig));
        assert_eq!(
            parse_with("tick_rate", json!(241)),
            Err(SimError::BadConfig)
        );
        assert!(parse_with("tick_rate", json!(1)).is_ok());
        assert!(parse_with("tick_rate", json!(240)).is_ok());
    }

    #[test]
    fn player_must_be_at_least_as_tall_as_wide() {
        assert_eq!(
            parse_with("player_height", json!(0.7)),
            Err(SimError::BadConfig)
        );
        let mut lowest: Value = serde_json::from_slice(CONFIG).unwrap();
        lowest["player_height"] = json!(0.8);
        lowest["eye_height"] = json!(0.7);
        assert!(Config::parse(lowest.to_string().as_bytes()).is_ok());
    }

    #[test]
    fn player_must_be_wider_than_the_skin() {
        assert_eq!(
            parse_with("player_radius", json!(SKIN)),
            Err(SimError::BadConfig)
        );
        assert!(parse_with("player_radius", json!(0.05)).is_ok());
    }

    #[test]
    fn max_slope_must_be_below_vertical() {
        assert_eq!(
            parse_with("max_slope_deg", json!(90.0)),
            Err(SimError::BadConfig)
        );
    }

    #[test]
    fn ticks_per_slice_is_bounded() {
        for seconds in [0.001, 1100.0] {
            assert_eq!(
                parse_with("action_seconds", json!(seconds)),
                Err(SimError::BadConfig)
            );
        }
    }
}
