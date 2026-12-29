defmodule FpsGameWeb.Router do
  use FpsGameWeb, :router

  pipeline :browser do
    plug :accepts, ["html"]
    plug :fetch_session
    plug :fetch_live_flash
    plug :put_root_layout, html: {FpsGameWeb.Layouts, :root}
    plug :protect_from_forgery
    plug :put_secure_browser_headers
    plug :put_noindex
  end

  pipeline :api do
    plug :accepts, ["json"]
    plug :put_noindex
  end

  scope "/", FpsGameWeb do
    pipe_through :browser

    get "/", PageController, :home
    post "/r", RoomController, :create
    get "/r/:id", RoomController, :show
    get "/sandbox", SandboxController, :index
    get "/selfcheck", SelfcheckController, :index
    get "/demos", DemoController, :index
  end

  scope "/", FpsGameWeb do
    pipe_through :api

    get "/demos/:id", DemoController, :show
  end

  scope "/api", FpsGameWeb do
    pipe_through :api

    get "/room", RoomController, :bootstrap
    get "/sandbox", SandboxController, :show
    get "/selfcheck", SelfcheckController, :show
  end

  scope "/health", FpsGameWeb do
    get "/live", HealthController, :live
  end

  defp put_noindex(conn, _opts) do
    put_resp_header(conn, "x-robots-tag", "noindex")
  end
end
