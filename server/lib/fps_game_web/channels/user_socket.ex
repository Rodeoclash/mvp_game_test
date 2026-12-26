defmodule FpsGameWeb.UserSocket do
  @moduledoc """
  Connects anyone. A player proves who it is to its room, see `FpsGameWeb.RoomChannel`.
  """
  use Phoenix.Socket

  channel "room:*", FpsGameWeb.RoomChannel

  @impl true
  def connect(_params, socket, _connect_info), do: {:ok, socket}

  @impl true
  def id(_socket), do: nil
end
