import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture, button, envelope, owned, actor, messageText} from './worker-fixture.mjs';
import {act, press, register, rows} from './accounting-screens.mjs';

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
    '### 牛乳　1,201円\n支払：利用者1\n\n> **利用者1**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **利用者2**　600¹⁄₂円（**−600**¹⁄₂円）\n\n**説明**：週末の買い出し\n\n-# 負担額（残高の変化：＋受取／−支払）', color:0xF59E0B}]);
  assert.deepEqual(rows(confirmation), [[['この内容で登録',3]], [['戻って修正',2], ['詳しく設定',2]], [['下書きを破棄',4]]]);
  const {screen:result} = await f.settled(envelope(3, {component_type:2, custom_id:button(confirmation,'この内容で登録')}, {message:owned}));
  assert.equal(result.content, '✅ **牛乳**（1,201円）を登録しました\n-# #会計に投稿しました。');
  assert.deepEqual(result.embeds, []);
  assert.deepEqual(rows(result), [[['詳細',2], ['共通メニューに戻る',2]]]);
  const [post] = f.posts;
  const receipt = Object.values((await f.state()).receipts)[0];
  assert.equal(post.content, '');
  assert.deepEqual(post.embeds, [{title:'牛乳　1,201円', description:
    '支払：利用者1\n\n> **利用者1**　600¹⁄₂円（**＋600**¹⁄₂円）\n> **利用者2**　600¹⁄₂円（**−600**¹⁄₂円）\n\n-# <@'+actor+'> ・ <t:'+Math.floor(receipt.at/1000)+':f>', color:0x22C55E}]);
  assert.deepEqual(post.allowed_mentions, {parse:[]});
  assert.deepEqual(rows(post), [[['詳細',2]]]);
  const home = await f.click(button(result,'共通メニューに戻る'));
  assert.equal(home.type, 7);
  assert.equal(home.data.content, '### 共通メニュー');
  assert.deepEqual(home.data.embeds, []);
  const text = await f.settled(envelope(3, {component_type:2, custom_id:button(post,'詳細')}, {message:owned}));
  assert.equal(text.response.type, 6);
  assert.equal(text.screen.embeds[0].title, '牛乳　1,201円');
  assert.match(text.screen.embeds[0].description, /-# ID: E-1 ・ <@\d+> ・ <t:\d+:f>$/);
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
