//! How alike two plans for the same slice are: that of a person, and that of a bot in
//! the person's place.

use fps_sim::Sim;
use fps_sim::state::State;

use super::Rules;
use super::habits::STANDING;
use crate::common::{Plan, decode_trace, distance};

/// Anchors that lie this far apart, seen by the person, have nothing in common.
const OFF_TARGET_DEG: f32 = 45.0;

/// What a plan leads to if nobody else does anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Intent {
    /// Feet position.
    pub end: [f32; 3],
    pub stands: bool,
    pub anchor: Option<[f32; 3]>,
    /// Whether it throws, with a grenade to throw.
    pub throws: bool,
}

impl Intent {
    /// What a valid plan of the player at index `player` leads to. `before` is `state`,
    /// decoded, and `plan` is `encoded`.
    pub fn of(
        sim: &Sim,
        state: &[u8],
        before: &State,
        player: usize,
        encoded: &[u8],
        plan: &Plan,
    ) -> Intent {
        let preview = sim
            .preview(state, player as u32, encoded)
            .expect("the plan is valid");
        let mut end = before.players[player].pos;
        let mut walked = 0.0;
        for tick in decode_trace(&preview.trace) {
            let pos = tick.players[0].pos;
            walked += (pos[0] - end[0]).hypot(pos[2] - end[2]);
            end = pos;
        }
        let mut waiting = before.grenades.iter();
        let has_grenade = !waiting.any(|grenade| usize::from(grenade.owner) == player);
        Intent {
            end,
            stands: walked < STANDING,
            // Of the last zone, as that is the one it watches where it ends.
            anchor: plan.windows.last().map(|window| window.zone.anchor),
            throws: has_grenade && plan.frames.iter().any(|frame| frame.throw),
        }
    }
}

/// How alike two plans are, from 0 to 1 in each part. A part that says nothing about
/// this slice is left out.
pub type Parts = [Option<f64>; PARTS.len()];

pub const PARTS: [&str; 4] = ["end", "standing", "zone", "throw"];

/// - end: 1 for the same place, 0 for a whole slice's walk apart or more.
/// - standing: whether both stand or both walk.
/// - zone: 1 for the same anchor or for none in both plans, 0 for one in only one plan
///   or for anchors [`OFF_TARGET_DEG`] apart or more, as seen from where the person ends.
/// - throw: whether both throw. Counts only if any of the two does, as most plans have
///   no throw, which would be easy to guess.
pub fn compare(person: &Intent, bot: &Intent, rules: Rules) -> Parts {
    let yes = |is_so: bool| f64::from(u8::from(is_so));
    let falling = |value: f32, zero: f32| f64::from((1.0 - value / zero).max(0.0));
    let zone = match (person.anchor, bot.anchor) {
        (None, None) => 1.0,
        (Some(own), Some(other)) => {
            let [x, y, z] = person.end;
            let eye = [x, y + rules.eye_height, z];
            falling(angle_deg(eye, own, other), OFF_TARGET_DEG)
        }
        _ => 0.0,
    };
    [
        Some(falling(distance(person.end, bot.end), rules.reach)),
        Some(yes(person.stands == bot.stands)),
        Some(zone),
        (person.throws || bot.throws).then(|| yes(person.throws == bot.throws)),
    ]
}

/// Between the directions from `eye` to `a` and to `b`.
fn angle_deg(eye: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let [a, b] = [a, b].map(|point| [0, 1, 2].map(|axis| point[axis] - eye[axis]));
    let cross: [f32; 3] = [0, 1, 2].map(|axis| {
        let (next, last) = ((axis + 1) % 3, (axis + 2) % 3);
        a[next] * b[last] - a[last] * b[next]
    });
    let dot: f32 = (0..3).map(|axis| a[axis] * b[axis]).sum();
    distance(cross, [0.0; 3]).atan2(dot).to_degrees()
}

/// The mean over slices, of each part and of the score. The score of a slice is the mean
/// of the parts that count in it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Score {
    parts: [(f64, u32); PARTS.len()],
    whole: (f64, u32),
}

impl Score {
    pub fn note(&mut self, parts: Parts) {
        let (mut sum, mut count) = (0.0, 0);
        for (total, part) in self.parts.iter_mut().zip(parts) {
            if let Some(part) = part {
                *total = (total.0 + part, total.1 + 1);
                sum += part;
                count += 1;
            }
        }
        self.whole = (
            self.whole.0 + sum / f64::from(count.max(1)),
            self.whole.1 + 1,
        );
    }

    pub fn add(&mut self, other: &Score) {
        let pairs = self.parts.iter_mut().zip(other.parts);
        for (total, other) in pairs.chain([(&mut self.whole, other.whole)]) {
            *total = (total.0 + other.0, total.1 + other.1);
        }
    }

    /// `None` without a slice.
    pub fn mean(&self) -> Option<f64> {
        (self.whole.1 > 0).then(|| self.whole.0 / f64::from(self.whole.1))
    }
}

/// Prints the scores, a row for each.
pub fn print(rows: &[(String, Score)]) {
    println!("\nPlans of bots in people's place, 1 for the same plan and 0 for nothing alike");
    print!("  {:<16}", "");
    for title in PARTS.into_iter().chain(["score", "slices"]) {
        print!("{title:>10}");
    }
    println!();
    for (name, score) in rows {
        print!("  {name:<16}");
        for (sum, count) in score.parts.into_iter().chain([score.whole]) {
            if count == 0 {
                print!("{:>10}", "-");
            } else {
                print!("{:>10.3}", sum / f64::from(count));
            }
        }
        println!("{:>10}", score.whole.1);
    }
}
