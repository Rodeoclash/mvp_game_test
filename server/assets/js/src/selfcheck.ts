import { fetchOk } from "./http";
import { loadSim, type Sim } from "./sim";

interface Scenario {
  name: string;
  /** The name of the map it plays on. */
  map: string;
  player_count: number;
  /** 16 hex digits. */
  seed: string;
  slices: { plans: string[]; hash: string }[];
}

interface SelfcheckResponse {
  abi_version: number;
  config_b64: string;
  wasm_path: string;
  /** By name, every map that a scenario plays on. */
  map_paths: Record<string, string>;
  scenarios: Scenario[];
}

/**
 * Replays the server's scenarios in this browser and renders into `root`
 * whether every state hash matches the one the server computed.
 */
export async function runSelfcheck(root: HTMLElement): Promise<void> {
  const list = document.createElement("ul");
  root.replaceChildren(list);
  try {
    const response = await fetchOk("/api/selfcheck");
    const expected: SelfcheckResponse = await response.json();
    const [sim, maps] = await Promise.all([
      loadSim(expected.wasm_path),
      loadMaps(expected.map_paths),
    ]);
    if (sim.abiVersion() !== expected.abi_version) {
      throw new Error(
        `ABI version is ${sim.abiVersion()}, server has ${expected.abi_version}`,
      );
    }
    const config = Uint8Array.fromBase64(expected.config_b64);

    let allPassed = true;
    for (const scenario of expected.scenarios) {
      const map = maps.get(scenario.map);
      if (!map) throw new Error(`the server named no map ${scenario.map}`);
      sim.init(config, map);
      const passed = matchesServer(sim, scenario);
      allPassed &&= passed;
      list.append(scenarioItem(scenario.name, passed));
    }
    root.append(resultParagraph(allPassed ? "PASS" : "FAIL"));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    root.append(resultParagraph(`FAIL: ${message}`));
  }
}

async function loadMaps(
  paths: Record<string, string>,
): Promise<Map<string, Uint8Array>> {
  const maps = Object.entries(paths).map(async ([name, path]) => {
    const response = await fetchOk(path);
    return [name, new Uint8Array(await response.arrayBuffer())] as const;
  });
  return new Map(await Promise.all(maps));
}

function matchesServer(sim: Sim, scenario: Scenario): boolean {
  let state = sim.initialState(
    scenario.player_count,
    BigInt(`0x${scenario.seed}`),
  );
  for (const slice of scenario.slices) {
    const plans = slice.plans.map((plan) => Uint8Array.fromHex(plan));
    const resolved = sim.resolve(state, plans);
    if (resolved.hash !== slice.hash) return false;
    state = resolved.state;
  }
  return true;
}

function scenarioItem(name: string, passed: boolean): HTMLLIElement {
  const status = passed ? "pass" : "fail";
  const item = document.createElement("li");
  item.dataset.testid = "selfcheck-scenario";
  item.dataset.status = status;
  item.textContent = `${name}: ${status}`;
  return item;
}

function resultParagraph(text: string): HTMLParagraphElement {
  const paragraph = document.createElement("p");
  paragraph.dataset.testid = "selfcheck-result";
  paragraph.textContent = text;
  return paragraph;
}
