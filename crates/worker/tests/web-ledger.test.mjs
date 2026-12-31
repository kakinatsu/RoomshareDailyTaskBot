import assert from 'node:assert/strict';
import test from 'node:test';
import {button, envelope, fixture, owned} from './worker-fixture.mjs';

const today = () => new Date(Date.now() + 9 * 3_600_000).toISOString().slice(0, 10);
const yen = (whole, sign = 'plus') => ({sign, whole: String(whole), fraction: null});
const part = (whole, numerator, denominator, sign = 'plus') => ({sign, whole: String(whole), fraction: {numerator, denominator}});
const zero = yen(0, 'zero');
const me = {kind: 'named', name: '利用者1'};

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

  const link = await f.click('v1:w:link', {message: undefined});
  const key = new URL(link.data.components[0].components[0].url).hash.slice(1);
  const login = await fetch(new URL('/api/login', f.url), {method: 'POST', headers: {Origin: new URL(f.url).origin}, body: key});
  const Cookie = login.headers.get('Set-Cookie').split(';')[0];
  const read = async path => {
    const response = await fetch(new URL(path, f.url), {headers: {Cookie}});
    assert.equal(response.status, 200, path);
    assert.equal(response.headers.get('Content-Type'), 'application/json; charset=utf-8');
    assert.equal(response.headers.get('Cache-Control'), 'no-store');
    return response.json();
  };
  return {f, read, food, goods, adjustment};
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
    months: [{month: day.slice(0, 7), total: yen(1000), rows: [adjustmentLine, settlement, goodsLine, foodLine]}],
    found: null,
  });
  assert.deepEqual(await read(`/api/ledger?${new URLSearchParams({kind: 'other', from: day})}`), {
    balances,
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
