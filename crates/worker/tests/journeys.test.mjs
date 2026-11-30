import assert from 'node:assert/strict';
import {messageText} from './worker-fixture.mjs';
import test from 'node:test';
import {fixture as accountingFixture, envelope, button, owned, actor} from './worker-fixture.mjs';
import {fixture as taskFixture, event as taskEvent, click, other} from './task-worker-fixture.mjs';

const view = screen => ({
  content: messageText(screen),
  buttons: (screen.components ?? []).flatMap(r => r.components).map(b => ({
    label: b.label, kind: b.custom_id.split(':').slice(0, b.custom_id.startsWith('v1:o:') ? 2 : 3).join(':'),
  })),
});
function screenIs(screen, text, buttons = [], absent = []) {
  const actual = view(screen);
  for (const part of text) assert.ok(actual.content.includes(part), JSON.stringify(actual));
  for (const [label, kind] of buttons) assert.ok(actual.buttons.some(b => b.label === label && b.kind === kind), JSON.stringify(actual));
  for (const label of absent) assert.ok(actual.buttons.every(b => b.label !== label), JSON.stringify(actual));
}
function replayView(screen, renewedPlan = null) {
  return {
    content: messageText(screen),
    buttons: (screen.components ?? []).flatMap(r => r.components).map(b => ({
      label: b.label,
      // Form launch/reason controls are reissued; record, confirmation and task IDs stay fixed.
      id: b.custom_id.startsWith('v1:o:') ? 'v1:o:<form-session>'
        : b.custom_id.startsWith('v1:e:cancel_pick:') ? 'v1:e:cancel_pick:<reason-session>'
        : b.custom_id.split(':').map(part => part === renewedPlan ? '<new-plan>' : part).join(':'),
    })),
  };
}
function sameScreen(screen, planButton) {
  const planId = planButton && button(screen, planButton).split(':').at(-1);
  const expected = replayView(screen, planId);
  return actual => assert.deepEqual(replayView(actual,
    planButton ? button(actual, planButton)?.split(':').at(-1) : null), expected);
}
async function snapshot(f, tables) {
  return {
    rows: Object.fromEntries(await Promise.all(tables.map(async table =>
      [table, (await f.db.prepare(`SELECT * FROM ${table} ORDER BY rowid`).all()).results]))),
    messages: [...f.messages.values()].map(m => structuredClone(m)),
    writes: f.requests.filter(r => ['POST', 'PATCH', 'DELETE'].includes(r.method) && r.path.startsWith('/api/v10/channels/')),
  };
}
// Replay the identical delivery and press the same control with a fresh Interaction ID.
// Form sessions and uncommitted settlement proposals may be refreshed;
// committed business rows and public writes must stay fixed.
async function replay(f, tables, e, settled, [sameDelivery, freshInteraction]) {
  const before = await snapshot(f, tables);
  const fresh = envelope(e.type, e.data);
  for (const [again, check] of [[e, sameDelivery], [{...e, id: fresh.id, token: fresh.token}, freshInteraction]]) {
    const screen = await settled(again);
    check(screen);
    assert.deepEqual(await snapshot(f, tables), before);
  }
}
const accountingTables = ['accounting_members', 'accounting_member_changes',
  'ledger_records', 'ledger_events', 'expense_versions', 'expense_people', 'expense_shares',
  'adjustment_versions', 'record_changes', 'ledger_posts', 'settlements', 'settlement_assignments'];
const taskTables = ['tasks', 'task_versions', 'task_assignees', 'task_events', 'task_posts'];

