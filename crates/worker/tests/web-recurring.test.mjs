import assert from 'node:assert/strict';
import {randomBytes} from 'node:crypto';
import test from 'node:test';
import {actor, button, envelope, fixture, guild, owned} from './billing-worker-fixture.mjs';
import {messageText} from './worker-fixture.mjs';
import {browser} from './web-browser.mjs';

const yen = (whole, sign = 'plus') => ({sign, whole: String(whole), fraction: null});
const today = () => new Date(Date.now() + 9 * 3_600_000).toISOString().slice(0, 10);
const newOperation = () => randomBytes(16).toString('base64url');
const count = (f, table) => f.db.prepare(`SELECT COUNT(*) n FROM ${table}`).first('n');
const REGISTER = '/api/recurring/register';
const SKIP = '/api/recurring/skip';

/** Discord で、固定型の家賃（R-1）と変動型の電気代（R-2）を先月から毎月で作り、ログインしたところ。 */
async function site(t) {
  const f = await fixture(t, {WEB_UI: 'open'});
  const act = async id => (await f.settled(envelope(3, {component_type: 2, custom_id: id}, {message: owned}))).screen;
  const [last, now, next] = [-1, 0, 1].map(n => {
    const [year, month] = today().split('-').map(Number);
    return new Date(Date.UTC(year, month - 1 + n, 1)).toISOString().slice(0, 7);
  });
  const create = async (kind, values) => {
    const schedule = {interval: '1', first_month: last, first_run: `${last}-01`};
    const people = (await f.fill(await act(`v1:b:${kind}`), {...values, ...schedule})).screen;
    await act(button((await f.fill(people, {participants: ['M-1', 'M-2']})).screen, '作成する'));
  };
  await create('fixed', {title: '家賃', amount: '1200'});
  await create('variable', {title: '電気代'});
  const cron = async () => {
    const scheduledTime = Date.parse(`${today()}T09:00:00Z`);
    assert.equal((await (await f.mf.getWorker()).scheduled({cron: '0 * * * *', scheduledTime})).outcome, 'ok');
  };
  const ask = await browser(await f.click('v1:w:link', {message: undefined}), f.url);
  const open = (rule, month) => ask(`/api/recurring/occurrence?rule=${rule}&month=${month}`);
  return {f, act, ask, cron, open, last, now, next};
}

const registering = ({seen, input}, amount) =>
  ({operation: newOperation(), seen, input: {...input, terms: {...input.terms, amount}}});
const skipping = ({seen}) => ({operation: newOperation(), seen});

test('金額を入れて変動型の回を登録すると、登録依頼の投稿が済みになり、前回との差も分かる', async t => {
  const {f, ask, cron, open, last, now} = await site(t);
  await cron();
  const {entry, status} = await open(2, last);
  assert.equal(status.kind, 'waiting');
  assert.deepEqual([entry.canRegister, entry.canSkip, entry.input.terms.title, entry.input.terms.amount], [true, true, '電気代', '']);

  const request = registering(entry, '5000');
  const preview = await ask(`${REGISTER}/preview`, 200, {rule: '2', month: last, input: request.input});
  assert.deepEqual([preview.problem, preview.difference, preview.rows.map(r => r.share)], [null, null, [yen(2500), yen(2500), yen(0, 'zero')]]);
  const result = await ask(REGISTER, 200, request);
  assert.deepEqual([result.posted, result.line.item.title, result.line.item.amount, result.line.item.months],
    [true, '電気代', yen(5000), {first: last, last}]);
  assert.equal((await f.db.prepare("SELECT result_status s FROM billing_requests WHERE guild=? AND rule=2 AND month=?").bind(guild, last).first('s')), 'sent');
  assert.deepEqual(await ask(REGISTER, 200, request), result, '送り直しても1回だけ');
  assert.equal(await ask(REGISTER, 409, {...request, input: {...request.input, memo: '別'}}), 'alreadyUsed');
  const after = await open(2, last);
  assert.deepEqual([after.status.kind, after.entry], ['registered', null]);

  const current = registering((await open(2, now)).entry, '4200');
  const compared = await ask(`${REGISTER}/preview`, 200, {rule: '2', month: now, input: current.input});
  assert.deepEqual(compared.difference, yen(800, 'minus'));
  // その月だけ、件名と支払う人を変える。
  Object.assign(current.input.terms, {title: '電気代（冬）', payer: 'M-2'});
  const changed = await ask(REGISTER, 200, current);
  assert.deepEqual([changed.line.item.title, changed.line.item.payer], ['電気代（冬）', '利用者2']);
  assert.equal((await ask('/api/recurring/rule?rule=2')).title, '電気代', '設定は変わらない');
});

test('定時の処理より先に登録・請求なしにした回を、定時の処理は重ねて扱わない', async t => {
  const {f, act, ask, cron, open, last, now} = await site(t);
  // まだ一度も定時の処理をしていないので、今月の回は、予定日の前と同じ扱いになる。
  const fixed = (await open(1, now)).entry;
  assert.deepEqual([fixed.canRegister, fixed.canSkip], [false, true], '固定型は、先に登録できない');
  const early = {operation: newOperation(), seen: fixed.seen, input: null};
  assert.equal(await ask(REGISTER, 409, early), 'recordChanged');
  const skipped = await ask(SKIP, 200, skipping(fixed));
  assert.deepEqual([skipped.line.item.kind, skipped.posted], ['skip', true]);
  // 請求なしにした固定型の回は、Discord の会計履歴からも開ける。
  const menu = (await act('v1:e:history:0')).components.flatMap(row => row.components).find(part => part.type === 3);
  const choice = menu.options.find(({value}) => value.startsWith(`v1:b:occurrence:1:${now}`)).value;
  const pick = envelope(3, {component_type: 3, custom_id: menu.custom_id, values: [choice]}, {message: owned});
  const {screen} = await f.settled(pick);
  assert.match(messageText(screen), /家賃/);
  assert.match(messageText(screen), /請求なし/);
  await ask(REGISTER, 200, registering((await open(2, now)).entry, '3000'));

  const before = await count(f, 'ledger_events');
  await cron();
  assert.equal((await open(1, now)).status.kind, 'noCharge');
  assert.equal((await open(2, now)).status.kind, 'registered');
  assert.equal((await open(1, last)).status.kind, 'registered', '先月の家賃は、いつもどおり登録する');
  assert.equal((await open(2, last)).status.kind, 'waiting', '先月の電気代は、いつもどおり登録を頼む');
  assert.equal(await count(f, 'ledger_events'), before + 1);
});

