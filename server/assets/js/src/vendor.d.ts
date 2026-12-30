// Resolved from the Mix deps, and ships no types.
declare module "phoenix" {
  export class Socket {
    constructor(endPoint: string, opts?: Record<string, unknown>);
    connect(): void;
    disconnect(): void;
    channel(topic: string, params?: object | (() => object)): Channel;
  }

  export class Channel {
    join(): Push;
    leave(): Push;
    on(event: string, callback: (payload: unknown) => void): number;
    onError(callback: (reason?: unknown) => void): number;
    push(event: string, payload: object): Push;
  }

  export class Push {
    receive(
      status: "ok" | "error" | "timeout",
      callback: (response: unknown) => void,
    ): this;
  }
}

// Bundled by esbuild into app.css.
declare module "*.css";
