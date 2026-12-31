import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture, guild, messageText} from './worker-fixture.mjs';
import {act, options, press, register, rows, select} from './accounting-screens.mjs';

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
  assert.match(messageText(detail),/-# ID: E-1 ・ <@\d+> ・ \d{4}\/\d{2}\/\d{2}（.）$/);
  assert.deepEqual(rows(detail),[[['訂正',1],['取消',4]],[['残高調整',2],['会計メニューに戻る',2]]]);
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
