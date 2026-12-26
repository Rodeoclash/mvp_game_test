defmodule FpsGame.Rooms.Supervisor do
  @moduledoc false

  use Supervisor

  alias FpsGame.Rooms.Room

  @rooms FpsGame.Rooms.DynamicSupervisor

  @spec start_link(keyword()) :: Supervisor.on_start()
  def start_link(opts) when is_list(opts) do
    Supervisor.start_link(__MODULE__, opts, name: __MODULE__)
  end

  @spec start_room(keyword()) :: DynamicSupervisor.on_start_child()
  def start_room(opts) when is_list(opts) do
    DynamicSupervisor.start_child(@rooms, {Room, opts})
  end

  @impl true
  def init(_opts) do
    children = [
      {Registry, keys: :unique, name: FpsGame.Rooms.Registry},
      {DynamicSupervisor, name: @rooms}
    ]

    Supervisor.init(children, strategy: :one_for_one)
  end
end
