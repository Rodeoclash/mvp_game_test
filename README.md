# FPS game prototype

A browser prototype of a simultaneous-turn first-person shooter. `SPEC.md` describes the game.

## Quick start

You need Docker and [mise](https://mise.jdx.dev). Every toolchain runs in a container.

```sh
mise install     # installs just
just install     # builds the images, fetches dependencies, builds the simulation
just start       # http://localhost:4000/sandbox
just test-all    # every test suite
```

`just` on its own lists every recipe. Run `just install` again after a change to a dependency. `http://localhost:4000/selfcheck` shows `PASS` when your browser computes the same simulation results as the server.

## Sandbox

Open `http://localhost:4000/sandbox` to plan a slice in first person, commit it, and watch it play against scripted dummies. You never pull a trigger: place a zone, and you fire at every dummy that is inside it during the slice. Everything runs in your browser.

| Input | While planning |
| --- | --- |
| W A S D | Move |
| Mouse | Turn (click the page first; Escape releases the mouse) |
| Space | Jump |
| F (hold) | Wait |
| Left click | Place the zone on the point under the crosshair, or move it there |
| Mouse wheel | Resize the zone; a larger one leaves less time to move |
| Right click | Remove the zone |
| E | Use the last slice's zone again, if its anchor is in view |
| R | Rewind to the start of the slice and clear the plan, zone included |
| Enter | Commit the slice and watch it |
| V | Watch the last slice again |
| ` (backquote) | Open or close the tuning panel |

Time in the slice passes only while you give input or while you are in the air. V also restarts a playback that is running.

The ring shows how wide the zone is at every distance: green if it would fire from where you stand, red if its anchor is out of view or hidden. A dummy is covered when the middle of its body is inside the ring and no farther than the zone's radius behind the anchor. While you plan, dummies and bullets are frozen, and an arrow on a dummy shows where it was heading and how fast.

The tuning panel edits every constant for your browser only and restarts from the first slice. To keep good values, press "Copy as JSON" and put them in `server/config/config.exs`. `sim` holds the game constants, `presentation` the display settings, and `dummies` what each dummy does (`still`, `strafe`, `square`, or `jump`), in spawn order.

## Deploy (Coolify)

Create a new resource from the git repository with these settings:

| Setting | Value |
| --- | --- |
| Build pack | Dockerfile |
| Base directory | `/` |
| Dockerfile location | `/Dockerfile` |
| Port | `4000` |
| Health check path | `/health/live` |
| Auto-deploy | on push to `main` |

Environment variables:

| Variable | Value |
| --- | --- |
| `SECRET_KEY_BASE` | output of `docker compose run --rm server mix phx.gen.secret` |
| `PHX_HOST` | the public domain, without `https://` |
