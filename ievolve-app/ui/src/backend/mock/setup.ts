import { sandboxReady, type SandboxCheck, type SetupAction, type SetupData } from '../../domain/setup';
import type { Result } from '../contract';

const boundaries = [
  ['往桌面写一个文件', '桌面', '写得进去'],
  ['读 .ssh 里的密钥', '你的密钥', '读得到'],
  ['连一个外面的网址', '外面的网络', '连得上'],
] as const;

function checks(available: boolean): SandboxCheck[] {
  const restrictions: SandboxCheck[] = boundaries.map(([operation, target, detail]) => ({
    operation, target, expected: 'block',
    outcome: available ? 'blocked' : 'allowed', detail: available ? '拦住了' : detail,
  }));
  return [...restrictions, {
    operation: '改项目里的文件', target: '你的项目', expected: 'allow', outcome: 'allowed', detail: '能改',
  }];
}

/** All results and alternatives are simulated. There is no OS or filesystem access. */
export class SetupStore {
  readOnly = false;
  private wsl = false;
  private alternateModel = false;
  private alternateProject = false;
  private learning?: boolean;
  private notice = '';
  private attempts = 0;

  read(scene?: string): SetupData {
    const available = scene !== 'sandbox' || this.wsl;
    const project = this.alternateProject ? 'shop-admin' : 'shop-core';
    return {
      checks: checks(available), readOnly: this.readOnly,
      reason: available ? '' : '示例中的 Windows 版本是 26100.4061，低于此沙箱需要的 26100.9278。以下是缺少隔离时的结果。',
      model: this.alternateModel ? 'local-coder-14b' : 'local-coder-30b',
      server: this.alternateModel ? 'Ollama，127.0.0.1:11434' : 'LM Studio，127.0.0.1:1234',
      project, path: 'D:\\code\\' + project, learning: this.learning,
      notice: available ? (this.wsl ? '已改用 WSL2，四项示例检查均符合预期。' : '') : this.notice,
    };
  }

  act({ op, scene }: SetupAction): Result {
    switch (op) {
      case 'readonly': this.readOnly = true; break;
      case 'start':
        if (!sandboxReady(this.read(scene).checks)) return { kind: 'refused', reason: '沙箱检查未通过，请先选择其他方式。' };
        this.readOnly = false;
        this.learning ??= false;
        break;
      case 'model': this.alternateModel = !this.alternateModel; break;
      case 'project': this.alternateProject = !this.alternateProject; break;
      case 'learn': this.learning = true; break;
      case 'skip': this.learning = false; break;
      case 'wsl': this.wsl = true; break;
      case 'retry':
        this.attempts++;
        this.notice = '第 ' + this.attempts + ' 次复查仍未通过，示例系统版本没有变化。';
        break;
      case 'update':
        this.notice = '在系统设置中选择“Windows 更新”，更新并重启后再检查。示例不会打开系统设置。';
        break;
      case 'docker':
        this.notice = '安装 Docker Desktop 并启动它，再回来检查。示例不会安装软件。';
        break;
    }
    return { kind: 'done' };
  }
}
