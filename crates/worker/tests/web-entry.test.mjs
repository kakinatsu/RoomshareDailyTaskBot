import assert from 'node:assert/strict';
import {randomBytes} from 'node:crypto';
import test from 'node:test';
import {browser} from './web-browser.mjs';
import {actor, button, envelope, fixture, guild, messageText, owned} from './worker-fixture.mjs';

const yen = (whole, sign = 'plus') => ({sign, whole: String(whole), fraction: null});
const zero = yen(0, 'zero');
const PATH = '/api/expense';
const newOperation = () => randomBytes(16).toString('base64url');

const signIn = async (f, who) => browser(await f.click('v1:w:link', {message: undefined, ...(who && {member: {user: {id: who}}})}), f.url);
const balances = result => result.balances.map(({amount}) => amount);
const count = (f, table) => f.db.prepare(`SELECT COUNT(*) n FROM ${table}`).first('n');

/** ログインして、900円を3人で均等に分ける立替を入力したところ。 */
async function entering(t, bindings) {
  const f = await fixture(t, {WEB_UI: 'open', ...bindings});
  const ask = await signIn(f);
  const {membersVersion, input} = await ask('/api/expense/new');
  input.terms.title = '食材';
  input.terms.amount = '900';
  return {f, ask, request: {operation: newOperation(), membersVersion, input}};
}

test('WebUI で立替を登録すると、Discord に投稿し、台帳と貸し借りに入る', async t => {
  const {f, ask, request} = await entering(t);
  const {terms} = request.input;
  assert.deepEqual(terms.shares.map(s => s.member), ['M-1', 'M-2', 'M-3']);
  const after = [yen(600), yen(300, 'minus'), yen(300, 'minus')];
  const preview = await ask('/api/expense/preview', 200, request.input);
  assert.equal(preview.problem, null);
  assert.deepEqual(preview.rows.map(r => [r.share, r.after]), after.map(balance => [yen(300), balance]));
  assert.equal(await count(f, 'ledger_events'), 0, '計算だけでは記録しない');

  const result = await ask(PATH, 200, request);
  assert.equal(result.posted, true);
  assert.deepEqual(balances(result), after);
  assert.deepEqual([result.line.item.title, result.line.item.payer, result.line.item.amount], ['食材', '利用者1', yen(900)]);
  assert.equal(f.posts.length, 1);
  assert.match(messageText(f.posts[0]), /食材/);
  assert.deepEqual(result.line, (await ask('/api/ledger')).months[0].rows[0]);
  const detail = await ask(`/api/record?id=${result.line.item.record}`);
  assert.equal(detail.content.title, '食材');

  // Discord からも、同じ記録を訂正できる。
  const act = async id => (await f.settled(envelope(3, {component_type: 2, custom_id: id}, {message: owned}))).screen;
  const {screen} = await f.fill(await act(`v1:r:change:${result.line.item.record}:correct`), {amount: '1200'});
  await act(button(screen, 'この内容で訂正'));
  assert.deepEqual((await ask('/api/ledger')).balances.map(b => b.amount), [yen(800), yen(400, 'minus'), yen(400, 'minus')]);
  const [past] = await ask(`/api/expense/past?${new URLSearchParams({title: '食'})}`);
  assert.deepEqual(past.terms, {...terms, amount: '1200'});
});

test('同じ操作は、送り直しても同時に届いても1件だけ記録し、内容が違えば断る', async t => {
  const {f, ask, request} = await entering(t);
  const results = await Promise.all([ask(PATH, 200, request), ask(PATH, 200, request)]);
  results.push(await ask(PATH, 200, request));
  assert.equal(new Set(results.map(r => r.line.item.record)).size, 1);
  assert.deepEqual(balances(results[2]), [yen(600), yen(300, 'minus'), yen(300, 'minus')]);
  const other = structuredClone(request);
  other.input.terms.amount = '901';
  assert.equal(await ask(PATH, 409, other), 'alreadyUsed');
  const someone = await signIn(f, '100000000000000008');
  assert.equal(await someone(PATH, 409, request), 'alreadyUsed', 'ほかの人の操作は使えない');
  assert.equal(await count(f, 'ledger_events'), 1);
  assert.equal(f.posts.length, 1);
});

