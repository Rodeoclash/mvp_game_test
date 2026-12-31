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
3. Choose a level if you like. Anyone in the lobby can, and the room keeps it for later matches.
4. The match starts once everyone in the lobby has pressed Ready, with 2 to 6 players.

Everyone plans the next one and a half seconds of the match at the same time, for at most 20 seconds. Then the server plays all plans at once, and everyone watches the outcome at half speed. You never pull a trigger: walk, then place a zone, which ends your movement. From there on you stand and look the way that you placed it. The zone first has to arm, which takes from about a twentieth to a quarter of a second: longer for a large zone and for one that is far away, and less if you only turn a little from the zone that you have up and place another. Once it is armed, you fire at once at the nearest player you can see inside it. Without an armed zone you do not fire. A shot at somebody who stands goes exactly where it is aimed, and one at somebody who moves can miss, the more so the faster they are. Whoever has an armed zone on the other first shoots first: walk less and place the zone earlier, and it is armed for more of the slice. The zone stays up in the next slices, and armed, until you move, turn, throw, drop it, or place another. Drop it without moving to bank the time that you wait. Any part of a player that you can see will do, such as the head over a desk. A larger zone catches more, but takes longer to arm. A grenade is what drives out somebody who watches. You can throw one before you place your zone. After 10 minutes the player with the most frags wins, and the room is back in the lobby for another match.

Time that you leave unused is not lost. Every moment in which you do nothing, with no zone up, is banked for the next slice: for that long you run and turn one and a half times as fast. Banked time that you do not use then is gone.

| Level | What it is like |
| --- | --- |
| `office02` | The head office of a tech company: an open hall with two decks above it around an atrium, and three wide lanes, one through the building and one on either side of it, from one car park to the other. The players of one side begin in each. Every new room starts with it. It is made for two teams and a flag, which do not exist yet, so everyone still plays against everyone |
| `office01` | One floor of offices around a hall with cubicles |
| `campus01` | About three times as large: an office building with two floors, galleries, and balconies, and open ground around it |

- Nobody can join while a match is running.
- If you reload the page or lose the connection, open the link again in the same browser to get your place back. Until then your character stands still.
- If your tab is in the background, the match goes on without you, with the plan you had made. When you come back, you are in the slice that everyone else is in.
- A browser is one player: a second tab with the same room takes over from the first. To be two players on one computer, use a private window or another browser for the second.
- A room closes 5 minutes after the last player has left.

### Bots and playing alone

Anyone in the lobby can add bots: choose a style and press "Add bot". "Remove" next to a bot takes it out again. Bots count towards the 2 to 6 players and are always ready, so you can play a match alone against one to five of them. A match needs at least one person.

| Style | How it plays |
| --- | --- |
| Camper | Stands still and watches a large zone |
| Rusher | Runs at you with a small zone |
| Strafer | Walks sideways while it faces you |
| Peeker | Walks for a moment, then stands and shoots |
| Sieger | Throws grenades at players who look the other way or have just gone out of sight, and otherwise plays like a peeker |
| Adaptive | Picks a new tactic every slice, such as holding, flanking, or getting above you, and learns during the match what works against whom |
| Human | Plays like a person: goes after a goal for several slices, works out where you probably are, picks up your habits, and makes mistakes |

Bots see only what is in front of them, in a cone of 90 degrees, and not through walls. Like you, they are also shown where the others who moved went in the last slice, but only while nothing stood between them, whichever way they looked. They are shown nothing of who stood still. When they see nobody, all but the camper go after someone who moved, or to where they last knew someone to be, or search the level, other floors included. Every bot runs from a grenade that it sees.

To see how the styles do against each other, run `just selfplay`. It plays bots against bots on every level and prints the results. `just selfplay map=office01 matches=4` is quicker, and `move_speed=9` or any other constant tries out a value. `skill=novice` and `skill=expert` change how well the Human bots play.

### Recorded matches

The server records every match when it ends, and lists the recordings under `/demos`, where you can download each one as a JSON file. A recording holds the constants, the level, and everyone's plans for every slice, which is enough to play the match again exactly. There is no viewer yet. Names are not recorded. A match that a restart of the server cuts short is lost.

With `just start` the files are in the directory `demos/`, and the list is open. On the live server it asks for a password, see "Deploy".

To see how people play and which bots come close to that, put recordings into `demos/` and run `just demostats demos`. For each level it prints how far the people and each style of bot walk, how they place zones, how long their fights last, and more, and the distance between people and each style, from 0 for the same to 1. `just demostats demos predict=all` also has every style plan the slices of the people, and scores how alike the plans are. To try it before anybody has played, `just selfplay matches=2 demos=demos/try` writes recordings of bots, and `just demostats demos/try people=human` takes one style for the people. A recording from before a change to the rules or to a level cannot be played again on the newer code, and is left out.

