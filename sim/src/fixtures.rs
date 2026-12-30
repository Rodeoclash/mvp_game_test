//! Fixture files shared with the server and browser tests.

use serde_json::Value;

pub const CONFIG: &[u8] = include_bytes!("../../server/priv/sim_fixtures/config.json");
pub const MAP: &[u8] = include_bytes!("../../server/priv/static/maps/arena01.json");
pub const OFFICE: &[u8] = include_bytes!("../../server/priv/static/maps/office01.json");
pub const CAMPUS: &[u8] = include_bytes!("../../server/priv/static/maps/campus01.json");
pub const HEADQUARTERS: &[u8] = include_bytes!("../../server/priv/static/maps/office02.json");

/// The fixture config with one key set to `value`.
pub fn config_with(key: &str, value: Value) -> Vec<u8> {
    let mut config: Value = serde_json::from_slice(CONFIG).unwrap();
    config[key] = value;
    config.to_string().into_bytes()
}