test('別の立替が先に入っても登録し、会計メンバーが変わったら登録しない', async t => {
  const {f, ask, request} = await entering(t);
  const operations = [1, 2, 3].map(() => ({...request, operation: newOperation()}));
  await Promise.all(operations.map(each => ask(PATH, 200, each)));
  assert.equal(await count(f, 'ledger_events'), 3);

  await f.db.prepare("INSERT INTO accounting_member_changes(guild,roster_version,request,actor,kind,member_no,old_name,new_name,at) VALUES(?,1,'1',?,'rename',2,'利用者2','ふたりめ',0)").bind(guild, actor).run();
  assert.equal(await ask(PATH, 409, request), 'membersChanged');
  assert.equal(await count(f, 'ledger_events'), 3);
  assert.equal((await ask(PATH, 200, operations[0])).line.item.record, operations[0].operation, '記録済みの操作は、同じ結果を返す');
  const {membersVersion} = await ask('/api/expense/new');
  await ask(PATH, 200, {...request, operation: newOperation(), membersVersion});
  assert.equal(await count(f, 'ledger_events'), 4);
});

test('Bot が投稿できなければ登録せず、投稿だけ失敗したら登録は残して後で送る', async t => {
  const {f, ask, request} = await entering(t);
  f.fault.rolePermissions = '0';
  assert.equal(await ask(PATH, 409, request), 'cannotPost');
  assert.equal(await count(f, 'ledger_events'), 0);
  assert.equal(await count(f, 'accounting_confirmations'), 0);

  delete f.fault.rolePermissions;
  f.fault.postStatus = 500;
  const result = await ask(PATH, 200, request);
  assert.equal(result.posted, false);
  assert.equal(await count(f, 'ledger_events'), 1);
  assert.deepEqual(balances(result)[0], yen(600));
});

test('入力が規則に合わなければ登録せず、Discord の下書きには触れない', async t => {
  const {f, ask, request} = await entering(t);
  await f.fill(await f.prepare(), {title: '書きかけ', amount: '100'});
  const draft = await f.active();
  const wrong = structuredClone(request);
  wrong.input.terms.amount = '0';
  assert.equal(await ask(PATH, 409, wrong), 'input');
  await ask(PATH, 400, {...request, operation: 'billing:1:2026-12'});
  await ask(PATH, 400, '');
  assert.equal(await count(f, 'ledger_events'), 0);
  await ask(PATH, 200, request);
  assert.deepEqual(await f.active(), draft);
});

/** 900円の立替を登録し、訂正・取消する画面を開いたところ。 */
async function changing(t) {
  const {f, ask, request} = await entering(t);
  const {line} = await ask(PATH, 200, request);
  const open = () => ask(`${PATH}/change?id=${line.item.record}`);
  return {f, ask, open, record: line.item.record, request, shown: await open()};
}
const corrected = ({seen, input}, amount, reason = '') =>
  ({operation: newOperation(), seen, input: {...input, terms: {...input.terms, amount}}, reason});

