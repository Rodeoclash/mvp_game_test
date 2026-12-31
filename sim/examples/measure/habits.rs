//! How somebody plays, as distributions by which people and bots can be compared.

use std::collections::BTreeMap;

use fps_sim::Sim;
use fps_sim::bot;
use fps_sim::map::Map;
use fps_sim::state::{Player, State};
use fps_sim::trace::EventKind;

use super::fights::target_of;
use super::{Rules, Who};
use crate::common::{Plan, Tick, distance};

/// Whoever walks less than this in a slice stands, in metres.
pub const STANDING: f32 = 0.5;
/// Within this many metres it is still the same place.
const SAME_PLACE: f32 = 2.0;
/// Who sees whom is looked up as a slice begins and then every so many ticks.
const LOOK_EVERY: usize = 10;
/// A fight is over after more quiet slices in a row than this.
const QUIET: u32 = 1;
/// Fewer samples say nothing about a distribution.
const LEAST_SAMPLES: usize = 20;
/// Side of a cell of the printed level, in metres.
const CELL: f32 = 5.0;

/// What is counted or measured of a player, slice by slice or event by event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Habit {
    Walked,
    Standing,
    Burst,
    HeldAgain,
    Turned,
    Zone,
    ZoneRadius,
    ZoneDistance,
    Throw,
    ThrowRange,
    SawNobody,
    Blind,
    FightLength,
    KillDistance,
    UnseenKill,
    UnseenDeath,
}

impl Habit {
    pub const ALL: [Habit; 16] = [
        Habit::Walked,
        Habit::Standing,
        Habit::Burst,
        Habit::HeldAgain,
        Habit::Turned,
        Habit::Zone,
        Habit::ZoneRadius,
        Habit::ZoneDistance,
        Habit::Throw,
        Habit::ThrowRange,
        Habit::SawNobody,
        Habit::Blind,
        Habit::FightLength,
        Habit::KillDistance,
        Habit::UnseenKill,
        Habit::UnseenDeath,
    ];

    fn label(self) -> &'static str {
        match self {
            Habit::Walked => "metres walked in a slice",
            Habit::Standing => "slices standing",
            Habit::Burst => "burst ticks in a slice",
            Habit::HeldAgain => "holds of a place held before",
            Habit::Turned => "degrees turned in a slice",
            Habit::Zone => "slices with a zone",
            Habit::ZoneRadius => "zone radius, m",
            Habit::ZoneDistance => "distance to the anchor, m",
            Habit::Throw => "slices with a throw",
            Habit::ThrowRange => "range of a throw, m",
            Habit::SawNobody => "slices begun seeing nobody",
            Habit::Blind => "slices between sightings",
            Habit::FightLength => "slices a fight lasts",
            Habit::KillDistance => "distance of a kill, m",
            Habit::UnseenKill => "kills unseen by the victim",
            Habit::UnseenDeath => "deaths by a killer unseen",
        }
    }

    /// Whether its samples are shares, of which only the mean is of interest.
    fn is_share(self) -> bool {
        matches!(
            self,
            Habit::Standing
                | Habit::Burst
                | Habit::HeldAgain
                | Habit::Zone
                | Habit::Throw
                | Habit::SawNobody
                | Habit::UnseenKill
                | Habit::UnseenDeath
        )
    }

    /// Samples are rounded to multiples of this, so that two players who both run for a
    /// whole slice do the same, whatever the last millimetre says.
    fn grain(self) -> f32 {
        match self {
            Habit::Turned => 5.0,
            Habit::Walked | Habit::ZoneDistance | Habit::ThrowRange | Habit::KillDistance => 0.5,
            Habit::ZoneRadius => 0.1,
            Habit::Burst => 0.01,
            _ => 1.0,
        }
    }
}

/// The samples of one player, or of several.
#[derive(Clone, Debug, Default)]
pub struct Habits {
    samples: [Vec<f32>; Habit::ALL.len()],
    /// Where the killer stood.
    kills: Vec<[f32; 3]>,
    /// Where the victim was.
    deaths: Vec<[f32; 3]>,
}

