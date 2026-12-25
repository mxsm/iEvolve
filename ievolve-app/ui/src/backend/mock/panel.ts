import type { DiffLine, Session, Status } from '../../domain/types';
import type { Action, Args, Page, Result } from '../contract';

export const unsafeText = '<script>alert(1)</script><form><button>测试按钮</button></form>';
export const largeCount = 5000;

export function isLarge(id: string, file: number, scene?: string) {
  return scene === 'large' && id === 'order' && file === 0;
}

export function checkRange({ offset, limit }: { offset: number; limit: number }) {
  if (!Number.isInteger(offset) || offset < 0 || !Number.isInteger(limit) || limit < 1 || limit > 500) {
    throw new Error('分页范围无效');
  }
}

/** Generate just the requested slice. Only added notes need storage across page reads. */
export class Changes {
  private notes = new Map<number, string>();

  page(session: Session, args: Args<'diff'>): Page<DiffLine> {
    checkRange(args);
    const { id, file, scene, offset, limit } = args;
    if (!isLarge(id, file, scene)) {
      const lines = session.files[file]?.lines ?? [];
      return { rows: lines.slice(offset, offset + limit), offset, total: lines.length };
    }
    const rows: DiffLine[] = [];
    for (let i = offset; i < Math.min(offset + limit, largeCount); i++) {
      rows.push({ n: i + 1, sign: '+', text: `    validate_discount(order, ${i + 1});`, note: this.notes.get(i) });
    }
    return { rows, offset, total: largeCount };
  }

  comment(session: Session, action: Extract<Action, { type: 'comment' }>): Result {
    const { id, scene, file, line } = action;
    const diff = session.files[file];
    const text = action.text.trim();
    if (!text) return { kind: 'refused', reason: '请输入意见' };
    if (!diff || !Number.isInteger(line) || line < 0) return { kind: 'stale' };
    const row = this.page(session, { id, file, scene, offset: line, limit: 1 }).rows[0];
    if (!row?.sign) return { kind: 'stale' };
    row.note = text;
    if (isLarge(id, file, scene)) this.notes.set(line, text);
    const label = `${diff.dir}${diff.name} · 第 ${row.n} 行`;
    session.items.push({ kind: 'user', quote: { icon: 'file', label }, text });
    return { kind: 'done' };
  }
}

/** Each recovery decision consumes its original prompt exactly once. */
export function resolveRun(session: Session, choice: number): Status | undefined {
  const index = session.items.findIndex(item => item.kind === 'broken' || item.kind === 'recovery');
  const item = session.items[index];
  if (!Number.isInteger(choice) || choice < 0 || choice > 2) return;
  let result: string;
  if (item?.kind === 'broken') {
    const way = item.run.ways[choice];
    if (!way) return;
    result = [way.result, way.next].filter(Boolean).join('。');
    if (choice === 0) session.who = 'native';
    if (choice === 1) {
      session.files = [];
      session.criteria.forEach(c => { c.state = 'idle'; c.from = '你说的，等待重新检查'; });
      session.checks.passed = 0;
      session.diffNote = '副本已退回开工前，等待新的改动';
    }
  } else if (item?.kind === 'recovery') {
    const messages = [
      '已按你的决定把命令标为跑完，保留这 2 个文件的改动，继续检查。',
      '已退回这 2 个文件的改动，正在重新运行清理命令。',
      '已暂停，保留现有改动和命令记录。没有重跑命令。',
    ];
    result = messages[choice]!;
    if (choice !== 1) session.files.push(...item.recovery.files);
    if (choice === 1) session.commands.push({ cmd: './scripts/prune-flags.sh', state: 'now', result: '重新运行中' });
  } else {
    return;
  }
  session.items[index] = { kind: 'text', text: result };
  session.note = choice === 2 ? '已暂停' : '已恢复，正在处理';
  return choice === 2 ? 'bad' : 'now';
}
