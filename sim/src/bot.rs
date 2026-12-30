//! Bots: plans that follow from what a bot sees as its slice begins, from where the
//! others went in the slice before, as far as [`crate::trail`] shows it to it, and from
//! what it remembers, so that the same arguments always give the same plan.
//!
//! [`view`] cuts a state down to what a bot sees, and nothing here, in
//! [`crate::adaptive`] or in [`crate::human`] gets to know any other. The rest is in
//! [`crate::memory`].

use std::f32::consts::FRAC_1_SQRT_2;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::adaptive::Lessons;
use crate::combat::{body_center, body_points, center, visible_point};
use crate::error::SimError;
use crate::grenade::{self, Blast};
use crate::human;
use crate::memory::{Memory, News};
use crate::plan::{Frame, MOST_WINDOWS, Plan, Window, Zone};
use crate::resolve::Ghost;
use crate::rng::Rng;
use crate::skill::Skill;
use crate::state::{Player, State, state_hash};
use crate::trail::Trail;
use crate::zone::{eye, facing, view_direction};

/// How a bot plays. The discriminants are the numbers used across the WASM
/// boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Style {
    /// Never walks, and watches a large zone.
    Camper = 0,
    /// Runs at the enemy and sidesteps when it is there, with a small zone.
    Rusher = 1,
    /// Walks sideways all the time while it faces the enemy.
    Strafer = 2,
    /// Walks for the first half, then stands and shoots.
    Peeker = 3,
    /// A peeker that also throws a grenade at an enemy who does not see it whenever it
    /// can.
    Sieger = 4,
    /// Picks one of the others' ways to play in every slice, by how they have worked
    /// against whom. See [`crate::adaptive`].
    Adaptive = 5,
    /// Plays like a person: guesses where the others are, follows goals over several
    /// slices, and errs. See [`crate::human`].
    Human = 6,
}

impl Style {
    pub const ALL: [Style; 7] = [
        Style::Camper,
        Style::Rusher,
        Style::Strafer,
        Style::Peeker,
        Style::Sieger,
        Style::Adaptive,
        Style::Human,
    ];

    /// The radius of its zone in metres, before the config's limits.
    fn zone_radius(self) -> f32 {
        match self {
            Style::Camper => 2.5,
            Style::Rusher => 0.5,
            Style::Strafer => 1.0,
            Style::Peeker | Style::Sieger | Style::Adaptive | Style::Human => 1.5,
        }
    }
}

impl TryFrom<u32> for Style {
    type Error = SimError;

    fn try_from(number: u32) -> Result<Style, SimError> {
        Style::ALL
            .into_iter()
            .find(|style| *style as u32 == number)
            .ok_or(SimError::BadBotStyle)
    }
}

/// The cosine of the angle from the middle of a bot's view to its edge: 45 degrees.
/// That is what a bot perceives, whatever the field of view of the game.
const VIEW_EDGE: f32 = FRAC_1_SQRT_2;
/// A rusher in sight of its enemy stops running this close to it, in metres.
const RUSH_UNTIL: f32 = 5.0;
/// Within this distance it shoots while it runs.
const RUSH_SHOOTS_WITHIN: f32 = 10.0;
/// Ticks of sidestepping one way before a bot goes back the other way.
const SIDESTEP_TICKS: usize = 30;
/// For how many of them, the last ones, a strafer has its zone up: enough for two shots.
const VOLLEY_TICKS: usize = 18;
/// The part of a slice for which a bot that is after somebody stops to watch in the end,
/// if it does not expect to meet that one before.
const LOOKOUT_PART: usize = 4;
/// How many ticks it thinks ahead at a time to find out when it meets somebody.
const CONTACT_STEP: usize = 3;
/// A zone is kept if it is no farther from where the bot wants one than this part of its
/// radius, and no more than this many times as large or as small.
const KEPT_WITHIN: f32 = 0.5;
const KEPT_SIZE: f32 = 1.6;
/// A peeker also walks towards an enemy in sight who is farther away than this.
const PEEK_WITHIN: f32 = 12.0;
/// How far ahead a bot watches that looks around, in metres.
const LOOK_DISTANCE: f32 = 10.0;
/// How far it turns to look around the first, second and third time in a row, in
/// centidegrees. Together with where it looked before that is all around.
const LOOKS: [i32; 3] = [18000, 9000, 18000];
/// Bots run from grenades that go off this close beyond their blast radius.
const DANGER_MARGIN: f32 = 1.0;
/// Nobody watches a place closer than this.
const NEAREST_WATCHED: f32 = 1.5;
/// Share of a step that has to lead along the way for a bot to take it.
const LEAST_PROGRESS: f32 = 0.3;
/// Closer to a place than this, a bot has arrived.
const ARRIVED: f32 = 0.2;
/// Closer to where it looks than this, seen from above, a bot does not turn.
const TOO_CLOSE_TO_TURN: f32 = 0.5;
/// How many points of a path to walk and to look ahead.
const WALK_AHEAD: usize = 2;
const LOOK_AHEAD: usize = 6;
/// Share of a grenade's full damage that makes it worth a throw.
const WORTHWHILE: f32 = 0.4;
/// Where a bot considers throwing at an enemy, as shares of the way there in a
/// straight line. A grenade rolls on after it lands.
const THROW_AIMS: [f32; 8] = [1.1, 1.0, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4];
/// It also considers every second point of the way, the last ones first.
const THROWS_ALONG_THE_WAY: usize = 8;

pub fn flat(vector: Vector) -> Vector {
    Vector::new(vector.x, 0.0, vector.z)
}

/// The same angle in -18000..18000.
pub fn wrap(centidegrees: i32) -> i32 {
    (centidegrees + 18000).rem_euclid(36000) - 18000
}

