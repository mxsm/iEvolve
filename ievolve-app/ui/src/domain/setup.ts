import type { Action, SandboxCheck } from './generated';

export type { SandboxCheck, SetupData } from './generated';
export type SetupAction = Extract<Action, { type: 'setup' }>;

export function passed(check: SandboxCheck) {
  return check.expected === 'allow' ? check.outcome === 'allowed' : check.outcome === 'blocked';
}

export function sandboxReady(checks: SandboxCheck[]) {
  return checks.length === 4 && checks.every(passed);
}
