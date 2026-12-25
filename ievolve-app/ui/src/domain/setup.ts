export interface SandboxCheck {
  operation: string;
  target: string;
  expected: 'block' | 'allow';
  outcome: 'blocked' | 'allowed';
  detail: string;
}

export interface SetupData {
  checks: SandboxCheck[];
  reason: string;
  readOnly: boolean;
  model: string;
  server: string;
  project: string;
  path: string;
  learning?: boolean;
  notice: string;
}

export interface SetupAction {
  type: 'setup';
  op: 'readonly' | 'start' | 'wsl' | 'retry' | 'update' | 'docker' | 'model' | 'project' | 'learn' | 'skip';
  scene?: string;
}

export function passed(check: SandboxCheck) {
  return check.expected === 'allow' ? check.outcome === 'allowed' : check.outcome === 'blocked';
}

export function sandboxReady(checks: SandboxCheck[]) {
  return checks.length === 4 && checks.every(passed);
}
