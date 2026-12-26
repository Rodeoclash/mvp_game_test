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

Open `http://localhost:4000/sandbox` to plan a slice in first person, commit it, and watch it play. Everything runs in your browser.

| Input | While planning |
| --- | --- |
| W A S D | Move |
| Mouse | Turn (click the page first; Escape releases the mouse) |
| Space | Jump |
| F (hold) | Wait |
| R | Rewind to the start of the slice and clear the plan |
| Enter | Commit the slice and watch it |
| V | Watch the last slice again |
| ` (backquote) | Open or close the tuning panel |

Time in the slice passes only while you give input or while you are in the air. V also restarts a playback that is running.

The tuning panel edits every constant for your browser only and restarts from the first slice. To keep good values, press "Copy as JSON" and put them in `server/config/config.exs`. `sim` holds the game constants and `presentation` the display settings.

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
