import { readFileSync } from "node:fs";

/** Reads a file under server/priv. */
export function readPriv(path: string): Uint8Array<ArrayBuffer> {
  return new Uint8Array(
    readFileSync(new URL(`../../../priv/${path}`, import.meta.url)),
  );
}