test('WebUI で訂正し取り消すと、元の投稿に返信し、変更の記録に残る', async t => {
  const {f, ask, open, record, request, shown} = await changing(t);
  assert.deepEqual(shown.input, request.input);
  assert.deepEqual([shown.recurring, shown.seen.settled, shown.reasons], [false, false, ['mistake', 'fullRefund', 'other']]);
  const {rows, problem} = await ask(`${PATH}/correct/preview`, 200, {record, input: corrected(shown, '1200').input});
  assert.equal(problem, null);
  assert.deepEqual([rows[0].before, rows[0].after], [yen(600), yen(800)]);
  assert.equal((await ask(`${PATH}/correct/preview`, 200, {record, input: shown.input})).problem, 'unchanged');

  const correction = corrected(shown, '1200', '打ち間違い');
  const result = await ask(`${PATH}/correct`, 200, correction);
  assert.deepEqual([result.posted, balances(result)[0]], [true, yen(800)]);
  assert.deepEqual(await ask(`${PATH}/correct`, 200, correction), result, '送り直しても1回だけ');
  const other = {...correction, reason: '別の理由'};
  assert.equal(await ask(`${PATH}/correct`, 409, other), 'alreadyUsed', '同じ ID で違う内容は断る');
  assert.equal(f.posts.length, 2);
  assert.ok(f.posts[1].message_reference, '元の投稿への返信');
  assert.match(messageText(f.posts[1]), /打ち間違い/);

  const after = await open();
  assert.deepEqual(after.cancelled.map(c => c.after.sign), ['zero', 'zero', 'zero']);
  const cancel = {operation: newOperation(), seen: after.seen, reason: 'other', text: ' '};
  assert.equal(await ask(`${PATH}/cancel`, 409, cancel), 'input', '「その他」には説明が要る');
  const done = await ask(`${PATH}/cancel`, 200, {...cancel, reason: 'mistake'});
  assert.equal(done.line.item.cancelled, true);
  assert.deepEqual(balances(done)[0], zero);
  const {steps} = await ask(`/api/record?id=${record}`);
  assert.deepEqual(steps.map(s => [s.action, s.reason]), [
    ['registered', null],
    ['corrected', {choice: null, text: '打ち間違い'}],
    ['cancelled', {choice: 'mistake', text: '誤登録'}],
  ]);
  assert.equal(await count(f, 'ledger_events'), 3);
  await ask(`${PATH}/change?id=${record}`, 404);
});

test('見ている間に立替が変わるか精算に入ったら、訂正も取消もせず、断る', async t => {
  const {f, ask, open, shown} = await changing(t);
  const cancel = seen => ({operation: newOperation(), seen, reason: 'fullRefund', text: ''});
  await ask(`${PATH}/correct`, 200, corrected(shown, '1200'));
  assert.equal(await ask(`${PATH}/correct`, 409, corrected(shown, '1500')), 'recordChanged');
  assert.equal(await ask(`${PATH}/cancel`, 409, cancel(shown.seen)), 'recordChanged');

  const again = await open();
  const act = async id => (await f.settled(envelope(3, {component_type: 2, custom_id: id}, {message: owned}))).screen;
  await act(button(await act(button(await act('v1:e:balances'), '精算案を見る')), 'この案で精算を確定'));
  const before = await count(f, 'ledger_events');
  assert.equal(await ask(`${PATH}/correct`, 409, corrected(again, '1500')), 'recordChanged');
  assert.equal(await count(f, 'ledger_events'), before);

  const settled = await open();
  const rename = "INSERT INTO accounting_member_changes(guild,roster_version,request,actor,kind,member_no,old_name,new_name,at) VALUES(?,1,'1',?,'rename',2,'利用者2','ふたりめ',0)";
  await f.db.prepare(rename).bind(guild, actor).run();
  assert.equal(await ask(`${PATH}/cancel`, 409, cancel(settled.seen)), 'membersChanged');
  settled.seen = (await open()).seen;
  assert.equal(settled.seen.settled, true);
  await act(button((await f.fill(await act('v1:r:adjust'), {amount: '100', increase: ['M-2'], decrease: ['M-1'], adjustment_reason: '補正'})).screen, 'この内容で登録'));
  const adjustment = (await f.events()).at(-1);
  await ask(`${PATH}/change?id=${adjustment.record}`, 404);
  const mistaken = {...cancel({...settled.seen, record: adjustment.record, version: adjustment.seq, settled: false}), reason: 'mistake'};
  assert.equal(await ask(`${PATH}/cancel`, 409, mistaken), 'input', '残高調整は、立替として取り消せない');
  const both = await Promise.allSettled([1, 2].map(() => ask(`${PATH}/cancel`, 200, cancel(settled.seen))));
  assert.deepEqual(both.map(b => b.status).sort(), ['fulfilled', 'rejected'], '同時の取消は1回だけ成立する');
  assert.equal(await count(f, 'ledger_events'), before + 2);
  const {balances: now} = await ask('/api/ledger');
  assert.deepEqual(now.map(b => b.amount), [yen(900, 'minus'), yen(500), yen(400)], '差額は次の精算に入る');
});
