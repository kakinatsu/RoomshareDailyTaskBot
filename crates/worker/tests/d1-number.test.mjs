import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture, envelope, guild, actor, messageText} from './worker-fixture.mjs';

async function seedVersion(db, version) {
  await db.prepare("INSERT INTO accounting_member_changes(guild,request,roster_version,member_no,kind,actor,at) VALUES(?1,'seed-version',?2,1,'rejoin',?3,0)")
    .bind(guild, version, actor).run();
}

function rename() {
  return envelope(2, {
    name: 'member-rename', type: 1,
    options: [
      {name: 'member', type: 3, value: 'M-1'},
      {name: 'name', type: 3, value: '変更後'},
    ],
  });
}

async function snapshot(db) {
  return (await db.batch([
    db.prepare('SELECT * FROM accounting_members ORDER BY guild,member_no'),
    db.prepare('SELECT * FROM accounting_member_changes ORDER BY guild,roster_version'),
  ])).map(result => result.results);
}

test('名簿の版は2の53乗マイナス1を同じ値で保存する', async t => {
  const f = await fixture(t);
  await seedVersion(f.db, 9_007_199_254_740_990);
  const request = rename();

  const result = await f.settled(request);

  assert.equal(messageText(result.screen), '表示名を変えました：利用者1 → 変更後（M-1）。過去の投稿の名前は変わりません。');
  assert.deepEqual(await f.db.prepare('SELECT roster_version,new_name FROM accounting_member_changes WHERE request=?')
    .bind(request.id).first(), {roster_version: 9_007_199_254_740_991, new_name: '変更後'});
  assert.deepEqual(await f.db.prepare('SELECT name FROM accounting_members WHERE guild=? AND member_no=1')
    .bind(guild).first(), {name: '変更後'});
});

test('名簿の版が2の53乗ちょうどになる更新は保存エラーで拒み_名簿と履歴を変えない', async t => {
  const f = await fixture(t);
  await seedVersion(f.db, 9_007_199_254_740_991);
  const before = await snapshot(f.db);

  const result = await f.settled(rename());

  assert.equal(messageText(result.screen), '保存を開始できませんでした。');
  assert.deepEqual(await snapshot(f.db), before);
});
