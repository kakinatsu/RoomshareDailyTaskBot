import assert from 'node:assert/strict';
import test from 'node:test';
import {actor, button, click, event, fixture, guild, other} from './task-worker-fixture.mjs';
import {browser} from './web-browser.mjs';

const jst = days => new Date(Date.now() + 9 * 3_600_000 + days * 86_400_000).toISOString().slice(0, 10);
const named = name => ({kind: 'named', name});
const [me, guest, gone] = [named('あおい'), named('ひなた'), {kind: 'unknown'}];

test('Discord で足して終わらせたタスクを、件数・一覧・終わったもの・1件の中身で見られる', async t => {
  const f = await fixture(t, {WEB_UI: 'open'});
  await f.db.prepare('INSERT INTO accounting_members VALUES(?,1,?,?,1)').bind(guild, 'あおい', actor).run();
  // `other` は会計メンバーではないがサーバーにいる。`left` はもういない。
  const left = '100000000000000077';
  f.profiles.set(other, {nick: null, user: {id: other, username: 'hinata', global_name: 'ひなた'}});
  const {screen: late} = await f.create({title: 'あとで', deadline: `${jst(40).replaceAll('-', '/')} 18:00`, assignees: [other, left]});
  const {screen: soon} = await f.create({title: '粗大ごみ', deadline: jst(1).replaceAll('-', '/')});
  const {screen: free} = await f.create({title: '電球'});
  await f.create({title: '風呂掃除'});
  await f.create({title: '旅行の準備'});
  const [lateId, soonId, freeId, bath, trip] = (await f.rows('tasks')).map(task => task.id);
  assert.ok([late, soon, free].every(Boolean));
  const press = async (id, label, user = actor) => f.settled(click(button(await f.detail(id, user), label), user));
  await press(bath, '完了', other);
  // 別の人が再開して元に戻しても、終わらせたのは先に完了した人のまま。
  await f.settled(click(button(await press(bath, '再開'), '元に戻す')));
  await f.settled(click(button(await press(freeId, '完了'), '完了を取り消す')));
  const reason = await f.fill(await f.prepare(button(await f.detail(trip), 'スキップ')), {reason: '延期になった'});
  await f.settled(click(button(reason.screen, 'この理由で取り消す')));

  const read = await browser(await f.call(event(3, {component_type: 2, custom_id: 'v1:w:link'}, actor, {message: undefined})), f.url);
  const before = (await f.rows('task_events')).length;
  assert.deepEqual(await read('/api/menu'), {openTasks: 3});

  const today = jst(0);
  const untimed = ({actor, at}) => [actor, at.day];
  const board = await read('/api/tasks');
  assert.deepEqual(board.open.map(({added, ...task}) => ({...task, added: untimed(added)})), [
    {task: soonId, title: '粗大ごみ', deadline: {day: jst(1), time: null, nearness: 'tomorrow'}, assignees: [], added: [me, today]},
    {task: lateId, title: 'あとで', deadline: {day: jst(40), time: '18:00', nearness: 'later'}, assignees: [guest, gone], added: [me, today]},
    {task: freeId, title: '電球', deadline: null, assignees: [], added: [me, today]},
  ]);
  const finished = [
    {task: trip, title: '旅行の準備', cancelled: true, ended: [me, today]},
    {task: bath, title: '風呂掃除', cancelled: false, ended: [guest, today]},
  ];
  const rows = list => list.map(({ended, ...task}) => ({...task, ended: untimed(ended)}));
  assert.deepEqual(rows(board.finished), finished);
  const months = await read('/api/tasks/finished');
  assert.deepEqual(months.map(({month, rows: list}) => [month, rows(list)]), [[today.slice(0, 7), finished]]);

  const steps = detail => detail.steps.map(({actor, action, reason}) => [actor, action, reason]);
  const bulb = await read(`/api/task?id=${freeId}`);
  assert.equal(bulb.state, 'open');
  assert.deepEqual(steps(bulb), [[me, 'added', null], [me, 'completed', null], [me, 'completionUndone', null]]);
  assert.deepEqual(steps(await read(`/api/task?id=${trip}`)), [[me, 'added', null], [me, 'cancelled', '延期になった']]);
  await read(`/api/task?id=${'x'.repeat(freeId.length)}`, 404);
  assert.equal((await f.rows('task_events')).length, before, '見るだけでは記録は増えない');
});

test('会計メンバーがいなくても見られ、終わったものは、一覧に新しい5件だけ、すべて見る画面に全部出る', async t => {
  const f = await fixture(t, {WEB_UI: 'open'});
  const titles = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '10', '11', '12'];
  for (const title of titles) await f.create({title});
  const ids = (await f.rows('tasks')).map(task => task.id);
  const read = await browser(await f.call(event(3, {component_type: 2, custom_id: 'v1:w:link'}, actor, {message: undefined})), f.url);
  assert.equal((await read('/api/tasks')).open.length, 12, '未完了は、Discord の1ページより多くても全部出る');
  for (const id of ids) await f.settled(click(button(await f.detail(id), '完了')));
  const newest = titles.toReversed();
  assert.deepEqual((await read('/api/tasks')).finished.map(task => task.title), newest.slice(0, 5));
  assert.deepEqual((await read('/api/tasks/finished')).flatMap(({rows}) => rows).map(task => task.title), newest);
});
