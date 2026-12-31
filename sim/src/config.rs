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
    /// How long a zone takes to arm after it was placed, at least. The next three add to it.
    pub aim_base_ticks: u16,
    /// For a zone that looks as wide as `aim_zone_full_deg` or wider, and in proportion
    /// for a narrower one.
    pub aim_zone_radius_ticks: u16,
    /// From the middle of a zone to its edge, seen from the shooter's eye.
    pub aim_zone_full_deg: f32,
    /// For every 20 m to the anchor.
    pub aim_distance_ticks: u16,
    /// How far another zone has to be from the one that is up, seen from the shooter's
    /// eye, to take as long to arm as without that one.
    pub aim_adjust_deg: f32,
    /// How far a shot misses its direction at most if the target moves at `move_speed`. In
    /// proportion for a slower or faster one.
    pub spread_target_speed_deg: f32,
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
const AIM_DISTANCE: f32 = 20.0;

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
            config.aim_zone_full_deg,
            config.aim_adjust_deg,
            config.bullet_speed,
            config.grenade_speed,
            config.grenade_radius,
            config.grenade_body_radius,
        ];
        let not_negative = [
            config.spread_target_speed_deg,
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

    /// Metres that a player walks in one tick.
    pub fn stride(&self, is_burst: bool) -> f32 {
        let factor = if is_burst { self.burst_factor } else { 1.0 };
        self.move_speed * factor * self.dt
    }

    /// Angle from the centre of the view to its edge, in radians.
    pub fn half_fov(&self) -> f32 {
        self.fov_deg * (PI / 360.0)
    }

    /// How many ticks a zone takes to arm that is placed `distance` metres from the eye,
    /// without another one that is up. `half_width` is the angle from its middle to its
    /// edge, in degrees. Rounded, half a tick up, and at least 1.
    pub fn arm_ticks(&self, half_width: f32, distance: f32) -> u16 {
        let ticks = f64::from(self.aim_base_ticks)
            + self.width_ticks(half_width)
            + f64::from(self.aim_distance_ticks) * f64::from(distance) / f64::from(AIM_DISTANCE);
        libm::round(ticks).max(1.0) as u16
    }

    /// The part of [`Config::arm_ticks`] that is for the width of the zone, not rounded.
    pub fn width_ticks(&self, half_width: f32) -> f64 {
        let width = (half_width / self.aim_zone_full_deg).min(1.0);
        f64::from(self.aim_zone_radius_ticks) * f64::from(width)
    }

    /// How far a shot at somebody of this speed misses its direction at most, in radians.
    pub fn spread(&self, target_speed: f32) -> f32 {
        let degrees = self.spread_target_speed_deg * target_speed / self.move_speed;
        degrees.min(180.0) * (PI / 180.0)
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
            "aim_zone_full_deg",
            "aim_adjust_deg",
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
            "spread_target_speed_deg",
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
            "aim_distance_ticks",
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
    fn arming_takes_exactly_the_configured_ticks_at_the_extremes() {
        let mut json: Value = serde_json::from_slice(CONFIG).unwrap();
        for (key, ticks) in [
            ("aim_base_ticks", 15),
            ("aim_zone_radius_ticks", 10),
            ("aim_distance_ticks", 4),
        ] {
            json[key] = json!(ticks);
        }
        let config = Config::parse(json.to_string().as_bytes()).unwrap();
        for (half_width, distance, ticks) in [
            (0.0, 0.0, 15),
            (20.0, 0.0, 25),
            // No more than at the full width.
            (90.0, 0.0, 25),
            (0.0, 20.0, 19),
            (20.0, 80.0, 41),
            // In proportion between them, and rounded.
            (10.0, 0.0, 20),
            (0.0, 50.0, 25),
            (0.0, 2.4, 15),
            (0.0, 2.6, 16),
        ] {
            let actual = config.arm_ticks(half_width, distance);
            assert_eq!(actual, ticks, "{half_width} {distance}");
        }
        // It never takes less than a tick.
        json["aim_base_ticks"] = json!(0);
        let config = Config::parse(json.to_string().as_bytes()).unwrap();
        assert_eq!(config.arm_ticks(0.0, 0.0), 1);
    }

    #[test]
    fn shots_miss_by_the_speed_of_the_target() {
        let config = parse_with("spread_target_speed_deg", json!(2.0)).unwrap();
        for (speed, degrees) in [(0.0, 0.0), (3.5, 1.0), (7.0, 2.0), (10.5, 3.0)] {
            let actual = config.spread(speed) * 180.0 / PI;
            assert!((actual - degrees).abs() < 1e-5, "{speed}: {actual}");
        }
        // Never by more than a half turn.
        let config = parse_with("spread_target_speed_deg", json!(500.0)).unwrap();
        assert_eq!(config.spread(7.0), PI);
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
