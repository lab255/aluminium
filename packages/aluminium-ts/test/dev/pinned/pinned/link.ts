// Pinned: loaded once, by whatever version first asks for it, and never again.
// It asks for things itself, long after that version was replaced.
import { invokeCommand } from 'aluminium';

export class Link {
  onMessage: ((what: string) => void) | null = null;
  settle: () => void = () => {};
  private todo: string[] = [];
  private timer = setInterval(() => this.turn(), 5);

  /** Done by the link itself, with no code of the app's on the stack. */
  soon(what: string): void {
    this.todo.push(what);
  }
  turn(): void {
    for (const what of this.todo.splice(0)) this.does[what]!();
  }
  does: Record<string, () => void> = {
    call: () => { invokeCommand('say'); },
    'tail call': () => invokeCommand('say'),
    timer: () => { setTimeout(() => { invokeCommand('say'); }, 0); },
    'timer, tail call': () => { setTimeout(() => invokeCommand('say'), 0); },
    'timer, bound': () => { setTimeout(invokeCommand.bind(null, 'say'), 0); },
    await: () => { void this.awaits(); },
    then: () => { void Promise.resolve().then(() => { invokeCommand('say'); }); },
    'then, tail call': () => { void Promise.resolve().then(() => invokeCommand('say')); },
    message: () => { this.onMessage?.('say'); },
  };
  private async awaits(): Promise<void> {
    await null;
    invokeCommand('say');
  }
  /** Asked by the app; it answers when `settle` is called. */
  request(): void {
    void new Promise<void>((resolve) => { this.settle = resolve; }).then(() => { invokeCommand('say'); });
  }
  async requestAwait(): Promise<void> {
    await new Promise<void>((resolve) => { this.settle = resolve; });
    invokeCommand('say');
  }
  close(): void {
    clearInterval(this.timer);
  }
}
