defmodule FpsGameWeb.RoomController do
  use FpsGameWeb, :controller

  alias FpsGame.Rooms
  alias FpsGameWeb.Presentation

  @spec create(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def create(conn, _params) do
    {:ok, room_id} = Rooms.create()
    redirect(conn, to: ~p"/r/#{room_id}")
  end

  @spec show(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def show(conn, params) do
    %{"id" => room_id} = params

    if Rooms.exists?(room_id) do
      render(conn, :show, page_title: "Room", room_id: room_id)
    else
      conn
      |> put_status(:not_found)
      |> render(:not_found, page_title: "Room not found")
    end
  end

  @doc "What the client needs before it joins a room. The rest comes from the channel."
  @spec bootstrap(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def bootstrap(conn, _params) do
    map = :fps_game |> Application.fetch_env!(Rooms) |> Keyword.fetch!(:map)

    json(conn, %{
      wasm_path: ~p"/sim/sim.wasm",
      map_path: ~p"/maps/#{map <> ".json"}",
      presentation: Presentation.constants()
    })
  end
end
