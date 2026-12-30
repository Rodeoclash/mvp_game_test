defmodule FpsGameWeb.ConnCase do
  @moduledoc """
  The test case for requests to the endpoint.
  """

  use ExUnit.CaseTemplate

  using do
    quote do
      use FpsGameWeb, :verified_routes

      import Phoenix.ConnTest
      import Plug.Conn

      @endpoint FpsGameWeb.Endpoint
    end
  end

  setup _tags do
    {:ok, conn: Phoenix.ConnTest.build_conn()}
  end
end
