import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import test from 'node:test';
import type { Amount } from '../src/api-types.ts';
import { deadlineText, longDay, monthName, monthsName, reasonText, shortDay, yen } from '../src/format.ts';

const amount = (sign: Amount['sign'], whole: string, fraction?: [string, string]): Amount => ({
  sign,
  whole,
  fraction: fraction ? { numerator: fraction[0], denominator: fraction[1] } : null,
});

test('額は3桁ごとに区切り、端数を分数で添える', () => {
  for (const [value, plain, signed] of [
    [amount('zero', '0'), '0円', '0円'],
    [amount('plus', '698'), '698円', '＋698円'],
    [amount('plus', '1234567'), '1,234,567円', '＋1,234,567円'],
    [amount('minus', '37986', ['1', '2']), '−37,986¹⁄₂円', '−37,986¹⁄₂円'],
    [amount('plus', '0', ['10', '13']), '¹⁰⁄₁₃円', '＋¹⁰⁄₁₃円'],
  ] as const) {
    assert.equal(yen(value), plain);
    assert.equal(yen(value, true), signed);
  }
});

test('日付と月の書き方', () => {
  assert.equal(shortDay('2026-12-05'), '12/5');
  assert.equal(longDay('2026-01-25'), '2026/1/25');
  assert.equal(monthName('2026-09'), '2026年9月');
  assert.equal(monthsName({ first: '2026-12', last: '2026-12' }), '12月分');
  assert.equal(monthsName({ first: '2026-12', last: '2027-01' }), '12〜1月分');
});

test('取消の理由は、選んだ文を1回だけ出し、「その他」には説明を添える', () => {
  assert.equal(reasonText({ choice: 'mistake', text: '誤登録' }), '誤登録');
  assert.equal(reasonText({ choice: 'other', text: '別の店で買った' }), 'その他：別の店で買った');
});

test('期限は、近い日を言葉で、過ぎた日をそうと分かるように出す', () => {
  for (const [day, time, nearness, text] of [
    ['2027-01-03', null, 'later', '1/3 まで'],
    ['2027-01-01', null, 'tomorrow', 'あしたまで'],
    ['2026-12-31', '18:00', 'today', '今日 18:00 まで'],
    ['2026-12-30', null, 'overdue', '12/30 まで（過ぎています）'],
  ] as const) {
    assert.equal(deadlineText({ day, time, nearness }), text);
  }
});

// 計算を Rust の1か所だけに置く決まり（docs/decisions/0007）を守る。
test('画面のコードは、文字を数に変えたり数を計算したりする関数を使わない', () => {
  const src = new URL('../src/', import.meta.url);
  for (const file of readdirSync(src).filter((name) => /\.tsx?$/.test(name))) {
    assert.doesNotMatch(readFileSync(new URL(file, src), 'utf8'), /\b(Number|parseInt|parseFloat|BigInt|Math)\b/, file);
  }
});
