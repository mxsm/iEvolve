import type { FileDiff, Status } from './types';

export interface TrailPoint {
  time: string;
  /** Position on the shared 0–50 axis from 13:30 to 14:35. */
  x: number;
  passed: number;
  kind: 'you' | 'mem' | 'write' | 'ok' | 'bad' | 'now' | 'ask' | 'idle';
  title: string;
}
export interface MonitorTask {
  id: string; name: string; who: string; route: '/monitor/compare' | `/session/${string}`;
  status: Status; doing: string; used: string; total: number; points: TrailPoint[];
}
export interface Overview {
  ticks: Array<{ label: string; x: number }>;
  tasks: MonitorTask[]; running: number; waiting: number; doneToday: number; blockedToday: number;
  events: Array<{ time: string; mark: TrailPoint['kind'] | 'shield'; text: string }>;
  tokens: Array<{ who: string; share?: number; text: string }>;
}
export interface Proof { state: 'ok' | 'bad' | 'ask' | 'now'; title: string; text: string }
export interface DeliveryItem { name: string; from: string; note: string; proof: Proof[]; files: FileDiff[] }
export interface Delivery {
  name: string; summary: string; minutes: number; items: DeliveryItem[];
  extra: FileDiff; decision?: 'keep' | 'remove';
}
export interface Candidate {
  who: string; passed: number; total: number;
  approach: string; tradeoff: string; code: string;
  seconds: number; memoryGb: number; extra?: string; changed: string; cost: string;
}
export interface Comparison {
  name: string; question: string; limitSeconds: number; limitGb: number;
  candidates: Candidate[]; same: string[]; selected?: string;
}
