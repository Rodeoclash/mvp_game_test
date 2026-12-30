import { beforeEach, expect, test } from "vitest";
import { type Controls, IDLE } from "../../src/game/planning";
import type { Session } from "../../src/game/session";
import type {
  Lobby,
  RoomChannel,
  RoomEvents,
  RoomRequests,
  SliceMessage,
} from "../../src/room/channel";
import { feedLines, RoomDriver } from "../../src/room/driver";
import { lobbyRefusalText, mapLabel } from "../../src/room/lobby";
import { BOT_STYLES, instantiateSim, type Sim } from "../../src/sim";
import { decodeState, encodePlan } from "../../src/wire";
import { readPriv } from "../priv";

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");

const FORWARD: Controls = { ...IDLE, forward: 1 };
const FRAME_MS = 20;
// One second of action at half speed.
const PLAYBACK_MS = 2000;
const PLANNING_MS = 10_000;
// The second of two players.
const USER = 1;
const MAP_PATH = "/maps/arena01.json";

type Push = {
  [R in keyof RoomRequests]: { request: R; payload: RoomRequests[R] };
}[keyof RoomRequests] & {
  at: number;
  reply(refusal?: string): void;
};

class FakeChannel implements RoomChannel {
  readonly pushes: Push[] = [];
  readonly #handlers = new Map<string, (payload: never) => void>();

  on<E extends keyof RoomEvents>(
    event: E,
    handler: (payload: RoomEvents[E]) => void,
  ): void {
    this.#handlers.set(event, handler);
  }

  push<R extends keyof RoomRequests>(
    request: R,
    payload: RoomRequests[R],
    onReply?: (refusal: string | null) => void,
  ): void {
    const reply = (refusal?: string) => onReply?.(refusal ?? null);
    this.pushes.push({ request, payload, at: now, reply } as Push);
  }

  emit<E extends keyof RoomEvents>(event: E, payload: RoomEvents[E]): void {
    this.#handlers.get(event)?.(payload as never);
  }

  /** The requests since the last call, without their replies. */
  take(): Push[] {
    return this.pushes.splice(0);
  }
}

let now: number;
let server: Sim;
let state: Uint8Array;
let channel: FakeChannel;
let driver: RoomDriver;
let refusals: string[];
let loaded: string[];
let loadMap: (path: string) => Promise<Uint8Array>;

beforeEach(async () => {
  now = 5000;
  server = await instantiateSim(wasm);
  server.init(config, map);
  state = server.initialState(2, 0n);
  channel = new FakeChannel();
  refusals = [];
  loaded = [];
  loadMap = async () => map;
  driver = await newDriver();
});

async function newDriver(): Promise<RoomDriver> {
  return new RoomDriver({
    sim: await instantiateSim(wasm),
    loadMap: (path) => {
      loaded.push(path);
      return loadMap(path);
    },
    presentation: {
      playback_speed: 1,
      mouse_sensitivity_cdeg_per_px: 10,
      zone_resize_step_m: 0.5,
      aim_ease_seconds: 0.12,
      trail_mode: "all",
      mark_mode: "all",
    },
    channel,
    onLobbyRefused: (reason) => refusals.push(reason),
    onLoadFailed: (error) => refusals.push(String(error)),
    now: () => now,
  });
}

function lobby(ready: boolean): Lobby {
  return {
    players: [
      { name: "Ann", bot: null, ready: true, connected: true, you: false },
      { name: "Bob", bot: null, ready, connected: true, you: true },
    ],
    min_players: 2,
    max_players: 6,
    map: "office01",
    maps: ["office01", "campus01"],
    last_result: null,
  };
}

/** Lets a level that is there already finish loading. */
async function settle(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve));
}

async function start(): Promise<void> {
  channel.emit("started", {
    slot: USER,
    players: [
      { slot: 0, name: "Ann", bot: null },
      { slot: 1, name: "Bob", bot: null },
    ],
    config_b64: config.toBase64(),
    map_path: MAP_PATH,
    playback_speed: 0.5,
  });
  await settle();
}

