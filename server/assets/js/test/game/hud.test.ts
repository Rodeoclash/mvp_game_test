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
    aimEaseSeconds: 0.12,
    showsTrails: true,
    dummies: [],
  });
});

test("the HUD tells what the grenade is up to", () => {
  const expectStatus = (state: string, text: string, distance = /^$/) =>
    expect(grenadeStatus(session)).toEqual({
      state,
      text,
      distance: expect.stringMatching(distance),
    });
  const finish = () => session.update(1000, () => IDLE);

  expectStatus("ready", "ready");
  session.toggleThrow();
  expectStatus("armed", "armed", /^\d+\.\d m$/);
  session.place();
  expectStatus("set", "set", /^\d+\.\d m$/);
  session.commit();
  expectStatus("set", "thrown", /^\d+\.\d m$/);
  finish();
  expectStatus("waiting", "ready in 2 slices");
  session.commit();
  finish();
  expectStatus("waiting", "ready in 1 slice");
  session.commit();
  finish();
  expectStatus("ready", "ready");
});