impl Habits {
    pub fn push(&mut self, habit: Habit, value: f32) {
        let grain = habit.grain();
        // Adding zero turns a negative zero into a positive one.
        self.samples[habit as usize].push((value / grain).round() * grain + 0.0);
    }

    fn note(&mut self, habit: Habit, is_so: bool) {
        self.push(habit, f32::from(u8::from(is_so)));
    }

    /// In the order in which they came up, until they are sorted.
    pub fn samples(&self, habit: Habit) -> &[f32] {
        &self.samples[habit as usize]
    }

    fn add(&mut self, other: &Habits) {
        for (samples, others) in self.samples.iter_mut().zip(&other.samples) {
            samples.extend(others);
        }
        self.kills.extend(&other.kills);
        self.deaths.extend(&other.deaths);
    }

    fn sort(&mut self) {
        for samples in &mut self.samples {
            samples.sort_unstable_by(f32::total_cmp);
        }
    }

    /// All of `parts` in one, in the state in which they can be compared and printed.
    pub fn sum<'a>(parts: impl IntoIterator<Item = &'a Habits>) -> Habits {
        let mut sum = Habits::default();
        for part in parts {
            sum.add(part);
        }
        sum.sort();
        sum
    }

    /// Slices that they are made of.
    pub fn slices(&self) -> usize {
        self.samples(Habit::SawNobody).len()
    }

    fn cell(&self, habit: Habit) -> String {
        let samples = self.samples(habit);
        if samples.is_empty() {
            return "-".to_owned();
        }
        if habit.is_share() {
            let sum: f64 = samples.iter().copied().map(f64::from).sum();
            return format!("{:.1}%", 100.0 * sum / samples.len() as f64);
        }
        let quantile = |share: f64| samples[((samples.len() - 1) as f64 * share).round() as usize];
        let digits = usize::from(habit.grain() < 1.0);
        let [low, middle, high] = [0.1, 0.5, 0.9].map(quantile);
        format!("{middle:.digits$} ({low:.digits$}-{high:.digits$})")
    }
}

/// The largest difference between the shares of `a` and of `b` that are at most some
/// value, whichever makes it largest (the statistic of Kolmogorov and Smirnov): 0 for
/// the same distribution, 1 if all of one is below all of the other. For yes and no it
/// is the difference between the shares of yes. Both have to be sorted, not empty.
pub fn gap(a: &[f32], b: &[f32]) -> f64 {
    let (mut below_a, mut below_b, mut largest) = (0, 0, 0f64);
    while below_a < a.len() && below_b < b.len() {
        let value = a[below_a].min(b[below_b]);
        below_a += a[below_a..].partition_point(|sample| *sample <= value);
        below_b += b[below_b..].partition_point(|sample| *sample <= value);
        let share_a = below_a as f64 / a.len() as f64;
        let share_b = below_b as f64 / b.len() as f64;
        largest = largest.max((share_a - share_b).abs());
    }
    largest
}

/// The largest [`gap`] of the three axes, by whole metres.
fn gap_of_places(a: &[[f32; 3]], b: &[[f32; 3]]) -> f64 {
    let along = |places: &[[f32; 3]], axis: usize| {
        let mut values: Vec<f32> = places.iter().map(|place| place[axis].round()).collect();
        values.sort_unstable_by(f32::total_cmp);
        values
    };
    (0..3)
        .map(|axis| gap(&along(a, axis), &along(b, axis)))
        .fold(0.0, f64::max)
}

/// Measures by which two players are compared: every habit, then where they kill and
/// where they die.
const MEASURES: usize = Habit::ALL.len() + 2;

/// How far `a` and `b` are apart in each measure, where both have at least `least`
/// samples. Both have to be sorted.
pub fn apart(a: &Habits, b: &Habits, least: usize) -> [Option<f64>; MEASURES] {
    let is_enough = |a: usize, b: usize| a.min(b) >= least.max(1);
    let places = [(&a.kills, &b.kills), (&a.deaths, &b.deaths)];
    std::array::from_fn(|measure| match Habit::ALL.get(measure) {
        Some(habit) => {
            let (a, b) = (a.samples(*habit), b.samples(*habit));
            is_enough(a.len(), b.len()).then(|| gap(a, b))
        }
        None => {
            let (a, b) = places[measure - Habit::ALL.len()];
            is_enough(a.len(), b.len()).then(|| gap_of_places(a, b))
        }
    })
}

