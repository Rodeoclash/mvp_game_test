defmodule FpsGameWeb.RoomJSON do
  @moduledoc """
  The payloads of a room's events, as the client receives them.

  They have the fields described in `FpsGame.Rooms`, except that binary ones are in Base64 and have
  a name ending in `_b64`:

    * `started` has `config_b64` for `config_json`, and also `map_path`, the URL path of the file of
      `map`
    * `slice` has `state_b64` for `state` and `trace_b64` for `trace`, which can be `null`
  """

  use FpsGameWeb, :verified_routes

  @type event :: :lobby | :started | :slice | :status | :finished

  @doc "Turns the payload of a `t:FpsGame.Rooms.message/0` into one that can be encoded as JSON."
  @spec event(event(), payload :: map()) :: map()
  def event(:started, payload) when is_map(payload) do
    {config_json, payload} = Map.pop!(payload, :config_json)

    Map.merge(payload, %{
      config_b64: Base.encode64(config_json),
      map_path: ~p"/maps/#{payload.map <> ".json"}"
    })
  end

  def event(:slice, payload) when is_map(payload) do
    {%{state: state, trace: trace}, payload} = Map.split(payload, [:state, :trace])

    Map.merge(payload, %{
      state_b64: Base.encode64(state),
      trace_b64: trace && Base.encode64(trace)
    })
  end

  def event(event, payload) when event in [:lobby, :status, :finished] and is_map(payload), do: payload
end