test('三人の会計を登録から訂正・取消・調整・精算まで続けて操作し_再送しても記録と投稿は増えず_全員の残高が0円になり履歴に全操作が新しい順で残る', async t => {
  const f = await accountingFixture(t, {}, {seedMembers: false});
  const settled = async e => (await f.settled(e)).screen;
  const act = async id => {
    assert.ok(id);
    const e = envelope(3, {component_type: 2, custom_id: id}, {message: owned});
    const screen = await settled(e);
    const check = sameScreen(screen, id === 'v1:s:new' ? 'この案で精算を確定' : undefined);
    await replay(f, accountingTables, e, settled, [check, check]);
    return screen;
  };
  const fill = async (screen, values, label) => {
    const result = await f.fill(screen, values, label);
    const check = sameScreen(result.screen);
    await replay(f, accountingTables, result.event, settled, [check, check]);
    return result.screen;
  };
  const rows = async (sql, ...values) => (await f.db.prepare(sql).bind(...values).all()).results;
  const expectedEvents = [];
  async function recorded(kind, id, postParts) {
    expectedEvents.push([expectedEvents.length + 1, kind, id]);
    assert.deepEqual((await f.events()).map(e => [e.seq, e.kind, JSON.parse(e.body).id]), expectedEvents);
    assert.equal(f.posts.length, expectedEvents.length);
    screenIs(f.posts.at(-1), postParts, [['詳細', kind === 'settlement_confirmed' ? 'v1:s:result' : 'v1:e:detail']]);
    assert.deepEqual(f.posts.at(-1).allowed_mentions,
      {expense_corrected: {parse: [], replied_user: false}, expense_cancelled: {parse: [], replied_user: false}}[kind] ?? {parse: []});
    assert.deepEqual(await rows('SELECT seq,status FROM ledger_posts ORDER BY seq'), expectedEvents.map(([seq]) => ({seq, status: 'sent'})));
  }

  for (const [i, user] of [actor, '100000000000000008', '100000000000000009'].entries()) {
    f.profiles.set(user, {nick: null, user: {id: user, username: `user${i + 1}`, global_name: `同居人${i + 1}`}});
    const e = envelope(2, {name: 'member-join', type: 1, options: [{name: 'user', type: 6, value: user}]});
    screenIs(await settled(e), [`同居人${i + 1}（M-${i + 1}）`, '登録しました']);
    await replay(f, accountingTables, e, settled, [
      screen => assert.deepEqual(replayView(screen), {content: `この指示は処理済みです。今の状態：同居人${i + 1}（M-${i + 1}）`, buttons: []}),
      screen => assert.deepEqual(replayView(screen), {content: `同居人${i + 1}（M-${i + 1}）は、すでに参加中です。変更していません。`, buttons: []}),
    ]);
    assert.deepEqual(await rows('SELECT member_no,name,discord_user_id,active FROM accounting_members ORDER BY member_no'),
      [actor, '100000000000000008', '100000000000000009'].slice(0, i + 1).map((discord_user_id, j) => ({member_no: j + 1, name: `同居人${j + 1}`, discord_user_id, active: 1})));
    assert.equal((await rows('SELECT * FROM accounting_member_changes')).length, i + 1);
    assert.equal(f.posts.length, 0);
  }

  let confirmation = await fill(await f.prepare(), {title: '食材', amount: '900', payer: ['M-1'], participants: ['M-1', 'M-2', 'M-3'], split: ['equal']});
  screenIs(confirmation, ['食材', '900円', '同居人1', '300円'], [['この内容で登録', 'v1:u:confirm']]);
  screenIs(await act(button(confirmation, 'この内容で登録')), ['**食材**（900円）', '登録']);
  await recorded('expense_registered', 'E-1', ['食材　900円', '**同居人1**　300円（**＋600円**）', '**同居人2**　300円（**−300円**）', '**同居人3**　300円（**−300円**）']);

  let basic = await fill(await f.prepare(), {title: '日用品', amount: '600', payer: ['M-2'], participants: ['M-1', 'M-2', 'M-3'], split: ['ratio']});
  screenIs(basic, ['日用品'], [['比率を入力', 'v1:o']], ['この内容で登録']);
  confirmation = await fill(basic, {share0: '1', share1: '2', share2: '3'}, '比率を入力');
  screenIs(confirmation, ['100円', '200円', '300円'], [['この内容で登録', 'v1:u:confirm']]);
  screenIs(await act(button(confirmation, 'この内容で登録')), ['**日用品**（600円）', '登録']);
  await recorded('expense_registered', 'E-2', ['日用品　600円', '**同居人1**　100円（**−100円**）', '**同居人2**　200円（**＋400円**）', '**同居人3**　300円（**−300円**）']);

  basic = await fill(await f.prepare(), {title: '共同備品', amount: '500', payer: ['M-3'], participants: ['M-1', 'M-2', 'M-3'], split: ['amounts']});
  screenIs(basic, ['共同備品'], [['個別金額を入力', 'v1:o']], ['この内容で登録']);
  confirmation = await fill(basic, {share0: '0', share1: '200', share2: '300'}, '個別金額を入力');
  screenIs(confirmation, ['**同居人1**　0円', '200円', '300円']);
  screenIs(await act(button(confirmation, 'この内容で登録')), ['**共同備品**（500円）', '登録']);
  await recorded('expense_registered', 'E-3', ['共同備品　500円', '**同居人1**　0円（**＋0円**）', '**同居人2**　200円（**−200円**）', '**同居人3**　300円（**＋200円**）']);
  assert.deepEqual(await rows('SELECT member,amount,share_n,share_d FROM expense_shares WHERE amount IS NOT NULL ORDER BY position'), [
    {member: 1, amount: '0', share_n: '0', share_d: '1'}, {member: 2, amount: '200', share_n: '200', share_d: '1'}, {member: 3, amount: '300', share_n: '300', share_d: '1'},
  ]);
  assert.deepEqual(await rows('SELECT title,amount,payer,split FROM expense_versions ORDER BY rowid'), [
    {title: '食材', amount: '900', payer: 1, split: 'equal'}, {title: '日用品', amount: '600', payer: 2, split: 'ratio'}, {title: '共同備品', amount: '500', payer: 3, split: 'amounts'},
  ]);
  assert.deepEqual(await rows('SELECT member,weight_n,weight_d,share_n,share_d FROM expense_shares WHERE weight_n IS NOT NULL ORDER BY position'),
    [1, 2, 3].map(member => ({member, weight_n: String(member), weight_d: '1', share_n: String(member * 100), share_d: '1'})));

  const [first, second] = await f.events();
  confirmation = await fill(await act(`v1:r:change:${first.record}:correct`), {amount: '1200'});
  screenIs(confirmation, ['900円', '1,200円'], [['この内容で訂正', 'v1:u:confirm']]);
  screenIs(await act(button(confirmation, 'この内容で訂正')), ['**食材**（1,200円）', '訂正']);
  await recorded('expense_corrected', 'E-1', ['訂正：食材', '金額：900円 → 1,200円', '同居人1：＋200円', '同居人2：−100円', '同居人3：−100円']);
  assert.equal((await rows('SELECT amount FROM expense_versions ORDER BY rowid')).at(-1).amount, '1200');
  assert.equal((await rows('SELECT previous_seq FROM record_changes ORDER BY rowid')).at(-1).previous_seq, 1);
  assert.equal(f.posts.at(-1).message_reference.message_id, [...f.messages.keys()][0]);

  const reasons = await act(`v1:r:change:${second.record}:cancel`);
  screenIs(reasons, ['取消'], [['誤登録', 'v1:e:cancel_pick']]);
  confirmation = await act(button(reasons, '誤登録'));
  screenIs(confirmation, ['取消確認', '誤登録', '600円'], [['この明細を取り消す', 'v1:u:confirm']]);
  screenIs(await act(button(confirmation, 'この明細を取り消す')), ['**日用品**（600円）', '取消']);
  await recorded('expense_cancelled', 'E-2', ['❌ 取消：日用品', '600円', '誤登録', '同居人1：＋100円', '同居人2：−400円', '同居人3：＋300円']);
  assert.equal(f.posts.at(-1).message_reference.message_id, [...f.messages.keys()][1]);
  assert.deepEqual((await rows('SELECT previous_seq,reason_preset FROM record_changes ORDER BY rowid')).at(-1), {previous_seq: 2, reason_preset: 'mistake'});

  confirmation = await fill(await act('v1:r:adjust'), {amount: '100', increase: ['M-2'], decrease: ['M-1'], adjustment_reason: '現金分の補正'});
  screenIs(confirmation, ['100円', '現金分の補正', '同居人2', '同居人1'], [['この内容で登録', 'v1:u:confirm']]);
  screenIs(await act(button(confirmation, 'この内容で登録')), ['**残高調整**（100円）', '登録']);
  await recorded('adjustment_registered', 'A-1', ['残高調整　100円', '現金分の補正', '残高を増やす人（＋）：同居人2', '残高を減らす人（−）：同居人1', '金額：100円']);
  assert.deepEqual(await rows('SELECT increase,decrease,amount,reason FROM adjustment_versions'), [{increase: 2, decrease: 1, amount: '100', reason: '現金分の補正'}]);

  const balances = await act('v1:e:balances');
  screenIs(balances, ['**同居人1**　**＋700円**', '**同居人2**　**−500円**', '**同居人3**　**−200円**'], [['精算案を見る', 'v1:s:new']]);
  const plan = await act(button(balances, '精算案を見る'));
  screenIs(plan, ['700円', '500円', '200円', '同居人1', '同居人2', '同居人3'], [['この案で精算を確定', 'v1:s:confirm'], ['対象を確認', 'v1:s:targets']]);
  assert.deepEqual(messageText(plan).split('\n').filter(line => line.includes(' → ')), [
    '> **同居人2 → 同居人1　500円**',
    '> **同居人3 → 同居人1　200円**',
  ]);
  const planId = button(plan, 'この案で精算を確定').split(':').at(-1);
  assert.deepEqual(await rows('SELECT sender,receiver,amount FROM plan_transfers WHERE plan=? ORDER BY position', planId), [{sender: 2, receiver: 1, amount: '500'}, {sender: 3, receiver: 1, amount: '200'}]);
  screenIs(await act(button(plan, 'この案で精算を確定')), ['✅ 精算確定', 'ID: S-1']);
  await recorded('settlement_confirmed', 'S-1', ['✅ 精算確定', '同居人2 → 同居人1　500円', '同居人3 → 同居人1　200円']);
  assert.deepEqual(await rows('SELECT seq,settlement FROM settlement_assignments ORDER BY seq'), [1, 2, 3, 4, 5, 6].map(seq => ({seq, settlement: 1})));
  assert.deepEqual(await rows('SELECT no,seq FROM settlements'), [{no: 1, seq: 7}]);
  // Exact zero balances are omitted from the sparse carry vector in storage.
  assert.deepEqual(await rows('SELECT member,before_n,before_d,carry_n,carry_d FROM plan_balances WHERE plan=? ORDER BY member', planId),
    ['700', '-500', '-200'].map((before_n, i) => ({member: i + 1, before_n, before_d: '1', carry_n: null, carry_d: null})));
  assert.deepEqual(JSON.parse((await f.events()).at(-1).body).plan.carry, []);
  screenIs(await act('v1:e:balances'), [1, 2, 3].map(i => `**同居人${i}**　**＋0円**`));
  const history = await act('v1:e:history:0');
  screenIs(history, ['会計履歴', '食材', '日用品', '共同備品', '残高調整']);
  assert.deepEqual(history.components[0].components[0].options.map(o => [o.label,o.description]),
    [['精算確定','同居人2 → 同居人1 500円／同居人3 → 同居人1 200円'], ['残高調整　100円','残高調整'], ['日用品　600円','❌ 取消'], ['食材　1,200円','訂正'], ['共同備品　500円','登録'], ['日用品　600円','登録'], ['食材　900円','登録']]);
  assert.deepEqual(await rows('PRAGMA foreign_key_check'), []);
});

