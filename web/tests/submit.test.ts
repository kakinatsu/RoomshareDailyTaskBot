import assert from 'node:assert/strict';
import test from 'node:test';
import { newOperation, nextOperation, type Request, submit } from '../src/submit.ts';

const request = { path: '/api/expense', body: { operation: 'x' } } as Request;

test('操作の ID は、毎回違う22文字になる', () => {
  const made = Array.from({ length: 50 }, newOperation);
  assert.equal(new Set(made).size, 50);
  // 16バイトの Base64 の最後の文字は、下の4ビットが0になる。
  for (const id of made) assert.match(id, /^[A-Za-z0-9_-]{21}[AQgw]$/);
});

test('記録していないと言い切れる答えのほかは、結果が分からないとする', async () => {
  const answer = (status: number, body: unknown) => submit(request, async () => Response.json(body, { status }));
  assert.deepEqual(await answer(200, { posted: true }), { state: 'recorded', result: { posted: true } });
  assert.deepEqual(await answer(409, 'cannotPost'), { state: 'refused', reason: 'cannotPost' });
  assert.deepEqual(await answer(401, null), { state: 'loggedOut' });
  for (const status of [400, 500, 503]) assert.deepEqual(await answer(status, null), { state: 'unknown' });
  const cut = submit(request, async () => {
    throw new TypeError('failed to fetch');
  });
  assert.deepEqual(await cut, { state: 'unknown' });
  const halfway = submit(request, async () => new Response('{"pos', { status: 200 }));
  assert.deepEqual(await halfway, { state: 'unknown' });
});

test('断られても、先の要求がまだ処理中かもしれない間は、同じ操作として送り直す', () => {
  for (const reason of ['input', 'cannotPost', 'postingUnknown', 'busy'] as const)
    assert.equal(nextOperation('x', reason), 'x');
  for (const reason of ['membersChanged', 'recordChanged', 'alreadyUsed'] as const) assert.notEqual(nextOperation('x', reason), 'x');
});