function slice(message: Partial<SliceMessage> = {}): SliceMessage {
  const { sliceIndex, players } = decodeState(state);
  return {
    index: sliceIndex,
    state_b64: state.toBase64(),
    trace_b64: null,
    hash: null,
    scores: players.map(({ frags }, slot) => ({ slot, frags })),
    playback_ms: 0,
    planning_ms: PLANNING_MS,
    match_ms_left: 60_000,
    ...message,
  };
}

/** The message after the server resolved the slice with `plan` for the user. */
function resolve(
  plan: Uint8Array,
  message: Partial<SliceMessage> = {},
): SliceMessage {
  const resolved = server.resolve(state, [encodePlan([]), plan]);
  state = resolved.state;
  return slice({
    trace_b64: resolved.trace.toBase64(),
    hash: resolved.hash,
    playback_ms: PLAYBACK_MS,
    ...message,
  });
}

async function begin(): Promise<void> {
  channel.emit("lobby", lobby(true));
  await start();
  channel.emit("slice", slice());
  channel.emit("status", { ready: [], connected: [0, 1] });
}

function session(): Session {
  if (!driver.match) throw new Error("no match");
  return driver.match.session;
}

function run(ms: number, controls: Controls = IDLE): void {
  for (let passed = 0; passed < ms; passed += FRAME_MS) {
    now += FRAME_MS;
    driver.update(() => controls);
  }
}

/** The plan of the only request, which has to be a draft. */
function planOf(pushes: Push[]): Uint8Array {
  expect(pushes.map(({ request }) => request)).toEqual(["plan"]);
  const [push] = pushes;
  if (push.request !== "plan") throw new Error("not a draft");
  return Uint8Array.fromBase64(push.payload.plan);
}

test("goes from the lobby through two slices", async () => {
  channel.emit("lobby", lobby(false));
  expect(driver.match).toBeNull();
  driver.toggleReady();
  expect(channel.take()).toMatchObject([
    { request: "ready", payload: { ready: true } },
  ]);

  await begin();
  expect(session().slice.index).toBe(0);
  expect(session().phase).toBe("planning");
  expect(driver.isPlanning).toBe(true);
  expect(driver.match?.names).toEqual(["Ann", "Bob"]);

  run(400, FORWARD);
  const { plan } = session();
  const { path } = session().slice;
  channel.emit("slice", resolve(plan));
  expect(session().phase).toBe("action");
  expect(driver.isPlanning).toBe(false);
  expect(session().slice.path.slice(0, path.length)).toEqual(path);
  run(PLAYBACK_MS);
  expect(session().phase).toBe("planning");
  expect(session().slice.index).toBe(1);
  expect(driver.isPlanning).toBe(true);
  expect(session().pose).toEqual(decodeState(state).players[USER].pose);
});

test("bots are asked for in the lobby, and refusals are reported", () => {
  driver.addBot("rusher");
  // Nobody is there to hear it yet.
  expect(channel.take()).toEqual([]);

  channel.emit("lobby", lobby(false));
  driver.addBot("rusher");
  driver.removeBot(1);
  const [add, remove] = channel.take();
  expect(add).toMatchObject({
    request: "add_bot",
    payload: { style: "rusher" },
  });
  expect(remove).toMatchObject({
    request: "remove_bot",
    payload: { index: 1 },
  });
  add.reply();
  expect(refusals).toEqual([]);
  remove.reply("not_a_bot");
  expect(refusals).toEqual(["not_a_bot"]);
});

test("every reason to refuse a change of the lobby has its own words", () => {
  const reasons = ["in_progress", "full", "bad_style", "not_a_bot", "bad_map"];
  const texts = reasons.map(lobbyRefusalText);
  expect(new Set(texts).size).toBe(reasons.length);
  for (const text of texts) expect(text).not.toContain("refused");
});

