import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture, envelope, signed, owned, guild, messageText} from './worker-fixture.mjs';
import {act, options, press, register, select} from './accounting-screens.mjs';

async function skipOccurrence(f) {
  const schedule=await f.fill(await act(f,'v1:b:variable'),{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
  const confirmation=await f.fill(schedule.screen,{participants:['M-1','M-2']});
  await press(f,confirmation.screen,'作成する');
  await f.db.prepare('INSERT INTO billing_occurrences VALUES(?,1,?,?)').bind(guild,'2026-11',Date.now()).run();
  await press(f,await act(f,'v1:b:skipdetail:1:2026-11'),'請求なしにする');
}

test('履歴の請求なしを選ぶとその回の現在状態を開き会計イベントを作らない',async t=>{
  const f=await fixture(t);await skipOccurrence(f);
  const history=await act(f,'v1:e:history:0');
  assert.equal(options(history)[0].value,'v1:b:occurrence:1:2026-11:1');
  assert.equal(options(history)[0].label,'電気代（2026年11月分）');
  const occurrence=await select(f,options(history)[0].value);
  assert.match(messageText(occurrence),/請求なし/);assert.match(messageText(occurrence),/2026年11月分/);
  assert.deepEqual(await f.events(),[]);
  assert.deepEqual(await select(f,'v1:b:occurrence:1:2026-11'),occurrence);
  assert.deepEqual(await select(f,'v1:b:occurrence:1:2026-11:10'),occurrence);
});

test('同じ請求回の請求なし履歴を2件読み込んでも描画でき両方から現在状態へ移る',async t=>{
  const f=await fixture(t);await skipOccurrence(f);
  await f.db.prepare("INSERT INTO billing_skips(guild,rule,month,actor,at,title,confirmation,through_seq) SELECT guild,rule,month,actor,at,title,'again',through_seq FROM billing_skips").run();
  const history=await act(f,'v1:e:history:0');
  assert.deepEqual(options(history).map(o=>o.value),['v1:b:occurrence:1:2026-11:1','v1:b:occurrence:1:2026-11:2']);
  assert.equal(messageText(history).match(/請求なし \*\*電気代\*\*/g).length,2);
  const before=await f.events(),posts=f.posts.length;
  const expected=await act(f,'v1:b:occurrence:1:2026-11');
  for(const option of options(history))assert.deepEqual(await select(f,option.value),expected);
  assert.match(messageText(expected),/請求なし/);
  assert.deepEqual(await f.events(),before);assert.equal(f.posts.length,posts);
});

test('選択値で破壊的操作や任意ルートや余分な引数を指定しても400で拒み保存と投稿を変えない',async t=>{
  const f=await fixture(t);await register(f);
  const before=await f.events(),posts=f.posts.length;
  const id=before[0].record;
  const invalid=[
    {values:[]},{values:['v1:e:balances','v1:e:history:0']},{values:[1]},{values:'v1:e:history:0'}, {},
    ...['v1:e:balances','v1:e:history:0',`v1:r:change:${id}:cancel`,'v1:u:confirm:abcdefghijklmnopqrstuA',
      'v1:s:confirm:abcdefghijklmnopqrstuA','v1:s:discard:abcdefghijklmnopqrstuA','v1:b:skipdetail:1:2026-11',
      `v1:e:detail:${id}:1:cancel`,`v1:e:detail:${id}:0`,`v1:e:detail:${id}:-1`,`v1:e:detail:${id}:01`,
      'v1:e:detail::1','v1:e:detail:日本語:1','v1:s:result:bad:0','v1:s:result:abcdefghijklmnopqrstuA:0:confirm',
      'v1:b:occurrence:0:2026-11','v1:b:occurrence:1:2026-13','v1:b:occurrence:1:2026-11:skip',
      ...['','0','-1','01','+1','1.0','11','256','18446744073709551616','1:skip','1:2'].map(index=>`v1:b:occurrence:1:2026-11:${index}`),
      'v1:b:occurrence:01:2026-11:1','v1:b:occurrence:0:2026-11:1','v1:b:occurrence:1:2026-13:1',
      'x'.repeat(101)].map(value=>({values:[value]})),
    {custom_id:'v1:e:detail:'+id+':1',values:['v1:e:detail:'+id+':1']},
    {custom_id:'v1:b:skipdetail:1:2026-11',values:['v1:b:occurrence:1:2026-11']},
  ];
  for(const data of invalid) {
    const e=envelope(3,{component_type:3,custom_id:'v1:e:history:pick',...data},{message:owned});
    const response=await fetch(f.url,signed(JSON.stringify(e)));
    assert.equal(response.status,400,JSON.stringify(data));assert.equal(await response.text(),'Invalid history selection');
  }
  assert.deepEqual(await f.events(),before);assert.equal(f.posts.length,posts);
});
