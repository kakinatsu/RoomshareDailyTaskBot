import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture, button, envelope, owned, actor, guild, messageText} from './worker-fixture.mjs';
import {act, jstDate, press, register, rows} from './accounting-screens.mjs';
import {seedReceipt} from './accounting-fixture.mjs';

test('準備の初回応答は操作名だけを添え元の再確認先を保つ', async t => {
  const f = await fixture(t);
  const reference = 'abcdefghijklmnopqrstuA';
  for (const [entry, operation] of [
    ['new', '立替登録'], ['adjust', '残高調整'], [`adjust:${reference}`, '残高調整'],
    [`change:${reference}:correct`, '訂正・取消'], [`change:${reference}:cancel`, '訂正・取消'],
    ['resume', '下書きから再開'], [`d:${reference}:1:ratio`, '下書きから再開'],
  ]) {
    const {response} = await f.settled(envelope(3, {component_type:2, custom_id:`v1:r:${entry}`}, {message:owned}));
    assert.equal(response.data.content, `⏳ 準備中...\n**${operation}**`, entry);
    assert.deepEqual(response.data.embeds, []);
    assert.deepEqual(rows(response.data), [[['再確認',2], ['準備をやめる',2]]]);
    assert.equal(button(response.data, '再確認'), `v1:r:${entry}`);
  }
});

test('残高調整の準備と確認は飾りを付けず調整用の凡例と三行の操作を示す', async t => {
  const f = await fixture(t);
  const {screen:ready} = await f.settled(envelope(3, {component_type:2, custom_id:'v1:r:adjust'}, {message:owned}));
  assert.equal(ready.content, '**残高調整**');
  assert.deepEqual(rows(ready), [[['入力フォームを開く',1], ['準備をやめる',2]]]);
  const {screen:confirmation} = await f.fill(ready, {increase:['M-1'], decrease:['M-2'], amount:'1201', adjustment_reason:'現金分の補正'});
  assert.deepEqual(confirmation.embeds, [{title:'残高調整の登録確認', description:
    '残高を増やす人（＋）：利用者1\n残高を減らす人（−）：利用者2\n金額：1,201円\n調整の理由：現金分の補正\n参照元：なし\n\n-# ＋受取／−支払', color:0xF59E0B}]);
  assert.deepEqual(rows(confirmation), [[['この内容で登録',3]], [['戻って修正',2]], [['下書きを破棄',4]]]);
});

