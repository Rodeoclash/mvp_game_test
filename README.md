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

`just` on its own lists every recipe. Run `just install` again after a change to a dependency. `http://localhost:4000/selfcheck` shows `PASS` when your browser computes the same simulation results as the server.

## Playing with others

1. Open `http://localhost:4000` and press "Create room".
2. Enter a name, then send the link of the page to the others.
3. The match starts once everyone in the lobby has pressed Ready, with 2 to 6 players.

Everyone plans the next second of the match at the same time, for at most 10 seconds. Then the server plays all plans at once, and everyone watches the outcome at half speed. You never pull a trigger: place a zone, and you fire at every player who is inside it during the slice. After 10 minutes the player with the most frags wins, and the room is back in the lobby for another match.

- Nobody can join while a match is running.
- If you reload the page or lose the connection, open the link again in the same browser to get your place back. Until then your character stands still.
- If your tab is in the background, the match goes on without you, with the plan you had made. When you come back, you are in the slice that everyone else is in.
- A browser is one player: a second tab with the same room takes over from the first. To try a room alone, use a private window or another browser for the second player.
- A room closes 5 minutes after the last player has left.

### On the local network

```sh
just start-lan
```

This opens the server to every device on your network. Find the address of your Mac in System Settings > Network > Wi-Fi (or Ethernet) > Details > TCP/IP, and open `http://<that address>:4000` on each device, including your own, so that the link of the room works for everyone. `just start` closes the port again.

The page is served without encryption, so only do this on a network that you trust.

## Controls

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
| Enter | Ready; press it again to change the plan while there is time. In the sandbox: play the slice |
| V | Watch the last slice again |
| Tab (hold) | Scoreboard, in a match only |
| ` (backquote) | Open or close the tuning panel, in the sandbox only |

Time in the slice passes only while you give input or while you are in the air. V also restarts a playback that is running. When the time for planning is up, your plan counts as it is, even if you did not press Enter.

The ring shows how wide the zone is at every distance: green if it would fire from where you stand, red if its anchor is out of view or hidden. A player is covered when the middle of the body is inside the ring and no farther than the zone's radius behind the anchor. While you plan, players and bullets are frozen, and an arrow on a player shows where it was heading and how fast.

## Sandbox

Open `http://localhost:4000/sandbox` to plan slices alone, without a clock, and watch them play against scripted dummies. Everything runs in your browser.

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
| `PHX_HOST` | the public domain, without `https://`. It must be the one that players open, or the server refuses their connections to rooms |
| `PLANNING_SECONDS` | optional, whole seconds to plan a slice (10) |
| `MATCH_SECONDS` | optional, whole seconds that a match lasts (600) |

- Players connect to rooms by WebSocket, under the path `/socket`. A proxy or firewall in front of Coolify has to let that through.
- Run one instance only. Each room lives in the memory of one server, and a second one would not know it.
- Every deploy or restart closes all rooms and ends their matches.