test("a match against a bot waits for nobody else", async () => {
  channel.emit("started", {
    slot: 1,
    players: [
      { slot: 0, name: "Bot Camper", bot: "camper" },
      { slot: 1, name: "Bob", bot: null },
    ],
    config_b64: config.toBase64(),
    map_path: MAP_PATH,
    playback_speed: 0.5,
  });
  await settle();
  channel.emit("slice", slice());
  channel.emit("status", { ready: [0], connected: [0, 1] });
  expect(driver.match?.names).toEqual(["Bot Camper", "Bob"]);
  expect(driver.waitingFor).toBe(0);
});

test("sends at most ten drafts per second, the last one complete", async () => {
  await begin();
  run(700, FORWARD);
  run(200);
  const drafts = channel.take();
  expect(drafts.length).toBeGreaterThan(4);
  for (const [i, { at }] of drafts.entries()) {
    if (i > 0) expect(at - drafts[i - 1].at).toBeGreaterThanOrEqual(100);
  }
  expect(planOf(drafts.slice(-1))).toEqual(session().plan);
  run(1000);
  expect(channel.take()).toEqual([]);
});

test("Ready follows the latest draft", async () => {
  await begin();
  run(20, FORWARD);
  const [early] = channel.take();
  run(20, FORWARD);
  driver.toggleReady();
  expect(session().isLocked).toBe(true);
  const [draft, ...rest] = channel.take();
  expect(rest).toEqual([]);
  expect(planOf([draft])).toEqual(session().plan);
  early.reply();
  expect(channel.take()).toEqual([]);
  draft.reply();
  expect(channel.take()).toMatchObject([
    { request: "ready", payload: { ready: true } },
  ]);
});

test("Ready can be taken back while planning lasts", async () => {
  await begin();
  driver.toggleReady();
  channel.take()[0].reply();
  channel.take();
  driver.toggleReady();
  expect(channel.take()).toMatchObject([
    { request: "ready", payload: { ready: false } },
  ]);
  expect(driver.isReady).toBe(false);
  run(100, FORWARD);
  expect(session().slice.kinds.length).toBeGreaterThan(0);
  driver.toggleReady();
  expect(session().isLocked).toBe(true);
});

test("Ready taken back before the draft arrived is never sent", async () => {
  await begin();
  driver.toggleReady();
  const [draft] = channel.take();
  driver.toggleReady();
  channel.take();
  draft.reply();
  expect(channel.take()).toEqual([]);
});

test("a plan made early waits until the server is planning", async () => {
  await begin();
  // A player who reloads during playback has no slice to watch.
  driver.close();
  await start();
  channel.emit("slice", resolve(encodePlan([]), { playback_ms: 1000 }));
  expect(session().phase).toBe("planning");
  run(200, FORWARD);
  driver.toggleReady();
  run(780);
  expect(channel.take()).toEqual([]);
  run(20);
  const [draft] = channel.take();
  expect(planOf([draft])).toEqual(session().plan);
  draft.reply();
  expect(channel.take()).toMatchObject([{ request: "ready" }]);
});

test("tries again when the server is not planning yet", async () => {
  await begin();
  run(100, FORWARD);
  channel.take();
  driver.toggleReady();
  channel.take()[0].reply("not_planning");
  expect(channel.take()).toEqual([]);
  expect(session().isLocked).toBe(true);
  run(120);
  const [again] = channel.take();
  expect(planOf([again])).toEqual(session().plan);
  again.reply();
  expect(channel.take()).toMatchObject([{ request: "ready" }]);
});

test("time runs out: the last draft goes out and input locks", async () => {
  await begin();
  run(9780);
  expect(session().isLocked).toBe(false);
  run(20, FORWARD);
  expect(driver.planningMsLeft).toBe(0);
  expect(session().isLocked).toBe(true);
  const [draft] = channel.take();
  expect(planOf([draft])).toEqual(session().plan);
  draft.reply("not_planning");
  run(200, FORWARD);
  driver.toggleReady();
  expect(driver.isReady).toBe(false);
  expect(channel.take()).toEqual([]);

  channel.emit("slice", resolve(session().plan));
  run(PLAYBACK_MS);
  expect(session().isLocked).toBe(false);
});

