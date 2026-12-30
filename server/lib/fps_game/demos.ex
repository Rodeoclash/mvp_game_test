defmodule FpsGame.Demos do
  @moduledoc """
  Recordings of matches, as files in a directory.

  A demo is the JSON file `<id>.json`. It has all that it takes to resolve the match again: the
  constants, the map, the seed, and the plans of every slice, with the hash of the state after it.
  A small file next to it, `<id>.summary`, is what `list/1` reads. To delete a demo, delete both.

  Only the build that recorded a demo is sure to give its hashes again: the rules, the bots, and the
  maps change without the versions of the interface or the state. So a demo names its build.
  """

  @version 2
  @id ~r/\A[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}-[1-9][0-9]{0,8}\z/

  @typedoc "The UUID of the room, a dash, and which of the room's matches it was, from 1."
  @type id :: String.t()

  @typedoc "Lowercase hex digits."
  @type hex :: String.t()

  @typedoc "The full git commit that the server was built from, or `dev` if it runs from the sources."
  @type build :: String.t()

  @typedoc """
  A match that has ended. `players` are in the order of their slots, and so are the plans of a slice.
  `style` is `nil` for a human.
  """
  @type recording :: %{
          id: id(),
          build: build(),
          abi_version: non_neg_integer(),
          state_version: non_neg_integer(),
          map: String.t(),
          config_json: binary(),
          seed: non_neg_integer(),
          players: [%{style: atom(), frags: integer()}],
          slices: [%{plans: [hex()], hash: hex()}]
        }

  @typedoc "`build` is `nil` for a demo from before they named it."
  @type summary :: %{
          id: id(),
          build: build() | nil,
          ended_at: DateTime.t(),
          map: String.t(),
          players: [%{style: String.t() | nil, frags: integer()}],
          slice_count: pos_integer()
        }

  @doc "Writes a match that has just ended to `dir`, which is created if it does not exist."
  @spec record(Path.t(), recording()) :: :ok | {:error, File.posix()}
  def record(dir, recording) when is_binary(dir) and is_map(recording) do
    ended_at = DateTime.to_iso8601(DateTime.utc_now())

    demo = %{
      version: @version,
      build: recording.build,
      abi_version: recording.abi_version,
      state_version: recording.state_version,
      id: recording.id,
      ended_at: ended_at,
      map: recording.map,
      config: JSON.decode!(recording.config_json),
      seed: Integer.to_string(recording.seed),
      players: for({player, slot} <- Enum.with_index(recording.players), do: player_json(player, slot)),
      slices: recording.slices
    }

    summary = %{
      id: recording.id,
      build: recording.build,
      ended_at: ended_at,
      map: recording.map,
      players: recording.players,
      slice_count: length(recording.slices)
    }

    # In this order, so that every demo in the list can be downloaded.
    with :ok <- File.mkdir_p(dir),
         :ok <- write(demo_path(dir, recording.id), demo) do
      write(Path.join(dir, recording.id <> ".summary"), summary)
    end
  end

  @doc "The demos in `dir`, the latest first."
  @spec list(Path.t()) :: [summary()]
  def list(dir) when is_binary(dir) do
    paths = dir |> Path.join("*.summary") |> Path.wildcard()

    # One that is deleted meanwhile is left out.
    summaries = for path <- paths, {:ok, json} <- [File.read(path)], do: json |> JSON.decode!() |> summary()
    Enum.sort_by(summaries, & &1.ended_at, {:desc, DateTime})
  end

  @doc "The path of a demo's file. `id` can be any string."
  @spec fetch_path(Path.t(), String.t()) :: {:ok, Path.t()} | {:error, :not_found}
  def fetch_path(dir, id) when is_binary(dir) and is_binary(id) do
    path = demo_path(dir, id)
    if id =~ @id and File.regular?(path), do: {:ok, path}, else: {:error, :not_found}
  end

  defp demo_path(dir, id), do: Path.join(dir, id <> ".json")

  defp player_json(player, slot) do
    %{slot: slot, kind: if(player.style, do: "bot", else: "human"), style: player.style}
  end

  defp summary(json) do
    {:ok, ended_at, 0} = DateTime.from_iso8601(json["ended_at"])

    %{
      id: json["id"],
      build: json["build"],
      ended_at: ended_at,
      map: json["map"],
      players: for(player <- json["players"], do: %{style: player["style"], frags: player["frags"]}),
      slice_count: json["slice_count"]
    }
  end

  # Nobody ever finds half a file under its final name.
  defp write(path, content) do
    unfinished = path <> ".tmp"

    with :ok <- File.write(unfinished, JSON.encode_to_iodata!(content)) do
      File.rename(unfinished, path)
    end
  end
end
