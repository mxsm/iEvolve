import type { Action, ActionResult, SessionEvent, Snapshot, Views } from '../domain/generated';

export type { Action, ActionResult as Result, Page, Refusal, SessionEvent, SessionView, Snapshot, Views } from '../domain/generated';

export type View = keyof Views;
// The sample client can select a scene even when the real view takes no arguments.
export type Args<V extends View> = (Views[V][0] extends null ? object : Views[V][0]) & { scene?: string };
export type Data<V extends View> = Views[V][1];

export interface Backend {
  load<V extends View>(view: V, args: Args<V>): Promise<Snapshot<Data<V>>>;
  act(action: Action): Promise<ActionResult>;
  follow(id: string, after: number, listener: (event: SessionEvent) => void): () => void;
  onChanged(listener: (view: View) => void): () => void;
}
