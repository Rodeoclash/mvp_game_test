//! View angles are integers in centidegrees (hundredths of a degree).

use std::ops::RangeInclusive;

pub const YAW_RANGE: RangeInclusive<i32> = 0..=35999;
pub const PITCH_RANGE: RangeInclusive<i32> = -8900..=8900;
