defmodule FpsGameWeb.HealthController do
  use FpsGameWeb, :controller

  @spec live(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def live(conn, _params) do
    text(conn, "ok")
  end
end