/// Horizontal.
fn flat_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

/// One player from slice to slice.
struct Seat {
    habits: Habits,
    /// Slices in a row without an enemy in view. Unknown after an absence.
    blind: Option<u32>,
    /// The first and the last slice of the fight that it is in.
    fight: Option<(u32, u32)>,
    /// Where its grenade left from that has not gone off yet.
    thrown_from: Option<[f32; 3]>,
    /// The places that it has held.
    places: Vec<[f32; 3]>,
    /// Which of them it has not left since.
    at: Option<usize>,
}

impl Seat {
    fn end_fight(&mut self) {
        if let Some((first, last)) = self.fight.take() {
            self.habits
                .push(Habit::FightLength, (last - first + 1) as f32);
        }
    }

    fn fight(&mut self, slice: u32) {
        match &mut self.fight {
            Some((_, last)) if slice - *last <= 1 + QUIET => *last = slice,
            _ => {
                self.end_fight();
                self.fight = Some((slice, slice));
            }
        }
    }

    /// Takes in where it is at the end of a slice, and whether it stood in it.
    fn hold(&mut self, pos: [f32; 3], stands: bool) {
        let is_at = |place: &[f32; 3]| distance(*place, pos) <= SAME_PLACE;
        self.at = self.at.filter(|at| is_at(&self.places[*at]));
        if !stands || self.at.is_some() {
            return;
        }
        let known = self.places.iter().position(is_at);
        // The first of a match cannot have been held before.
        if !self.places.is_empty() {
            self.habits.note(Habit::HeldAgain, known.is_some());
        }
        self.at = known.or_else(|| {
            self.places.push(pos);
            Some(self.places.len() - 1)
        });
    }
}

/// One player within a slice.
#[derive(Clone, Copy)]
struct Now {
    /// Where it was at the end of the last tick that it lived through or died in.
    pos: [f32; 3],
    alive: bool,
    walked: f32,
    ticks: u32,
    burst_ticks: u32,
    /// Whether its grenade is on its way or it has to wait for the next one.
    has_thrown: bool,
    throws: bool,
    fights: bool,
}

/// Follows the habits of everyone in one match.
pub struct Watcher<'a> {
    sim: &'a Sim,
    rules: Rules,
    slice: u32,
    seats: Vec<Seat>,
}

