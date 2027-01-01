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
  assert.deepEqual(preview.rows.map(r => [r.share, r.balance]), after.map(balance => [yen(300), balance]));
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
