defmodule FpsGameWeb.DemoController do
  @moduledoc """
  The recorded matches.

  They come from every room, so the `access` in the configuration of this module decides who gets
  to see them: `:open`, `{:password, password}` for HTTP basic authentication with any user name, or
  `:closed`, which answers as if there were no such pages.
  """
  use FpsGameWeb, :controller

  alias FpsGame.Demos
  alias FpsGame.Rooms
  alias FpsGameWeb.ErrorJSON
  alias Plug.BasicAuth

  plug :authorize

  @spec index(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def index(conn, _params) do
    render(conn, :index, page_title: "Demos", demos: Demos.list(rooms_config(:demo_dir)), build: rooms_config(:build))
  end

  @spec show(Plug.Conn.t(), map()) :: Plug.Conn.t()
  def show(conn, params) do
    %{"id" => id} = params

    case Demos.fetch_path(rooms_config(:demo_dir), id) do
      {:ok, path} -> send_download(conn, {:file, path}, content_type: "application/json")
      {:error, :not_found} -> not_found(conn)
    end
  end

  defp rooms_config(key) do
    :fps_game |> Application.fetch_env!(Rooms) |> Keyword.fetch!(key)
  end

  defp authorize(conn, _opts) do
    case :fps_game |> Application.fetch_env!(__MODULE__) |> Keyword.fetch!(:access) do
      :open -> conn
      :closed -> conn |> not_found() |> halt()
      {:password, password} -> check_password(conn, password)
    end
  end

  defp check_password(conn, password) do
    with {_user, given} <- BasicAuth.parse_basic_auth(conn),
         true <- Plug.Crypto.secure_compare(given, password) do
      conn
    else
      _refused -> conn |> BasicAuth.request_basic_auth(realm: "Demos") |> halt()
    end
  end

  defp not_found(conn) do
    conn
    |> put_status(:not_found)
    |> json(ErrorJSON.render("404.json", %{}))
  end
end
