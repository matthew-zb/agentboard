// Sidebar clock text (plan 261206_사이드바시계 K1·K2·K6): this device's local time, hours and
// minutes only (24-hour, two digits, no seconds), over the date with a Korean weekday and no year.
// Built by hand, not with Intl, so it reads the same on every machine and in the tests.

const DAYS = ['일', '월', '화', '수', '목', '금', '토'];
const MIN = 60000;
const p2 = (n) => String(n).padStart(2, '0');
const asDate = (v) => (v instanceof Date ? v : new Date(v));

/**
 * `date` (a Date or ms) → `{ time: '17:04', date: '12월 5일 (토)', day: 6, dow: '토' }` in local
 * time. `day` is 0 (일) .. 6 (토); `dow` is the weekday in `date`'s brackets.
 */
export function clockText(date) {
  const d = asDate(date);
  const day = d.getDay();
  return {
    time: `${p2(d.getHours())}:${p2(d.getMinutes())}`,
    date: `${d.getMonth() + 1}월 ${d.getDate()}일 (${DAYS[day]})`,
    day,
    dow: DAYS[day],
  };
}

/** The weekend mark of a weekday 0..6 (K11: only Saturday and Sunday are coloured): 'sat' | 'sun' | ''. */
export function weekendOf(day) {
  return day === 6 ? 'sat' : day === 0 ? 'sun' : '';
}

/** Delay from `date` (a Date or ms) to the next whole minute: 1 at :59.999, 60000 exactly on it. */
export function msToNextMinute(date) {
  const ms = asDate(date).getTime();
  return MIN - (((ms % MIN) + MIN) % MIN);
}
