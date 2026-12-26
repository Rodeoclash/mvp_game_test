// Modules resolved from Mix deps, the Mix build or assets/vendor that ship no types.
declare module "phoenix" {
  export class Socket {
    constructor(endPoint: string, opts?: Record<string, unknown>);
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
