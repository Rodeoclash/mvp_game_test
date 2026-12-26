const NAME_KEY = "fps_game.room.name";

/** What this browser remembers about the user and about one room. */
export class RoomStorage {
  readonly #tokenKey: string;
  readonly #tabKey: string;

  constructor(roomId: string) {
    this.#tokenKey = `fps_game.room.${roomId}.token`;
    this.#tabKey = `fps_game.room.${roomId}.tab`;
  }

  get name(): string | null {
    return localStorage.getItem(NAME_KEY);
  }

  set name(name: string) {
    localStorage.setItem(NAME_KEY, name);
  }

  /** Proves to the room that this is the player who joined earlier. */
  get token(): string | null {
    return localStorage.getItem(this.#tokenKey);
  }

  set token(token: string) {
    localStorage.setItem(this.#tokenKey, token);
  }

  /** Forgets the room, but not the name. */
  forget(): void {
    localStorage.removeItem(this.#tokenKey);
    localStorage.removeItem(this.#tabKey);
  }

  /** Tells the other tabs of this browser that this one has joined. */
  claim(): void {
    localStorage.setItem(this.#tabKey, String(Math.random()));
  }

  /** Calls back when another tab joins, which takes the place of this one. */
  onClaimed(callback: () => void): void {
    window.addEventListener("storage", ({ key, newValue }) => {
      if (key === this.#tabKey && newValue !== null) callback();
    });
  }
}
