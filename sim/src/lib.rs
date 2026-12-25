//! Deterministic simulation core, shared by the server and the browser as one
//! WASM module.

pub mod abi;
pub mod error;

pub use error::SimError;
