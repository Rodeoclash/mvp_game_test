import { beforeEach, expect, test } from "vitest";
import { grenadeStatus } from "../../src/game/hud";
import { IDLE } from "../../src/game/planning";
import { SandboxSession } from "../../src/sandbox/driver";
import { instantiateSim } from "../../src/sim";
import { readPriv } from "../priv";

let session: SandboxSession;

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
    powerStep: 10,
    dummies: [],
  });
});

test("the HUD tells what the grenade is up to", () => {
  const expectStatus = (state: string, text: string, power: RegExp | null) =>
    expect(grenadeStatus(session)).toEqual({
      state,
      text,
      power: power && expect.stringMatching(power),
    });
  const finish = () => session.update(1000, () => IDLE);

  expectStatus("ready", "ready", null);
  session.toggleThrow();
  session.adjust(1);
  expectStatus("armed", "armed", /^80%, \d+\.\d m$/);
  session.place();
  expectStatus("set", "set", /^80%, \d+\.\d m$/);
  session.commit();
  expectStatus("set", "thrown", /^80%, \d+\.\d m$/);
  finish();
  expectStatus("waiting", "ready in 2 slices", null);
  session.commit();
  finish();
  expectStatus("waiting", "ready in 1 slice", null);
  session.commit();
  finish();
  expectStatus("ready", "ready", null);
});