test('説明付きの1,201円の立替は正確な半額を示し説明は確認と詳細にだけ残す', async t => {
  const f = await fixture(t);
  const ready = await f.prepare();
  assert.equal(ready.content, '**立替登録**');
  assert.deepEqual(ready.embeds, []);
  assert.deepEqual(rows(ready), [[['入力フォームを開く',1], ['準備をやめる',2]]]);
  const {screen:basic} = await f.fill(ready, {amount:'1201', participants:['M-1','M-2']});
  const {screen:confirmation} = await f.fill(basic, {description:'週末の買い出し'}, '詳しく設定');
  assert.deepEqual(confirmation.embeds, [{title:'立替の登録確認', description:
    '### 牛乳　1,201円\n支払：利用者1\n\n> **利用者1**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **利用者2**　600¹⁄₂円（**−600**¹⁄₂円）\n\n**説明**：週末の買い出し\n\n**立替日**：'+jstDate(Date.now())+'\n\n-# 負担額（残高の変化：＋受取／−支払）', color:0xF59E0B}]);
  assert.deepEqual(rows(confirmation), [[['この内容で登録',3]], [['戻って修正',2], ['詳しく設定',2]], [['下書きを破棄',4]]]);
  const {screen:result} = await f.settled(envelope(3, {component_type:2, custom_id:button(confirmation,'この内容で登録')}, {message:owned}));
  assert.equal(result.content, '✅ **牛乳**（1,201円）を登録しました\n-# #会計に投稿しました。');
  assert.deepEqual(result.embeds, []);
  assert.deepEqual(rows(result), [[['詳細',2], ['共通メニューに戻る',2]]]);
  const [post] = f.posts;
  const receipt = Object.values((await f.state()).receipts)[0];
  assert.equal(post.content, '');
  assert.deepEqual(post.embeds, [{title:'牛乳　1,201円', description:
    '支払：利用者1\n\n> **利用者1**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **利用者2**　600¹⁄₂円（**−600**¹⁄₂円）\n\n-# <@'+actor+'> ・ '+jstDate(receipt.at), color:0x22C55E}]);
  assert.deepEqual(post.allowed_mentions, {parse:[]});
  assert.deepEqual(rows(post), [[['詳細',2]]]);
  const home = await f.click(button(result,'共通メニューに戻る'));
  assert.equal(home.type, 7);
  assert.equal(home.data.content, '### 共通メニュー');
  assert.deepEqual(home.data.embeds, []);
  const text = await f.settled(envelope(3, {component_type:2, custom_id:button(post,'詳細')}, {message:owned}));
  assert.equal(text.response.type, 6);
  assert.equal(text.screen.embeds[0].title, '牛乳　1,201円');
  assert.match(text.screen.embeds[0].description, /-# ID: E-1 ・ <@\d+> ・ \d{4}\/\d{2}\/\d{2}（.）$/);
  assert.match(text.screen.embeds[0].description, /\*\*説明\*\*：週末の買い出し/);
  assert.equal(text.screen.embeds[0].color, 0x3B82F6);
});

test('公開投稿が403でも記録を保存し注意色の結果と再確認ボタンを示す', async t => {
  const f = await fixture(t, {POST_STATUS:'403'});
  const {screen} = await f.fill(await f.prepare());
  const {screen:result} = await f.settled(envelope(3, {component_type:2, custom_id:button(screen,'この内容で登録')}, {message:owned}));
  assert.deepEqual(result.embeds, [{title:'⚠️ 登録済み（#会計への投稿未完了）', description:'**牛乳**（1,000円）の記録は保存済みです。\n投稿できませんでした。記録から3日間は、時間を置いて自動で投稿し直します。', color:0xF59E0B}]);
  assert.deepEqual(rows(result), [[['詳細',2], ['結果を再確認',1], ['共通メニューに戻る',2]]]);
  assert.equal(Object.keys((await f.state()).receipts).length, 1);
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

test('立替日は過去も未来も選べ、訂正で直せて、操作した時刻と残高を変えない', async t => {
  const f = await fixture(t);
  const versions = async () => (await f.db.prepare('SELECT expense_date FROM expense_versions ORDER BY rowid').all()).results.map(r => r.expense_date);
  const {screen:basic} = await f.fill(await f.prepare(), {amount:'1200', participants:['M-1','M-2']});
  const {opened:first, screen:wrong} = await f.fill(basic, {expense_date:'昨日'}, '詳しく設定');
  assert.equal(first.data.components[0].component.value, jstDate(Date.now()).slice(0, 10));
  assert.match(messageText(wrong), /立替日は「12\/28」か「2026\/12\/28」の形で/);
  const {opened, screen:confirmation} = await f.fill(wrong, {expense_date:'2020/1/2'}, '詳しく設定');
  assert.equal(opened.data.components[0].component.value, '昨日');
  assert.match(messageText(confirmation), /\*\*立替日\*\*：2020\/01\/02（木）\n/);
  const before = Date.now();
  await press(f, confirmation, 'この内容で登録');
  assert.match(f.posts[0].embeds[0].description, / ・ 2020\/01\/02（木）$/);
  const [event] = (await f.db.prepare('SELECT at FROM ledger_events').all()).results;
  assert.ok(event.at >= before - 1000);
  assert.match(messageText(await act(f, 'v1:e:history:0')), /登録 \*\*牛乳\*\*　1,200円 ・ 2020\/01\/02$/);

  const detail = await act(f, button(f.posts[0], '詳細'));
  assert.match(messageText(detail), / ・ 2020\/01\/02（木）$/);
  const {screen:same} = await f.fill(await press(f, detail, '訂正'));
  const {screen:corrected} = await f.fill(same, {expense_date:'2099-12-31'}, '詳しく設定');
  assert.match(messageText(corrected), /2099\/12\/31（木） ※未来の日付です/);
  await press(f, corrected, 'この内容で訂正');
  assert.match(f.posts.at(-1).embeds[0].description, /^立替日：2020\/01\/02（木） → 2099\/12\/31（木）\n\n残高の変化はありません/);
  assert.equal((await versions()).at(-1), '2099-12-31');
});

test('立替日の列がない古い立替は登録した日を立替日とし、金額の訂正でも変えない', async t => {
  const f = await fixture(t);
  const {screen:confirmation} = await f.fill(await f.prepare(), {amount:'1200', participants:['M-1','M-2']});
  await press(f, confirmation, 'この内容で登録');
  const legacy = JSON.parse((await f.events())[0].body);
  Object.assign(legacy, {id:'E-2', confirmation:'legacy-confirmation', record_id:'abcdefghijklmnopqrstuA', at:Date.parse('2026-11-30T15:00:00Z'), delivery:'sent'});
  legacy.guard.draft_id = 'legacy-draft';
  await seedReceipt(f.db, guild, actor, legacy, 2);
  const detail = await act(f, 'v1:e:detail:abcdefghijklmnopqrstuA');
  assert.match(messageText(detail), / ・ 2026\/12\/01（火）$/);
  const {screen:corrected} = await f.fill(await press(f, detail, '訂正'), {amount:'1300'});
  assert.equal(messageText(corrected).match(/\*\*立替日\*\*：2026\/12\/01（火）/g).length, 2);
  await press(f, corrected, 'この内容で訂正');
  assert.doesNotMatch(f.posts.at(-1).embeds[0].description, /立替日/);
});

test('保存できる立替日の両端を登録でき、その外は案内して登録させない', async t => {
  for (const [typed, shown] of [['1970/1/1', '1970/01/01（木）'], ['2099/12/31', '2099/12/31（木）'], ['1969/12/31', null], ['2100/1/1', null]]) {
    const f = await fixture(t);
    const {screen:basic} = await f.fill(await f.prepare());
    const {screen} = await f.fill(basic, {expense_date:typed}, '詳しく設定');
    if (shown === null) {
      assert.match(messageText(screen), /1970〜2099年の日付を入力してください/, typed);
      assert.equal(button(screen, 'この内容で登録'), undefined, typed);
      continue;
    }
    await press(f, screen, 'この内容で登録');
    assert.ok(f.posts[0].embeds[0].description.endsWith(` ・ ${shown}`), typed);
  }
});
