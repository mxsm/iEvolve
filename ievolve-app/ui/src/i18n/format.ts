import { getLocale } from './language';

export function formatNumber(value: number, options?: Intl.NumberFormatOptions) {
  return new Intl.NumberFormat(getLocale(), options).format(value);
}

export function formatDate(value: Date, options: Intl.DateTimeFormatOptions = { month: 'short', day: 'numeric' }) {
  return new Intl.DateTimeFormat(getLocale(), options).format(value);
}

export function formatTime(value: Date) {
  return formatDate(value, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
}
