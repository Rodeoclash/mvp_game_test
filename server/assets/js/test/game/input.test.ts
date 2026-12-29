import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { grenadeStatus } from "../../src/game/hud";
import { Keyboard, listen } from "../../src/game/input";
import { SandboxSession } from "../../src/sandbox/driver";
import { instantiateSim } from "../../src/sim";
import { readPriv } from "../priv";

const LEFT = 0;
const RIGHT = 2;

let session: SandboxSession;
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
  listen(canvas as HTMLCanvasElement, new Keyboard(), {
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
