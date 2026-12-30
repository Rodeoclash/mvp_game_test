defmodule FpsGameWeb.ChannelCase do
  @moduledoc """
  The test case for channels.
  """

  use ExUnit.CaseTemplate

  using do
    quote do
      import FpsGame.TestRooms
      import Phoenix.ChannelTest

      @endpoint FpsGameWeb.Endpoint
    end
  end
end