A recording names the build that made it: the git commit of the server, as `build` in the file. The list shows it in short, and marks the recordings of other builds than the running one. To play an old one again, put it into `demos/`, check out its commit, and rebuild:

```sh
git checkout <build>
just build
just demostats demos/<file>.json
git checkout main
```

Recordings of `just start` have `dev` as their build, so note the commit yourself if you want to keep one. Recordings from before builds were noted do not say theirs; the commit that was live at the time in `ended_at` is the one to try.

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
| Mouse | Turn, at a limited rate; takes time while you stand, and none on top of moving, waiting, or falling (click the page first; Escape releases the mouse) |
| Space | Jump |
| F (hold) | Wait, which banks time for a burst in the next slice |
| Left click | Put the zone where the crosshair is, which ends your movement. You can still look around and click again to move the zone, but you keep facing where you placed it first. After G: throw at this point of the plan, for a moment of its time |
| Mouse wheel | Size of the zone, before and after you place it; a larger one takes longer to arm |
| Right click | Take the zone back and plan on from there, or drop the one from the last slice, to bank the time. Without a zone, take back the throw |
| G | Get a throw ready, which follows your view: look up a little to throw farther; press it again to take the throw back |
| R | Rewind to the start of the slice and clear the plan, with its zone and throw |
| Enter | Ready; press it again to change the plan while there is time. In the sandbox: play the slice |
| V | Watch the last slice again, while the time for planning runs on. Move, click, turn, or press any other key that plans, and you are back at your plan, which is as you left it |
| T | Show or hide where the others went in the last slice, as far as you had a line of sight to them |
| H | Show or hide the list of keys |
| Tab (hold) | Scoreboard, in a match only |
| ` (backquote) | Open or close the tuning panel, in the sandbox only |

Time in the slice passes only while you walk, jump, turn, throw, or wait, and while you are in the air. V also restarts a playback that is running. When the time for planning is up, your plan counts as it is, even if you did not press Enter.

The ring shows how wide the zone is at every distance: green if it would fire from where you stand, red if its point is out of the view that you planned, or if something is in the way. Whoever is inside the ring as you see it is covered, however far behind it. The yellow arc around it is the time that the zone takes to arm, as a share of the longest it can take: the smaller it looks and the nearer it is, the shorter the arc. The panel at the bottom right says it in seconds, and tells you if the zone is only armed in the next slice. It also says what a click would give right now on the point you look at, with the size and the distance, so you can see that far and large is dear. A zone from the last slice holds until you walk, turn, jump, or throw. Until you do more than turn, another one in the same slice is quick: "Re-aim" in the panel says how long it takes to arm, with any turning that is still to be paid for. That is less the closer the two are, and more if you make it wider. In the timeline, the band along the bottom shows when a zone is up: dark until it is armed, and bright green from then on. The ring shows only while a zone is up. While you watch the slice, the arc fills up while the zone arms, and the circle is full and white once it can fire. While you plan, players, bullets, and grenades are frozen, and an arrow on a player shows where it was heading and how fast. A thin line in a player's colour shows where it went in the last slice, but only the stretches in which some of its body was in sight from where you were, whichever way you looked. Somebody who went behind a wall and came out again leaves two lines with a gap. A faint body stands where the slice began, if you had the player in sight then. The farther apart the arrowheads, the faster the player was, and a cross marks a death that you could see. Whoever hardly moved, less than half a metre, leaves no line: standing still hides you.

A grenade always leaves at the same speed in the direction you look, but twice as steeply when you look up. Only that decides how far it goes: looking up by about 17 degrees gives the longest throw, about 30 m on level ground, and looking higher gives a lob. The game shows its whole path and where the blast reaches. Left click fixes the throw at this point of your plan, and it leaves from where you are then. It goes off two and a quarter seconds of game time after the throw, so always in a later slice. It hurts everyone near it who is not behind something, you included. You can throw again two slices after the slice of the throw.

## Sandbox

Open `http://localhost:4000/sandbox` to plan slices alone, without a clock, and watch them play against scripted dummies. Everything runs in your browser.

The tuning panel edits every constant for your browser only and restarts from the first slice. To keep good values, press "Copy as JSON" and copy them by hand into `server/config/config.exs`, which is written in Elixir (`move_speed: 10.0`, not `"move_speed": 10`):