test("the clock runs on in a replay, and the plan goes out as it was", async () => {
  await begin();
  channel.emit("slice", resolve(session().plan));
  run(PLAYBACK_MS);
  run(300, FORWARD);
  session().turn(400, 0);
  const { plan } = session();
  run(100);
  channel.take();

  const left = driver.planningMsLeft;
  session().replay();
  run(1000, FORWARD);
  expect(session()).toMatchObject({ phase: "replay", isLocked: false });
  expect(session().playhead).toBeCloseTo(30);
  expect(driver.planningMsLeft).toBe(left - 1000);
  expect(channel.take()).toEqual([]);
  run(PLAYBACK_MS);
  expect(session().phase).toBe("planning");
  expect(session().plan).toEqual(plan);

  // Nor does the end of planning wait for it.
  session().turn(100, 0);
  const { plan: last } = session();
  run(driver.planningMsLeft - 500);
  channel.take();
  session().turn(50, 0);
  const { plan: changed } = session();
  expect(changed).not.toEqual(last);
  session().replay();
  run(500);
  expect(driver.planningMsLeft).toBe(0);
  expect(planOf(channel.take())).toEqual(changed);
  channel.emit("slice", resolve(changed));
  expect(session()).toMatchObject({ phase: "action", playhead: 0 });
});

test("asks for a sign of life when the next slice is late", async () => {
  await begin();
  run(PLANNING_MS + 1500);
  expect(channel.take()).toEqual([]);
  run(500);
  expect(channel.take()).toHaveLength(1);
});

test("back in the same slice, the plan and Ready are sent again", async () => {
  await begin();
  run(300, FORWARD);
  driver.toggleReady();
  const lost = channel.take().at(-1);
  const { plan } = session();
  driver.connectionLost();
  run(500);
  expect(channel.take()).toEqual([]);

  await start();
  channel.emit("slice", slice({ planning_ms: 5000 }));
  channel.emit("status", { ready: [], connected: [0, 1] });
  lost?.reply();
  expect(channel.take()).toEqual([]);
  expect(session().plan).toEqual(plan);
  expect(driver.planningMsLeft).toBeLessThanOrEqual(5000);
  run(20);
  const [draft] = channel.take();
  expect(planOf([draft])).toEqual(plan);
  draft.reply();
  expect(channel.take()).toMatchObject([
    { request: "ready", payload: { ready: true } },
  ]);
});

test("a slice that was shown while the user was gone is not played", async () => {
  await begin();
  run(100, FORWARD);
  driver.connectionLost();
  await start();
  channel.emit("slice", resolve(encodePlan([]), { playback_ms: 0 }));
  expect(session().phase).toBe("planning");
  expect(session().slice).toMatchObject({ index: 1, kinds: [] });
  expect(driver.isPlanning).toBe(true);
});

test("a user who is back during playback joins it where it is", async () => {
  await begin();
  driver.connectionLost();
  await start();
  channel.emit("slice", resolve(encodePlan([]), { playback_ms: 500 }));
  expect(session().phase).toBe("action");
  expect(session().playhead).toBeCloseTo(45);
});

test("a playback starts when it arrives, however late the next frame is", async () => {
  await begin();
  now += 10_000;
  channel.emit("slice", resolve(encodePlan([])));
  run(500);
  expect(session().phase).toBe("action");
  expect(session().playhead).toBeCloseTo(15);
});

test("a tab that was hidden for several slices is in the current one", async () => {
  await begin();
  for (let i = 0; i < 3; i++) {
    now += 10_000;
    channel.emit("slice", resolve(encodePlan([])));
  }
  now += PLAYBACK_MS + 3000;
  run(FRAME_MS);
  expect(session().phase).toBe("planning");
  expect(session().slice).toMatchObject({ index: 3, kinds: [] });
  expect(driver.isPlanning).toBe(true);
  expect(driver.planningMsLeft).toBeLessThan(PLANNING_MS - 3000);
});

