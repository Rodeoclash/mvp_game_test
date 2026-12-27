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

    <div class="sandbox-status">
      <div class="sandbox-phase" data-testid="phase">LOADING</div>
      {render_slot(@status)}
      <div>Slice <span data-testid="slice-index"></span></div>
      <div>Position <span data-testid="ghost-position"></span></div>
      <div class="sandbox-zone" data-testid="zone">
        Zone <span data-testid="zone-radius"></span>
        <strong data-testid="zone-status"></strong>
      </div>
      <div class="sandbox-grenade" data-testid="grenade">
        Grenade <span data-testid="grenade-distance"></span>
        <strong data-testid="grenade-status"></strong>
      </div>
      <ul class="sandbox-live-grenades" data-testid="live-grenades"></ul>
    </div>

    <dl class="sandbox-help">
      <dt>W A S D</dt>
      <dd>Move</dd>
      <dt>Mouse</dt>
      <dd>Turn</dd>
      <dt>Space</dt>
      <dd>Jump</dd>
      <dt>F (hold)</dt>
      <dd>Wait, which banks time for a burst in the next slice</dd>
      <dt>Left click</dt>
      <dd>Place the zone, or aim the armed throw</dd>
      <dt>Wheel</dt>
      <dd>Resize the zone, or move the armed throw nearer or farther</dd>
      <dt>Right click</dt>
      <dd>Remove the zone or the throw</dd>
      <dt>G</dt>
      <dd>Throw a grenade instead of a zone, or cancel it</dd>
      <dt>E</dt>
      <dd>Use the last slice's zone again</dd>
      <dt>R</dt>
      <dd>Rewind and clear the plan</dd>
      <dt>Enter</dt>
      <dd>{@enter_help}</dd>
      <dt>V</dt>
      <dd>Watch the last slice again</dd>
      {render_slot(@help)}
      <dt>Esc</dt>
      <dd>Release the mouse</dd>
    </dl>

    <div class="sandbox-hint">Click to look around with the mouse</div>
    <div class="sandbox-notice" data-testid="zone-notice" role="status" hidden></div>

    <div class="sandbox-budget">
      <div class="sandbox-budget-header">
        <div class="sandbox-readout">
          <span data-testid="seconds-used"></span>
          / <span data-testid="seconds-usable"></span>
          s <small>+ <span data-testid="seconds-reserved"></span> s reserved</small>
        </div>
        <div class="sandbox-legend">
          <span><i data-kind="moving"></i>Moving</span>
          <span><i data-kind="turning"></i>Standing turn</span>
          <span><i data-kind="waiting"></i>Waiting</span>
          <span><i data-kind="airborne"></i>Airborne</span>
          <span><i data-kind="unspent"></i>Unspent</span>
          <span><i data-kind="reserved"></i>Zone or throw</span>
          <span><i data-kind="burst"></i>Burst</span>
        </div>
        <div>
          <span data-testid="ticks-used"></span>
          / <span data-testid="ticks-usable"></span>
          ticks, <span data-testid="ticks-reserved"></span>
          reserved of <span data-testid="ticks-per-slice"></span>
        </div>
      </div>
      <div class="sandbox-burst">
        <span>Burst left <strong data-testid="burst-left"></strong> s</span>
        <span>Banks <strong data-testid="burst-banks"></strong> s for the next slice</span>
      </div>
      <div class="sandbox-timeline">
        <div class="sandbox-segments" data-testid="timeline-segments"></div>
        <div class="sandbox-playhead" data-testid="playhead" hidden></div>
      </div>
    </div>

    {render_slot(@inner_block)}

    <div class="sandbox-combat">
      <div class="sandbox-score">
        <span>Health <strong data-testid="health"></strong></span>
        <span>Frags <strong data-testid="frags"></strong></span>
        <span>Bullets <strong data-testid="bullet-count"></strong></span>
      </div>
      <ul data-testid={@players_testid}></ul>
      <div class="sandbox-events" data-testid="events"></div>
    </div>
    """
  end
end
