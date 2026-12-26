//! Match constants, passed in as JSON by the host.

use std::ops::RangeInclusive;

use serde::Deserialize;

use crate::error::SimError;

const TICK_RATES: RangeInclusive<u32> = 1..=240;

/// Gap in metres kept between a player's collision capsule and the level. The
/// capsule is the player size shrunk by this much on every side, so that capsule
/// plus gap is the configured size.
pub const SKIN: f32 = 0.02;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub action_seconds: f32,
    pub tick_rate: u32,
    pub turn_rate_deg_per_s: f32,
    pub move_speed: f32,
    pub jump_velocity: f32,
    pub gravity: f32,
    pub arena_scale: f32,
    pub player_radius: f32,
    pub player_height: f32,
    pub step_height: f32,
    pub max_slope_deg: f32,

    /// Derived: simulation ticks in one action slice.
    #[serde(skip)]
    pub ticks_per_slice: u16,
    /// Derived: seconds per tick.
    #[serde(skip)]
    pub dt: f32,
    /// Derived: longest view delta allowed in one tick, in centidegrees.
    #[serde(skip)]
    pub turn_cap: i64,
}

impl Config {
    pub fn parse(json: &[u8]) -> Result<Config, SimError> {
        let mut config: Config = serde_json::from_slice(json).map_err(|_| SimError::BadConfig)?;
        let floats = [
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
        ];
        if !floats.iter().all(|value| value.is_finite() && *value > 0.0)
            || !TICK_RATES.contains(&config.tick_rate)
            || config.player_radius <= SKIN
            // Shrinking takes `SKIN` off the radius and off both ends, so the
            // capsule's segment is as long as that of the full-size player.
            || config.player_height < 2.0 * config.player_radius
            || config.max_slope_deg >= 90.0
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
        config.turn_cap =
            (f64::from(config.turn_rate_deg_per_s) * 100.0 / tick_rate).floor() as i64;
        Ok(config)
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
        assert!(parse_with("player_height", json!(0.8)).is_ok());
    }

    #[test]
    fn player_must_be_wider_than_the_skin() {
        assert_eq!(
            parse_with("player_radius", json!(SKIN)),
            Err(SimError::BadConfig)
        );
        assert!(parse_with("player_radius", json!(0.03)).is_ok());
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
