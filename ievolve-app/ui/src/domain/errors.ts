export interface ErrorNotice {
  id: 'model' | 'timeout' | 'isolation' | 'terminal' | 'conflict' | 'preview' | 'signature' | 'disk';
  title: string;
  place: string;
  tone: 'bad' | 'ask' | 'warn' | 'term';
  what: string;
  now: string;
  actions: Array<{ label: string; result: string }>;
  result?: string;
}

export type ErrorData = ErrorNotice[];
export type ErrorAction = { type: 'error'; id: string; index: number };
