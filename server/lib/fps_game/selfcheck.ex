defmodule FpsGame.Selfcheck do
  @moduledoc """
  Replays the golden demos on this server, so their state hashes can be compared with the recorded
  ones and with the ones another host computes.
  """

  alias FpsGame.Sim

  @typedoc "Lowercase hex digits."
  @type hex :: String.t()

  @typedoc "`hash` was computed by this server, `golden_hash` is the recorded one."
  @type slice :: %{plans: [hex()], hash: hex(), golden_hash: hex()}

  @typedoc "`map` is the name of the level that the demo was recorded in."
  @type scenario :: %{
          name: String.t(),
          map: String.t(),
          player_count: pos_integer(),
          seed: hex(),
          slices: [slice()]
        }

  @type t :: %{
          abi_version: non_neg_integer(),
          config_json: binary(),
          scenarios: [scenario()]
        }

  @doc "Replays every golden demo from its initial state."
  @spec run() :: t()
  def run do
    config_json = read_priv!("sim_fixtures/config.json")
    %{"scenarios" => scenarios} = JSON.decode!(read_priv!("sim_fixtures/golden.json"))
    sims = scenarios |> Enum.map(& &1["map"]) |> Enum.uniq() |> Map.new(&{&1, open!(config_json, &1)})
    [any_sim | _] = Map.values(sims)

    result = %{
      abi_version: Sim.abi_version(any_sim),
      config_json: config_json,
      scenarios: Enum.map(scenarios, &replay(Map.fetch!(sims, &1["map"]), &1))
    }

    sims |> Map.values() |> Enum.each(&Sim.close/1)
    result
  end

  defp open!(config_json, map) do
    {:ok, sim} = Sim.open(config_json, read_priv!("static/maps/#{map}.json"))
    sim
  end

  defp replay(sim, scenario) do
    %{
      "name" => name,
      "map" => map,
      "player_count" => player_count,
      "seed" => seed,
      "slices" => slices
    } = scenario

    {:ok, state} = Sim.initial_state(sim, player_count, String.to_integer(seed, 16))

    {slices, _state} =
      Enum.map_reduce(slices, state, fn slice, state ->
        %{"plans" => plans, "hash" => golden_hash} = slice

        {:ok, resolved} =
          Sim.resolve(sim, state, Enum.map(plans, &Base.decode16!(&1, case: :lower)))

        {%{plans: plans, hash: resolved.hash, golden_hash: golden_hash}, resolved.state}
      end)

    %{name: name, map: map, player_count: player_count, seed: seed, slices: slices}
  end

  defp read_priv!(path) do
    :fps_game |> Application.app_dir(Path.join("priv", path)) |> File.read!()
  end
end
