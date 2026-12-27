/** Fetches `url`, throwing unless the response is a success. */
export async function fetchOk(url: string): Promise<Response> {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`GET ${url} returned ${response.status}`);
  }
  return response;
}

/** Fetches the bytes of the file at `url`. */
export async function fetchBytes(url: string): Promise<Uint8Array> {
  const response = await fetchOk(url);
  return new Uint8Array(await response.arrayBuffer());
}