/// The keys that walk most nearly along `direction` while looking along `yaw`,
/// as forward and strafe.
fn keys(yaw: i32, direction: Vector) -> (i8, i8) {
    let left = wrap(facing(direction).0 - yaw);
    match (left + 2250).div_euclid(4500) {
        0 => (1, 0),
        1 => (1, -1),
        2 => (0, -1),
        3 => (-1, -1),
        -1 => (1, 1),
        -2 => (0, 1),
        -3 => (-1, 1),
        _ => (-1, 0),
    }
}

/// Whether `point` is in the view of `viewer`: close enough to its middle, and
/// with nothing of the level in between.
fn is_in_view(sim: &Sim, viewer: &Player, point: Vector) -> bool {
    let offset = point - eye(viewer, &sim.config);
    offset.dot(view_direction(viewer)) >= VIEW_EDGE * offset.length() && sees(sim, viewer, point)
}

/// Whether `viewer` could see `point` if it turned there.
fn sees(sim: &Sim, viewer: &Player, point: Vector) -> bool {
    let eye = eye(viewer, &sim.config);
    sim.level.cast_ray(eye, point - eye, 1.0).is_none()
}

/// Whether any point of `other` that a zone could fire at is in the view of `viewer`.
pub fn is_body_in_view(sim: &Sim, viewer: &Player, other: &Player) -> bool {
    let points = body_points(other.pos.into(), &sim.config);
    points
        .into_iter()
        .any(|point| is_in_view(sim, viewer, point))
}

/// What the player at `index`, who has to exist, sees of `state`: itself, its own
/// grenade and bullets, and whatever else is in its view. Players out of view are dead
/// and without a place. Only their frags are left, which everyone knows. Of those in
/// view it is left out what nobody can see: how much time they have banked, how far their
/// weapon has aimed or reloaded, and whether they have a zone up.
pub fn view(sim: &Sim, state: &State, index: usize) -> State {
    let viewer = &state.players[index];
    let is_visible = |point: Vector| is_in_view(sim, viewer, point);
    let players = state.players.iter().enumerate().map(|(other, player)| {
        let is_known = player.is_alive() && is_body_in_view(sim, viewer, player);
        if other == index {
            *player
        } else if is_known {
            Player {
                cooldown: 0,
                banked: 0,
                focus: None,
                watch: None,
                ..*player
            }
        } else {
            Player {
                frags: player.frags,
                ..Player::standing_at([0.0; 3])
            }
        }
    });
    let is_own = |owner: u8| usize::from(owner) == index;
    let bullets = state.bullets.iter().copied();
    let grenades = state.grenades.iter().copied();
    State {
        slice_index: state.slice_index,
        // Nobody knows the match's own.
        rng: Rng(state_hash(&state.slice_index.to_le_bytes()) ^ index as u64),
        next_bullet_id: 0,
        players: players.collect(),
        bullets: bullets
            .filter(|bullet| is_own(bullet.owner) || is_visible(bullet.pos.into()))
            .collect(),
        grenades: grenades
            .filter(|grenade| {
                is_own(grenade.owner) || grenade.is_live() && is_visible(grenade.pos.into())
            })
            .collect(),
    }
}

/// A bot in front of the slice that it plans, or of the rest of it.
#[derive(Clone, Copy)]
pub struct Bot<'a> {
    pub sim: &'a Sim,
    /// What it sees as the slice begins.
    pub state: &'a State,
    pub index: usize,
    /// Itself as the rest of the slice begins.
    pub own: Player,
    /// Ticks that are left of the slice.
    pub ticks: usize,
    /// Which way it sidesteps first: 1 for right, -1 for left.
    pub side: i8,
    /// Where the others went in the slice before, as far as it had them in sight.
    pub trails: &'a [Trail],
}

/// The enemy that a bot deals with.
pub struct Target {
    pub index: usize,
    /// As the bot sees it, or saw it last.
    pub player: Player,
    /// Whether the bot does not see it.
    pub is_hidden: bool,
    pub distance: f32,
    /// Where it is going to be soon if it goes on the way that its trail ends, or else
    /// where it is.
    pub soon: [f32; 3],
}

/// A blast to come, and how many ticks after the beginning of the slice.
pub type Coming = (usize, Blast);

/// `plan`, with the frames `first` ahead of its own. No zone is up in them, unless they
/// are only a wait: whoever begins with a zone has it up by then.
pub fn prefixed(first: &[Frame], mut plan: Plan) -> Plan {
    let ticks = first.len() as u16;
    let only_waits = first.iter().all(Frame::is_idle);
    for window in &mut plan.windows {
        if window.start > 0 || !only_waits {
            window.kept = false;
            window.start += ticks;
        }
        window.end += ticks;
    }
    plan.frames.splice(0..0, first.iter().copied());
    plan
}

/// Which way the bot at `index` sidesteps first: the other way in every slice, and not
/// the same way for all bots.
pub fn side_of(state: &State, index: usize) -> i8 {
    let turn = state.slice_index.wrapping_add(index as u32);
    if turn.is_multiple_of(2) { -1 } else { 1 }
}

/// Plans a slice for the player at `index`, who has to exist. If it is dead, it does
/// nothing. Returns the memory for the next slice as well.
pub fn plan(
    sim: &Sim,
    state: &State,
    trails: &[Trail],
    index: usize,
    style: Style,
    skill: &Skill,
    memory: &[u8],
) -> (Plan, Vec<u8>) {
    let seen = &view(sim, state, index);
    let bot = Bot {
        trails,
        ..Bot::new(sim, seen, index, side_of(seen, index))
    };
    if style == Style::Human {
        return human::plan(&bot, skill, memory);
    }

    let (mut memory, more) = Memory::decode(memory, index, seen.players.len())
        .unwrap_or_else(|| (Memory::new(seen, index), &[]));
    let mut lessons = (style == Style::Adaptive).then(|| {
        let mut lessons = Lessons::decode(more, seen.players.len());
        lessons.learn(&memory, &bot);
        lessons
    });
    bot.update(&mut memory, style != Style::Camper);
    let plan = if bot.own.is_alive() {
        bot.act(style, &memory, lessons.as_mut())
    } else {
        Plan::default()
    };
    let more = lessons.map_or_else(Vec::new, |lessons| lessons.encode());
    (plan, memory.encode(&more))
}