test('請求なしにした回と取り消した回を登録し直せ、固定型は設定のとおりの内容になる', async t => {
  const {f, act, ask, cron, open, last, now} = await site(t);
  await cron();
  const skip = skipping((await open(2, last)).entry);
  const result = await ask(SKIP, 200, skip);
  assert.deepEqual(await ask(SKIP, 200, skip), result, '送り直しても1回だけ');
  assert.equal(await ask(SKIP, 409, {...skip, seen: (await open(2, now)).entry.seen}), 'alreadyUsed', '別の回には使えない');
  assert.equal(await count(f, 'billing_skips'), 1);
  const again = (await open(2, last)).entry;
  assert.equal(again.canSkip, false);
  await ask(REGISTER, 200, registering(again, '5000'));
  assert.equal((await open(2, last)).status.kind, 'registered');

  const {seen} = await ask(`/api/expense/change?id=billing_1_${now}`);
  await ask('/api/expense/cancel', 200, {operation: newOperation(), seen, reason: 'mistake', text: ''});
  const rent = (await open(1, now)).entry;
  assert.deepEqual([rent.canRegister, rent.canSkip, rent.input.terms.amount], [true, true, '1200']);
  const wrong = registering(rent, '900');
  assert.equal(await ask(REGISTER, 409, wrong), 'input', '固定型の額は、その回だけ変えられない');
  const preview = await ask(`${REGISTER}/preview`, 200, {rule: '1', month: now, input: null});
  assert.deepEqual([preview.problem, preview.difference], [null, yen(0, 'zero')]);
  const registered = await ask(REGISTER, 200, {...wrong, input: null});
  assert.deepEqual([registered.line.item.amount, registered.line.day], [yen(1200), today()]);
  const {status, occurrences} = await open(1, now);
  assert.equal(status.kind, 'registered');
  assert.equal(status.record, registered.line.item.record);
  assert.deepEqual(occurrences.map(o => o.months.first), [now, last]);
  // 先に請求なしにした回は、次の予定として出さない。
  const upcoming = (await ask('/api/recurring/rule?rule=1')).next.months.first;
  await ask(SKIP, 200, skipping((await open(1, upcoming)).entry));
  assert.notEqual((await ask('/api/recurring/rule?rule=1')).next.months.first, upcoming);
  // 登録し直した立替は、Discord からも訂正できる。
  const {screen} = await f.fill(await act(`v1:r:change:${status.record}:correct`), {amount: '1300'});
  await act(button(screen, 'この内容で訂正'));
  assert.deepEqual((await open(1, now)).status.amount, yen(1300));
});

test('見ている間に回が変わったら、登録も請求なしもせず、先の記録を残す', async t => {
  const {f, act, ask, cron, open, last, now} = await site(t);
  await cron();
  const {entry} = await open(2, last);
  await act(button(await act(`v1:b:skip:2:${last}`), '請求なしにする'));
  assert.equal(await ask(REGISTER, 409, registering(entry, '5000')), 'recordChanged');
  assert.equal(await ask(SKIP, 409, skipping(entry)), 'recordChanged');
  assert.equal(await count(f, 'billing_skips'), 1);

  // 同時に届いた登録と請求なしは、どちらか1つだけが成り立つ。
  const both = (await open(2, now)).entry;
  const before = await count(f, 'ledger_events');
  const outcomes = await Promise.all([[REGISTER, registering(both, '4000')], [SKIP, skipping(both)], [REGISTER, registering(both, '4100')]]
    .map(async ([path, body]) => {
      try {
        return await ask(path, 200, body) && 1;
      } catch (error) {
        if (error.code !== 'ERR_ASSERTION') throw error;
        return 0;
      }
    }));
  assert.equal(outcomes.reduce((a, b) => a + b), 1);
  assert.equal(await count(f, 'ledger_events') - before + await count(f, 'billing_skips') - 1, 1);
});

test('終了した後の月は登録できず、回が残っていれば請求なしにだけできる', async t => {
  const {f, ask, cron, open, last, now, next} = await site(t);
  await cron();
  const ahead = (await open(2, next)).entry;
  assert.ok(ahead.canRegister);
  await f.db.prepare('INSERT INTO billing_rule_endings(guild,rule,last_month,actor,at,request) VALUES(?,2,?,?,0,?)').bind(guild, last, actor, 'end').run();
  assert.equal(await ask(REGISTER, 409, registering(ahead, '5000')), 'recordChanged');
  const left = (await open(2, now)).entry;
  assert.deepEqual([left.canRegister, left.canSkip], [false, true]);
  await ask(SKIP, 200, skipping(left));
  const closed = await ask(`/api/recurring/occurrence?rule=2&month=${now}`);
  assert.deepEqual([closed.status.kind, closed.entry], ['noCharge', null]);
});
