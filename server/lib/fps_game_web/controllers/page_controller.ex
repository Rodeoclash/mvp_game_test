defmodule FpsGameWeb.PageController do
  use FpsGameWeb, :controller

  def home(conn, _params) do
    render(conn, :home)
  end
end
