import { expect, test } from 'vitest';
import { activityStats } from './ProfileStats';

test('local activity groups known usage by calendar day and finds the longest recorded run', () => {
  const now = new Date(2026, 11, 31, 12);
  const date = (day:number, hour:number) => new Date(2026,11,day,hour).toISOString();
  const result = activityStats([
    {when:date(19,4), used:'700'},
    {when:date(29,23), used:'—'},
    {when:date(30,1), used:'24', durationMs:1240},
    {when:date(30,5), used:'37', durationMs:7100},
    {when:date(31,2), used:'50', durationMs:500},
    {when:'unknown', used:'not a number'},
  ],7,now);
  expect(result).toMatchObject({total:811,peak:700,best:3,longest:7100});
  expect(result.series.map(row=>row.count)).toEqual([undefined,undefined,undefined,undefined,0,61,50]);
});

test('unknown usage and missing timing never appear as measured totals', () => {
  const stats = activityStats([{used:'—'}, {used:'1e9'}, {used:'99999999999999999999'}],30);
  expect(stats.total).toBeUndefined();
  expect(stats.peak).toBeUndefined();
  expect(stats.longest).toBeUndefined();
  expect(stats.series).toHaveLength(30);
});
