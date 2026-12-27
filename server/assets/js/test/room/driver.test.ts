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
import { botRefusalText } from "../../src/room/lobby";
import { instantiateSim, type Sim } from "../../src/sim";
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
let botRefusals: string[];

beforeEach(async () => {
  now = 5000;
  server = await instantiateSim(wasm);
  server.init(config, map);
  state = server.initialState(2, 0n);
  channel = new FakeChannel();
  botRefusals = [];
  driver = await newDriver();
});

async function newDriver(): Promise<RoomDriver> {
  return new RoomDriver({
    sim: await instantiateSim(wasm),
    map,
    presentation: {
      playback_speed: 1,
      mouse_sensitivity_cdeg_per_px: 10,
      zone_resize_step_m: 0.25,
    },
    channel,
    onBotRefused: (reason) => botRefusals.push(reason),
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
    last_result: null,
  };
}

function start(): void {
  channel.emit("started", {
    slot: USER,
    players: [
      { slot: 0, name: "Ann", bot: null },
      { slot: 1, name: "Bob", bot: null },
    ],
    config_b64: config.toBase64(),
    playback_speed: 0.5,
  });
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

function begin(): void {
  channel.emit("lobby", lobby(true));
  start();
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

test("goes from the lobby through two slices", () => {
  channel.emit("lobby", lobby(false));
  expect(driver.match).toBeNull();
  driver.toggleReady();
  expect(channel.take()).toMatchObject([
    { request: "ready", payload: { ready: true } },
  ]);

  begin();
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
  expect(botRefusals).toEqual([]);
  remove.reply("not_a_bot");
  expect(botRefusals).toEqual(["not_a_bot"]);
});

test("every reason to refuse a bot has its own words", () => {
  const reasons = ["in_progress", "full", "bad_style", "not_a_bot"];
  const texts = reasons.map(botRefusalText);
  expect(new Set(texts).size).toBe(reasons.length);
  for (const text of texts) expect(text).not.toContain("refused");
});

test("a match against a bot waits for nobody else", () => {
  channel.emit("started", {
    slot: 1,
    players: [
      { slot: 0, name: "Bot Camper", bot: "camper" },
      { slot: 1, name: "Bob", bot: null },
    ],
    config_b64: config.toBase64(),
    playback_speed: 0.5,
  });
  channel.emit("slice", slice());
  channel.emit("status", { ready: [0], connected: [0, 1] });
  expect(driver.match?.names).toEqual(["Bot Camper", "Bob"]);
  expect(driver.waitingFor).toBe(0);
});

test("sends at most ten drafts per second, the last one complete", () => {
  begin();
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

test("Ready follows the latest draft", () => {
  begin();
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

test("Ready can be taken back while planning lasts", () => {
  begin();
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

test("Ready taken back before the draft arrived is never sent", () => {
  begin();
  driver.toggleReady();
  const [draft] = channel.take();
  driver.toggleReady();
  channel.take();
  draft.reply();
  expect(channel.take()).toEqual([]);
});

test("a plan made early waits until the server is planning", () => {
  begin();
  // A player who reloads during playback has no slice to watch.
  driver.close();
  start();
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

test("tries again when the server is not planning yet", () => {
  begin();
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

test("time runs out: the last draft goes out and input locks", () => {
  begin();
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

test("asks for a sign of life when the next slice is late", () => {
  begin();
  run(PLANNING_MS + 1500);
  expect(channel.take()).toEqual([]);
  run(500);
  expect(channel.take()).toHaveLength(1);
});

test("back in the same slice, the plan and Ready are sent again", () => {
  begin();
  run(300, FORWARD);
  driver.toggleReady();
  const lost = channel.take().at(-1);
  const { plan } = session();
  driver.connectionLost();
  run(500);
  expect(channel.take()).toEqual([]);

  start();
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

test("a slice that was shown while the user was gone is not played", () => {
  begin();
  run(100, FORWARD);
  driver.connectionLost();
  start();
  channel.emit("slice", resolve(encodePlan([]), { playback_ms: 0 }));
  expect(session().phase).toBe("planning");
  expect(session().slice).toMatchObject({ index: 1, kinds: [] });
  expect(driver.isPlanning).toBe(true);
});

test("a user who is back during playback joins it where it is", () => {
  begin();
  driver.connectionLost();
  start();
  channel.emit("slice", resolve(encodePlan([]), { playback_ms: 500 }));
  expect(session().phase).toBe("action");
  expect(session().playhead).toBeCloseTo(45);
});

test("a playback starts when it arrives, however late the next frame is", () => {
  begin();
  now += 10_000;
  channel.emit("slice", resolve(encodePlan([])));
  run(500);
  expect(session().phase).toBe("action");
  expect(session().playhead).toBeCloseTo(15);
});

test("a tab that was hidden for several slices is in the current one", () => {
  begin();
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

test("the last slice cannot be planned, and the result comes first", () => {
  begin();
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
  begin();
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
    playback_speed: 0.5,
  });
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
