import assert from 'node:assert/strict';
import test from 'node:test';
import {BEFORE_FIRST_RUN,fixture, envelope, button, owned} from './billing-worker-fixture.mjs';

const responseId = '900000000000000001';
const act = async (f, id) => (await f.settled(envelope(3,
  {component_type: 2, custom_id: id}, {message: owned}))).screen;
async function press(f, screen, label) {
  const id = button(screen, label);
  assert.ok(id, JSON.stringify(screen));
  return act(f, id);
}
async function createRule(f, kind) {
  const schedule = await f.fill(await act(f, `v1:b:${kind}`), {
    title: '家賃', amount: '1200', interval: '1', first_month: '2026-11', first_run: '2026-11-25',
  });
  const confirmation = await f.fill(schedule.screen, {participants: ['M-1', 'M-2']});
  return f.at(BEFORE_FIRST_RUN,()=>press(f, confirmation.screen, '作成する'));
}
async function tick(f, time = Date.parse('2026-11-25T09:00:00Z')) {
  const result = await (await f.mf.getWorker()).scheduled({
    cron: '0 * * * *', scheduledTime: time,
  });
  assert.deepEqual(result, {outcome: 'ok', noRetry: false});
}
const rows = async (f, sql) => (await f.db.prepare(sql).all()).results;

for (const status of [403, 500]) {
  test(`作成通知が${status}で識別子を返したら_失敗と応答IDを保存する`, async t => {
    const f = await fixture(t);
    f.fault.postStatus = status;
    f.fault.postResponse = {id: responseId};
    await createRule(f, 'fixed');
    assert.deepEqual(await rows(f, 'SELECT status,message_id FROM billing_rule_posts'),
      [{status: 'failed', message_id: responseId}]);
  });

  test(`登録依頼の新規投稿が${status}で識別子を返したら_失敗と応答IDを保存する`, async t => {
    const f = await fixture(t);
    await createRule(f, 'variable');
    f.fault.postStatus = status;
    f.fault.postResponse = {id: responseId};
    await tick(f);
    assert.deepEqual(await rows(f, 'SELECT status,message_id FROM billing_requests'),
      [{status: 'failed', message_id: responseId}]);
  });

  test(`記録の投稿が${status}で識別子を返しても_失敗だけを保存する`, async t => {
    const f = await fixture(t);
    const {screen} = await f.fill(await f.prepare());
    f.fault.postStatus = status;
    f.fault.postResponse = {id: responseId};
    await press(f, screen, 'この内容で登録');
    assert.deepEqual(await rows(f, 'SELECT status,message_id FROM ledger_posts'),
      [{status: 'failed', message_id: null}]);
  });

  test(`終了通知が${status}で識別子を返しても_失敗だけを保存する`, async t => {
    const f = await fixture(t);
    await createRule(f, 'fixed');
    const {screen} = await f.fill(await act(f, 'v1:b:end:1'), {last_month: '2026-11'});
    f.fault.postStatus = status;
    f.fault.postResponse = {id: responseId};
    await press(f, screen, 'この対象月までで終了');
    assert.deepEqual(await rows(f, 'SELECT status,message_id FROM billing_rule_ending_posts'),
      [{status: 'failed', message_id: null}]);
  });

  test(`登録依頼の結果更新が${status}で別の識別子を返しても_元の投稿IDを保つ`, async t => {
    const f = await fixture(t);
    await createRule(f, 'variable');
    await tick(f);
    const [original] = await rows(f, 'SELECT message_id FROM billing_requests');
    const {screen} = await f.fill(await act(f, 'v1:b:register:1:2026-11'), {amount: '1200'});
    f.fault.requestEditStatus = status;
    f.fault.requestEditResponse = {id: responseId};
    await press(f, screen, 'この内容で登録');
    assert.deepEqual(await rows(f, 'SELECT status,result_status,message_id FROM billing_requests'),
      [{status: 'sent', result_status: 'failed', message_id: original.message_id}]);
  });
}

