# FPS game prototype

A browser prototype of a simultaneous-turn first-person shooter. `SPEC.md` describes the game.

## Quick start

You need Docker and [mise](https://mise.jdx.dev). Every toolchain runs in a container.

```sh
mise install     # installs just
just install     # builds the images, fetches dependencies, builds the simulation
just start       # http://localhost:4000
just test-all    # every test suite
```

`just` on its own lists every recipe. `http://localhost:4000/selfcheck` shows `PASS` when your browser computes the same simulation results as the server.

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
