import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture as billingFixture, envelope as billingEnvelope, owned as billingOwned} from './billing-worker-fixture.mjs';
import {browser} from './web-browser.mjs';
import {button, envelope, fixture, owned} from './worker-fixture.mjs';

const today = () => new Date(Date.now() + 9 * 3_600_000).toISOString().slice(0, 10);
const yen = (whole, sign = 'plus') => ({sign, whole: String(whole), fraction: null});
const part = (whole, numerator, denominator, sign = 'plus') => ({sign, whole: String(whole), fraction: {numerator, denominator}});
const zero = yen(0, 'zero');
const me = {kind: 'named', name: '利用者1'};

const reader = async f => browser(await f.click('v1:w:link', {message: undefined}), f.url);

/** Discord で立替・訂正・取消・残高調整・精算をして、ログインしたブラウザーから見る。 */
async function site(t) {
  const f = await fixture(t, {WEB_UI: 'open'});
  const act = async id => (await f.settled(envelope(3, {component_type: 2, custom_id: id}, {message: owned}))).screen;
  const fill = async (screen, values) => (await f.fill(screen, values)).screen;
  const register = async values => act(button(await fill(await f.prepare(), values), 'この内容で登録'));
  const everyone = ['M-1', 'M-2', 'M-3'];
  await register({title: '食材', amount: '900', payer: ['M-1'], participants: everyone, split: ['equal']});
  await register({title: '日用品', amount: '600', payer: ['M-2'], participants: everyone, split: ['equal']});
  const [food, goods] = (await f.events()).map(e => e.record);
  await act(button(await fill(await act(`v1:r:change:${food}:correct`), {amount: '1000'}), 'この内容で訂正'));
  await act(button(await act(button(await act(`v1:r:change:${goods}:cancel`), '誤登録')), 'この明細を取り消す'));
  await act(button(await act(button(await act('v1:e:balances'), '精算案を見る')), 'この案で精算を確定'));
  await act(button(await fill(await act('v1:r:adjust'), {amount: '100', increase: ['M-2'], decrease: ['M-1'], adjustment_reason: '現金分の補正'}), 'この内容で登録'));
  const adjustment = (await f.events()).at(-1).record;

  return {f, read: await reader(f), food, goods, adjustment};
}

