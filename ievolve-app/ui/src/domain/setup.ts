import type { Action, SandboxCheck } from './generated';

export type { SandboxCheck, SetupData } from './generated';
export type SetupAction = Extract<Action, { type: 'setup' }>;

/** A supplied check passes when its outcome matches the expectation:
 * an expected block was blocked, or an expected allow was allowed.
 * This evaluates the sample result; it does not run a sandbox operation.
 */
export function passed(check: SandboxCheck) {
  return check.expected === 'allow' ? check.outcome === 'allowed' : check.outcome === 'blocked';
}

/** The sample setup is ready only when exactly four checks are supplied
 * and all four pass, including the positive control. This evaluates the
 * supplied results rather than running the checks.
 */
export function sandboxReady(checks: SandboxCheck[]) {
  return checks.length === 4 && checks.every(passed);
}
