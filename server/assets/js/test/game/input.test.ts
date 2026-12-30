import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { grenadeStatus } from "../../src/game/hud";
import { Keyboard, listen } from "../../src/game/input";
import { IDLE } from "../../src/game/planning";
import { SandboxSession } from "../../src/sandbox/driver";
import { instantiateSim } from "../../src/sim";
import { readPriv } from "../priv";

const LEFT = 0;
const RIGHT = 2;

let session: SandboxSession;
let keyboard: Keyboard;
let page: EventTarget;
let canvas: EventTarget;
let time: number;

beforeEach(async () => {
  const sim = await instantiateSim(readPriv("static/sim/sim.wasm"));
  sim.init(
    readPriv("sim_fixtures/config.json"),
    readPriv("static/maps/arena01.json"),
  );
  session = new SandboxSession(sim, {
    tickRate: 60,
    playbackSpeed: 0.5,
    zone: { minRadius: 0.5, maxRadius: 4, resizeStep: 0.5 },
    aimEaseSeconds: 0.12,
    showsTrails: true,
    dummies: [],
  });
  page = new EventTarget();
  canvas = new EventTarget();
  time = 0;
  vi.stubGlobal("window", page);
  vi.stubGlobal(
    "document",
    Object.assign(new EventTarget(), { pointerLockElement: canvas }),
  );
  keyboard = new Keyboard();
  listen(canvas as HTMLCanvasElement, keyboard, {
    session: () => session,
    isPaused: () => false,
    mouseSensitivity: () => 10,
    onEnter: () => session.commit(),
    onHelp: () => {},
    onRefusal: (refusal) => {
      throw new Error(`refused: ${refusal}`);
    },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

function send(target: EventTarget, type: string, fields: object): void {
  const event = new Event(type, { cancelable: true });
  for (const [key, value] of Object.entries(fields)) {
    Object.defineProperty(event, key, { value });
  }
  target.dispatchEvent(event);
}

function press(code: string): void {
  send(page, "keydown", { code });
  send(page, "keyup", { code });
}

/** One notch. A real mouse takes a moment between two of them. */
function wheel(deltaY: number): void {
  time += 100;
  send(canvas, "wheel", { deltaY, timeStamp: time });
}

const status = () => grenadeStatus(session).state;

test("G arms again after every way to take a throw back", () => {
  press("KeyG");
  expect(status()).toBe("armed");
  send(document, "mousemove", { movementX: 0, movementY: -200 });
  send(document, "mousemove", { movementX: 300, movementY: 0 });
  expect(status()).toBe("armed");
  // It is still armed, so this takes it back.
  press("KeyG");
  expect(status()).toBe("ready");

  for (const takeBack of [
    () => press("KeyG"),
    () => send(canvas, "mousedown", { button: RIGHT }),
    () => press("KeyR"),
  ]) {
    for (const isMade of [false, true]) {
      press("KeyG");
      expect(status()).toBe("armed");
      expect(session.armedThrow?.path).toHaveLength(90);
      if (isMade) {
        send(canvas, "mousedown", { button: LEFT });
        expect(status()).toBe("set");
      }
      takeBack();
      expect(status()).toBe("ready");
      expect(session.armedThrow).toBeNull();
      expect(session.slice.grenade).toBeNull();
    }
  }
  expect(session.slice.kinds).toEqual([]);
});

test("the first input of planning ends a replay, and does nothing else", () => {
  const tick = () => session.update(1 / 60, () => keyboard.poll());
  // Looks down, places a zone, walks a little, and gets a throw ready.
  session.commit();
  session.update(1000, () => IDLE);
  send(document, "mousemove", { movementX: 0, movementY: 50 });
  send(canvas, "mousedown", { button: LEFT });
  send(page, "keydown", { code: "KeyW" });
  for (let i = 0; i < 5; i++) tick();
  send(page, "keyup", { code: "KeyW" });
  for (let i = 0; i < 2; i++) tick();
  press("KeyG");
  const { plan, slice, pose } = session;
  expect(slice.kinds.length).toBeGreaterThan(0);

  const endings: [string, () => void][] = [
    ...["KeyW", "Space", "KeyF", "KeyE", "KeyG", "KeyR", "Enter"].map(
      (code): [string, () => void] => [code, () => press(code)],
    ),
    ["left click", () => send(canvas, "mousedown", { button: LEFT })],
    ["right click", () => send(canvas, "mousedown", { button: RIGHT })],
    ["wheel", () => wheel(-100)],
    [
      "mouse",
      () => send(document, "mousemove", { movementX: 60, movementY: 0 }),
    ],
  ];
  for (const [name, end] of endings) {
    press("KeyV");
    session.update(0.2, () => IDLE);
    expect(session.phase, name).toBe("replay");
    end();
    expect(session.phase, name).toBe("planning");
    tick();
    expect(session.plan, name).toEqual(plan);
    expect(session.slice, name).toBe(slice);
    expect(session.pose, name).toEqual(pose);
    expect(session, name).toMatchObject({ isArmed: true, isLocked: false });
  }

  // These are no part of planning, and a hand is never quite still.
  press("KeyV");
  for (const code of ["KeyT", "KeyH", "KeyV"]) press(code);
  for (const movementX of [20, -20, 20, -20]) {
    send(document, "mousemove", { movementX, movementY: 1 });
  }
  expect(session.phase).toBe("replay");
  // A key that is held down has to be pressed again to count.
  send(page, "keydown", { code: "KeyW" });
  send(page, "keydown", { code: "KeyW", repeat: true });
  tick();
  expect(session.plan).toEqual(plan);
  send(page, "keyup", { code: "KeyW" });
  send(page, "keydown", { code: "KeyW" });
  tick();
  expect(session.plan).not.toEqual(plan);
});

test("the wheel resizes the zone and never changes a throw", () => {
  send(document, "mousemove", { movementX: 0, movementY: 50 });
  send(canvas, "mousedown", { button: LEFT });
  expect(session.zone?.radius).toBe(0.5);
  press("KeyG");
  const armed = session.armedThrow;
  expect(armed?.path).toHaveLength(90);
  wheel(-100);
  wheel(-100);
  expect(session.zone?.radius).toBe(1.5);
  expect(session.armedThrow).toEqual(armed);

  send(canvas, "mousedown", { button: LEFT });
  wheel(100);
  expect(session.zone?.radius).toBe(1);
  expect(session.slice.grenade).toEqual(armed);
});