test('Discord で登録した記録を、台帳の一覧・検索・1件の中身・精算で見られる', async t => {
  const {f, read, food, goods, adjustment} = await site(t);
  const day = today();
  const settlement = {day, item: {kind: 'settlement', settlement: 'S-1', transfers: [
    {from: '利用者2', to: '利用者1', amount: yen(333)}, {from: '利用者3', to: '利用者1', amount: yen(333)}]}};
  const expense = (record, title, payer, amount, cancelled) => ({day, item: {kind: 'expense', record, title, months: null, payer, amount, cancelled}});
  const foodLine = expense(food, '食材', '利用者1', yen(1000), false);
  const goodsLine = expense(goods, '日用品', '利用者2', yen(600), true);
  const adjustmentLine = {day, item: {kind: 'adjustment', record: adjustment, raised: '利用者2', lowered: '利用者1', amount: yen(100), cancelled: false}};
  // 精算で1円未満の端数だけが残り、その後の調整で100円動いた。
  const balances = [
    ['M-1', '利用者1', part(99, '1', '3', 'minus')], ['M-2', '利用者2', part(99, '2', '3')], ['M-3', '利用者3', part(0, '1', '3', 'minus')],
  ].map(([member, name, amount]) => ({member, name, active: true, amount}));

  assert.deepEqual(await read('/api/ledger'), {
    balances,
    waiting: [],
    months: [{month: day.slice(0, 7), total: yen(1000), rows: [adjustmentLine, settlement, goodsLine, foodLine]}],
    found: null,
  });
  assert.deepEqual(await read(`/api/ledger?${new URLSearchParams({kind: 'other', from: day})}`), {
    balances,
    waiting: [],
    months: [{month: day.slice(0, 7), total: null, rows: [goodsLine, foodLine]}],
    found: {count: 1, total: yen(1000)},
  });
  assert.deepEqual((await read(`/api/ledger?${new URLSearchParams({title: '無い'})}`)).months, []);

  const steps = record => record.steps.map(({at, ...rest}) => {
    assert.equal(at.day, day);
    assert.match(at.time, /^\d\d:\d\d$/);
    return rest;
  });
  const foodDetail = await read(`/api/record?id=${food}`);
  const third = part(333, '1', '3');
  assert.deepEqual(foodDetail.content, {kind: 'expense', title: '食材', months: null, payer: '利用者1', amount: yen(1000), split: 'equal',
    shares: ['利用者1', '利用者2', '利用者3'].map(name => ({name, amount: third})), memo: ''});
  assert.deepEqual([foodDetail.day, foodDetail.cancelled, foodDetail.standing, foodDetail.occurrences],
    [day, false, {kind: 'settled', settlement: 'S-1', day}, []]);
  assert.deepEqual(steps(foodDetail), [
    {actor: me, action: 'registered', reason: null, changes: []},
    {actor: me, action: 'corrected', reason: null, changes: [
      {field: 'amount', before: yen(900), after: yen(1000)},
      ...['利用者1', '利用者2', '利用者3'].map(name => ({field: 'share', name, before: yen(300), after: third})),
    ]},
  ]);
  const goodsDetail = await read(`/api/record?id=${goods}`);
  assert.equal(goodsDetail.cancelled, true);
  assert.deepEqual(steps(goodsDetail).at(-1), {actor: me, action: 'cancelled', reason: {choice: 'mistake', text: '誤登録'}, changes: []});
  const adjusted = await read(`/api/record?id=${adjustment}`);
  assert.deepEqual([adjusted.content, adjusted.standing],
    [{kind: 'adjustment', raised: '利用者2', lowered: '利用者1', amount: yen(100), reason: '現金分の補正', reference: null}, {kind: 'open'}]);

  const {at, ...settled} = await read('/api/settlement?id=S-1');
  assert.equal(at.day, day);
  const before = {...foodLine, item: {...foodLine.item, amount: yen(900)}};
  const uncancelled = {...goodsLine, item: {...goodsLine.item, cancelled: false}};
  assert.deepEqual(settled, {actor: me, transfers: settlement.item.transfers, balances, included: [
    {action: 'cancelled', line: goodsLine}, {action: 'corrected', line: foodLine},
    {action: 'registered', line: uncancelled}, {action: 'registered', line: before},
  ]});
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first('n')), 6, '見るだけでは記録は増えない');
});

