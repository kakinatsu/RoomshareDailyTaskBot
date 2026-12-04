import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture} from './worker-fixture.mjs';

test('HTTP入口は疎通確認とDiscordのPOSTだけを受け付ける', async t => {
  const f = await fixture(t);
  for (const {path, method, expected} of [
    {path:'/health', method:'GET', expected:{status:200, body:'roomshare tasks + accounting'}},
    {path:'/health', method:'POST', expected:{status:404, body:'Not found'}},
    {path:'/interactions', method:'GET', expected:{status:404, body:'Not found'}},
    {path:'/interactions', method:'PUT', expected:{status:404, body:'Not found'}},
    {path:'/interactions', method:'POST', expected:{status:401, body:'Invalid signature'}},
    {path:'/api/records', method:'GET', expected:{status:404, body:'Not found'}},
    {path:'/assets/app.js', method:'GET', expected:{status:404, body:'Not found'}},
    {path:'/', method:'GET', expected:{status:404, body:'Not found'}},
  ]) {
    const response = await fetch(new URL(path, f.url), {method});
    assert.deepEqual({status:response.status, body:await response.text()}, expected, `${method} ${path}`);
  }
  assert.deepEqual(f.requests, []);
  assert.equal(await f.state(), null);
});
