// Modules resolved from Mix deps, the Mix build or assets/vendor that ship no types.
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

declare module "phoenix-colocated/fps_game" {
  import type { HooksOptions } from "phoenix_live_view";

  export const hooks: HooksOptions;
}

declare module "*/vendor/topbar" {
  const topbar: {
    config(options: {
      barColors: Record<number, string>;
      shadowColor: string;
    }): void;
    show(delay?: number): void;
    hide(): void;
  };
  export default topbar;
}

// Bundled by esbuild into app.css.
declare module "*.css";