impl<'a> Bot<'a> {
    pub fn new(sim: &'a Sim, state: &'a State, index: usize, side: i8) -> Bot<'a> {
        Bot {
            sim,
            state,
            index,
            own: state.players[index],
            ticks: sim.config.ticks_per_slice.into(),
            side,
            trails: &[],
        }
    }

    /// Takes in what it gets to know as the slice begins.
    pub fn update(&self, memory: &mut Memory, walks: bool) {
        let news = News {
            seen: self.state,
            trails: self.trails,
            is_in_sight: &|feet| self.is_seen_at(feet, &self.own),
            full_health: self.sim.config.player_health,
        };
        memory.update(&news, &self.sim.patrol[self.index % 2], walks);
    }

    /// The pieces of the way that the player at `index` went in the slice before.
    pub fn trails_of(&self, index: usize) -> impl DoubleEndedIterator<Item = &'a Trail> {
        let trails = self.trails.iter();
        trails.filter(move |trail| trail.player == index)
    }

    /// The last of them, unless it saw that player die.
    pub fn trail_of(&self, index: usize) -> Option<&'a Trail> {
        self.trails_of(index)
            .next_back()
            .filter(|trail| !trail.died)
    }

    /// Where the player at `index`, who is at `feet` or was seen there last, would be after
    /// half of the slice if it went on the way that its trail ends, but not through walls.
    pub fn soon(&self, index: usize, feet: Vector) -> Vector {
        let Sim { config, level, .. } = self.sim;
        let Some(trail) = self.trail_of(index) else {
            return feet;
        };
        let ticks = f32::from(config.ticks_per_slice) / 2.0 + trail.ticks_ago(config) as f32;
        let way = flat(trail.velocity()) * ticks;
        let length = way.length();
        if length < ARRIVED {
            return feet;
        }
        let wall = level.cast_ray(body_center(feet, config), way, 1.0);
        let free = wall.map_or(1.0, |wall| (wall - config.player_radius / length).max(0.0));
        feet + way * free
    }

    /// Itself, to walk ahead with.
    fn ghost(&self) -> Ghost<'a> {
        let mut ghost = Ghost::new(self.sim, &self.state.players, self.index);
        ghost.player = self.own;
        ghost
    }

    /// The same bot once it has played `frames`.
    pub fn after(&self, frames: &[Frame]) -> Bot<'a> {
        let mut ghost = self.ghost();
        for frame in frames {
            ghost.step(*frame, false);
        }
        Bot {
            own: ghost.player,
            ticks: self.ticks - frames.len(),
            ..*self
        }
    }

    /// Itself after the first `ticks` of `plan`.
    pub fn at(&self, plan: &Plan, ticks: usize) -> Player {
        let mut ghost = self.ghost();
        ghost.play(plan, ticks);
        ghost.player
    }

    /// Ticks of the slice that are over.
    fn elapsed(&self) -> usize {
        usize::from(self.sim.config.ticks_per_slice) - self.ticks
    }

    /// The point of a body whose feet are at `feet` that `viewer` would shoot at, if it
    /// sees any or would if it turned there.
    pub fn mark(&self, viewer: &Player, feet: Vector) -> Option<Vector> {
        let Sim { config, level, .. } = self.sim;
        visible_point(eye(viewer, config), feet, config, level)
    }

    /// The same, or the middle of the body if none is in sight.
    pub fn mark_or_middle(&self, viewer: &Player, feet: Vector) -> Vector {
        self.mark(viewer, feet)
            .unwrap_or_else(|| body_center(feet, &self.sim.config))
    }

    /// Whether `viewer` sees a body whose feet are at `feet`, or would if it turned
    /// there.
    pub fn is_seen_at(&self, feet: Vector, viewer: &Player) -> bool {
        self.mark(viewer, feet).is_some()
    }

    /// The nearest enemy that it sees.
    pub fn target(&self) -> Option<Target> {
        let enemies = self.state.players.iter().enumerate();
        enemies
            .filter(|(index, player)| *index != self.index && player.is_alive())
            .map(|(index, _)| self.target_at(index))
            .min_by(|a, b| {
                let by_distance = a.distance.total_cmp(&b.distance);
                a.is_hidden.cmp(&b.is_hidden).then(by_distance)
            })
    }

    /// The player at `index` as a target.
    pub fn target_at(&self, index: usize) -> Target {
        let player = self.state.players[index];
        Target {
            index,
            player,
            is_hidden: !self.is_seen_at(player.pos.into(), &self.own),
            distance: Vector::from(player.pos).distance(self.own.pos.into()),
            soon: self.soon(index, player.pos.into()).into(),
        }
    }

    /// Whom to deal with: whoever is in sight, or else the one whose place it learned
    /// last, from a trail or as it saw that one.
    fn target_from(&self, memory: &Memory) -> Option<Target> {
        self.target().or_else(|| {
            let (index, sighting) = memory.last_seen(self.own.pos)?;
            let player = sighting.player(self.state.players[index].frags);
            Some(Target {
                index,
                player,
                is_hidden: true,
                distance: Vector::from(player.pos).distance(self.own.pos.into()),
                soon: self.soon(index, player.pos.into()).into(),
            })
        })
    }

    /// The plan for the slice.
    fn act(&self, style: Style, memory: &Memory, lessons: Option<&mut Lessons>) -> Plan {
        let mut blasts = self.blasts();
        // Without anyone in sight, whoever hurts it is worth a look first.
        let find = |bot: &Bot| {
            if memory.looks > 0 {
                bot.target()
            } else {
                bot.target_from(memory)
            }
        };
        let mut target = find(self);
        let mut first = Vec::new();
        if let Some(escape) = self.flee(&blasts) {
            first = escape;
        } else if let Some(target) = target.as_ref().filter(|target| {
            // Whoever looks up to throw takes its zone off an enemy who may shoot first.
            let is_unnoticed =
                || target.is_hidden || !is_body_in_view(self.sim, &target.player, &self.own);
            // Nor at someone out of view who is on the way to somewhere else.
            let is_there = || !target.is_hidden || target.soon == target.player.pos;
            matches!(style, Style::Sieger | Style::Adaptive)
                && memory.is_fresh(target.index)
                && is_unnoticed()
                && is_there()
        }) && let Some((frames, blast)) = self.throw(&target.player)
        {
            blasts.push((frames.len() + self.fuse(), blast));
            first = frames;
        }
        let rest = self.after(&first);
        if !first.is_empty() {
            target = find(&rest);
        }

        let plan = match (&target, lessons) {
            (Some(target), Some(lessons)) => lessons.choose(self, &rest, &first, target),
            (Some(target), None) if target.is_hidden => {
                rest.approach(&rest.way_to(target.soon), style, Some(target))
            }
            (Some(target), None) => rest.fight(target, style),
            (None, _) if memory.looks > 0 => rest.look_around(memory.looks),
            (None, _) => rest.approach(&rest.way_to(memory.goal), style, None),
        };
        prefixed(&first, rest.avoid(&blasts, plan))
    }

    fn fuse(&self) -> usize {
        self.sim.config.grenade_fuse_ticks.into()
    }

    /// Those of the grenades that it knows of.
    pub fn blasts(&self) -> Vec<Coming> {
        let Sim { config, level, .. } = self.sim;
        let live = self.state.grenades.iter();
        live.filter(|grenade| grenade.is_live())
            .map(|grenade| {
                let blast = grenade::blast_of(grenade, config, level);
                (grenade.fuse as usize, blast)
            })
            .collect()
    }

    /// The `plan`, or one that stands if that one leads into a blast. Where the bot
    /// stands it is safe, or it would have to flee. A blast in a later slice counts as
    /// if it came at the end of this one, as there may be no time left to get away.
    pub fn avoid(&self, blasts: &[Coming], plan: Plan) -> Plan {
        let Sim { config, level, .. } = self.sim;
        let is_caught = |(tick, blast): &Coming| {
            let Some(left) = tick.checked_sub(self.elapsed()).filter(|left| *left > 0) else {
                return false;
            };
            let end = self.at(&plan, left.min(self.ticks));
            blast.damage(end.pos.into(), config, level) > 0
        };
        if !blasts.iter().any(is_caught) {
            return plan;
        }
        match plan.windows.last() {
            Some(Window { zone, .. }) => self.guard(zone.anchor.into(), zone.radius),
            None => Plan::default(),
        }
    }

    /// The way to a place, from where it is.
    pub fn way_to(&self, place: [f32; 3]) -> Vec<Vector> {
        self.sim.nav.path(self.own.pos.into(), place.into())
    }

    /// Metres that it can walk within `ticks`, if it walks in every one of them.
    pub fn range(&self, ticks: usize) -> f32 {
        let config = &self.sim.config;
        let burst = ticks.min(self.own.banked.into());
        burst as f32 * config.stride(true) + (ticks - burst) as f32 * config.stride(false)
    }

    /// The zone that it had up as the slice began, if that is about what it wants, as it has
    /// settled already, and otherwise a new one. Also whether it is the former.
    fn zone(&self, anchor: Vector, radius: f32) -> (Zone, bool) {
        let config = &self.sim.config;
        let radius = radius.clamp(config.zone_min_radius, config.zone_max_radius);
        let is_alike = |zone: &Zone| {
            anchor.distance(zone.anchor.into()) <= KEPT_WITHIN * zone.radius
                && zone.radius <= KEPT_SIZE * radius
                && radius <= KEPT_SIZE * zone.radius
        };
        let kept = self.own.watch.map(|watch| watch.zone).filter(is_alike);
        let anchor = anchor.into();
        (kept.unwrap_or(Zone { anchor, radius }), kept.is_some())
    }

    /// The windows in which `zone` is up in the ticks that say so. Too many are cut.
    fn windows(&self, is_up: &[bool], (zone, is_kept): (Zone, bool)) -> Vec<Window> {
        let mut start = 0;
        let runs = is_up.chunk_by(|a, b| a == b).map(|run| {
            start += run.len();
            (run[0], start - run.len(), start)
        });
        let windows = runs.filter(|(is_up, ..)| *is_up);
        windows
            .map(|(_, start, end)| Window {
                start: start as u16,
                end: end as u16,
                kept: is_kept && start == 0,
                zone,
            })
            .take(MOST_WINDOWS)
            .collect()
    }

    /// Stands, turns to `anchor`, and watches it for the rest of the slice.
    pub fn guard(&self, anchor: Vector, radius: f32) -> Plan {
        let zone = self.zone(anchor, radius);
        let there = self.towards(&self.own, zone.0.anchor.into());
        Plan {
            windows: self.windows(&vec![true; self.ticks], zone),
            frames: self.turns(self.own, there, self.ticks),
        }
    }

    /// Goes on along `path` for the rest of the slice, and watches `anchor` all the while.
    fn charge(&self, path: &[Vector], anchor: Vector, radius: f32) -> Plan {
        let zone = self.zone(anchor, radius);
        Plan {
            windows: self.windows(&vec![true; self.ticks], zone),
            frames: self.walk(path, self.ticks, Some(anchor), true).0,
        }
    }

    /// Yaw and pitch at which `viewer` looks at `point`. What is too close does not
    /// make it turn.
    pub fn towards(&self, viewer: &Player, point: Vector) -> (i32, i32) {
        let offset = point - eye(viewer, &self.sim.config);
        if offset.length() < TOO_CLOSE_TO_TURN {
            return (viewer.yaw, viewer.pitch);
        }
        let (yaw, pitch) = facing(offset);
        if flat(offset).length() < TOO_CLOSE_TO_TURN {
            (viewer.yaw, pitch)
        } else {
            (yaw, pitch)
        }
    }

    /// Turns `viewer` towards a yaw and pitch as far as one tick allows. The frame
    /// holds that turn and nothing else.
    fn turn(&self, viewer: &mut Player, (yaw, pitch): (i32, i32)) -> Frame {
        let cap = self.sim.config.next_turn_cap(viewer.banked);
        // No frame can say more, and its square still fits.
        let cap = cap.min(i16::MAX.into()) as i32;
        let yaw_delta = wrap(yaw - viewer.yaw).clamp(-cap, cap);
        // Both share the cap.
        let room = (cap * cap - yaw_delta * yaw_delta).isqrt();
        let pitch_delta = (pitch - viewer.pitch).clamp(-room, room);
        viewer.turn(yaw_delta, pitch_delta);
        Frame {
            yaw_delta: yaw_delta as i16,
            pitch_delta: pitch_delta as i16,
            ..Frame::default()
        }
    }

    /// The frames in which `viewer` stands and turns to a yaw and pitch, but at most
    /// `most`.
    pub fn turns(&self, mut viewer: Player, angles: (i32, i32), most: usize) -> Vec<Frame> {
        let mut frames = Vec::new();
        while frames.len() < most {
            let frame = self.turn(&mut viewer, angles);
            if frame.is_idle() {
                break;
            }
            frame.spend(&mut viewer.banked);
            frames.push(frame);
        }
        frames
    }

    /// Frames that walk along `path`, looking at `look_at`, or ahead without it, and
    /// where they lead if nobody else moves, with a zone up if it `is_watching`. They are
    /// fewer than `ticks` if it arrives.
    pub fn walk(
        &self,
        path: &[Vector],
        ticks: usize,
        look_at: Option<Vector>,
        is_watching: bool,
    ) -> (Vec<Frame>, Player) {
        let slowed = if is_watching {
            self.sim.config.watch_move_factor
        } else {
            1.0
        };
        let least_step = LEAST_PROGRESS * self.sim.config.stride(false) * slowed;
        let mut ghost = self.ghost();
        let mut frames = Vec::with_capacity(ticks);
        let mut reached = 0;
        let ahead = |reached: usize, by: usize| path[(reached + by).min(path.len() - 1)];
        for _ in 0..ticks {
            let start = ghost.player;
            let pos = Vector::from(start.pos);
            let distance = |point: Vector| flat(point - pos).length();
            while reached + 1 < path.len() && distance(path[reached + 1]) <= distance(path[reached])
            {
                reached += 1;
            }
            let look_at = look_at.unwrap_or_else(|| {
                ahead(reached, LOOK_AHEAD) + Vector::Y * self.sim.config.eye_height
            });
            let mut own = start;
            let turn = self.turn(&mut own, self.towards(&start, look_at));
            let has_arrived = distance(ahead(reached, WALK_AHEAD)) < ARRIVED;
            if has_arrived && start.grounded && turn.is_idle() {
                break;
            }

            // The keys lead a little off the way and cut its corners. If that ends at a
            // wall or over a drop, those next to them may not, or a smaller step.
            let mut taken = None;
            let tries = [WALK_AHEAD, 1]
                .into_iter()
                .flat_map(|by| [0, 4500, -4500].map(|aside| (by, aside)));
            for (by, aside) in tries {
                let way = flat(ahead(reached, by) - pos);
                if way.length() < ARRIVED {
                    break;
                }
                let (forward, strafe) = keys(own.yaw + aside, way);
                let frame = Frame {
                    forward,
                    strafe,
                    ..turn
                };
                ghost.step(frame, is_watching);
                let progress = (Vector::from(ghost.player.pos) - pos).dot(way.normalize());
                let is_safe = ghost.player.grounded || !start.grounded;
                if is_safe && progress > least_step {
                    taken = Some(frame);
                    break;
                }
                ghost.player = start;
            }
            frames.push(taken.unwrap_or_else(|| {
                ghost.step(turn, is_watching);
                turn
            }));
        }
        (frames, ghost.player)
    }

    /// The same along a `route` that may have leaps in it, see [`crate::nav::Nav::route`].
    pub fn travel(
        &self,
        mut route: &[Vector],
        ticks: usize,
        look_at: Option<Vector>,
    ) -> (Vec<Frame>, Player) {
        let is_leap =
            |pair: &[Vector]| flat(pair[1] - pair[0]).length() > 1.5 * self.sim.nav.cell();
        let mut frames = Vec::with_capacity(ticks);
        let mut bot = *self;
        while let Some(edge) = route.windows(2).position(is_leap) {
            let (walk, end) = bot.walk(&route[..=edge], ticks - frames.len(), look_at, false);
            frames.extend(walk);
            bot.own = end;
            let Some((leap, end)) = bot.leap(route[edge + 1], ticks - frames.len()) else {
                if !frames.is_empty() {
                    return (frames, bot.own);
                }
                // It stands at the edge without the time to get across, so it goes around.
                let end = route[route.len() - 1];
                return self.walk(&self.way_to(end.into()), ticks, look_at, false);
            };
            frames.extend(leap);
            bot.own = end;
            route = &route[edge + 1..];
        }
        let (walk, end) = bot.walk(route, ticks - frames.len(), look_at, false);
        frames.extend(walk);
        (frames, end)
    }

    /// The frames that take it from the edge that it stands on to above `landing`, and
    /// itself then. It steps off the edge, or jumps if that does not get it there. `None`
    /// if that takes more than `ticks`.
    pub fn leap(&self, landing: Vector, ticks: usize) -> Option<(Vec<Frame>, Player)> {
        let config = &self.sim.config;
        let arrived = ARRIVED.max(config.stride(true));
        // Straight on, and straight up before it goes on, as it gets over what is right
        // in front of it. In metres per second, how fast it may still rise then.
        let try_with = |jump: Option<f32>| {
            let mut ghost = self.ghost();
            let mut frames = Vec::with_capacity(ticks);
            let mut has_jumped = false;
            let way = flat(landing - Vector::from(self.own.pos));
            let (yaw, _) = facing(way);
            while frames.len() < ticks {
                let own = ghost.player;
                let offset = landing - Vector::from(own.pos);
                let left = offset.dot(way.normalize_or(Vector::X));
                if left < arrived {
                    // It may still stand on the edge with one foot.
                    let has_left = own.pos[1] + config.step_height / 2.0 < self.own.pos[1];
                    let is_on_its_way = !own.grounded && (has_left || has_jumped)
                        || offset.y.abs() < config.step_height;
                    if is_on_its_way {
                        return (offset.y < config.step_height).then_some((frames, own));
                    } else if left < -2.0 * config.player_radius {
                        return None;
                    }
                }
                let mut turned = own;
                let turn = self.turn(&mut turned, (yaw, own.pitch));
                // It has no time to lose in the air, so it turns first.
                let is_ready = !own.grounded || turned.yaw == yaw;
                let jumps = jump.is_some() && is_ready && !has_jumped;
                has_jumped |= jumps;
                let is_high = |rising: f32| !jumps && own.vel_y <= rising;
                let frame = Frame {
                    forward: i8::from(is_ready && jump.is_none_or(is_high)),
                    jump: jumps,
                    ..turn
                };
                ghost.step(frame, false);
                frames.push(frame);
            }
            None
        };
        let most = config.jump_velocity;
        try_with(None)
            .or_else(|| try_with(Some(most)))
            .or_else(|| try_with(Some(0.3 * most)))
    }

    /// What to watch from where `viewer` stands on the way along `path`: the last place
    /// ahead where it would see somebody, or else the end of the way.
    pub fn ahead(&self, viewer: &Player, path: &[Vector]) -> Vector {
        let config = &self.sim.config;
        let own_center = center(viewer, config);
        let distance = |point: &Vector| point.distance_squared(viewer.pos.into());
        let nearest = (0..path.len()).min_by(|a, b| {
            let (a, b) = (distance(&path[*a]), distance(&path[*b]));
            a.total_cmp(&b)
        });
        let is_apart = |point: &Vector| point.distance(own_center) > NEAREST_WATCHED;
        let rest = &path[nearest.unwrap_or(0)..];
        let is_far = |feet: &&Vector| is_apart(&body_center(**feet, config));
        let end = rest.last().filter(is_far);
        let end = end.map(|feet| body_center(*feet, config));
        let mut places = rest.iter().rev().filter(is_far);
        places
            .find_map(|feet| self.mark(viewer, *feet))
            .or(end)
            .unwrap_or_else(|| self.straight_ahead(viewer))
    }

    /// The point in the middle of the view of `viewer`, not farther away than it looks.
    fn straight_ahead(&self, viewer: &Player) -> Vector {
        let (eye, view) = (eye(viewer, &self.sim.config), view_direction(viewer));
        let wall = self.sim.level.cast_ray(eye, view, LOOK_DISTANCE);
        eye + view * wall.unwrap_or(LOOK_DISTANCE)
    }

    /// Runs from the grenades that are going to go off nearby, if there are any, and
    /// waits until they have. Keeps an eye on an enemy in sight.
    pub fn flee(&self, blasts: &[Coming]) -> Option<Vec<Frame>> {
        let Sim {
            config, level, nav, ..
        } = self.sim;
        let own_center = center(&self.own, config);
        let reach = config.grenade_radius + DANGER_MARGIN;
        let threats = || {
            blasts
                .iter()
                .filter(|(_, blast)| blast.pos.distance(own_center) < reach)
        };
        let first = threats().map(|(tick, _)| *tick).min()?.min(self.ticks);
        let last = threats().map(|(tick, _)| *tick).max()?.min(self.ticks);

        // As far from all of them as there is time for. Shelter is worth as much
        // as being out of reach.
        let own_pos = Vector::from(self.own.pos);
        let (mut shelter, mut best) = (own_pos, f32::NEG_INFINITY);
        for point in nav.reachable(own_pos, self.range(first)) {
            let safety = |(_, blast): &Coming| {
                let is_safe = blast.damage(point, config, level) == 0;
                blast.pos.distance(point) + if is_safe { config.grenade_radius } else { 0.0 }
            };
            let safety = threats().map(safety).fold(f32::INFINITY, f32::min);
            if safety > best {
                (shelter, best) = (point, safety);
            }
        }
        let enemy = self.target().map(|target| center(&target.player, config));
        let path = nav.path(own_pos, shelter);
        let (mut frames, _) = self.walk(&path, last, enemy, false);
        frames.resize(last, Frame::default());
        Some(frames)
    }

    /// The frames of a throw that is going to hurt an enemy who stays where it is, and
    /// its blast, if there is such a throw. It ends with the frame that throws.
    pub fn throw(&self, enemy: &Player) -> Option<(Vec<Frame>, Blast)> {
        let Sim {
            config, level, nav, ..
        } = self.sim;
        // In the air it would be somewhere else by the time it has turned.
        if !self.own.grounded || !self.state.can_throw(self.index) {
            return None;
        }
        let (own_feet, enemy_feet) = (Vector::from(self.own.pos), Vector::from(enemy.pos));
        let direction = enemy_feet - own_feet;
        // No throw gets farther, but for the last few bounces: at 45 degrees on
        // level ground, and less than the drop farther from above.
        let drop = (-direction.y).max(0.0);
        let range = config.grenade_speed * config.grenade_speed / config.gravity + drop;
        if flat(direction).length() > range + config.grenade_radius {
            return None;
        }
        let path = nav.path(own_feet, enemy_feet);
        let way = path.iter().rev().step_by(2).take(THROWS_ALONG_THE_WAY);
        let aims = THROW_AIMS
            .into_iter()
            .map(|share| own_feet + direction * share)
            .chain(way.copied())
            .flat_map(|target| self.throws_at(target).into_iter().flatten());

        let least = config.grenade_damage as f32 * WORTHWHILE;
        let mut best = None;
        let mut best_gain = 0.0;
        for (yaw, pitch) in aims {
            let thrower = Player {
                yaw,
                pitch,
                ..self.own
            };
            let Some(end) = grenade::path(&thrower, config, level).last() else {
                continue;
            };
            let blast = Blast::at(end, level);
            let gain = blast.damage(enemy_feet, config, level) as f32
                - blast.damage(own_feet, config, level) as f32;
            if gain >= least && gain > best_gain {
                (best, best_gain) = (Some(((yaw, pitch), blast)), gain);
            }
        }
        let (view, blast) = best?;
        // It leaves with the last of the turns, or takes a tick of its own.
        let mut frames = self.turns(self.own, view, self.ticks);
        if frames.is_empty() {
            frames.push(Frame::default());
        }
        frames.last_mut()?.throw = true;
        let end = self.after(&frames).own;
        ((end.yaw, end.pitch) == view).then_some((frames, blast))
    }

    /// The views along which a grenade comes down at `target` with nothing in between,
    /// a flat one and a steep one. Without those that do not get there before it goes
    /// off, but at 45 degrees if the target is too far away for any.
    fn throws_at(&self, target: Vector) -> [Option<(i32, i32)>; 2] {
        let config = &self.sim.config;
        let offset = target - eye(&self.own, config);
        let (across, gravity) = (flat(offset).length(), config.gravity);
        if across < TOO_CLOSE_TO_TURN {
            return [None; 2];
        }
        let yaw = facing(offset).0;
        // The slopes of the two parabolas through the target solve
        // gravity * across * slope = square -+ sqrt(root).
        let square = config.grenade_speed * config.grenade_speed;
        let root =
            square * square - gravity * (gravity * across * across + 2.0 * offset.y * square);
        if root < 0.0 {
            return [Some((yaw, grenade::view_pitch(4500, config))), None];
        }
        let time = self.fuse() as f32 * config.dt;
        [-1.0, 1.0].map(|sign| {
            let slope = (square + sign * libm::sqrtf(root)) / (gravity * across);
            let level = config.grenade_speed / libm::sqrtf(1.0 + slope * slope);
            let (_, pitch) = facing(Vector::new(0.0, slope, -1.0));
            (across < level * time).then_some((yaw, grenade::view_pitch(pitch, config)))
        })
    }

    /// With nobody in sight: runs along `path` without a zone. After an `enemy`, it raises
    /// one when it comes into sight of where that one is or is headed, or else for the end
    /// of the slice, on the last place that it sees on the rest of the way. There it stops,
    /// but for a rusher that meets its enemy. Whoever arrives early watches as well. A
    /// camper only watches.
    pub fn approach(&self, path: &[Vector], style: Style, enemy: Option<&Target>) -> Plan {
        let radius = style.zone_radius();
        if style == Style::Camper {
            return self.hold(path, radius);
        }
        let (mut frames, _) = self.walk(path, self.ticks, None, false);
        let contact = enemy.and_then(|enemy| self.contact(&frames, enemy));
        let lookout = enemy.map(|_| self.ticks - self.ticks / LOOKOUT_PART);
        let stop = contact.map(|(tick, _)| tick).or(lookout);
        frames.truncate(stop.unwrap_or(self.ticks));
        let there = self.after(&frames);
        let then = match contact {
            Some((_, mark)) if style == Style::Rusher => there.charge(path, mark, radius),
            Some((_, mark)) => there.guard(mark, radius),
            None => there.guard(there.ahead(&there.own, path), radius),
        };
        prefixed(&frames, then)
    }

    /// The tick of `frames` after which it first sees somebody at the place where the enemy
    /// is taken to be, or at the one where that one is headed, and what it sees there.
    /// Places that it sees from the start do not count, as the enemy is not there.
    fn contact(&self, frames: &[Frame], enemy: &Target) -> Option<(usize, Vector)> {
        let places = [enemy.player.pos, enemy.soon].map(Vector::from);
        let places =
            places.map(|feet| Some(feet).filter(|feet| self.mark(&self.own, *feet).is_none()));
        let mut ghost = self.ghost();
        let mut ticks = 0;
        for frames in frames.chunks(CONTACT_STEP) {
            for frame in frames {
                ghost.step(*frame, false);
            }
            ticks += frames.len();
            let mut places = places.iter().flatten();
            if let Some(mark) = places.find_map(|feet| self.mark(&ghost.player, *feet)) {
                return Some((ticks, mark));
            }
        }
        None
    }

    /// Stands and watches the last place in view along `path`.
    pub fn hold(&self, path: &[Vector], radius: f32) -> Plan {
        self.guard(self.ahead(&self.own, path), radius)
    }

    /// Turns to where it has not looked yet, for the `times`th time in a row, and
    /// watches as much of that as it can.
    fn look_around(&self, times: u8) -> Plan {
        let turn = LOOKS[usize::from(times - 1) % LOOKS.len()];
        let viewer = Player {
            yaw: (self.own.yaw + turn).rem_euclid(36000),
            pitch: 0,
            ..self.own
        };
        let most = self.sim.config.zone_max_radius;
        self.guard(self.straight_ahead(&viewer), most)
    }

    /// Against an enemy in sight: faces it, watches it, and walks as the style
    /// demands. A camper stands and shoots all the time. A rusher runs up to it, and
    /// shoots once it is close, or in the last third of the slice. A strafer never stands,
    /// and shoots at the end of each sidestep. The others shoot, move, and shoot again, a
    /// third of the slice each.
    pub fn fight(&self, enemy: &Target, style: Style) -> Plan {
        self.fight_within(enemy, style, style.zone_radius())
    }

    /// The same with a zone of another `radius`. A smaller one aims sooner.
    pub fn fight_within(&self, enemy: &Target, style: Style, radius: f32) -> Plan {
        let target = self.mark_or_middle(&self.own, enemy.player.pos.into());
        let ticks = self.ticks;
        let (first_third, last_third) = (ticks / 3, ticks - ticks / 3);

        // Neither straight ahead nor aside is the way to another floor or up a ramp.
        let climb = (enemy.player.pos[1] - self.own.pos[1]).abs();
        if style == Style::Rusher && climb > self.sim.config.step_height {
            let path = self.way_to(enemy.player.pos);
            let (frames, _) = self.walk(&path, last_third, Some(target), false);
            let there = self.after(&frames);
            return prefixed(&frames, there.charge(&path, target, radius));
        }

        let zone = self.zone(target, radius);
        let comes_closer = i8::from(enemy.distance > PEEK_WITHIN);
        let mut ghost = self.ghost();
        let mut frames = Vec::with_capacity(ticks);
        let mut is_up = Vec::with_capacity(ticks);
        for tick in 0..ticks {
            let own = ghost.player;
            let is_back = (tick / SIDESTEP_TICKS) % 2 == 1;
            let side = if is_back { -self.side } else { self.side };
            let distance = Vector::from(own.pos).distance(enemy.player.pos.into());
            let (forward, strafe) = match style {
                Style::Rusher if distance > RUSH_UNTIL => (1, 0),
                Style::Rusher | Style::Strafer => (0, side),
                Style::Peeker | Style::Sieger | Style::Adaptive | Style::Human
                    if (first_third..last_third).contains(&tick) =>
                {
                    (comes_closer, side)
                }
                _ => (0, 0),
            };
            let is_watching = match style {
                Style::Camper => true,
                Style::Rusher => {
                    distance < RUSH_SHOOTS_WITHIN
                        || tick >= last_third
                        || is_up.last() == Some(&true)
                }
                Style::Strafer => {
                    tick % SIDESTEP_TICKS >= SIDESTEP_TICKS - VOLLEY_TICKS
                        || tick >= MOST_WINDOWS * SIDESTEP_TICKS
                }
                _ => !(first_third..last_third).contains(&tick),
            };
            is_up.push(is_watching);
            let frame = Frame {
                forward,
                strafe,
                ..self.turn(&mut own.clone(), self.towards(&own, target))
            };
            ghost.step(frame, is_watching);
            frames.push(frame);
        }
        while frames.last().is_some_and(Frame::is_idle) {
            frames.pop();
        }
        Plan {
            windows: self.windows(&is_up, zone),
            frames,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use super::*;
    use crate::fixtures::{CAMPUS, CONFIG, MAP, OFFICE, config_with};
    use crate::movement::wish_direction;

    #[test]
    fn every_leap_gets_a_bot_across() {
        // As fast as in the game, and as in the other tests.
        let fast = config_with("move_speed", 10.5.into());
        let cases = [OFFICE, MAP, CAMPUS].map(|map| [(CONFIG, map), (&fast[..], map)]);
        let mut total = 0;
        for (config, map) in cases.into_iter().flatten() {
            let sim = Sim::new(config, map).unwrap();
            let state = sim.initial_state(1, 0).unwrap();
            let mut state = State::decode(&state).unwrap();
            let (mut count, mut failed) = (0, vec![]);
            for (from, to) in sim.nav.leaps() {
                state.players[0].pos = from.into();
                state.players[0].yaw = facing(to - from).0;
                let bot = Bot::new(&sim, &state, 0, 1);
                count += 1;
                let Some((frames, end)) = bot.leap(to, bot.ticks) else {
                    failed.push((from, to, None));
                    continue;
                };
                // Then it falls.
                let mut ghost = bot.ghost();
                let ticks = frames.len() + 60;
                let windows = vec![];
                ghost.play(&Plan { windows, frames }, ticks);
                let landed = Vector::from(ghost.player.pos);
                let is_off = flat(landed).distance(flat(end.pos.into())) > 0.3;
                if is_off || (landed.y - to.y).abs() > sim.config.step_height {
                    failed.push((from, to, Some(landed)));
                }
            }
            assert!(failed.is_empty(), "{count}: {failed:?}");
            total += count;
        }
        assert!(total > 100, "{total}");
    }

    #[test]
    fn a_route_leads_down_from_a_gallery_where_a_path_goes_around() {
        let sim = Sim::new(CONFIG, CAMPUS).unwrap();
        let mut leaps = sim.nav.leaps();
        let (from, to) = leaps.find(|(from, to)| from.y - to.y > 3.0).unwrap();
        let mut state = State::decode(&sim.initial_state(1, 0).unwrap()).unwrap();
        state.players[0].pos = from.into();
        let bot = Bot::new(&sim, &state, 0, 1);
        let route = sim.nav.route(from, to, |_| true).unwrap();
        assert!(3 * route.len() < bot.way_to(to.into()).len());
        let (frames, end) = bot.travel(&route, bot.ticks, None);
        assert!(frames.len() <= bot.ticks);
        // It may still be falling.
        assert!(
            flat(Vector::from(end.pos)).distance(flat(to)) < 1.0,
            "{end:?}"
        );
        assert!(end.pos[1] < from.y - 0.5);
    }

    #[test]
    fn keys_walk_along_the_direction() {
        for yaw in [0, 4500, 13000, 31500] {
            for eighth in 0..8 {
                let angle = eighth as f32 * PI / 4.0;
                let direction = Vector::new(libm::sinf(angle), 0.0, libm::cosf(angle));
                let (forward, strafe) = keys(yaw, direction);
                let frame = Frame {
                    forward,
                    strafe,
                    ..Frame::default()
                };
                // Within half an eighth of a turn, and a little for rounding.
                let along = wish_direction(yaw, frame).dot(direction);
                assert!(along > 0.92, "{yaw} {direction} {frame:?}");
            }
        }
    }
}
