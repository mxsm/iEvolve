import { getLocale, type Locale } from './language';

const numbers: Partial<Record<Locale, Intl.NumberFormat>> = {};

export function formatNumber(value: number, options?: Intl.NumberFormatOptions) {
  const locale = getLocale();
  const formatter = options ? new Intl.NumberFormat(locale, options) : (numbers[locale] ??= new Intl.NumberFormat(locale));
  return formatter.format(value);
}

export function formatDate(value: Date, options: Intl.DateTimeFormatOptions = { month: 'short', day: 'numeric' }) {
  return new Intl.DateTimeFormat(getLocale(), options).format(value);
}

export function formatTime(value: Date) {
  return formatDate(value, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
}