test("the last slice cannot be planned, and the result comes first", async () => {
  await begin();
  const last = resolve(encodePlan([]), { planning_ms: 0 });
  last.scores = [
    { slot: 0, frags: 1 },
    { slot: 1, frags: 0 },
  ];
  channel.emit("slice", last);
  expect(driver.isLastSlice).toBe(true);
  // Does not give away what is still to be seen.
  expect(driver.scores[0].frags).toBe(0);
  run(PLAYBACK_MS + 100, FORWARD);
  expect(driver.scores[0].frags).toBe(1);
  driver.toggleReady();
  expect(session()).toMatchObject({ phase: "planning", isLocked: true });
  expect(session().slice.kinds).toEqual([]);
  expect(channel.take()).toEqual([]);

  const result = {
    scores: [
      { slot: 0, name: "Ann", frags: 1 },
      { slot: 1, name: "Bob", frags: 0 },
    ],
    winners: [0],
  };
  channel.emit("finished", result);
  channel.emit("lobby", { ...lobby(false), last_result: result });
  expect(driver).toMatchObject({ match: null, result });
  driver.dismissResult();
  expect(driver).toMatchObject({ result: null, isReady: false });

  state = server.initialState(2, 1n);
  await begin();
  expect(session().slice.index).toBe(0);
});

test("players can be missing from the state and the trace", async () => {
  // As if the user, alone in slot 0, could not see the other player.
  state = server.initialState(1, 0n);
  channel.emit("started", {
    slot: 0,
    players: [
      { slot: 0, name: "Ann", bot: null },
      { slot: 1, name: "Bob", bot: null },
    ],
    config_b64: config.toBase64(),
    map_path: MAP_PATH,
    playback_speed: 0.5,
  });
  await settle();
  const both = server.initialState(2, 0n);
  channel.emit("slice", slice({ state_b64: both.toBase64() }));
  const { trace, state: next } = server.resolve(state, [encodePlan([])]);
  state = next;
  channel.emit(
    "slice",
    slice({ trace_b64: trace.toBase64(), playback_ms: PLAYBACK_MS }),
  );
  expect(session().phase).toBe("action");
  expect(session().bodies[1]).toMatchObject({ alive: true });
  run(200);
  expect(session().bodies[0]).toMatchObject({ alive: true });
  expect(session().bodies[1]).toBeUndefined();
  run(PLAYBACK_MS);
  expect(session().bodies[1]).toBeUndefined();
  expect(session().velocities).toHaveLength(1);
});

test("the feed names everyone, and the user is you", () => {
  const point = { x: 0, y: 0, z: 0 };
  const hit = (owner: number, victim: number, killed: boolean) => ({
    event: { kind: "hit" as const, bullet: 1, owner, victim, killed, point },
    age: 0,
  });
  const events = [hit(1, 0, false), hit(0, 1, true), hit(0, 5, false)];
  expect(feedLines(events, ["Ann", "Bob"], 1)).toEqual([
    "you hit Ann",
    "Ann killed you",
    "Ann hit someone",
  ]);
});

test("the feed tells whose grenade hurt whom", () => {
  const hurt = (owner: number, victim: number, killed: boolean) => ({
    event: {
      kind: "blast_hit" as const,
      owner,
      victim,
      damage: 43,
      killed,
      point: { x: 0, y: 0, z: 0 },
    },
    age: 0,
  });
  const events = [
    hurt(1, 0, false),
    hurt(0, 1, true),
    hurt(1, 1, true),
    hurt(0, 0, false),
  ];
  expect(feedLines(events, ["Ann", "Bob"], 1)).toEqual([
    "you hit Ann with a grenade for 43",
    "Ann killed you with a grenade",
    "you killed yourself with a grenade",
    "Ann hit themselves with a grenade for 43",
  ]);
});

