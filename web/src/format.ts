import type { Amount, Deadline, LineItem, Months, Reason, ReasonChoice, Split, Who } from './api-types.ts';

const SUPERSCRIPT = '⁰¹²³⁴⁵⁶⁷⁸⁹';
const SUBSCRIPT = '₀₁₂₃₄₅₆₇₈₉';

const small = (text: string, glyphs: string) =>
  text.replace(/\d/g, (digit) => glyphs.charAt('0123456789'.indexOf(digit)));

/** 整数の文字に、桁の区切りを入れる。小数が付いていれば、そのまま返す。 */
export const grouped = (whole: string) => (/^\d+$/.test(whole) ? whole.replace(/\B(?=(\d{3})+$)/g, ',') : whole);

/** 「1,600¹⁄₂円」。`signed` なら、受け取る額に＋を付ける。 */
export const yen = (amount: Amount, signed = false) => `${digits(amount, signed)}円`;

/** 「1,600¹⁄₂」。見出しに「円」と書いた表で使う。 */
export function digits({ sign, whole, fraction }: Amount, signed = false): string {
  const mark = sign === 'minus' ? '−' : signed && sign === 'plus' ? '＋' : '';
  if (!fraction) return `${mark}${grouped(whole)}`;
  const rest = `${small(fraction.numerator, SUPERSCRIPT)}⁄${small(fraction.denominator, SUBSCRIPT)}`;
  return `${mark}${whole === '0' ? '' : grouped(whole)}${rest}`;
}

const parts = (date: string) => date.split('-').map((part) => part.replace(/^0/, ''));

/** 「12/25」。 */
export function shortDay(day: string): string {
  const [, month, date] = parts(day);
  return `${month}/${date}`;
}

/** 「2026/12/25」。 */
export const longDay = (day: string) => parts(day).join('/');

/** 「1/3 まで」「あした 18:00 まで」。 */
export function deadlineText({ day, time, nearness }: Deadline): string {
  const near = nearness === 'today' ? '今日' : nearness === 'tomorrow' ? 'あした' : null;
  const until = time ? `${near ?? shortDay(day)} ${time} まで` : near ? `${near}まで` : `${shortDay(day)} まで`;
  return nearness === 'overdue' ? `${until}（過ぎています）` : until;
}

/** 「2026年12月」。 */
export function monthName(month: string): string {
  const [year, number] = parts(month);
  return `${year}年${number}月`;
}

/** 「毎月」「2か月ごと」。 */
export const everyMonths = (interval: number) => (interval === 1 ? '毎月' : `${interval}か月ごと`);

/** 「12月分」「11〜12月分」。 */
export function monthsName({ first, last }: Months): string {
  const [, from] = parts(first);
  const [, to] = parts(last);
  return from === to ? `${from}月分` : `${from}〜${to}月分`;
}

export function whoName(who: Who): string {
  switch (who.kind) {
    case 'named':
      return who.name;
    case 'recurring':
      return '自動登録';
    case 'unknown':
      return '不明な人';
  }
}

export const SPLITS: Record<Split, string> = { equal: '均等', ratio: '比率', amounts: '金額' };

export const REASONS: Record<ReasonChoice, string> = {
  mistake: '誤登録',
  fullRefund: '全額返金',
  noCharge: '今回は請求がなかった',
  other: 'その他',
};

export function reasonText({ choice, text }: Reason): string {
  // 「その他」のほかは、確定したときの選択肢の文が `text` に入っている。
  return choice === 'other' ? `${REASONS.other}：${text}` : text;
}

export function itemTitle(item: LineItem): string {
  switch (item.kind) {
    case 'expense':
    case 'skip':
      return item.months ? `${item.title}（${monthsName(item.months)}）` : item.title;
    case 'adjustment':
      return '残高調整';
    case 'settlement':
      return '精算';
  }
}
