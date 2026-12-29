defmodule FpsGameWeb.Presentation do
  @moduledoc """
  How the client shows the game, whatever the kind of match.
  """

  alias FpsGame.Rooms

  @doc "The configured constants of the client. None of them reach the simulation core."
  @spec constants() :: %{atom() => number() | String.t()}
  def constants do
    rooms = Application.fetch_env!(:fps_game, Rooms)

    :fps_game
    |> Application.fetch_env!(__MODULE__)
    |> Map.new()
    |> Map.put(:playback_speed, Keyword.fetch!(rooms, :playback_speed))
  end
end