impl<'a> Watcher<'a> {
    pub fn new(sim: &'a Sim, rules: Rules, count: usize) -> Watcher<'a> {
        let seat = || Seat {
            habits: Habits::default(),
            blind: Some(0),
            fight: None,
            thrown_from: None,
            places: Vec::new(),
            at: None,
        };
        Watcher {
            sim,
            rules,
            slice: 0,
            seats: (0..count).map(|_| seat()).collect(),
        }
    }

    /// Notes in `seen`, by viewer and then by whom, who has an enemy in view.
    fn look(&self, players: &[Player], seen: &mut [Vec<bool>]) {
        for (index, viewer) in players.iter().enumerate() {
            for (other, player) in players.iter().enumerate() {
                let is_seen = &mut seen[index][other];
                *is_seen = *is_seen
                    || (index != other
                        && viewer.is_alive()
                        && player.is_alive()
                        && bot::is_body_in_view(self.sim, viewer, player));
            }
        }
    }

    /// Takes in the slice that began with `before`. Returns who saw nobody then.
    pub fn slice(
        &mut self,
        before: &State,
        plans: &[Plan],
        ticks: &[Tick],
        away: &[bool],
    ) -> Vec<bool> {
        let count = before.players.len();
        let mut seen = vec![vec![false; count]; count];
        self.look(&before.players, &mut seen);
        let saw_nobody: Vec<bool> = seen.iter().map(|seen| !seen.contains(&true)).collect();

        let mut now: Vec<Now> = (0..)
            .zip(&before.players)
            .map(|(index, player)| Now {
                pos: player.pos,
                alive: player.is_alive(),
                walked: 0.0,
                ticks: 0,
                burst_ticks: 0,
                has_thrown: before.grenades.iter().any(|grenade| grenade.owner == index),
                throws: false,
                fights: false,
            })
            .collect();
        for (number, tick) in (1..).zip(ticks) {
            self.tick(number, tick, &before.players, &mut now, &mut seen, away);
        }

        for (index, (seat, now)) in self.seats.iter_mut().zip(&now).enumerate() {
            if away[index] {
                seat.blind = None;
                continue;
            }
            seat.habits.note(Habit::SawNobody, saw_nobody[index]);
            seat.habits.note(Habit::Throw, now.throws);
            let burst = now.burst_ticks as f32 / now.ticks.max(1) as f32;
            seat.habits.push(Habit::Burst, burst);
            let plan = &plans[index];
            seat.habits.note(Habit::Zone, plan.zone().is_some());
            if let Some(zone) = plan.zone() {
                let [x, y, z] = now.pos;
                let eye = [x, y + self.rules.eye_height, z];
                seat.habits.push(Habit::ZoneRadius, zone.radius);
                seat.habits
                    .push(Habit::ZoneDistance, distance(eye, zone.anchor));
            }
            if seen[index].contains(&true) {
                if let Some(blind) = seat.blind.filter(|blind| *blind > 0) {
                    seat.habits.push(Habit::Blind, blind as f32);
                }
                seat.blind = Some(0);
            } else {
                seat.blind = seat.blind.map(|blind| blind + 1);
            }
            if now.fights {
                seat.fight(self.slice);
            }
            if now.alive {
                let turns = plan.frames.iter();
                let turns = turns.map(|frame| [frame.yaw_delta, frame.pitch_delta]);
                let turns = turns.chain([plan.end_turn]).map(|turn| {
                    let [yaw, pitch] = turn.map(f32::from);
                    yaw.hypot(pitch) / 100.0
                });
                let stands = now.walked < STANDING;
                seat.habits.push(Habit::Turned, turns.sum());
                seat.habits.push(Habit::Walked, now.walked);
                seat.habits.note(Habit::Standing, stands);
                seat.hold(now.pos, stands);
            } else {
                seat.end_fight();
                seat.at = None;
                seat.blind = Some(0);
            }
        }
        self.slice += 1;
        saw_nobody
    }

    fn tick(
        &mut self,
        number: usize,
        tick: &Tick,
        before: &[Player],
        now: &mut [Now],
        seen: &mut [Vec<bool>],
        away: &[bool],
    ) {
        for (index, (now, point)) in now.iter_mut().zip(&tick.players).enumerate() {
            if !now.alive {
                continue;
            }
            let is_owner = |owner: u8| usize::from(owner) == index;
            if !now.has_thrown && tick.grenades.iter().any(|grenade| is_owner(grenade.owner)) {
                (now.has_thrown, now.throws) = (true, true);
                self.seats[index].thrown_from = Some(now.pos);
            }
            now.walked += flat_distance(now.pos, point.pos);
            now.ticks += 1;
            now.burst_ticks += u32::from(point.burst);
            now.pos = point.pos;
        }
        let players: Vec<Player> = before
            .iter()
            .zip(&tick.players)
            .map(|(player, point)| Player {
                pos: point.pos,
                yaw: point.yaw,
                pitch: point.pitch,
                health: point.health,
                ..*player
            })
            .collect();
        if number.is_multiple_of(LOOK_EVERY) {
            self.look(&players, seen);
        }
        for event in &tick.events {
            let owner = usize::from(event.owner);
            let (other, killed) = match event.kind {
                EventKind::Shot { direction, .. } => {
                    let alive: Vec<bool> = now.iter().map(|now| now.alive).collect();
                    match target_of(owner, event.point, direction, tick, &alive) {
                        Some((target, _)) => (target, false),
                        None => continue,
                    }
                }
                EventKind::Hit { victim, killed, .. }
                | EventKind::BlastHit { victim, killed, .. } => (usize::from(victim), killed),
                EventKind::Impact { .. } => continue,
                EventKind::Blast => {
                    let seat = &mut self.seats[owner];
                    if let Some(from) = seat.thrown_from.take() {
                        let range = flat_distance(from, event.point);
                        seat.habits.push(Habit::ThrowRange, range);
                    }
                    continue;
                }
            };
            if other != owner {
                now[owner].fights = true;
                now[other].fights = true;
            }
            if !killed {
                continue;
            }
            now[other].alive = false;
            let at = players[other].pos;
            if !away[other] {
                self.seats[other].habits.deaths.push(at);
            }
            if other == owner {
                continue;
            }
            let is_seen = seen[other][owner]
                || bot::is_body_in_view(self.sim, &players[other], &players[owner]);
            if !away[other] {
                self.seats[other].habits.note(Habit::UnseenDeath, !is_seen);
            }
            let killer = &mut self.seats[owner].habits;
            killer.kills.push(players[owner].pos);
            killer.push(Habit::KillDistance, distance(players[owner].pos, at));
            killer.note(Habit::UnseenKill, !is_seen);
        }
    }

    /// By seat. Fights that the end of the match cuts short count as they are.
    pub fn finish(mut self) -> Vec<Habits> {
        for seat in &mut self.seats {
            seat.end_fight();
        }
        self.seats.into_iter().map(|seat| seat.habits).collect()
    }
}

/// The habits of all seats, by who plays them, people first. Whoever does not play is
/// left out.
pub fn by_who<'a>(seats: impl Iterator<Item = &'a (Who, Habits)> + Clone) -> Vec<(String, Habits)> {
    Who::all()
        .map(|who| {
            let own = seats.clone().filter(|(other, _)| *other == who);
            (who.to_string(), Habits::sum(own.map(|(_, habits)| habits)))
        })
        .filter(|(_, habits)| habits.slices() > 0)
        .collect()
}

