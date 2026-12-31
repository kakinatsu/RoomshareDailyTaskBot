import assert from 'node:assert/strict';
import test from 'node:test';
import {actor, button, envelope, fixture, owned} from './worker-fixture.mjs';

const other = '100000000000000008';
const open = t => fixture(t, {WEB_UI:'open'});
const origin = f => new URL(f.url).origin;
const as = who => ({member:{user:{id:who}}});
async function link(f, extra={}) {
  const reply = await f.click('v1:w:link', {message:undefined, ...extra});
  assert.equal(reply.type, 4);
  assert.equal(reply.data.flags, 64);
  const [open, ...rest] = reply.data.components.flatMap(r => r.components);
  assert.deepEqual(rest, []);
  const url = new URL(open.url);
  assert.equal(url.origin + url.pathname, `${origin(f)}/login`);
  assert.equal(url.search, '');
  return url.hash.slice(1);
}
const login = (f, key, headers={Origin:origin(f)}) => fetch(new URL('/api/login', f.url), {method:'POST', headers, body:key});
const session = (f, cookie) => fetch(new URL('/api/session', f.url), {headers:cookie ? {Cookie:cookie} : {}});
async function logIn(f, extra) {
  const response = await login(f, await link(f, extra));
  assert.equal(response.status, 204);
  return response.headers.get('Set-Cookie').split(';')[0];
}

test('Web で開くのリンクは押した人だけに見え、1回だけログインできる', async t => {
  const f = await open(t);
  const key = await link(f);
  const first = await login(f, key);
  assert.equal(first.status, 204);
  assert.equal(first.headers.get('Cache-Control'), 'no-store');
  assert.match(first.headers.get('Set-Cookie'), /^__Host-login=[\w-]{22}; Max-Age=86400; Path=\/; Secure; HttpOnly; SameSite=Strict$/);
  assert.equal((await session(f, first.headers.get('Set-Cookie').split(';')[0])).status, 204);
  assert.equal((await login(f, key)).status, 401);
});

test('同時に2回使っても、リンクでログインできるのは1回だけ', async t => {
  const f = await open(t);
  const key = await link(f);
  const statuses = (await Promise.all([login(f, key), login(f, key), login(f, key)])).map(r => r.status);
  assert.deepEqual(statuses.sort(), [204, 401, 401]);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM web_logins').first('n')), 1);
});

test('新しいリンクは同じ人の前のリンクだけを置き換える', async t => {
  const f = await open(t);
  const [old, others] = [await link(f), await link(f, as(other))];
  const next = await link(f);
  assert.equal((await login(f, old)).status, 401);
  assert.equal((await login(f, others)).status, 204);
  assert.equal((await login(f, next)).status, 204);
  assert.deepEqual((await f.db.prepare('SELECT actor FROM web_logins ORDER BY actor').all()).results, [{actor}, {actor:other}]);
});

test('期限の過ぎたリンクとログインは使えない', async t => {
  const f = await open(t);
  const cookie = await logIn(f);
  const {expires} = await f.db.prepare('SELECT expires FROM web_logins').first();
  assert.ok(Math.abs(expires - Date.now() - 86_400_000) < 60_000);
  const key = await link(f);
  await f.db.batch([
    f.db.prepare('UPDATE web_logins SET expires=?').bind(Date.now()),
    f.db.prepare('UPDATE web_login_links SET expires=?').bind(Date.now()),
  ]);
  assert.equal((await session(f, cookie)).status, 401);
  assert.equal((await login(f, key)).status, 401);
});

test('鍵そのものは保存しない', async t => {
  const f = await open(t);
  const cookie = await logIn(f);
  const key = await link(f);
  const saved = JSON.stringify([
    (await f.db.prepare('SELECT * FROM web_login_links').all()).results,
    (await f.db.prepare('SELECT * FROM web_logins').all()).results,
  ]);
  assert.ok(!saved.includes(key));
  assert.ok(!saved.includes(cookie.split('=')[1]));
});

test('/web-logout は確認してから全員のログインと未使用のリンクを無効にし、入り直せる', async t => {
  const f = await open(t);
  const [mine, others] = [await logIn(f), await logIn(f, as(other))];
  const unused = await link(f);
  const asked = await f.call(envelope(2, {name:'web-logout'}));
  assert.equal(asked.data.flags, 64);

  assert.equal((await f.click(button(asked.data, 'やめる'), {message:owned})).type, 7);
  assert.equal((await session(f, mine)).status, 204);

  const done = await f.click(button(asked.data, '全員のログインを無効にする'), {message:owned});
  assert.equal(done.data.content, '全員の WebUI のログインを無効にしました。使うときは［Web で開く］から入り直してください。');
  for (const cookie of [mine, others]) assert.equal((await session(f, cookie)).status, 401);
  assert.equal((await login(f, unused)).status, 401);
  assert.equal((await session(f, await logIn(f))).status, 204);
  assert.deepEqual(f.posts, []);
});

test('ほかのサイトからのログインは断り、リンクは使わずに残す', async t => {
  const f = await open(t);
  const key = await link(f);
  assert.equal((await login(f, key, {Origin:'https://evil.example'})).status, 403);
  assert.equal((await login(f, key, {})).status, 403);
  assert.equal((await login(f, key)).status, 204);
});

test('大きすぎる本文は断る', async t => {
  const f = await open(t);
  assert.equal((await login(f, 'a'.repeat(16 * 1024 + 1))).status, 413);
});

test('WebUI を開けていない環境では、APIもボタンもコマンドも使えない', async t => {
  const f = await fixture(t);
  assert.equal((await session(f)).status, 404);
  assert.equal((await login(f, 'x')).status, 404);
  const menu = await f.call(envelope(2, {name:'menu'}));
  assert.equal(button(menu.data, 'Web で開く'), undefined);
  for (const reply of [await f.click('v1:w:link'), await f.click('v1:w:logout'), await f.call(envelope(2, {name:'web-logout'}))]) {
    assert.match(JSON.stringify(reply.data), /WebUI はまだ使えません。/);
  }
  assert.deepEqual((await f.db.prepare('SELECT * FROM web_login_links').all()).results, []);
});
