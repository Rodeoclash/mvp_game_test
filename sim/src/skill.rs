//! How good a bot of the style `human` is: what keeps it from playing as well as it
//! could. See [`crate::human`].

/// The limits of a player. Shares are between 0 and 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skill {
    /// How far off its zone is put, as a share of the distance: typically half of that,
    /// and at most twice.
    pub aim_error: f32,
    /// How much larger than it wants its zone gets at most, as a share of the radius.
    pub zone_error: f32,
    /// Share of a slice that it loses when it sees something new.
    pub hesitation: f32,
    /// Share of what it believes about an unseen enemy that it forgets in a slice.
    pub blur: f32,
    /// Slices after which it does not know any more where it saw somebody.
    pub forgets_after: u8,
    /// How many things to do in a slice it weighs against each other.
    pub options: usize,
    /// Against how many things that the others may do, each.
    pub cases: usize,
    /// How many goals it weighs, and how many slices ahead it plays them through.
    pub goals: usize,
    pub depth: usize,
    /// How far off its judgement of an option is at most, in percent of a life.
    pub whim: f32,
    /// How much less it minds its losses right after a death.
    pub tilt: f32,
}

impl Skill {
    pub const NOVICE: Skill = Skill {
        aim_error: 0.1,
        zone_error: 1.0,
        hesitation: 0.35,
        blur: 0.2,
        forgets_after: 3,
        options: 3,
        cases: 1,
        goals: 2,
        depth: 1,
        whim: 40.0,
        tilt: 0.6,
    };
    /// What rooms play with.
    pub const AVERAGE: Skill = Skill {
        aim_error: 0.04,
        zone_error: 0.4,
        hesitation: 0.15,
        blur: 0.05,
        forgets_after: 6,
        options: 7,
        cases: 3,
        goals: 3,
        depth: 3,
        whim: 12.0,
        tilt: 0.3,
    };
    pub const EXPERT: Skill = Skill {
        aim_error: 0.01,
        zone_error: 0.1,
        hesitation: 0.05,
        blur: 0.01,
        forgets_after: 12,
        options: 12,
        cases: 4,
        goals: 5,
        depth: 3,
        whim: 5.0,
        tilt: 0.1,
    };
    /// By name, from the worst to the best.
    pub const PRESETS: [(&str, Skill); 3] = [
        ("novice", Skill::NOVICE),
        ("average", Skill::AVERAGE),
        ("expert", Skill::EXPERT),
    ];
}