fn print_row(label: &str, cells: impl Iterator<Item = String>) {
    print!("  {label:<30}");
    for cell in cells {
        print!("{cell:>18}");
    }
    println!();
}

/// Prints the distributions, a column for each.
pub fn print(columns: &[(String, Habits)]) {
    println!("\nHabits: shares, or the median with the 10th and the 90th percentile");
    print_row("", columns.iter().map(|(name, _)| name.clone()));
    let counts = |count: fn(&Habits) -> usize| {
        let counts = columns.iter().map(move |(_, habits)| count(habits));
        counts.map(|count| count.to_string())
    };
    print_row("slices", counts(Habits::slices));
    print_row("kills", counts(|habits| habits.kills.len()));
    print_row("deaths", counts(|habits| habits.deaths.len()));
    for habit in Habit::ALL {
        let cells = columns.iter().map(|(_, habits)| habits.cell(habit));
        print_row(habit.label(), cells);
    }
}

/// Prints how far each of `bots` is from people, by measure and overall. `people` are
/// the habits of each person's seat. To tell what chance and taste make of it, one half of
/// the people is compared with the other as well. Returns the overall number of each bot, where there
/// is one.
pub fn print_apart(people: &[&Habits], bots: &[(String, Habits)]) -> BTreeMap<String, f64> {
    let all = Habits::sum(people.iter().copied());
    // Not every second one, which could be all those who begin at the same place.
    let half = |rest: u32| {
        let own = (0u32..).zip(people.iter().copied());
        let own = own.filter(|(index, _)| index.count_ones() % 2 == rest);
        Habits::sum(own.map(|(_, habits)| habits))
    };
    // Half the samples are in each.
    let among_people = apart(&half(0), &half(1), LEAST_SAMPLES / 2);
    let bots: Vec<_> = bots
        .iter()
        .map(|(name, habits)| (name, apart(&all, habits, LEAST_SAMPLES)))
        .filter(|(_, apart)| apart.iter().any(Option::is_some))
        .collect();
    println!("\nDistance from people, 0 for the same and 1 for nothing in common");
    if bots.is_empty() {
        println!("  too few slices to compare: it takes {LEAST_SAMPLES} of people and of a bot");
        return BTreeMap::new();
    }
    let names = bots.iter().map(|(name, _)| (*name).clone());
    print_row("", ["among people".to_owned()].into_iter().chain(names));
    let labels = Habit::ALL.map(Habit::label).into_iter();
    let labels = labels.chain(["where they kill", "where they die"]);
    let is_shared = |measure: usize| bots.iter().all(|(_, apart)| apart[measure].is_some());
    let cell = |distance: Option<f64>| distance.map_or("-".to_owned(), |it| format!("{it:.2}"));
    for (measure, label) in labels.enumerate() {
        let mark = if is_shared(measure) { "" } else { " *" };
        let columns = [&among_people].into_iter();
        let columns = columns.chain(bots.iter().map(|(_, apart)| apart));
        let cells = columns.map(|apart| cell(apart[measure]));
        print_row(&format!("{label}{mark}"), cells);
    }
    let shared: Vec<usize> = (0..MEASURES).filter(|it| is_shared(*it)).collect();
    let overall = |apart: &[Option<f64>; MEASURES]| {
        let distances: Option<Vec<f64>> = shared.iter().map(|it| apart[*it]).collect();
        let distances = distances.filter(|distances| !distances.is_empty())?;
        Some(distances.iter().sum::<f64>() / distances.len() as f64)
    };
    let overalls = [overall(&among_people)].into_iter();
    let overalls = overalls.chain(bots.iter().map(|(_, apart)| overall(apart)));
    print_row("overall", overalls.map(cell));
    if shared.len() < MEASURES {
        println!("  * not in the overall number: a column has fewer than {LEAST_SAMPLES} samples");
    }
    let overalls = bots
        .iter()
        .filter_map(|(name, apart)| Some(((*name).clone(), overall(apart)?)));
    overalls.collect()
}