for (const {name, status, response, expected} of [
  {name: '200で投稿IDがあれば_送信済みと投稿IDを保存する', status: 200, response: {id: responseId}, expected: {status: 'sent', message_id: responseId}},
  {name: '200でも投稿IDがなければ_失敗だけを保存する', status: 200, response: {}, expected: {status: 'failed', message_id: null}},
  {name: '201で識別子を返しても_失敗だけを保存する', status: 201, response: {id: responseId}, expected: {status: 'failed', message_id: null}},
  {name: '403で識別子を返しても_失敗だけを保存する', status: 403, response: {id: responseId}, expected: {status: 'failed', message_id: null}},
  {name: '500で識別子を返しても_失敗だけを保存する', status: 500, response: {id: responseId}, expected: {status: 'failed', message_id: null}},
]) {
  test(`精算の投稿が${name}`, async t => {
    const f = await fixture(t);
    const {screen} = await f.fill(await f.prepare());
    await press(f, screen, 'この内容で登録');
    const plan = await act(f, 'v1:s:new');
    f.fault.postStatus = status;
    f.fault.postResponse = response;
    await press(f, plan, 'この案で精算を確定');
    assert.deepEqual(await rows(f, `SELECT p.status,p.message_id FROM ledger_posts p
      JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.kind='settlement_confirmed'`),
      [expected]);
  });
}

const settlementPost = f => rows(f, `SELECT p.status,p.message_id FROM ledger_posts p
  JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.kind='settlement_confirmed'`);

test('精算の投稿が届いて応答だけ間に合わなければ_同じnonceで送り直して前の投稿を受け取る', async t => {
  const f = await fixture(t);
  const {screen} = await f.fill(await f.prepare());
  await press(f, screen, 'この内容で登録');
  const plan = await act(f, 'v1:s:new');
  const before = f.posts.length;
  f.fault.postReplyDelayMs = 2500;
  assert.match(JSON.stringify(await press(f, plan, 'この案で精算を確定')), /S-1/);
  assert.equal(f.posts.length, before + 1);
  assert.deepEqual(await settlementPost(f), [{status: 'sent', message_id: [...f.messages.keys()].at(-1)}]);
});

test('精算の投稿に応答がないままなら_精算は確定し_すぐには送り直さず_1時間後の定時処理で投稿する', async t => {
  const f = await fixture(t);
  const {screen} = await f.fill(await f.prepare());
  await press(f, screen, 'この内容で登録');
  const plan = await act(f, 'v1:s:new');
  const before = f.posts.length;
  f.fault.noAnswer = true;
  assert.match(JSON.stringify(await press(f, plan, 'この案で精算を確定')), /精算は確定しています/);
  await press(f, plan, 'この案で精算を確定');
  assert.equal(f.posts.length, before);
  assert.deepEqual(await settlementPost(f), [{status: 'sending', message_id: null}]);
  f.fault.noAnswer = false;
  for (const hours of [1, 2]) await tick(f, Date.now() + hours * 3600000);
  assert.equal(f.posts.length, before + 1);
  assert.equal(f.posts.at(-1).content, '-# 遅れて投稿');
  assert.equal((await settlementPost(f))[0].status, 'sent');
});

test('確定済みの精算は_投稿先の設定が誤っている間は投稿待ちのまま残り_直して開き直すと1回だけ投稿する', async t => {
  const f = await fixture(t);
  const configure = async settings => (await f.mf.getWorker()).fetch('http://test/__test/settings',
    {method: 'POST', body: JSON.stringify(settings)});
  const settlementPost = () => rows(f, `SELECT p.status FROM ledger_posts p
    JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.kind='settlement_confirmed'`);
  const {screen} = await f.fill(await f.prepare());
  await press(f, screen, 'この内容で登録');
  const plan = await act(f, 'v1:s:new');
  await press(f, plan, 'この案で精算を確定');
  // 確定の直後に処理が途切れ、投稿だけが残った状態にする。
  await f.db.prepare(`UPDATE ledger_posts SET status='pending',message_id=NULL
    WHERE seq=(SELECT seq FROM ledger_events WHERE kind='settlement_confirmed')`).run();
  const before = f.posts.length;
  for (const settings of [{ACCOUNTING_CHANNEL_ID: 'invalid'}, {DISCORD_BOT_TOKEN: null}]) {
    await configure(settings);
    await press(f, plan, 'この案で精算を確定');
    assert.deepEqual(await settlementPost(), [{status: 'pending'}]);
    assert.equal(f.posts.length, before);
  }
  await configure({});
  for (let i = 0; i < 2; i++) await press(f, plan, 'この案で精算を確定');
  // 投稿済みなら、設定が誤っていても精算の結果を見られる。
  await configure({ACCOUNTING_CHANNEL_ID: 'invalid'});
  assert.match(JSON.stringify(await press(f, plan, 'この案で精算を確定')), /S-1/);
  assert.deepEqual(await settlementPost(), [{status: 'sent'}]);
  assert.equal(f.posts.length, before + 1);
});