test("a level is asked for in the lobby, and refusals are reported", () => {
  driver.setMap("campus01");
  expect(channel.take()).toEqual([]);

  channel.emit("lobby", lobby(false));
  driver.setMap("campus01");
  const [request] = channel.take();
  expect(request).toMatchObject({
    request: "set_map",
    payload: { map: "campus01" },
  });
  // Until the server says so, nothing changes.
  expect(driver.lobby?.map).toBe("office01");
  request.reply("bad_map");
  expect(refusals).toEqual(["bad_map"]);
  channel.emit("lobby", { ...lobby(false), map: "campus01" });
  expect(driver.lobby?.map).toBe("campus01");
});

test("the levels of rooms have names of their own", () => {
  const { maps } = lobby(false);
  for (const name of maps) expect(mapLabel(name)).not.toBe(name);
  expect(new Set(maps.map(mapLabel)).size).toBe(maps.length);
  // One that only the server knows can still be chosen.
  expect(mapLabel("cellar01")).toBe("cellar01");
});

test("a match is played on the level that the server names", async () => {
  const campus = readPriv("static/maps/campus01.json");
  loadMap = async () => campus;
  server.init(config, campus);
  state = server.initialState(2, 0n);
  await begin();
  expect(loaded).toEqual([MAP_PATH]);
  expect(driver.match?.map).toBe(campus);
  // Where the second player starts on the campus.
  expect(session().pose).toMatchObject({ x: 31.5, z: -27.5 });
  run(1000, FORWARD);
  const { plan, pose } = session();
  channel.emit("slice", resolve(plan));
  run(PLAYBACK_MS);
  expect(session().pose).toMatchObject({ x: pose.x, z: pose.z });

  // A user who reloads has a new driver, which loads it again.
  driver = await newDriver();
  await start();
  expect(loaded).toEqual([MAP_PATH, MAP_PATH]);
});

/** Makes the next level take until the returned function is called. */
function slowMap(): (map: Uint8Array | Error) => Promise<void> {
  const { promise, resolve, reject } = Promise.withResolvers<Uint8Array>();
  loadMap = () => promise;
  return async (map) => {
    if (map instanceof Error) reject(map);
    else resolve(map);
    await settle();
  };
}

test("messages wait for the level, and count from when they came", async () => {
  const finish = slowMap();
  await start();
  channel.emit("slice", slice());
  channel.emit("status", { ready: [0], connected: [0, 1] });
  now += 400;
  driver.update(() => IDLE);
  expect(driver.match).toBeNull();

  await finish(map);
  expect(session().slice.index).toBe(0);
  expect(driver.isPlayerReady(0)).toBe(true);
  // 400 ms have passed, and the last 200 are not used.
  expect(driver.planningMsLeft).toBe(PLANNING_MS - 600);
});

test("a slice that ends while the level loads is watched from there", async () => {
  const finish = slowMap();
  await start();
  channel.emit("slice", slice());
  channel.emit("slice", resolve(encodePlan([])));
  now += 1000;
  await finish(map);
  driver.update(() => IDLE);
  expect(session().phase).toBe("action");
  expect(session().playhead).toBeCloseTo(30);
});

test("a level that comes too late does nothing", async () => {
  const finish = slowMap();
  await start();
  channel.emit("slice", slice());
  driver.connectionLost();
  await finish(map);
  expect(driver).toMatchObject({ match: null, isOnline: false });

  loadMap = async () => map;
  await begin();
  expect(session().slice.index).toBe(0);
});

test("a level that does not load is reported", async () => {
  const finish = slowMap();
  await start();
  channel.emit("slice", slice());
  await finish(new Error("gone"));
  expect(refusals).toEqual(["Error: gone"]);
  expect(driver.match).toBeNull();
});

test("every style of bot can be asked for", () => {
  channel.emit("lobby", lobby(false));
  for (const style of BOT_STYLES) driver.addBot(style);
  expect(channel.take().map(({ payload }) => payload)).toEqual(
    BOT_STYLES.map((style) => ({ style })),
  );
  expect(BOT_STYLES).toContain("human");
});
