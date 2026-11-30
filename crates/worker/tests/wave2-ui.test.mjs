import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture, envelope, signed, button, owned, guild, messageText} from './worker-fixture.mjs';

const act = async (f, id) => (await f.settled(envelope(3, {component_type:2, custom_id:id}, {message:owned}))).screen;
const press = (f, screen, label) => { const id=button(screen,label); assert.ok(id,JSON.stringify(screen)); return act(f,id); };
const select = async (f, value) => (await f.settled(envelope(3, {component_type:3, custom_id:'v1:e:history:pick', values:[value]}, {message:owned}))).screen;
const options = screen => screen.components[0].components[0].options;
const rows = screen => screen.components.map(row => row.components.map(c => [c.label,c.style]));
async function register(f,amount='1201') {
  const {screen}=await f.fill(await f.prepare(),{amount,participants:['M-1','M-2']});
  return press(f,screen,'この内容で登録');
}

test('残高と精算と選択履歴は端数を保ち公開idを隠して詳細へ遷移する',async t=>{
  const f=await fixture(t);await register(f);
  const balances=await act(f,'v1:e:balances');
  assert.equal(balances.embeds[0].title,'現在の残高');assert.equal(balances.embeds[0].color,0x3B82F6);
  assert.match(messageText(balances),/\*\*利用者1\*\*　\*\*＋600\*\*¹⁄₂円/);
  assert.deepEqual(rows(balances),[[['精算案を見る',1]],[['会計メニューに戻る',2]]]);
  const plan=await press(f,balances,'精算案を見る');
  assert.equal(plan.embeds[0].color,0xF59E0B);
  assert.deepEqual(rows(plan),[[['この案で精算を確定',3]],[['対象を確認',2],['再計算',2]],[['案を破棄',4]]]);
  const targets=await press(f,plan,'対象を確認');assert.doesNotMatch(messageText(targets),/seq |E-1|／>/);assert.match(messageText(targets),/牛乳/);
  assert.match(messageText(targets),/> \*\*利用者1\*\*　＋600¹⁄₂円\n> \*\*利用者2\*\*　−600¹⁄₂円/);
  const result=await press(f,plan,'この案で精算を確定');
  assert.equal(result.embeds[0].title,'✅ 精算確定');assert.equal(result.embeds[0].color,0x22C55E);
  assert.doesNotMatch(messageText(result),/／>/);
  assert.match(messageText(result),/-# ID: S-1 ・ <@\d+> ・ <t:\d+:f>$/);
  const post=f.posts.at(-1);assert.equal(post.embeds[0].title,'✅ 精算確定');assert.doesNotMatch(messageText(post),/S-1|操作者：/);assert.match(messageText(post),/繰越/);
  const history=await act(f,'v1:e:history:0');
  assert.equal(history.embeds[0].title,'会計履歴（1/1ページ）');assert.equal(history.components[0].components[0].type,3);
  assert.doesNotMatch(messageText(history),/E-1|S-1|<@/);
  assert.deepEqual(options(history).map(o=>[o.label,o.description]),[['精算確定','利用者2 → 利用者1 600円'],['牛乳　1,201円','登録']]);
  const settlement=await select(f,options(history)[0].value);assert.equal(settlement.embeds[0].title,'✅ 精算確定');
  const detail=await select(f,options(history)[1].value);assert.equal(detail.embeds[0].title,'牛乳　1,201円');
  assert.match(detail.embeds[0].description,/^支払：利用者1\n/);
  assert.doesNotMatch(detail.embeds[0].description,/### 牛乳　1,201円/);
  assert.match(messageText(detail),/-# ID: E-1 ・ <@\d+> ・ <t:\d+:f>$/);
  assert.deepEqual(rows(detail),[[['訂正',1],['取消',4]],[['残高調整',2],['会計メニューに戻る',2]]]);
});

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
  const f=await fixture(t,{TEST_DUPLICATE_BILLING_SKIP_HISTORY:'1'});await skipOccurrence(f);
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

test('取消理由の戻り先と赤い確認と取消済み詳細を既存のボタン契約で辿れる',async t=>{
  const f=await fixture(t);await register(f);
  const record=(await f.events())[0].record;
  const reasons=await act(f,`v1:r:change:${record}:cancel`);
  assert.equal(button(reasons,'詳細に戻る'),`v1:e:detail:${record}`);
  assert.equal((await press(f,reasons,'詳細に戻る')).embeds[0].title,'牛乳　1,201円');
  const confirmation=await press(f,reasons,'誤登録');
  assert.equal(confirmation.embeds[0].title,'⚠️ 取消確認');assert.equal(confirmation.embeds[0].color,0xEF4444);
  assert.deepEqual(rows(confirmation),[[['この明細を取り消す',4]],[['詳細に戻る',2]]]);
  await press(f,confirmation,'この明細を取り消す');
  const post=f.posts.at(-1);assert.equal(post.embeds[0].title,'❌ 取消：牛乳');assert.equal(post.embeds[0].color,0xEF4444);
  assert.doesNotMatch(messageText(post),/E-1|分け方|操作者：/);
  const detail=await press(f,post,'詳細');assert.equal(detail.embeds[0].title,'❌ 牛乳　1,201円（取消済み）');
  assert.deepEqual(rows(detail),[[['残高調整',2],['会計メニューに戻る',2]]]);
});

test('残高の大きな整数は桁を区切り同名はその画面でだけ固定idを付ける',async t=>{
  const f=await fixture(t);await register(f,'24691');
  await f.db.prepare("UPDATE accounting_members SET name='同名' WHERE member_no IN (1,2)").run();
  const v=await act(f,'v1:e:balances');
  assert.match(messageText(v),/同名（M-1）\*\*　\*\*＋12,345\*\*¹⁄₂円/);
  assert.match(messageText(v),/同名（M-2）\*\*　\*\*−12,345\*\*¹⁄₂円/);
  assert.doesNotMatch(messageText(v),/利用者3（M-3）/);
  assert.equal((await f.db.prepare('SELECT COUNT(*) AS n FROM ledger_events WHERE guild=?').bind(guild).first()).n,1);
});

test('精算の配送失敗は保存済みの注意色で示し結果照会の失敗は赤と再計算を示す',async t=>{
  const f=await fixture(t,{POST_STATUS:'403'});await register(f,'1200');
  const result=await press(f,await act(f,'v1:s:new'),'この案で精算を確定');
  assert.equal(result.embeds[0].title,'⚠️ 精算確定（#会計への投稿未完了）');
  assert.equal(result.embeds[0].color,0xF59E0B);assert.doesNotMatch(messageText(result),/繰越/);
  const post=f.posts.at(-1);assert.equal(post.embeds[0].title,'✅ 精算確定');assert.doesNotMatch(messageText(post),/S-1|繰越/);
  const before=await f.events();
  const failure=await act(f,'v1:s:result:abcdefghijklmnopqrstuA:0');
  assert.equal(failure.embeds[0].color,0xEF4444);
  assert.deepEqual(rows(failure),[[['再計算',1],['結果を再確認',2]],[['会計メニューに戻る',2]]]);
  assert.deepEqual(await f.events(),before);
});
