import { runSandbox } from "./sandbox";
import "./sandbox/sandbox.css";
import { runRoom } from "./room";
import "./room/room.css";
import { runSelfcheck } from "./selfcheck";

interface LiveReloader {
  enableServerLogs(): void;
  openEditorAtCaller(target: EventTarget | null): void;
  openEditorAtDef(target: EventTarget | null): void;
}

declare global {
  interface Window {
    liveReloader: LiveReloader;
  }
}

const selfcheckRoot = document.querySelector<HTMLElement>("[data-selfcheck]");
if (selfcheckRoot) runSelfcheck(selfcheckRoot);

const sandboxRoot = document.querySelector<HTMLElement>("[data-sandbox]");
if (sandboxRoot) runSandbox(sandboxRoot);

const roomRoot = document.querySelector<HTMLElement>("[data-room]");
if (roomRoot) runRoom(roomRoot);

// phoenix_live_reload development features:
//
//     1. stream server logs to the browser console
//     2. click on elements to jump to their definitions in your code editor
//
if (process.env.NODE_ENV === "development") {
  window.addEventListener("phx:live_reload:attached", (event) => {
    const reloader = (event as CustomEvent<LiveReloader>).detail;
    reloader.enableServerLogs();

    // Open configured PLUG_EDITOR at file:line of the clicked element's HEEx component
    //
    //   * click with "c" key pressed to open at caller location
    //   * click with "d" key pressed to open at function component definition location
    let keyDown: string | null = null;
    window.addEventListener("keydown", (e) => {
      keyDown = e.key;
    });
    window.addEventListener("keyup", () => {
      keyDown = null;
    });
    window.addEventListener(
      "click",
      (e) => {
        if (keyDown === "c") {
          e.preventDefault();
          e.stopImmediatePropagation();
          reloader.openEditorAtCaller(e.target);
        } else if (keyDown === "d") {
          e.preventDefault();
          e.stopImmediatePropagation();
          reloader.openEditorAtDef(e.target);
        }
      },
      true,
    );

    window.liveReloader = reloader;
  });
}
