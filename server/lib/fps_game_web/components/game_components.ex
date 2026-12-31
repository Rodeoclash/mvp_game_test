defmodule FpsGameWeb.GameComponents do
  @moduledoc """
  What the pages with a game in them have in common.
  """
  use FpsGameWeb, :html

  @doc "A button that opens a new room and goes to it."
  def create_room_button(assigns) do
    ~H"""
    <.form for={%{}} action={~p"/r"}>
      <button type="submit" data-testid="create-room">Create room</button>
    </.form>
    """
  end

  @doc """
  The 3D view and everything shown over it, which the client fills in.

  It belongs in an element with the class `sandbox`. The client looks its parts up by their
  `data-testid`, see `assets/js/src/game/hud.ts`.
  """
  attr :players_testid, :string, required: true, doc: "for the list of the other players"
  attr :enter_help, :string, required: true, doc: "what the Enter key does"
  slot :status, doc: "more lines under the phase"
  slot :help, doc: "more keys, as pairs of dt and dd"
  slot :inner_block, doc: "panels that only this page has"

  def hud(assigns) do
    ~H"""
    <canvas class="sandbox-view" data-testid="view"></canvas>
    <div class="sandbox-crosshair"></div>
    <div class="sandbox-hit-marker" data-testid="hit-marker" hidden></div>

    {render_slot(@inner_block)}

    <div class="sandbox-hud" data-testid="hud">
      <div class="sandbox-info" data-testid="hud-info">
        <div>Slice <span data-testid="slice-index"></span></div>
        <div>Position <span data-testid="ghost-position"></span></div>
        <div>Bullets <span data-testid="bullet-count"></span></div>
        <div data-testid="help-hint">Press <kbd>H</kbd> for the keys</div>
      </div>

      <div class="sandbox-status" data-testid="hud-status">
        <div class="sandbox-phase" data-testid="phase">LOADING</div>
        {render_slot(@status)}
        <ul class="sandbox-live-grenades" data-testid="live-grenades"></ul>
      </div>

      <div class="sandbox-combat" data-testid="hud-combat">
        <div class="sandbox-frags">Frags <strong data-testid="frags"></strong></div>
        <ul data-testid={@players_testid}></ul>
        <div class="sandbox-events" data-testid="events"></div>
      </div>

      <dl class="sandbox-help" data-testid="help" hidden>
        <dt>W A S D</dt>
        <dd>Move</dd>
        <dt>Mouse</dt>
        <dd>Turn, which takes time while you stand</dd>
        <dt>Space</dt>
        <dd>Jump</dd>
        <dt>F (hold)</dt>
        <dd>Wait, which banks time for a burst</dd>
        <dt>Left click</dt>
        <dd>End the plan with a zone, or move it; throw if one is armed</dd>
        <dt>Wheel</dt>
        <dd>Size of the zone</dd>
        <dt>Right click</dt>
        <dd>Take the zone back and plan on, or drop the last slice's</dd>
        <dt>G</dt>
        <dd>Arm a throw, or take it back. Look up a little to throw farther</dd>
        <dt>R</dt>
        <dd>Rewind and clear the plan</dd>
        <dt>Enter</dt>
        <dd>{@enter_help}</dd>
        <dt>V</dt>
        <dd>Watch the last slice again; anything you plan with ends it</dd>
        <dt>T</dt>
        <dd>Show or hide where you saw the others go</dd>
        {render_slot(@help)}
        <dt>H</dt>
        <dd>Show or hide these keys</dd>
        <dt>Esc</dt>
        <dd>Release the mouse</dd>
      </dl>

      <div class="sandbox-messages">
        <div class="sandbox-hint">Click to look around with the mouse</div>
        <div class="sandbox-replay-hint">Move, click or press Enter to go on planning</div>
        <div class="sandbox-notice" data-testid="zone-notice" role="status" hidden></div>
      </div>

      <div class="sandbox-health" data-testid="hud-health">
        <div>Health <strong data-testid="health"></strong></div>
        <div class="sandbox-health-bar" data-testid="health-bar"></div>
      </div>

      <div class="sandbox-budget" data-testid="hud-budget">
        <div class="sandbox-budget-header">
          <div class="sandbox-readout">
            <span data-testid="seconds-used"></span>
            / <span data-testid="seconds-per-slice"></span>
            s <small data-testid="seconds-armed"></small>
          </div>
          <div>
            <span data-testid="ticks-used"></span> / <span data-testid="ticks-per-slice"></span> ticks
          </div>
        </div>
        <div class="sandbox-timeline">
          <div class="sandbox-segments" data-testid="timeline-segments"></div>
          <div class="sandbox-playhead" data-testid="playhead" hidden></div>
        </div>
        <div class="sandbox-legend">
          <span><i data-kind="moving"></i>Moving</span>
          <span><i data-kind="turning"></i>Turning</span>
          <span><i data-kind="waiting"></i>Waiting</span>
          <span><i data-kind="airborne"></i>In air</span>
          <span><i data-kind="throwing"></i>Throw</span>
          <span><i data-kind="unspent"></i>Free</span>
          <span><i data-kind="arming"></i>Arming</span>
          <span><i data-kind="armed"></i>Armed</span>
          <span><i data-kind="burst"></i>Burst</span>
        </div>
      </div>

      <div class="sandbox-loadout" data-testid="hud-loadout">
        <div class="sandbox-zone" data-testid="zone">
          Zone <span data-testid="zone-radius"></span>
          <strong data-testid="zone-status"></strong>
        </div>
        <div class="sandbox-zone-arming" data-testid="zone-arming"></div>
        <div class="sandbox-zone-reason" data-testid="zone-reason"></div>
        <div class="sandbox-zone-hold">Holds until you move</div>
        <div data-testid="zone-next"></div>
        <div class="sandbox-zone-arming" data-testid="zone-next-arming"></div>
        <div class="sandbox-looking" data-testid="looking-around"></div>
        <div class="sandbox-grenade" data-testid="grenade">
          Grenade <span data-testid="grenade-distance"></span>
          <strong data-testid="grenade-status"></strong>
        </div>
        <div class="sandbox-burst">Burst left <strong data-testid="burst-left"></strong> s</div>
        <div>Banks <strong data-testid="burst-banks"></strong> s</div>
      </div>
    </div>
    """
  end
end