/// A level seen from above, in cells.
pub struct Floor {
    corner: [f32; 2],
    columns: usize,
    rows: usize,
}

impl Floor {
    pub fn of(map: &Map) -> Floor {
        let ends = |axis: usize| {
            let spans = map.boxes.iter().map(|cuboid| {
                let (center, half) = (cuboid.center[axis], cuboid.half[axis]);
                (center - half, center + half)
            });
            spans.fold((f32::MAX, f32::MIN), |(low, high), span| {
                (low.min(span.0), high.max(span.1))
            })
        };
        let [(west, east), (north, south)] = [ends(0), ends(2)];
        let cells = |length: f32| (length / CELL).ceil() as usize;
        Floor {
            corner: [west, north],
            columns: cells(east - west),
            rows: cells(south - north),
        }
    }

    /// By row from north to south, how many of `places` are in each cell.
    fn count(&self, places: &[[f32; 3]]) -> Vec<Vec<usize>> {
        let mut counts = vec![vec![0; self.columns]; self.rows];
        for [x, _, z] in places {
            let cell = |value: f32, corner: f32, count: usize| {
                (((value - corner) / CELL) as usize).min(count - 1)
            };
            let row = cell(*z, self.corner[1], self.rows);
            counts[row][cell(*x, self.corner[0], self.columns)] += 1;
        }
        counts
    }

    /// Prints where `habits` have kills and deaths, side by side.
    pub fn print(&self, name: &str, habits: &Habits) {
        println!(
            "\nKills and deaths of {name}, by where they were, from above with -z at the top, \
             cells of {CELL} m, all storeys in one"
        );
        let width = 4 * self.columns;
        println!("  {:<width$}    deaths", "kills");
        let line = |counts: &[usize]| -> String {
            let cell = |count: &usize| match count {
                0 => format!("{:>4}", "."),
                _ => format!("{count:>4}"),
            };
            counts.iter().map(cell).collect()
        };
        let (kills, deaths) = (self.count(&habits.kills), self.count(&habits.deaths));
        for (kills, deaths) in kills.iter().zip(&deaths) {
            println!("  {}    {}", line(kills), line(deaths));
        }
    }
}