test('Discord で作った定期支払いを、表・1回分・設定で見られ、金額待ちが台帳にも出る', async t => {
  const f = await billingFixture(t, {WEB_UI: 'open'});
  const act = async id => (await f.settled(billingEnvelope(3, {component_type: 2, custom_id: id}, {message: billingOwned}))).screen;
  const create = async (kind, schedule) => {
    const people = (await f.fill(await act(`v1:b:${kind}`), schedule)).screen;
    await act(button((await f.fill(people, {participants: ['M-1', 'M-2']})).screen, '作成する'));
  };
  // 予定日が先月の回と、来月の回が1つずつある。
  const months = [-1, 0, 1].map(n => {
    const [year, month] = today().split('-').map(Number);
    return new Date(Date.UTC(year, month - 1 + n, 1)).toISOString().slice(0, 7);
  });
  const [last, now, next] = months;
  const one = month => ({first: month, last: month});
  await create('fixed', {title: '家賃', amount: '1200', interval: '1', first_month: last, first_run: `${last}-01`});
  await create('variable', {title: '電気代', interval: '2', first_month: last, first_run: `${last}-01`});
  // 定期支払いを処理する、日本時間の18時。
  const scheduledTime = Date.parse(`${today()}T09:00:00Z`);
  assert.deepEqual(await (await f.mf.getWorker()).scheduled({cron: '0 * * * *', scheduledTime}), {outcome: 'ok', noRetry: false});
  const read = await reader(f);

  const bill = {first: last, last: now};
  const waiting = {months: bill, status: {kind: 'waiting'}};
  const table = await read('/api/recurring');
  assert.deepEqual([table.month, table.previous, table.next], [now, last, next]);
  assert.deepEqual(table.columns.slice(3), [{month: last, total: yen(1200)}, {month: now, total: yen(1200)}, {month: next, total: zero}]);
  const [rent, power] = table.rows;
  const rentOf = month => ({months: one(month), starts: true, status: {kind: 'registered', record: `billing_1_${month}`, amount: yen(1200)}});
  assert.deepEqual(rent, {rule: '1', title: '家賃', payer: '利用者1', interval: 1,
    cells: [null, null, null, rentOf(last), rentOf(now), {months: one(next), starts: true, status: {kind: 'scheduled', day: `${next}-01`, automatic: true}}],
    last: {months: one(last), amount: yen(1200), same: true}});
  assert.deepEqual([power.interval, power.cells.slice(0, 5), power.last],
    [2, [null, null, null, {...waiting, starts: true}, {...waiting, starts: false}], null]);
  assert.deepEqual((await read('/api/ledger')).waiting, [{rule: '2', title: '電気代', months: bill}]);

  // 今月の予定時刻の前なら、次の予定は今月の回になる。
  const upcoming = Date.now() < Date.parse(`${now}-01T09:00:00Z`) ? now : next;
  const shares = amount => ['利用者1', '利用者2'].map(name => ({name, amount, ratio: null}));
  const {occurrences, ...rule} = await read('/api/recurring/rule?rule=1');
  assert.deepEqual(rule, {number: 'R-1', title: '家賃', interval: 1, ending: null,
    terms: {automatic: true, payer: '利用者1', amount: yen(1200), split: 'equal', shares: shares(yen(600)), memo: ''},
    first: {months: one(last), day: `${last}-01`}, next: {months: one(upcoming), day: `${upcoming}-01`}});
  assert.deepEqual(occurrences.map(o => o.months.first), [now, last]);

  const path = `/api/recurring/occurrence?rule=2&month=${last}`;
  const detail = {title: '電気代', months: bill, day: `${last}-01`, status: {kind: 'waiting'}, skip: null, cancelled: null, occurrences: [],
    terms: {automatic: false, payer: '利用者1', amount: null, split: 'equal', shares: shares(null), memo: ''}};
  // その回でできる操作（entry）は、web-recurring.test.mjs で確かめる。
  const {entry: _, ...shown} = await read(path);
  assert.deepEqual(shown, detail);
  // 会計メンバーでない人が操作しても、Discord の名前で出す。
  const guest = '100000000000000088';
  f.profiles.set(guest, {nick: 'みなと', user: {id: guest, username: 'minato'}});
  const byGuest = {member: {user: {id: guest}}, message: {...billingOwned, interaction_metadata: {user: {id: guest}}}};
  const clicked = async id => (await f.settled(billingEnvelope(3, {component_type: 2, custom_id: id}, byGuest))).screen;
  await clicked(button(await clicked(`v1:b:skip:2:${last}`), '請求なしにする'));
  const {skip, entry: __, ...skipped} = await read(path);
  assert.deepEqual({...skipped, skip: null}, {...detail, status: {kind: 'noCharge'}});
  assert.deepEqual([skip.actor, skip.at.day], [{kind: 'named', name: 'みなと'}, today()]);
  assert.deepEqual((await read('/api/ledger')).waiting, []);

  // WebUI で「今回は請求がなかった」として取り消すと、その回も請求なしになる。
  const {seen, recurring, reasons} = await read(`/api/expense/change?id=billing_1_${last}`);
  assert.deepEqual([recurring, reasons.includes('noCharge')], [true, true]);
  await read('/api/expense/cancel', 200, {operation: 'AAAAAAAAAAAAAAAAAAAAAA', seen, reason: 'noCharge', text: ''});
  assert.deepEqual((await read(`/api/recurring/occurrence?rule=1&month=${last}`)).status, {kind: 'noCharge'});
});
