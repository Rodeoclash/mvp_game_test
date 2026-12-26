defmodule FpsGame.Sim.Compiled do
  @moduledoc false

  # Holds the simulation compiled to machine code. Compiling is slow and starting an instance of
  # the result is not. Instances need a store of the engine the module was compiled with.

  use Agent

  alias Wasmex.Engine
  alias Wasmex.Module
  alias Wasmex.Store

  @spec start_link(wasm_path :: Path.t()) :: Agent.on_start()
  def start_link(wasm_path) when is_binary(wasm_path) do
    Agent.start_link(fn -> compile(wasm_path) end, name: __MODULE__)
  end

  @doc "The module with a new store to run one instance in, as `Wasmex.start_link/1` takes them."
  @spec new_instance() :: %{store: Wasmex.StoreOrCaller.t(), module: Module.t()}
  def new_instance do
    %{engine: engine, module: module} = Agent.get(__MODULE__, & &1)
    {:ok, store} = Store.new(nil, engine)
    %{store: store, module: module}
  end

  defp compile(wasm_path) do
    engine = Engine.default()
    {:ok, store} = Store.new(nil, engine)
    {:ok, module} = Module.compile(store, File.read!(wasm_path))
    %{engine: engine, module: module}
  end
end