test('タスクを作成して担当変更・完了・再開・取消まで続けて操作し_再送しても履歴と投稿は増えず_同じタスクの全操作を一覧と履歴から確認できる', async t => {
  const f = await taskFixture(t);
  const act = async (id, freshInteraction) => {
    assert.ok(id);
    const e = typeof id === 'string' ? click(id) : id, screen = await f.settled(e);
    const check = sameScreen(screen);
    await replay(f, taskTables, e, f.settled, [check, freshInteraction ?? check]);
    return screen;
  };
  const fill = async (screen, values) => {
    const result = await f.fill(screen, values);
    const check = sameScreen(result.screen);
    await replay(f, taskTables, result.event, f.settled, [check, check]);
    return result.screen;
  };
  const publicWrites = () => f.requests.filter(r => ['POST', 'PATCH', 'DELETE'].includes(r.method) && r.path.startsWith('/api/v10/channels/')).map(r => r.method);
  let taskId;
  function unchanged(screen) {
    assert.deepEqual(replayView(screen), {
      content: `既に同じ状態・内容です。記録は増やしていません。\n担当：<@${other}>`,
      buttons: [
        {label: '詳細を見る', id: `v1:t:detail:${taskId}:0`},
        {label: '未完了一覧に戻る', id: 'v1:t:list:0'},
      ],
    });
  }
  async function saved(state, assignees, actions, methods) {
    const tasks = await f.rows('tasks');
    assert.equal(tasks.length, 1);
    taskId ??= tasks[0].id;
    assert.deepEqual(tasks.map(r => [r.id, r.title, r.state, r.revision, JSON.parse(r.assignees)]), [[taskId, '風呂掃除', state, actions.length, assignees]]);
    assert.deepEqual((await f.rows('task_events')).map(e => [e.task, e.action, e.revision]), actions.map((action, i) => [taskId, action, i + 1]));
    assert.deepEqual((await f.rows('task_versions')).map(r => [r.task, r.revision]), actions.map((_, i) => [taskId, i + 1]));
    assert.deepEqual(publicWrites(), methods);
    assert.equal(f.messages.size, state === 'open' ? 1 : 0);
    if (state === 'open') {
      const post = [...f.messages.values()][0];
      screenIs(post, ['風呂掃除', ...assignees.map(id => `<@${id}>`)], [['完了', 'v1:t:a'], ['変更', 'v1:t:prepare'], ['詳細', 'v1:t:detail']]);
      assert.deepEqual(post.allowed_mentions, {parse: []});
    }
  }
  screenIs(await fill(await f.prepare(), {title: '風呂掃除', description: '洗剤は棚', assignees: [actor]}), ['しました：', '風呂掃除'], [['元に戻す', 'v1:t:undo']]);
  await saved('open', [actor], ['create'], ['POST']);
  const list = await act('v1:t:list:0');
  screenIs(list, ['風呂掃除', `<@${actor}>`]);
  assert.deepEqual(list.components[0].components[0].options.map(o=>[o.label,o.value]),[['風呂掃除',`v1:t:detail:${taskId}:0`]]);

  let detail = await act(`v1:t:detail:${taskId}:0`);
  screenIs(detail, ['未完了', '洗剤は棚'], [['変更', 'v1:t:prepare']]);
  screenIs(await fill(await f.prepare(button(detail, '変更')), {assignees: [other]}), ['しました：', `<@${other}>`]);
  await saved('open', [other], ['create', 'edit'], ['POST', 'PATCH']);
  detail = await act(`v1:t:detail:${taskId}:0`);
  screenIs(await act(button(detail, '完了'), unchanged), ['しました：'], [['完了を取り消す', 'v1:t:undo']]);
  await saved('done', [other], ['create', 'edit', 'complete'], ['POST', 'PATCH', 'DELETE']);
  screenIs(await act('v1:t:list:0'), ['未完了のタスクはありません'], [], ['風呂掃除']);
  detail = await act(`v1:t:detail:${taskId}:0`);
  screenIs(detail, ['完了'], [['再開', 'v1:t:a']], ['完了']);
  screenIs(await act(button(detail, '再開'), unchanged), ['しました：']);
  await saved('open', [other], ['create', 'edit', 'complete', 'reopen'], ['POST', 'PATCH', 'DELETE', 'POST']);

  detail = await act(`v1:t:detail:${taskId}:0`);
  const reason = await fill(await f.prepare(button(detail, 'スキップ')), {reason: '今週は不在'});
  screenIs(reason, ['今週は不在'], [['この理由で取り消す', 'v1:t:cancel']]);
  await saved('open', [other], ['create', 'edit', 'complete', 'reopen'], ['POST', 'PATCH', 'DELETE', 'POST']);
  screenIs(await act(button(reason, 'この理由で取り消す')), ['しました：']);
  await saved('cancelled', [other], ['create', 'edit', 'complete', 'reopen', 'cancel'], ['POST', 'PATCH', 'DELETE', 'POST', 'DELETE']);
  assert.equal((await f.rows('task_events')).at(-1).reason, '今週は不在');
  screenIs(await act('v1:t:list:0'), ['未完了のタスクはありません'], [], ['風呂掃除']);
  const history = await act('v1:t:history:0');
  screenIs(history, ['タスク履歴', '取消：風呂掃除', '再開：風呂掃除', '完了：風呂掃除', '変更：風呂掃除', '追加：風呂掃除']);
  const menu = history.components[0].components[0];
  assert.equal(menu.custom_id,'v1:t:history:pick');
  assert.deepEqual(menu.options.map(o=>[o.label,o.description]),['取消','再開','完了','変更','追加'].map(action=>['風呂掃除',action]));
  screenIs(await act(taskEvent(3,{component_type:3,custom_id:menu.custom_id,values:[menu.options[0].value]})), ['取消', '今週は不在', `<@${other}>`], [['再開', 'v1:t:a']], ['完了']);
  assert.deepEqual((await f.db.prepare('PRAGMA foreign_key_check').all()).results, []);
});
