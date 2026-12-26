// Pinned: its code is loaded once, and what it makes is not made anew.
let next = 1;

export class Connection {
  id = next++;
  open = true;
  onTick: (() => void) | null = null;
  tick(): void {
    this.onTick?.();
  }
  close(): void {
    this.open = false;
  }
}

export const connect = (): Connection => new Connection();