| In the JSON | In `config.exs` |
| --- | --- |
| `sim`, the game constants | `constants` of `FpsGame.Sim`. Keep the decimal point where there is one |
| `presentation`, the display settings | `FpsGameWeb.Presentation`, except `playback_speed`, which belongs to `FpsGame.Rooms` |
| `dummies`, what each dummy does (`still`, `strafe`, `square`, or `jump`), in spawn order | `dummies` of `FpsGameWeb.SandboxController` |

The values then count for rooms as well, after a restart of the server. Leave `server/priv/sim_fixtures/config.json` alone: it holds the constants of the tests and is separate from the game's.

## Deploy

Every push to `main` goes live through GitHub Actions (`.github/workflows/cd.yml`), unless it changes only Markdown files:

1. It builds the root `Dockerfile` and pushes the image to `ghcr.io/rodeoclash/mvp_game_test`, tagged with the commit SHA and `main`.
2. It sets that SHA as the image tag of the application in Coolify, starts a deployment, and waits until Coolify has finished it and `https://<DEPLOY_HOST>/health/live` answers `ok`.

The server only pulls and runs the image; it builds nothing. No tests run in Actions, so run them before you push. To deploy `main` again, run the CD workflow by hand from the Actions tab.

### One-time setup

**1. Coolify application.** Create a resource of type Docker Image, on [Coolify Cloud](https://app.coolify.io). If an older application still builds this repository from git, delete it first, or it keeps building on the server at every push.

| Setting | Value |
| --- | --- |
| Image | `ghcr.io/rodeoclash/mvp_game_test` |
| Tag | `main`; the first deploy replaces it with a commit SHA |
| Domain | `https://` and the public domain |
| Ports exposes | `4000` |
| Port mappings | empty. With one, Coolify stops the old container before it knows that the new one works |
| Health check | enabled, `GET` on path `/health/live`, port `4000`, return code `200` |

The image is built for `linux/amd64`, so the server must be x86-64.

Environment variables:

| Variable | Value |
| --- | --- |
| `SECRET_KEY_BASE` | output of `docker compose run --rm server mix phx.gen.secret` |
| `PHX_HOST` | the public domain, without `https://`. It must be the one that players open, or the server refuses their connections to rooms |
| `PLANNING_SECONDS` | optional, whole seconds to plan a slice (20) |
| `MATCH_SECONDS` | optional, whole seconds that a match lasts (600) |
| `DEMOS_PASSWORD` | the password for `/demos`, with any user name. Without it, matches are still recorded, but `/demos` answers 404 |
| `DEMO_DIR` | optional, the directory for the recordings (`/app/demos`) |

Storage: add a volume mount with the destination path `/app/demos`, under Persistent Storage. Without one, every deploy deletes the recorded matches. A volume belongs to the right user by itself; a directory of the server that you mount instead has to be writable for the user with the ID 65534. A long match with six players takes about a megabyte, and nothing deletes old ones. To delete one, delete both of its files, `<id>.json` and `<id>.summary`.

**2. GitHub.** In the repository, under Settings > Secrets and variables > Actions, create:

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `COOLIFY_TOKEN` | a Coolify API token with the permissions `read`, `write`, and `deploy`, from Keys & Tokens > API tokens |
| Variable | `COOLIFY_APP_UUID` | the UUID of the application, the last part of its address in Coolify |
| Variable | `DEPLOY_HOST` | the public domain, without `https://`, the same as `PHX_HOST` |

**3. Image access.** The first run of the CD workflow creates the package in GHCR. GitHub makes new packages private, so that run's deploy fails until the server can pull the image. Either make the package public (on GitHub, open the package > Package settings > Change visibility), or run `docker login ghcr.io` on the server, as the user that Coolify connects with, using a personal access token that has only `read:packages`. Then re-run the failed job.

### Roll back

Run the Rollback workflow from the Actions tab with the full SHA of an earlier commit on `main` that the CD workflow has built. It puts that commit's image live without a build. The next deploy puts the newest commit live again, so revert the bad one first.

If a new container does not become healthy, Coolify keeps the old one running and the workflow fails. The application still has the new tag then, so roll back before you restart it in Coolify.

### Server upkeep

The live game is https://mvp-fps.richardson.co.nz. It runs on the server `personal` of the Coolify team "Samuel Richardson". What keeps that server up to date is set up on the server and in Coolify, not in this repository:

- Coolify installs security updates every day at 14:00 UTC.
- A systemd timer, `reboot-if-required.timer`, reboots the server at 03:00 Australia/Melbourne, but only when an update asks for it. A reboot ends all matches, like every restart.

If you rebuild the server, install the timer again.

### Good to know

- Players connect to rooms by WebSocket, under the path `/socket`. A proxy or firewall in front of Coolify has to let that through.
- Run one instance only. Each room lives in the memory of one server, and a second one would not know it.
- Every deploy or restart closes all rooms and ends their matches.
