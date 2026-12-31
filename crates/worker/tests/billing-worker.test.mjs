import {messageText} from './worker-fixture.mjs';
import assert from 'node:assert/strict';
import test from 'node:test';
import {seedReceipt,receiptStatements,cloneGuild} from './accounting-fixture.mjs';
import {setTimeout as delay} from 'node:timers/promises';
import {BEFORE_FIRST_RUN,fixture,envelope,button,owned,app,guild,actor,channel,accounting} from './billing-worker-fixture.mjs';
const act=(f,id)=>f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned})).then(r=>r.screen);
const pick=async(f,screen,value)=>{
 const menu=screen.components.flatMap(r=>r.components).find(c=>c.type===3 && c.options.some(o=>o.value===value));assert.ok(menu,JSON.stringify(screen));
 return (await f.settled(envelope(3,{component_type:3,custom_id:menu.custom_id,values:[value]},{message:owned}))).screen;
};
const press=async(f,screen,label)=>{const id=button(screen,label);assert.ok(id,JSON.stringify(screen));return act(f,id);};
async function createRule(f,values={},people={},at=BEFORE_FIRST_RUN){
  const ready=await act(f,'v1:b:fixed');
  const schedule=await f.fill(ready,{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25',...values});
  const confirmation=await f.fill(schedule.screen,{participants:['M-1','M-2'],...people});
  const result=await f.at(at,()=>press(f,confirmation.screen,'作成する'));
  assert.match(messageText(result),/✅ 定期支払いを作成しました/);
  return {confirmation:confirmation.screen,result};
}
async function rawTick(f,date){const worker=await f.mf.getWorker();return worker.scheduled({cron:'0 * * * *',scheduledTime:typeof date==='number'?date:Date.parse(date)});}
async function tick(f,date){const result=await rawTick(f,date);assert.deepEqual(result,{outcome:'ok',noRetry:false});return result;}
const table=async(f,name)=>(await f.db.prepare(`SELECT * FROM ${name} ORDER BY rowid`).all()).results;
const configure=async(f,settings)=>(await f.mf.getWorker()).fetch('http://test/__test/settings',{method:'POST',body:JSON.stringify(settings)});
const queries=async f=>(await (await f.mf.getWorker()).fetch('http://test/__test/queries')).json();
async function rename(f,member,name){
 const {screen}=await f.settled(envelope(2,{name:'member-rename',options:[{type:3,name:'member',value:member},{type:3,name:'name',value:name}]}));
 assert.match(messageText(screen),/表示名を変えました/);
}
test('最初に動く日が先月以前なら_確認に警告を出し_作成はできる',async t=>{
 const f=await fixture(t),at='2025-11-26T00:00:00Z';
 const {confirmation}=await f.at(at,()=>createRule(f,{first_run:'2025-10-25'},{},at));
 assert.match(messageText(confirmation),/⚠️ 予定日時を過ぎた回が2件あります（2026年11月分から2026年12月分まで）。作成するとすぐ、立替2件・合計2,400円を自動登録します。/);
 assert.equal((await table(f,'billing_rules')).length,1);
 assert.equal(messageText(f.posts[0]),'定期支払い：家賃　1,200円\n支払：利用者1\n\n> **利用者1**　600円（**＋600円**）\n> **利用者2**　600円（**−600円**）\n\n固定型・1か月ごと\n初回：2026年11月分（2025/10/25（土） 18:00 JST）');
});
test('予定日時の前には_定時処理が動いても記録しない',async t=>{
 const f=await fixture(t);await createRule(f);
 await tick(f,'2026-11-25T08:59:59Z');
 assert.deepEqual(await table(f,'ledger_events'),[]);
});
test('同じ回の定時処理が2回動いても_立替は1件で残高も一度分だけ変わる',async t=>{
 const f=await fixture(t);await createRule(f);
 await tick(f,'2026-11-25T09:00:00Z');await tick(f,'2026-11-25T09:00:00Z');
 assert.equal((await table(f,'ledger_events')).length,1);
 assert.deepEqual(await table(f,'accounting_confirmations'),[]);
 assert.deepEqual((await table(f,'expense_shares')).map(r=>[r.member,r.share_n,r.share_d]),[[1,'600','1'],[2,'600','1']]);
 const balances=await act(f,'v1:e:balances');assert.match(JSON.stringify(balances),/600/);
});
test('二つの定時処理が同時に同じ回を処理しても_立替は1件になる',async t=>{
 const f=await fixture(t,{TEST_BILLING_BARRIER:'1'});await createRule(f);
 await Promise.all([tick(f,'2026-11-25T09:00:00Z'),tick(f,'2026-11-25T09:00:00Z')]);
 assert.deepEqual((await table(f,'ledger_records')).map(r=>[r.no,r.family]),[[1,'expense']]);
 assert.equal((await table(f,'billing_occurrences')).length,1);
 assert.deepEqual((await table(f,'test_billing_barrier')).map(r=>r.arrival).sort(),[1,2]);
});
test('定時処理が3日止まっていても_次に動いたときに予定が来た回をすべて記録する',async t=>{
 const f=await fixture(t);
 await createRule(f,{first_month:'2026-10',first_run:'2026-10-25'});
 await tick(f,'2026-11-28T09:00:00Z');
 assert.deepEqual((await table(f,'billing_occurrences')).map(r=>r.month),['2026-10','2026-11']);
 assert.deepEqual((await table(f,'ledger_records')).map(r=>r.no),[1,2]);
});
test('自動で記録した立替は_操作者が自動登録で_対象月だけを示す',async t=>{
 const f=await fixture(t);await createRule(f,{interval:'2'});await tick(f,'2026-11-25T09:00:00Z');
 assert.equal((await table(f,'ledger_events'))[0].actor,'recurring');
 assert.match(messageText(f.posts[1]),/\*\*対象\*\*：2026年11〜12月分/);assert.doesNotMatch(messageText(f.posts[1]),/R-1/);assert.match(messageText(f.posts[1]),/自動登録/);
 assert.doesNotMatch(messageText(f.posts[1]),/<@>/);
 const detail=await act(f,'v1:e:detail:billing_1_2026-11');assert.match(JSON.stringify(detail),/自動登録/);
});
for(const [reason,state] of [['今回は請求がなかった','請求なし'],['誤登録','取消済み']]){
 test(`自動で記録した立替を${reason}で取り消すと_その回は${state}になり_定時処理は記録し直さない`,async t=>{
  const f=await fixture(t);await createRule(f);await tick(f,'2026-11-25T09:00:00Z');
  const choices=await act(f,'v1:r:change:billing_1_2026-11:cancel');
  const confirmation=await press(f,choices,reason);
  const confirm=confirmation.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:'));
  assert.ok(confirm,JSON.stringify(confirmation));await act(f,confirm.custom_id);
  await tick(f,'2026-11-26T09:00:00Z');
  assert.equal((await table(f,'ledger_events')).length,2);
  const detail=await act(f,'v1:b:detail:1');assert.match(JSON.stringify(detail),new RegExp(state));
 });
}
test('一時立替の取消には_今回は請求がなかったを選べない',async t=>{
 const f=await fixture(t);const {screen}=await f.fill(await f.prepare());
 await press(f,screen,'この内容で登録');
 const record=(await table(f,'ledger_records'))[0].record;
 const choices=await act(f,`v1:r:change:${record}:cancel`);
 assert.equal(button(choices,'今回は請求がなかった'),undefined);
});
test('終了した月より後の回は_記録しない_終了した設定はもう一度終了できない',async t=>{
 const f=await fixture(t);await createRule(f);
 const ready=await act(f,'v1:b:end:1');const {screen}=await f.fill(ready,{last_month:'2026-11'});
 assert.match(messageText(screen),/終了のやり直しができません/);
 await press(f,screen,'この対象月までで終了');
 await tick(f,'2027-01-25T09:00:00Z');
 assert.deepEqual((await table(f,'billing_occurrences')).map(r=>r.month),['2026-11']);
 const detail=await act(f,'v1:b:detail:1');assert.equal(button(detail,'終了する'),undefined);
 const retry=await act(f,'v1:b:end:1');assert.match(messageText(retry),/変更・終了/);
});
test('R番号は作るたびに1つ進み_番号を使い回さない',async t=>{
 const f=await fixture(t);await createRule(f);await createRule(f);
 assert.deepEqual((await table(f,'billing_rules')).map(r=>r.no),[1,2]);
});
test('負担者が脱退していても_名前で指定した負担者のまま記録する',async t=>{
 const f=await fixture(t);await createRule(f);
 await f.db.prepare('UPDATE accounting_members SET active=0 WHERE guild=? AND member_no=2').bind(guild).run();
 await tick(f,'2026-11-25T09:00:00Z');
 assert.deepEqual((await table(f,'expense_shares')).map(r=>[r.member,r.name,r.share_n,r.share_d]),[[1,'利用者1','600','1'],[2,'利用者2','600','1']]);
});

test('batchの途中で失敗したら_回も立替も投稿予約も残さず_次の定時処理で一度だけ記録する',async t=>{
 const f=await fixture(t,{TEST_BILLING_FAILURE:'middle'});await createRule(f);
 assert.deepEqual(await rawTick(f,'2026-11-25T09:00:00Z'),{outcome:'exception',noRetry:false});
 for(const name of ['billing_occurrences','ledger_records','expense_versions','expense_shares','ledger_events','ledger_posts','billing_occurrence_records'])assert.deepEqual(await table(f,name),[]);
 await tick(f,'2026-11-26T09:00:00Z');assert.equal((await table(f,'ledger_events')).length,1);
});
test('保存成功後に応答が失われても_次の定時処理で同じ回を増やさない',async t=>{
 const f=await fixture(t,{TEST_BILLING_FAILURE:'reply'});await createRule(f);
 assert.deepEqual(await rawTick(f,'2026-11-25T09:00:00Z'),{outcome:'exception',noRetry:false});
 assert.equal((await table(f,'ledger_events')).length,1);
 assert.deepEqual((await table(f,'ledger_posts')).map(r=>r.status),['sent']);
 assert.equal(f.posts.length,2);
 await tick(f,'2026-11-26T09:00:00Z');assert.equal((await table(f,'ledger_events')).length,1);
 assert.deepEqual((await table(f,'ledger_posts')).map(r=>r.status),['sent']);
 assert.equal(f.posts.length,2);
});
test('別の回が同じE番号とイベント番号を先に保存したら_採番し直して両方を記録する',async t=>{
 const f=await fixture(t,{TEST_BILLING_FAILURE:'number'});await createRule(f);await createRule(f);
 await tick(f,'2026-11-25T09:00:00Z');
 assert.deepEqual((await table(f,'ledger_records')).map(r=>[r.record,r.no]),[['billing_2_2026-11',1],['billing_1_2026-11',2]]);
 assert.deepEqual((await table(f,'ledger_events')).map(r=>r.seq),[1,2]);
});
test('保存直前に終了が確定したら_終了境界より後の回は何も書かない',async t=>{
 const f=await fixture(t,{TEST_BILLING_ENDING_RACE:'2026-11'});await createRule(f);
 await tick(f,'2026-11-25T09:00:00Z');await tick(f,'2026-12-25T09:00:00Z');
 assert.deepEqual((await table(f,'billing_occurrences')).map(r=>r.month),['2026-11']);
 assert.equal((await table(f,'ledger_events')).length,1);
});
test('作成確認を再送しても設定は一つで_古い破棄から確定済み設定を消せない',async t=>{
 const f=await fixture(t);const {confirmation}=await createRule(f);
 await press(f,confirmation,'作成する');assert.equal((await table(f,'billing_rules')).length,1);
 const discarded=await press(f,confirmation,'下書きを破棄');assert.match(messageText(discarded),/変更・終了/);
 assert.equal((await table(f,'billing_rules')).length,1);
});
test('下書きを編集したら_前の確認は使えず_破棄した確認からも作成できない',async t=>{
 const f=await fixture(t);const schedule=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const {screen:old}=await f.fill(schedule.screen,{participants:['M-1','M-2']});
 const edit=await press(f,old,'予定を編集');const newer=await f.fill(edit,{title:'新しい家賃'});
 const rejected=await press(f,old,'作成する');assert.match(messageText(rejected),/変更・終了/);
 const {screen:next}=await f.fill(newer.screen);
 await press(f,next,'下書きを破棄');await press(f,next,'作成する');
 assert.deepEqual(await table(f,'billing_rules'),[]);
});
test('一時立替と定期設定の入力は同時に持てず_古いフォームから上書きしない',async t=>{
 const f=await fixture(t);const ordinary=await f.prepare();
 const recurring=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const {screen:rejected}=await f.fill(ordinary);assert.match(messageText(rejected),/下書きがあります/);
 const draft=await f.db.prepare('SELECT form FROM accounting_drafts').first();assert.equal(JSON.parse(draft.form).billing.expense.title,'家賃');
 assert.match(messageText((await f.click('v1:r:new')).data),/入力途中の下書きがあります/);
});
test('自動登録した立替を訂正して精算すると_差分を含めて一度だけ締める',async t=>{
 const f=await fixture(t);await createRule(f);await tick(f,'2026-11-25T09:00:00Z');
 const ready=await act(f,'v1:r:change:billing_1_2026-11:correct');
 const {screen}=await f.fill(ready,{amount:'1400'});
 await press(f,screen,'この内容で訂正');
 const plan=await act(f,'v1:s:new');await press(f,plan,'この案で精算を確定');
 assert.deepEqual((await table(f,'ledger_events')).map(r=>r.kind),['expense_registered','expense_corrected','settlement_confirmed']);
 assert.equal((await table(f,'settlement_assignments')).length,2);
 assert.match(JSON.stringify(await act(f,'v1:b:detail:1')),/1,400円/);
});

for(const [split,values,expected] of [['ratio',{share0:'1',share1:'2'},[[1,'400','1'],[2,'800','1']]],['amounts',{share0:'500',share1:'700'},[[1,'500','1'],[2,'700','1']]]]){
 test(`${split}の設定は配分の入力だけを保存し_回の登録時に負担額を計算する`,async t=>{
  const f=await fixture(t);
  const schedule=await f.fill(await act(f,'v1:b:fixed'),{title:'水道',amount:'1200',interval:'2',first_month:'2026-11',first_run:'2026-11-25'});
  const people=await f.fill(schedule.screen,{participants:['M-1','M-2'],split:[split]});
  const confirmation=await f.fill(people.screen,values);
  await f.at(BEFORE_FIRST_RUN,()=>press(f,confirmation.screen,'作成する'));
  const columns=(await f.db.prepare('PRAGMA table_info(billing_rule_shares)').all()).results.map(r=>r.name);assert.equal(columns.includes('share_n'),false);
  await tick(f,'2026-11-25T09:00:00Z');
  assert.deepEqual((await table(f,'expense_shares')).map(r=>[r.member,r.share_n,r.share_d]),expected);
  assert.deepEqual((await f.db.prepare('PRAGMA foreign_key_check').all()).results,[]);
 });
}
test('立替の取消は定期設定の入力中にも使え_入力の内容と版を変えない',async t=>{
 const f=await fixture(t);await createRule(f);await tick(f,'2026-11-25T09:00:00Z');
 await f.fill(await act(f,'v1:b:fixed'),{title:'次の設定',amount:'300',interval:'1',first_month:'2026-12',first_run:'2026-12-25'});
 const before=await f.db.prepare('SELECT draft_id,revision,edited_at,form FROM accounting_drafts').first();
 const choices=await act(f,'v1:r:change:billing_1_2026-11:cancel');const confirmation=await press(f,choices,'今回は請求がなかった');
 const confirm=confirmation.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:'));assert.ok(confirm,JSON.stringify(confirmation));
 await act(f,confirm.custom_id);
 assert.deepEqual(await f.db.prepare('SELECT draft_id,revision,edited_at,form FROM accounting_drafts').first(),before);
 assert.deepEqual((await table(f,'ledger_events')).map(r=>r.kind),['expense_registered','expense_cancelled']);
});
test('同じフォームを再送しても下書きの版は進まず_確認は同じ入力を示す',async t=>{
 const f=await fixture(t);const submitted=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const before=await f.db.prepare('SELECT draft_id,revision,edited_at,form FROM accounting_drafts').first();
 await f.settled(submitted.event);
 assert.deepEqual(await f.db.prepare('SELECT draft_id,revision,edited_at,form FROM accounting_drafts').first(),before);
});

test('終了の確認は境界より後の取消済み立替も数え_終了しても既存の回と履歴を残す',async t=>{
 const f=await fixture(t);await createRule(f,{first_month:'2026-10',first_run:'2026-10-25'});
 await tick(f,'2026-11-25T09:00:00Z');
 const choices=await act(f,'v1:r:change:billing_1_2026-11:cancel');const cancel=await press(f,choices,'誤登録');
 await act(f,cancel.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:')).custom_id);
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-10'});
 assert.match(messageText(screen),/1件（2026-11）/);
 await press(f,screen,'この対象月までで終了');
 assert.deepEqual((await table(f,'billing_occurrences')).map(r=>r.month),['2026-10','2026-11']);
 assert.equal((await table(f,'ledger_events')).length,3);
});

for(const [name,invalid] of [['周期0',{interval:'0'}],['存在しない日付',{first_run:'2026-02-30'}]]){
 test(`${name}の提出後は_フォームを開き直して正しい予定を保存できる`,async t=>{
  const f=await fixture(t);
  const {screen}=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25',...invalid});
  assert.match(button(screen,'結果を再確認'),/^v1:b:o:/);
  assert.deepEqual(await table(f,'billing_submissions'),[]);
  const corrected=await f.fill(screen,{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'},'結果を再確認');
  assert.match(button(corrected.screen,'分担を入力'),/^v1:b:o:/);
  assert.equal((await table(f,'billing_submissions')).length,1);
 });
}

test('個別金額の合計が違う提出後も_再入力して作成確認に進める',async t=>{
 const f=await fixture(t);
 const schedule=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const people=await f.fill(schedule.screen,{participants:['M-1','M-2'],split:['amounts']});
 const invalid=await f.fill(people.screen,{share0:'500',share1:'600'});
 assert.match(button(invalid.screen,'結果を再確認'),/^v1:b:o:/);
 const corrected=await f.fill(invalid.screen,{share0:'500',share1:'700'},'結果を再確認');
 assert.match(button(corrected.screen,'作成する'),/^v1:b:create:/);
});

test('モーダル提出の経路をボタンとして送っても_下書きを保存しない',async t=>{
 const f=await fixture(t);const ready=await act(f,'v1:b:fixed');
 const opened=await f.click(button(ready,'予定を入力'));
 const components=opened.data.components.map(c=>({type:18,component:{...c.component,value:({title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'})[c.component.custom_id]}}));
 await f.settled(envelope(3,{component_type:2,custom_id:opened.data.custom_id,components},{message:owned}));
 assert.deepEqual(await table(f,'billing_submissions'),[]);
});

for(const last of ['2026-10','2026-12']){
 test(`初回より前か周期に合わない終了月${last}は_理由を示して再入力できる`,async t=>{
  const f=await fixture(t);await createRule(f,{interval:'2'});
  const invalid=await f.fill(await act(f,'v1:b:end:1'),{last_month:last});
  assert.equal(messageText(invalid.screen),'⚠️ エラー\n最後の対象月は、最初の対象月以降で周期に合う対象開始月を指定してください。');
  const corrected=await f.fill(invalid.screen,{last_month:'2026-11'},'結果を再確認');
  assert.match(button(corrected.screen,'この対象月までで終了'),/^v1:b:end_confirm:/);
 });
}

test('変動型が最後のR番号を持っていても_次の固定型はその次の番号を使う',async t=>{
 const f=await fixture(t);await createRule(f);
 await f.db.prepare("INSERT INTO billing_rules VALUES(?,2,'variable',1,'2026-11','2026-11-25',?,0,'variable-rule')").bind(guild,actor).run();
 await createRule(f);
 assert.deepEqual((await table(f,'billing_rules')).map(r=>[r.no,r.kind]),[[1,'fixed'],[2,'variable'],[3,'fixed']]);
});

test('作成確認の後に改名したら_候補変更を示し_設定を作らず下書きを残す',async t=>{
 const f=await fixture(t);
 const schedule=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const {screen}=await f.fill(schedule.screen,{participants:['M-1','M-2']});
 await rename(f,'M-2','新しい名前');
 const before=await table(f,'accounting_drafts');
 const rejected=await press(f,screen,'作成する');
 assert.equal(messageText(rejected),'⚠️ エラー\n会計候補が変わりました。準備し直してください。');
 assert.deepEqual(await table(f,'billing_rules'),[]);
 assert.deepEqual(await table(f,'accounting_drafts'),before);
});

test('作成の保存直前に名簿が変わっても_候補変更を示し_8回の再試行をしない',async t=>{
 const f=await fixture(t,{TEST_BILLING_ROSTER_RACE:'1'});
 const schedule=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const {screen}=await f.fill(schedule.screen,{participants:['M-1','M-2']});
 await queries(f);
 const rejected=await press(f,screen,'作成する');
 assert.equal(messageText(rejected),'⚠️ エラー\n会計候補が変わりました。準備し直してください。');
 assert.deepEqual(await table(f,'billing_rules'),[]);
 assert.equal((await queries(f)).filter(q=>q?.startsWith('INSERT INTO billing_rules')).length,1);
});

test('設定作成後に改名すると_次の自動登録は最新名で_登録済みの立替は旧名を保つ',async t=>{
 const f=await fixture(t);await createRule(f);
 await tick(f,'2026-11-25T09:00:00Z');
 const original=await table(f,'expense_versions'),originalShares=await table(f,'expense_shares');
 await rename(f,'M-1','新しい支払者');await rename(f,'M-2','新しい負担者');
 await tick(f,'2026-12-25T09:00:00Z');
 assert.deepEqual((await table(f,'expense_versions')).map(r=>r.payer_name),['利用者1','新しい支払者']);
 assert.deepEqual((await table(f,'expense_shares')).map(r=>r.name),['利用者1','利用者2','新しい支払者','新しい負担者']);
 assert.deepEqual((await table(f,'expense_versions')).slice(0,1),original);
 assert.deepEqual((await table(f,'expense_shares')).slice(0,2),originalShares);
 const old=await act(f,'v1:e:detail:billing_1_2026-11'),next=await act(f,'v1:e:detail:billing_1_2026-12');
 assert.match(JSON.stringify(old),/利用者1/);assert.doesNotMatch(JSON.stringify(old),/新しい/);
 assert.match(JSON.stringify(next),/新しい支払者/);assert.match(JSON.stringify(next),/新しい負担者/);
});

test('自動登録の保存直前に改名しても_名簿を読み直して新名で一度だけ保存する',async t=>{
 const f=await fixture(t,{TEST_BILLING_AUTO_RENAME:'1'});await createRule(f);
 await tick(f,'2026-11-25T09:00:00Z');
 assert.deepEqual((await table(f,'expense_versions')).map(r=>r.payer_name),['保存直前の新名']);
 assert.deepEqual((await table(f,'expense_shares')).map(r=>r.name),['保存直前の新名','利用者2']);
 assert.equal((await table(f,'billing_occurrences')).length,1);
});

for(const [name,settings] of [['チャンネルID不正',{ACCOUNTING_CHANNEL_ID:'invalid'}],['トークン未設定',{DISCORD_BOT_TOKEN:null}]]){
 test(`${name}なら_設定の投稿予約をpendingのまま保ち_設定を直すと送れる`,async t=>{
  const f=await fixture(t);await createRule(f,{first_run:'2027-11-25'});
  await f.db.prepare("UPDATE billing_rule_posts SET status='pending',message_id=NULL").run();
  const count=f.posts.length;await configure(f,settings);
  assert.deepEqual(await rawTick(f,'2026-11-25T09:00:00Z'),{outcome:'exception',noRetry:false});
  assert.equal((await table(f,'billing_rule_posts'))[0].status,'pending');assert.equal(f.posts.length,count);
  await configure(f,{});await tick(f,'2026-11-25T09:00:00Z');
  assert.equal((await table(f,'billing_rule_posts'))[0].status,'sent');assert.equal(f.posts.length,count+1);
 });
}

test('Discordが不正な投稿IDを返しても_設定の投稿にそのIDを保存しない',async t=>{
 const f=await fixture(t);f.fault.messageId='invalid';await createRule(f);
 assert.deepEqual((await table(f,'billing_rule_posts')).map(r=>[r.status,r.message_id]),[['sent',null]]);
});

test('配送済みの過去の回は_次のCronで台帳を読み直さず_投稿のclaimもしない',async t=>{
 const f=await fixture(t);await createRule(f,{first_month:'2026-09',first_run:'2026-09-25'});
 await tick(f,'2026-11-25T09:00:00Z');const count=f.posts.length;await queries(f);
 await tick(f,'2026-11-26T09:00:00Z');
 const sql=await queries(f);
 assert.deepEqual(sql.filter(q=>q?.includes('FROM ledger_events')),[]);
 assert.deepEqual(sql.filter(q=>q?.startsWith('UPDATE billing_rule_posts')),[]);
 assert.equal(f.posts.length,count);
});

for(const [name,status] of [['失敗','failed'],['送信中','sending']]){
 test(`${name}の公開投稿は_1時間後の定時処理で遅れた投稿として送り直し_送れたら増やさない`,async t=>{
  const f=await fixture(t);await createRule(f);await tick(f,'2026-11-25T09:00:00Z');
  await f.db.prepare('UPDATE ledger_posts SET status=?,message_id=NULL').bind(status).run();
  const count=f.posts.length;
  await tick(f,'2026-11-25T09:30:00Z');assert.equal(f.posts.length,count);
  await tick(f,'2026-11-25T10:00:00Z');assert.equal(f.posts.length,count+1);
  assert.equal(f.posts.at(-1).content,'-# 遅れて投稿');
  assert.deepEqual(f.posts.at(-1).embeds,f.posts.at(-2).embeds);
  assert.equal((await table(f,'ledger_posts'))[0].status,'sent');
  await queries(f);await tick(f,'2026-11-25T11:00:00Z');
  assert.equal(f.posts.length,count+1);
  assert.deepEqual((await queries(f)).filter(q=>q?.includes('FROM ledger_events')),[]);
 });
}

test('止まった公開投稿の定時処理が同時に2回動いても_1件だけ送る',async t=>{
 const f=await fixture(t);await createRule(f);await tick(f,'2026-11-25T09:00:00Z');
 await f.db.prepare("UPDATE ledger_posts SET status='sending',message_id=NULL").run();
 const count=f.posts.length;f.fault.postReplyDelayMs=300;
 await Promise.all([1,2].map(()=>tick(f,'2026-11-25T10:00:00Z')));
 assert.equal(f.posts.length,count+1);assert.equal((await table(f,'ledger_posts'))[0].status,'sent');
});

for(const {name,code,expected} of [{name:'投稿が消えていれば_直し終えたことにする',code:10008,expected:'sent'},{name:'チャンネルが見つからなければ_あとで直せるように残す',code:10003,expected:'failed'}])
 test(`依頼の結果を直すとき${name}`,async t=>{
  const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
  const {screen}=await f.fill(await act(f,'v1:b:register:1:2026-11'),{amount:'1200'});
  f.fault.requestEditStatus=404;f.fault.requestEditResponse={code};
  await press(f,screen,'この内容で登録');
  assert.equal((await table(f,'billing_requests'))[0].result_status,expected);
 });

test('失敗が続く公開投稿は_間隔を広げながら3日まで送り直してやめる',async t=>{
 const f=await fixture(t);await createRule(f);const count=f.posts.length;f.fault.postStatus=500;
 const start=Date.parse('2026-11-25T09:00:00Z'),tried=[];
 for(let hour=0;hour<=100;hour++){
  const before=f.posts.length;await tick(f,start+hour*3600000);
  if(f.posts.length>before)tried.push(hour);
 }
 assert.deepEqual(tried,[0,1,2,4,8,16,32,64]);assert.equal(f.posts.length,count+tried.length);
 assert.equal((await table(f,'ledger_posts'))[0].status,'failed');
});

test('時刻を残す前に止まった公開投稿は_自動で送らない',async t=>{
 const f=await fixture(t);await createRule(f);await tick(f,'2026-11-25T09:00:00Z');
 await f.db.prepare("UPDATE ledger_posts SET status='failed',message_id=NULL,first_tried=NULL,tried=NULL").run();
 const count=f.posts.length;await tick(f,'2026-11-25T10:00:00Z');assert.equal(f.posts.length,count);
});

test('定時処理は_18時にだけ定期支払いの記録を作る',async t=>{
 const f=await fixture(t);await createRule(f);
 for(const time of ['2026-11-25T08:00:00Z','2026-11-25T10:00:00Z'])await tick(f,time);
 assert.deepEqual(await table(f,'ledger_events'),[]);
 await tick(f,'2026-11-26T09:00:00Z');assert.equal((await table(f,'ledger_events')).length,1);
});

test('同じ終了確認が保存直前に重なっても_両方とも同じ終了結果になる',async t=>{
 const f=await fixture(t,{TEST_BILLING_DUPLICATE:'end'});await createRule(f);
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});
 const result=await press(f,screen,'この対象月までで終了');
 assert.equal(messageText(result),'✅ 定期支払いを終了しました');
 assert.equal((await table(f,'billing_rule_endings')).length,1);
});

test('同じ破棄確認が保存直前に重なっても_両方とも破棄済みの結果になる',async t=>{
 const f=await fixture(t,{TEST_BILLING_DUPLICATE:'discard'});
 const {screen}=await f.fill(await act(f,'v1:b:fixed'),{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const choice=await act(f,'v1:b:new');
 const result=await press(f,choice,'下書きを破棄');
 assert.equal(messageText(result),'下書きを破棄しました。');
 assert.equal((await table(f,'draft_requests')).length,1);
 assert.equal((await table(f,'accounting_drafts'))[0].form,null);
});

test('毎月の予定は対象月を一度だけ示し_終了後に残る立替が0件なら空括弧を出さない',async t=>{
 const f=await fixture(t);const {confirmation}=await createRule(f);
 assert.match(messageText(confirmation),/・2026年11月分 → 2026\/11\/25（水）/);assert.doesNotMatch(messageText(confirmation),/2026-11〜2026-11/);
 assert.match(messageText((await act(f,'v1:b:list:0'))),/2026年11月分（2026\/11\/25（水） 18:00 JST）/);
 assert.match(messageText((await act(f,'v1:b:detail:1'))),/次回：2026年11月分（2026\/11\/25（水） 18:00 JST）/);
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});
 assert.match(messageText(screen),/0件\n/);assert.doesNotMatch(messageText(screen),/0件（）/);
});

async function createVariable(f, values={}, people={}, at=BEFORE_FIRST_RUN) {
 const ready=await act(f,'v1:b:variable');
 const schedule=await f.fill(ready,{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25',...values});
 assert.deepEqual(schedule.opened.data.components.map(x=>x.component.custom_id),['title','interval','first_month','first_run']);
 const confirmation=await f.fill(schedule.screen,{participants:['M-1','M-2'],...people});
 assert.deepEqual(confirmation.opened.data.components.map(x=>x.component.custom_id),['payer','participants','split']);
 const result=await f.at(at,()=>press(f,confirmation.screen,'作成する'));
 assert.match(messageText(result),/✅ 定期支払いを作成しました/);
 return confirmation.screen;
}
const requestCode=(action,month='2026-11',no=1)=>'v1:b:'+action+':'+no+':'+month;
async function amountDraft(f, amount='1200', month='2026-11') {
 const ready=await act(f,requestCode('register',month));
 const result=await f.fill(ready,{amount});
 assert.deepEqual(result.opened.data.components.map(x=>x.component.custom_id),['amount']);
 return result.screen;
}
async function endVariable(f,last='2026-11') {
 const ready=await act(f,'v1:b:end:1');
 const confirmation=await f.fill(ready,{last_month:last});
 return press(f,confirmation.screen,'この対象月までで終了');
}
test('変動型の定時処理は_立替を作らず_依頼を1件だけ投稿する',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 assert.deepEqual(await table(f,'ledger_events'),[]);
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.rule,r.month,r.status]),[[1,'2026-11','sent']]);
 assert.equal(f.posts.length,2);
 assert.equal(messageText(f.posts[1]),'<@'+actor+'>\n金額の登録をお願いします：電気代\n対象：2026年11月分\n支払った人：利用者1\n負担する人：利用者1、利用者2\n分け方：均等');
 assert.deepEqual(f.posts[1].allowed_mentions,{parse:[],users:[actor]});
 assert.deepEqual((await table(f,'billing_rule_versions')).map(r=>r.amount),[null]);
 const detail=await act(f,'v1:b:detail:1'),occurrence=await pick(f,detail,'v1:b:occurrence:1:2026-11');assert.ok(button(occurrence,'金額を登録'));assert.ok(button(occurrence,'今回は請求なし'));
});
test('同じ回の定時処理が2回動いても_依頼は1件だけ',async t=>{
 const f=await fixture(t);await createVariable(f);
 await Promise.all([tick(f,'2026-11-25T09:00:00Z'),tick(f,'2026-11-25T09:00:00Z')]);
 await tick(f,'2026-11-26T09:00:00Z');
 assert.equal(f.posts.length,2);assert.equal((await table(f,'billing_occurrences')).length,1);assert.equal((await table(f,'billing_requests')).length,1);
});

for(const status of [429,500])test(`依頼の投稿が${status}で失敗したら_次のCronで再送し_成功後は増やさない`,async t=>{
 const f=await fixture(t);await createVariable(f);f.fault.postStatus=status;
 await tick(f,'2026-11-25T09:00:00Z');
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.status,r.message_id]),[['failed',null]]);
 const count=f.posts.length;f.fault.postStatus=200;
 await tick(f,'2026-11-26T09:00:00Z');
 const request=(await table(f,'billing_requests'))[0];
 assert.equal(request.status,'sent');assert.ok(request.message_id);assert.equal(f.posts.length,count+1);
 assert.deepEqual(f.posts.at(-1),{...f.posts.at(-2),content:`-# 遅れて投稿\n${f.posts.at(-2).content}`});
 await tick(f,'2026-11-27T09:00:00Z');
 assert.equal(f.posts.length,count+1);assert.equal((await table(f,'billing_occurrences')).length,1);assert.equal((await table(f,'billing_requests')).length,1);
 assert.deepEqual(await table(f,'ledger_events'),[]);
});

test('依頼の投稿が成否不明のsendingなら_次の定時処理で送り直し_送れたら増やさない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 await f.db.prepare("UPDATE billing_requests SET status='sending',message_id=NULL").run();
 const count=f.posts.length;
 for(const time of ['2026-11-25T10:00:00Z','2026-11-25T11:00:00Z'])await tick(f,time);
 assert.equal(f.posts.length,count+1);
 const [request]=await table(f,'billing_requests');
 assert.equal(request.status,'sent');assert.ok(request.message_id);
});

async function waitingOccurrenceFromMenu(f,requests) {
 await createVariable(f);
 f.fault.postStatus=500;
 // 投稿が止まった時点の保存状態を与え、Cronによる再送を挟まず画面から操作する。
 await f.db.batch([
  f.db.prepare('INSERT INTO billing_occurrences(guild,rule,month,created_at) VALUES(?,1,?,?)').bind(guild,'2026-11',Date.parse('2026-11-25T09:00:00Z')),
  ...requests.map(status=>f.db.prepare('INSERT INTO billing_requests(guild,rule,month,status) VALUES(?,1,?,?)').bind(guild,'2026-11',status)),
 ]);
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.status,r.message_id]),requests.map(status=>[status,null]));
 const menu=await f.call(envelope(2,{name:'menu'}));
 assert.equal(menu.type,4);
 const account=await f.click(button(menu.data,'会計'));
 assert.equal(account.type,7);
 const rules=await press(f,account.data,'定期支払い');
 const detail=await pick(f,rules,'v1:b:detail:1');
 assert.match(messageText(detail),/2026年11月分：登録待ち/);
 assert.equal(button(detail,'金額を登録'),undefined);
 assert.equal(button(detail,'今回は請求なし'),undefined);
 const list=await press(f,detail,'請求回を見る');
 assert.equal(messageText(list),'電気代の請求回（1/1ページ）\n2026年11月分：登録待ち\n-# ID: R-1');
 const occurrence=await pick(f,list,'v1:b:occurrence:1:2026-11');
 assert.equal(messageText(occurrence),'電気代（2026年11月分）\n2026年11月分（2026/11/25（水） 18:00 JST）\n登録待ち\n-# ID: R-1');
 assert.equal(button(occurrence,'金額を登録'),'v1:b:register:1:2026-11');
 assert.equal(button(occurrence,'今回は請求なし'),'v1:b:skipdetail:1:2026-11');
 assert.deepEqual(await table(f,'ledger_records'),[]);
 assert.deepEqual(await table(f,'billing_skips'),[]);
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.status,r.message_id]),requests.map(status=>[status,null]));
 return {detail,occurrence};
}

for(const {name,requests} of [
 {name:'成否不明のsending',requests:['sending']},
 {name:'失敗のfailed',requests:['failed']},
 {name:'未作成',requests:[]},
]) {
 test(`依頼が${name}でも_メニューの回一覧から登録待ち回を見つけて金額を登録できる`,async t=>{
  const f=await fixture(t);
  const {occurrence}=await waitingOccurrenceFromMenu(f,requests);
  const ready=await press(f,occurrence,'金額を登録');
  const draft=await f.fill(ready,{amount:'1200'});
  await press(f,draft.screen,'この内容で登録');
  assert.deepEqual((await table(f,'ledger_records')).map(r=>[r.family,r.no]),[['expense',1]]);
  assert.deepEqual((await table(f,'billing_occurrence_records')).map(r=>[r.rule,r.month]),[[1,'2026-11']]);
  assert.deepEqual((await table(f,'expense_shares')).map(r=>[r.member,r.share_n,r.share_d]),[[1,'600','1'],[2,'600','1']]);
  assert.deepEqual(await table(f,'billing_skips'),[]);
  const current=await act(f,'v1:b:occurrence:1:2026-11');
  assert.equal(messageText(current),'電気代（2026年11月分）\n2026年11月分（2026/11/25（水） 18:00 JST）\n登録\n-# ID: R-1');
  assert.equal(button(current,'金額を登録'),undefined);
  assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.status,r.message_id]),requests.map(status=>[status,null]));
 });
 test(`依頼が${name}でも_メニューの設定詳細から登録待ち回を見つけて今回は請求なしにできる`,async t=>{
  const f=await fixture(t);
  const {detail}=await waitingOccurrenceFromMenu(f,requests);
  const before=await act(f,'v1:e:balances');
  const confirmation=await press(f,await pick(f,detail,'v1:b:occurrence:1:2026-11'),'今回は請求なし');
  assert.match(messageText(confirmation),/対象：2026年11月分/);
  assert.match(messageText(confirmation),/立替も残高の変更もありません/);
  await press(f,confirmation,'請求なしにする');
  assert.deepEqual((await table(f,'billing_skips')).map(r=>[r.rule,r.month,r.actor]),[[1,'2026-11',actor]]);
  assert.deepEqual(await table(f,'ledger_records'),[]);
  assert.deepEqual(await table(f,'ledger_events'),[]);
  assert.deepEqual(await table(f,'billing_occurrence_records'),[]);
  assert.deepEqual(await act(f,'v1:e:balances'),before);
  const current=await act(f,'v1:b:occurrence:1:2026-11');
  assert.match(messageText(current),/\n請求なし\n-# ID: R-1$/);
  assert.equal(button(current,'今回は請求なし'),undefined);
  assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.status,r.message_id]),requests.map(status=>[status,null]));
 });
}

test('依頼から金額を登録すると_設定の支払者と分け方で立替を登録し_その回に結びつく',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const screen=await amountDraft(f);assert.match(messageText(screen),/\*\*対象\*\*：2026年11月分/);
 await press(f,screen,'この内容で登録');
 assert.deepEqual((await table(f,'ledger_records')).map(r=>[r.family,r.no]),[['expense',1]]);
 assert.deepEqual((await table(f,'expense_shares')).map(r=>[r.member,r.share_n,r.share_d]),[[1,'600','1'],[2,'600','1']]);
 assert.deepEqual((await table(f,'billing_occurrence_records')).map(r=>[r.rule,r.month]),[[1,'2026-11']]);
 assert.equal((await table(f,'ledger_events'))[0].actor,actor);assert.doesNotMatch(messageText(f.posts.at(-1)),/自動登録/);
});
test('依頼から登録するときに分け方を変えても_設定は変わらない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const before=await table(f,'billing_rule_versions'),shares=await table(f,'billing_rule_shares');
 const draft=await amountDraft(f);const edit=await f.fill(draft,{payer:['M-2'],participants:['M-2','M-3'],split:['ratio']},'今回だけ内容を変える');
 const numbers=await f.fill(edit.screen,{share0:'1',share1:'2'},'比率を入力');
 await press(f,numbers.screen,'この内容で登録');
 assert.deepEqual(await table(f,'billing_rule_versions'),before);assert.deepEqual(await table(f,'billing_rule_shares'),shares);
 const id=(await table(f,'ledger_events'))[0].confirmation;
 assert.deepEqual((await table(f,'expense_versions')).filter(r=>r.confirmation===id).map(r=>r.payer),[2]);assert.deepEqual((await table(f,'expense_shares')).filter(r=>r.confirmation===id).map(r=>[r.member,r.share_n]),[[2,'400'],[3,'800']]);
});
test('依頼から登録した回に_もう一度登録はできない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const draft=await amountDraft(f);await press(f,draft,'この内容で登録');await press(f,draft,'この内容で登録');
 const again=await act(f,requestCode('register'));assert.match(messageText(again),/登録済み/);assert.equal(button(again,'入力フォームを開く'),undefined);
 assert.equal((await table(f,'ledger_records')).length,1);
});
test('請求なしにした回は_立替も残高の変化も作らず_会計履歴に請求なしの行を出す',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const before=await act(f,'v1:e:balances');const confirmation=await act(f,requestCode('skip'));
 assert.ok(button(confirmation,'やめる'));assert.match(messageText(confirmation),/立替も残高の変更もありません/);
 await press(f,confirmation,'請求なしにする');await press(f,confirmation,'請求なしにする');
 assert.deepEqual(await table(f,'ledger_events'),[]);assert.deepEqual(await table(f,'expense_versions'),[]);assert.deepEqual(await table(f,'accounting_confirmations'),[]);
 assert.deepEqual(await act(f,'v1:e:balances'),before);
 const history=await act(f,'v1:e:history:0');assert.match(messageText(history),/電気代/);assert.match(messageText(history),/請求なし \*\*電気代\*\*/);assert.equal((await table(f,'billing_skips')).length,1);
 await tick(f,'2026-11-26T09:00:00Z');assert.equal(f.posts.length,2);
});
test('今回は請求がなかったで取り消した回には_0円相当の行を足さない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');await press(f,await amountDraft(f),'この内容で登録');
 const record=(await table(f,'ledger_records'))[0].record;const reasons=await act(f,'v1:r:change:'+record+':cancel');
 const confirmation=await press(f,reasons,'今回は請求がなかった');const id=confirmation.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:')).custom_id;await act(f,id);
 const history=await act(f,'v1:e:history:0');assert.doesNotMatch(messageText(history),/0円相当/);assert.deepEqual(await table(f,'billing_skips'),[]);assert.equal((await table(f,'ledger_events')).length,2);
});
test('請求なしの確認のあとに別の人が登録していたら_請求なしは確定せず取消へ案内する',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const confirmation=await act(f,requestCode('skip'));
 const other='100000000000000007',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
 const ready=(await f.settled(envelope(3,{component_type:2,custom_id:requestCode('register')},extra))).screen;
 const draft=await f.fill(ready,{amount:'1200'},'入力フォームを開く',extra);
 await f.settled(envelope(3,{component_type:2,custom_id:button(draft.screen,'この内容で登録')},extra));
 const result=await press(f,confirmation,'請求なしにする');assert.match(messageText(result),/登録済み/);assert.ok(button(result,'取消'));assert.deepEqual(await table(f,'billing_skips'),[]);assert.equal((await table(f,'ledger_events'))[0].actor,other);
});
for(const scenario of [
 {winner:'register',loser:'skip',name:'登録',records:1,skips:0,events:1,confirmations:['committed']},
 {winner:'skip',loser:'register',name:'請求なし',records:0,skips:1,events:0,confirmations:['pending']},
])test(`登録と請求なしが双方の事前照合を通っても_${scenario.name}が先に保存したら他方は確定しない`,async t=>{
 const f=await fixture(t,{TEST_VARIABLE_RACE:scenario.winner});await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const skip=await act(f,requestCode('skip')),draft=await amountDraft(f);
 await Promise.all([press(f,skip,'請求なしにする'),press(f,draft,'この内容で登録')]);
 const phases=await table(f,'test_variable_race');
 assert.deepEqual(phases.slice(0,2).map(r=>[r.kind,r.phase]).sort(),[['register','ready'],['skip','ready']]);
 assert.deepEqual(phases.slice(2),[{kind:scenario.winner,phase:'committed'},{kind:scenario.loser,phase:'rejected'}]);
 assert.equal((await table(f,'ledger_records')).length,scenario.records);assert.equal((await table(f,'billing_skips')).length,scenario.skips);
 assert.equal((await table(f,'billing_occurrence_records')).length,scenario.records);assert.equal((await table(f,'ledger_events')).length,scenario.events);
 assert.deepEqual((await table(f,'accounting_confirmations')).map(r=>r.status),scenario.confirmations);
});
test('終了した月より後の回の依頼から金額を登録しようとすると_フォームを開かず終了を示す',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-12-25T09:00:00Z');await endVariable(f);
 const result=await act(f,requestCode('register','2026-12'));assert.match(messageText(result),/この設定は 2026年11月分までで終了しています/);assert.equal(button(result,'入力フォームを開く'),undefined);assert.ok(button(result,'今回は請求なし'));
 await press(f,await act(f,requestCode('skip','2026-12')),'請求なしにする');assert.deepEqual((await table(f,'billing_skips')).map(r=>r.month),['2026-12']);
});
test('フォームを開いたあとに設定が終了したら_確定のときに登録しない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-12-25T09:00:00Z');const draft=await amountDraft(f,'1200','2026-12');await endVariable(f);
 await press(f,draft,'この内容で登録');assert.deepEqual(await table(f,'ledger_records'),[]);assert.deepEqual(await table(f,'billing_occurrence_records'),[]);assert.ok(await f.active());
});
for(const scenario of [
 {name:'登録',finish:async f=>press(f,await amountDraft(f),'この内容で登録'),expected:/金額：1,200円/},
 {name:'請求なし',finish:async f=>press(f,await act(f,requestCode('skip')),'請求なしにする'),expected:/今回は請求なし/},
])test('登録か請求なしを確定すると_依頼の投稿のボタンが消える_'+scenario.name,async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');const request=(await table(f,'billing_requests'))[0];
 await scenario.finish(f);
 const edit=f.edits.get('/api/v10/channels/'+accounting+'/messages/'+request.message_id);assert.ok(edit);assert.deepEqual(edit.components,[]);assert.match(messageText(edit),scenario.expected);assert.equal((await table(f,'billing_requests'))[0].result_status,'sent');
});
test('設定作成後に改名すると_依頼からの次の登録は新しい名前で_登録済みの記録は旧名のまま',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');await press(f,await amountDraft(f),'この内容で登録');
 await rename(f,'M-1','改名した支払者');await rename(f,'M-2','改名した負担者');await tick(f,'2026-12-25T09:00:00Z');const draft=await amountDraft(f,'2400','2026-12');
 await rename(f,'M-1','確定時の名前');await press(f,draft,'この内容で登録');
 const records=await table(f,'ledger_events');assert.equal(records.length,2);
 const first=await act(f,'v1:e:detail:'+records[0].record),second=await act(f,'v1:e:detail:'+records[1].record);
 assert.match(messageText(first),/利用者1/);assert.match(messageText(first),/利用者2/);assert.doesNotMatch(messageText(first),/改名|確定時/);
 assert.match(messageText(second),/確定時の名前/);assert.match(messageText(second),/改名した負担者/);
});

test('請求なしが先に確定したら_開いていた登録確認から立替を作らない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const draft=await amountDraft(f),skip=await act(f,requestCode('skip'));
 await press(f,skip,'請求なしにする');await press(f,draft,'この内容で登録');
 assert.deepEqual(await table(f,'ledger_events'),[]);assert.deepEqual(await table(f,'billing_occurrence_records'),[]);assert.equal((await table(f,'billing_skips')).length,1);
});
for(const scenario of [
 {name:'登録',prepare:amountDraft,confirm:'この内容で登録',rows:'ledger_records'},
 {name:'請求なし',prepare:f=>act(f,requestCode('skip')),confirm:'請求なしにする',rows:'billing_skips'},
]) {
 test(scenario.name+'の保存途中で失敗したら_業務記録も回との関連も残らず_同じ確認からやり直せる',async t=>{
  const f=await fixture(t,{TEST_VARIABLE_FAILURE:'middle'});await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
  const confirmation=await scenario.prepare(f);await press(f,confirmation,scenario.confirm);
  assert.deepEqual(await table(f,'ledger_records'),[]);assert.deepEqual(await table(f,'billing_occurrence_records'),[]);assert.deepEqual(await table(f,'billing_skips'),[]);assert.deepEqual(await table(f,'billing_record_names'),[]);
  await press(f,confirmation,scenario.confirm);assert.equal((await table(f,scenario.rows)).length,1);
 });
 test(scenario.name+'の保存後に応答が失われても_同じ確認の再送で結果へ戻り_記録は増えない',async t=>{
  const f=await fixture(t,{TEST_VARIABLE_FAILURE:'reply'});await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
  const confirmation=await scenario.prepare(f);await press(f,confirmation,scenario.confirm);await press(f,confirmation,scenario.confirm);
  assert.equal((await table(f,scenario.rows)).length,1);
  const request=(await table(f,'billing_requests'))[0];assert.equal(request.result_status,'sent');
 });
}
test('請求なしの保存後に応答が失われても_1回目の確定で成功し依頼の結果更新まで終える',async t=>{
 const f=await fixture(t,{TEST_VARIABLE_FAILURE:'reply'});await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const confirmation=await act(f,requestCode('skip'));
 const result=await press(f,confirmation,'請求なしにする');
 assert.equal(result.content,'✅ 今回は請求なしにしました');
 assert.equal((await table(f,'billing_skips')).length,1);
 assert.equal((await table(f,'billing_requests'))[0].result_status,'sent');
});
test('下書きの保存後に応答が失われても_1回目の提出で次の段階へ進み_下書きは1件だけ保たれる',async t=>{
 const f=await fixture(t,{TEST_BILLING_DRAFT_FAILURE:'reply'});
 const schedule=await f.fill(await act(f,'v1:b:variable'),{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 assert.equal(schedule.screen.embeds.length,0);
 assert.ok(button(schedule.screen,'分担を入力'));
 assert.equal((await table(f,'billing_submissions')).length,1);
 const confirmation=await f.fill(schedule.screen,{participants:['M-1','M-2']});
 assert.ok(button(confirmation.screen,'作成する'));
});
test('登録の保存直前に設定が終了したら_バッチの照合で登録も回との関連も保存しない',async t=>{
 const f=await fixture(t,{TEST_VARIABLE_FAILURE:'end'});await createVariable(f);await tick(f,'2026-12-25T09:00:00Z');
 await press(f,await amountDraft(f,'1200','2026-12'),'この内容で登録');
 assert.deepEqual(await table(f,'ledger_records'),[]);assert.deepEqual(await table(f,'billing_occurrence_records'),[]);assert.deepEqual(await table(f,'billing_record_names'),[]);assert.ok(await f.active());
});
test('変動型で取りこぼした回は周期に沿ってすべて作り_それぞれに依頼を一つだけ送る',async t=>{
 const f=await fixture(t);await createVariable(f,{first_month:'2026-07',first_run:'2026-07-31',interval:'2'});
 await tick(f,'2026-11-30T09:00:00Z');await tick(f,'2026-11-30T09:00:00Z');
 assert.deepEqual((await table(f,'billing_occurrences')).map(r=>r.month),['2026-07','2026-09','2026-11']);
 assert.equal(f.posts.length,4);assert.deepEqual(await table(f,'ledger_events'),[]);assert.match(messageText(f.posts.at(-1)),/2026年11〜12月分/);
});
test('請求なしの確認は_別の人と別チャンネルと期限切れから確定できない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');const confirmation=await act(f,requestCode('skip')),id=button(confirmation,'請求なしにする');
 const other='100000000000000007';await f.settled(envelope(3,{component_type:2,custom_id:id},{member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}}));
 await f.settled(envelope(3,{component_type:2,custom_id:id},{channel_id:'100000000000000008',message:owned}));
 // 確認は追記専用なので時刻を過去へ書き換えず、期限を0にした別確認を試験入力として追加する。
 await f.db.prepare("INSERT INTO billing_skip_confirmations SELECT guild,?,actor,channel,rule,month,0,source FROM billing_skip_confirmations LIMIT 1").bind('00000000000000000000000000000000').run();
 await act(f,'v1:b:skipconfirm:00000000000000000000000000000000');assert.deepEqual(await table(f,'billing_skips'),[]);assert.deepEqual(await table(f,'ledger_records'),[]);
});

test('請求なしの履歴からは_対象の請求回の現在状態を開ける',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');await press(f,await act(f,requestCode('skip')),'請求なしにする');
 const history=await act(f,'v1:e:history:0'),detail=(await f.settled(envelope(3,{component_type:3,custom_id:'v1:e:history:pick',values:[history.components[0].components[0].options[0].value]},{message:owned}))).screen;
 assert.match(messageText(detail),/2026年11月分/);assert.match(messageText(detail),/請求なし/);assert.equal(button(detail,'金額を登録'),undefined);assert.equal(button(detail,'今回は請求なし'),undefined);
});
test('過去の登録待ち回は_回一覧の次のページからも金額を登録できる',async t=>{
 const f=await fixture(t);await createVariable(f,{first_month:'2026-05',first_run:'2026-05-25'});await tick(f,'2026-11-25T09:00:00Z');
 const detail=await act(f,'v1:b:detail:1'),list=await press(f,detail,'請求回を見る'),next=await press(f,list,'次のページ');
 const occurrence=await pick(f,next,'v1:b:occurrence:1:2026-05');assert.match(messageText(occurrence),/登録待ち/);assert.ok(button(occurrence,'金額を登録'));assert.ok(button(occurrence,'今回は請求なし'));
});

test('過去の回の請求なし確認から戻ると_設定詳細ではなく同じ請求回へ戻る',async t=>{
 const f=await fixture(t);await createVariable(f,{first_month:'2026-05',first_run:'2026-05-25'});await tick(f,'2026-11-25T09:00:00Z');
 const detail=await act(f,'v1:b:detail:1'),list=await press(f,detail,'請求回を見る'),next=await press(f,list,'次のページ');
 const occurrence=await pick(f,next,'v1:b:occurrence:1:2026-05'),confirmation=await press(f,occurrence,'今回は請求なし');
 assert.equal(button(confirmation,'請求回に戻る'),'v1:b:occurrence:1:2026-05');
 assert.deepEqual(await press(f,confirmation,'請求回に戻る'),occurrence);
 assert.deepEqual(await table(f,'billing_skips'),[]);assert.deepEqual(await table(f,'ledger_events'),[]);
});
test('依頼からの請求なし確認をやめても_下書きと回の記録を変えない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');const confirmation=await act(f,requestCode('skip'));const before=await table(f,'accounting_drafts');
 const quit=await press(f,confirmation,'やめる');assert.match(messageText(quit),/操作をやめました/);assert.deepEqual(await table(f,'accounting_drafts'),before);assert.deepEqual(await table(f,'billing_skips'),[]);
});

test('依頼の結果編集だけが失敗しても_確定の再送で同じ投稿を編集し_依頼も立替も増やさない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');const draft=await amountDraft(f);f.fault.requestEditStatus=500;
 await press(f,draft,'この内容で登録');assert.equal((await table(f,'billing_requests'))[0].result_status,'failed');
 const posts=f.posts.length;f.fault.requestEditStatus=200;await press(f,draft,'この内容で登録');
 assert.equal((await table(f,'billing_requests'))[0].result_status,'sent');assert.equal(f.posts.length,posts);assert.equal((await table(f,'ledger_records')).length,1);
});

test('変動型のratioは_設定時の配分を金額だけの登録へ引き継ぎ_数字を正規化する',async t=>{
 const f=await fixture(t),ready=await act(f,'v1:b:variable');
 const schedule=await f.fill(ready,{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const people=await f.fill(schedule.screen,{participants:['M-1','M-2'],split:['ratio']});
 const confirmation=await f.fill(people.screen,{share0:'01.0',share1:'02.00'});await f.at(BEFORE_FIRST_RUN,()=>press(f,confirmation.screen,'作成する'));
 assert.deepEqual((await table(f,'billing_rule_versions')).map(r=>r.amount),[null]);
 await tick(f,'2026-11-25T09:00:00Z');await press(f,await amountDraft(f),'この内容で登録');
 assert.deepEqual((await table(f,'expense_shares')).map(r=>[r.member,r.share_n,r.share_d]),[[1,'400','1'],[2,'800','1']]);
});
test('変動型の分担モーダルには個別金額を出さず_不正送信でも設定を保存しない',async t=>{
 const f=await fixture(t),ready=await act(f,'v1:b:variable');
 const schedule=await f.fill(ready,{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const opened=await f.click(button(schedule.screen,'分担を入力'));
 assert.equal(opened.type,9);
 const split=opened.data.components.find(c=>c.component.custom_id==='split');
 assert.deepEqual(split.component.options.map(o=>o.value),['equal','ratio']);
 const {screen}=await f.settled(envelope(5,{custom_id:opened.data.custom_id,components:[
  {type:18,component:{type:3,custom_id:'payer',values:['M-1']}},
  {type:18,component:{type:22,custom_id:'participants',values:['M-1','M-2']}},
  {type:18,component:{type:3,custom_id:'split',values:['amounts']}},
 ]},{message:owned}));
 assert.match(messageText(screen),/⚠️ エラー/);
 assert.deepEqual(await table(f,'billing_rules'),[]);
 assert.equal((await table(f,'billing_submissions')).length,1);
});
test('変動型の登録依頼から今回だけ内容を変えれば_その回だけ個別金額で登録でき設定は変わらない',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const before=await table(f,'billing_rule_versions'),shares=await table(f,'billing_rule_shares');
 const draft=await amountDraft(f,'1200');
 const edit=await f.fill(draft,{participants:['M-1','M-2'],split:['amounts']},'今回だけ内容を変える');
 const numbers=await f.fill(edit.screen,{share0:'500',share1:'700'},'個別金額を入力');
 await press(f,numbers.screen,'この内容で登録');
 assert.deepEqual(await table(f,'billing_rule_versions'),before);assert.deepEqual(await table(f,'billing_rule_shares'),shares);
 const id=(await table(f,'ledger_events'))[0].confirmation;
 assert.deepEqual((await table(f,'expense_shares')).filter(r=>r.confirmation===id).map(r=>[r.member,r.share_n,r.share_d]),[[1,'500','1'],[2,'700','1']]);
});
test('変動型の登録の確認で戻って修正すると_金額だけのフォームに戻り_今回だけ変えた内容は残る',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const draft=await amountDraft(f,'1200');
 const labels=screen=>screen.components.map(r=>r.components.map(b=>b.label));
 assert.deepEqual(labels(draft),[['この内容で登録'],['戻って修正','今回だけ内容を変える','詳しく設定'],['下書きを破棄']]);
 const conditions=await f.fill(draft,{title:'電気代（引っ越し月）',participants:['M-2']},'今回だけ内容を変える');
 assert.equal(conditions.opened.data.title,'今回だけ内容を変える');
 assert.deepEqual(conditions.opened.data.components.map(x=>x.component.custom_id),['title','payer','participants','split']);
 assert.match(messageText(conditions.screen),/電気代（引っ越し月）　1,200円/);
 const edit=await f.fill(conditions.screen,{amount:'1500'},'戻って修正');
 assert.equal(edit.opened.data.title,'金額を登録');
 assert.deepEqual(edit.opened.data.components.map(x=>[x.component.custom_id,x.component.value]),[['amount','1200']]);
 assert.match(messageText(edit.screen),/電気代（引っ越し月）　1,500円/);
 const resumed=await f.fill(await act(f,'v1:r:resume'),{});
 assert.deepEqual(resumed.opened.data.components.map(x=>[x.component.custom_id,x.component.value]),[['amount','1500']]);
 await press(f,resumed.screen,'この内容で登録');
 const id=(await table(f,'ledger_events'))[0].confirmation;
 assert.deepEqual((await table(f,'expense_shares')).filter(r=>r.confirmation===id).map(r=>[r.member,r.share_n]),[[2,'1500']]);
 assert.deepEqual((await table(f,'billing_occurrence_records')).map(r=>[r.rule,r.month]),[[1,'2026-11']]);
});
test('変動型で個別金額にしたあと金額だけ直すと_合計の不一致を示し_同じ入口から直せる',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 const edit=await f.fill(await amountDraft(f,'1200'),{split:['amounts']},'今回だけ内容を変える');
 const numbers=await f.fill(edit.screen,{share0:'500',share1:'700'},'個別金額を入力');
 const changed=await f.fill(numbers.screen,{amount:'1300'},'戻って修正');
 assert.match(messageText(changed.screen),/個別金額の合計が総額と一致しません/);
 assert.ok(button(changed.screen,'今回だけ内容を変える'));assert.equal(button(changed.screen,'この内容で登録'),undefined);
 const again=await f.fill(changed.screen,{share1:'800'},'個別金額を入力');
 assert.ok(button(again.screen,'この内容で登録'));
});
test('誤登録で取り消した回は_有効な立替がないので_登録前の請求なしを別の確認で確定できる',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');await press(f,await amountDraft(f),'この内容で登録');
 const record=(await table(f,'ledger_records'))[0].record,reasons=await act(f,'v1:r:change:'+record+':cancel');
 const confirmation=await press(f,reasons,'誤登録');const id=confirmation.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:')).custom_id;await act(f,id);
 const occurrence=await act(f,'v1:b:occurrence:1:2026-11');assert.match(messageText(occurrence),/取消済み/);assert.ok(button(occurrence,'今回は請求なし'));
 await press(f,await press(f,occurrence,'今回は請求なし'),'請求なしにする');
 assert.equal((await table(f,'billing_skips')).length,1);assert.equal((await table(f,'ledger_events')).length,2);assert.match(messageText((await act(f,'v1:b:occurrence:1:2026-11'))),/請求なし/);
 const detail=await act(f,'v1:b:detail:1');assert.match(messageText(detail),/2026年11月分：1,200円／請求なし/);
});

test('誤登録で取り消した回を請求なしにしたら_依頼の投稿も請求なしの操作者と日時に更新する',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');await press(f,await amountDraft(f),'この内容で登録');
 const record=(await table(f,'ledger_records'))[0].record,reasons=await act(f,'v1:r:change:'+record+':cancel');
 const cancellation=await press(f,reasons,'誤登録');await act(f,cancellation.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:')).custom_id);
 await press(f,await act(f,requestCode('skip')),'請求なしにする');
 const request=(await table(f,'billing_requests'))[0],skip=(await table(f,'billing_skips'))[0];
 assert.deepEqual(f.edits.get('/api/v10/channels/'+accounting+'/messages/'+request.message_id),{
  embeds:[{color:0x94A3B8,title:'電気代（2026年11月分）',description:'今回は請求なし（<@'+actor+'> <t:'+Math.floor(skip.at/1000)+':f>）'}],content:'',components:[],allowed_mentions:{parse:[]},
 });
});

test('変動型の一覧と詳細は_方式を変動型として示し_設定額を表示しない',async t=>{
 const f=await fixture(t);await createVariable(f);
 const list=await act(f,'v1:b:list:0'),detail=await act(f,'v1:b:detail:1');
 assert.deepEqual([messageText(list),messageText(detail)],[
  '定期支払い（1/1ページ）\n電気代・変動・2026年11月分（2026/11/25（水） 18:00 JST）',
  '電気代\n支払：利用者1\n\n> **利用者1**　均等\n> **利用者2**　均等\n\n変動型・1か月ごと\n初回：2026年11月分（2026/11/25（水） 18:00 JST）\n次回：2026年11月分（2026/11/25（水） 18:00 JST）\n\n#会計に投稿しました。\n-# ID: R-1',
 ]);
});

test('変動型の初回予定が過去月なら_作成するとすぐ依頼を投稿すると警告する',async t=>{
 const f=await fixture(t),at='2025-11-01T09:00:00Z',confirmation=await f.at(at,()=>createVariable(f,{first_run:'2025-10-25'},{},at));
 assert.deepEqual(messageText(confirmation).split('\n').filter(line=>line.startsWith('⚠️')),['⚠️ 予定日時を過ぎた回が1件あります（2026年11月分）。作成するとすぐ、登録依頼を投稿します。']);
});

for(const {name,at,months} of [
 {name:'予定日時の直前なら依頼を出さない',at:'2026-11-25T08:59:59Z',months:[]},
 {name:'予定日時ちょうどなら1件出す',at:'2026-11-25T09:00:00Z',months:['2026-11']},
 {name:'2回分過ぎていれば2件出す',at:'2026-12-25T09:00:00Z',months:['2026-11','2026-12']},
])test(`変動型を作った直後は_${name}`,async t=>{
 const f=await fixture(t);await createVariable(f,{},{},at);
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.month,r.status]),months.map(month=>[month,'sent']));
 assert.deepEqual(f.posts.slice(1).map(p=>messageText(p).split('\n')[2]),months.map(month=>`対象：${month.replace('-','年')}月分`));
 assert.deepEqual(await table(f,'ledger_events'),[]);
});
test('作った直後に依頼を出した回は_定時処理でも作成の再送でも増やさない',async t=>{
 const f=await fixture(t),confirmation=await createVariable(f,{},{},'2026-11-25T09:30:00Z');
 assert.equal(f.posts.length,2);
 await f.at('2026-11-25T09:31:00Z',()=>press(f,confirmation,'作成する'));
 await tick(f,'2026-11-25T09:59:00Z');await tick(f,'2026-11-26T09:00:00Z');
 assert.equal(f.posts.length,2);assert.equal((await table(f,'billing_requests')).length,1);
});
test('作った直後の依頼と定時処理が同じ回を同時に保存しても_依頼は1件だけ投稿する',async t=>{
 const f=await fixture(t,{TEST_BILLING_BARRIER:'1'});
 const schedule=await f.fill(await act(f,'v1:b:variable'),{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
 const {screen}=await f.fill(schedule.screen,{participants:['M-1','M-2']});
 const creating=f.at('2026-11-25T09:00:00Z',()=>press(f,screen,'作成する'));
 for(let n=0;n<300 && !(await table(f,'billing_rules')).length;n++)await delay(5);
 await Promise.all([creating,tick(f,'2026-11-25T09:00:00Z')]);
 assert.deepEqual((await table(f,'test_billing_barrier')).map(r=>r.arrival).sort(),[1,2]);
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.month,r.status]),[['2026-11','sent']]);
 assert.equal(f.posts.filter(p=>/金額の登録をお願いします/.test(messageText(p))).length,1);
});
test('作った直後の依頼の投稿が失敗しても_作成は成功し_次の毎時の処理で送り直す',async t=>{
 const f=await fixture(t);f.fault.postStatus=500;
 await createVariable(f,{},{},'2026-11-25T09:30:00Z');
 assert.equal((await table(f,'billing_rules')).length,1);
 assert.deepEqual((await table(f,'billing_requests')).map(r=>r.status),['failed']);
 f.fault.postStatus=200;await tick(f,'2026-11-25T10:30:00Z');
 assert.deepEqual((await table(f,'billing_requests')).map(r=>r.status),['sent']);
});
test('作った直後に回を保存できなくても_作成は成功し_次の18時の処理で依頼を出す',async t=>{
 const f=await fixture(t,{TEST_BILLING_FAILURE:'middle'});
 await createVariable(f,{},{},'2026-11-25T09:30:00Z');
 assert.equal((await table(f,'billing_rules')).length,1);assert.deepEqual(await table(f,'billing_occurrences'),[]);
 await tick(f,'2026-11-26T09:00:00Z');
 assert.deepEqual((await table(f,'billing_requests')).map(r=>[r.month,r.status]),[['2026-11','sent']]);
});
const isExpensePost=p=>/自動登録/.test(messageText(p));
const registered=async f=>({
 months:(await table(f,'billing_occurrence_records')).map(r=>r.month),
 events:(await table(f,'ledger_events')).map(r=>[r.kind,r.actor]),
 posts:(await table(f,'ledger_posts')).map(r=>r.status),
 published:f.posts.filter(isExpensePost).length,
});
const recorded=(months,status='sent',published=months.length)=>({months,events:months.map(()=>['expense_registered','recurring']),posts:months.map(()=>status),published});
for(const {name,at,months} of [
 {name:'予定日時の直前なら登録しない',at:'2026-11-25T08:59:59Z',months:[]},
 {name:'予定日時ちょうどなら1件登録する',at:'2026-11-25T09:00:00Z',months:['2026-11']},
 {name:'2回分過ぎていれば2件登録する',at:'2026-12-25T09:00:00Z',months:['2026-11','2026-12']},
])test(`固定型を作った直後は_${name}`,async t=>{
 const f=await fixture(t);await createRule(f,{},{},at);
 assert.deepEqual(await registered(f),recorded(months));
});
test('固定型を作った直後に登録した回は_定時処理でも作成の再送でも増やさない',async t=>{
 const f=await fixture(t),{confirmation}=await createRule(f,{},{},'2026-11-25T09:30:00Z');
 await f.at('2026-11-25T09:31:00Z',()=>press(f,confirmation,'作成する'));
 await tick(f,'2026-11-25T09:59:00Z');await tick(f,'2026-11-26T09:00:00Z');
 assert.deepEqual(await registered(f),recorded(['2026-11']));
});
test('固定型を作った直後の登録と定時処理が同じ回を同時に保存しても_立替は1件だけ',async t=>{
 const f=await fixture(t,{TEST_BILLING_BARRIER:'1'});
 const creating=createRule(f,{},{},'2026-11-25T09:00:00Z');
 for(let n=0;n<1000 && !(await table(f,'billing_rules')).length;n++)await delay(5);
 await Promise.all([creating,tick(f,'2026-11-25T09:00:00Z')]);
 assert.deepEqual((await table(f,'test_billing_barrier')).map(r=>r.arrival).sort(),[1,2]);
 assert.deepEqual(await registered(f),recorded(['2026-11']));
});
for(const {name,failure,before} of [
 {name:'途中で保存に失敗',failure:'middle',before:recorded([])},
 {name:'保存の応答が失われ',failure:'reply',before:recorded(['2026-11'])},
])test(`固定型を作った直後に${name}ても_作成は成功し_次の18時の処理で残りを一度だけ登録する`,async t=>{
 const f=await fixture(t,{TEST_BILLING_FAILURE:failure});
 await createRule(f,{},{},'2026-12-25T09:30:00Z');
 assert.equal((await table(f,'billing_rules')).length,1);
 assert.deepEqual(await registered(f),before);
 await tick(f,'2026-12-26T09:00:00Z');
 assert.deepEqual(await registered(f),recorded(['2026-11','2026-12']));
});
test('固定型を作った直後の投稿が失敗しても_立替は1件のまま_次の毎時の処理で送り直す',async t=>{
 const f=await fixture(t);f.fault.postStatus=500;
 await createRule(f,{},{},'2026-11-25T09:30:00Z');
 assert.deepEqual(await registered(f),recorded(['2026-11'],'failed',1));
 f.fault.postStatus=200;await tick(f,'2026-11-25T10:30:00Z');
 assert.deepEqual(await registered(f),recorded(['2026-11'],'sent',2));
});
test('過ぎた回が11件ある固定型は_すべて登録し_投稿は10件までで残りを次の毎時の処理で出す',async t=>{
 const f=await fixture(t);
 await createRule(f,{first_month:'2026-01',first_run:'2026-01-25'},{},'2026-11-25T09:30:00Z');
 assert.equal((await table(f,'ledger_events')).length,11);assert.equal(f.posts.filter(isExpensePost).length,10);
 await tick(f,'2026-11-25T10:00:00Z');
 assert.equal((await table(f,'ledger_events')).length,11);assert.equal(f.posts.filter(isExpensePost).length,11);
});

test('同名の会計メンバーがいても_変動型の設定内容と依頼には固定の会計IDを添える',async t=>{
 const f=await fixture(t);await rename(f,'M-2','利用者1');const confirmation=await createVariable(f);
 await tick(f,'2026-11-25T09:00:00Z');
 assert.deepEqual(messageText(confirmation).split('\n').filter(line=>line.startsWith('支払：')||line.startsWith('> **')),['支払：利用者1（M-1）','> **利用者1（M-1）**　均等','> **利用者1（M-2）**　均等']);
 assert.equal(messageText(f.posts[1]),'<@'+actor+'>\n金額の登録をお願いします：電気代\n対象：2026年11月分\n支払った人：利用者1（M-1）\n負担する人：利用者1（M-1）、利用者1（M-2）\n分け方：均等');
});

test('定期支払いのモーダル提出は本人向けメッセージから開いた場合に元のメッセージを更新し段階別の案内へ切り替える',async t=>{
 const f=await fixture(t);
 const step1=await act(f,'v1:b:fixed');
 assert.match(step1.content,/1\/2 予定の入力/);
 assert.ok(button(step1,'予定を入力'));
 const step2=await f.fill(step1,{title:'家賃',amount:'1200',interval:'1',first_month:'2026-11',first_run:'2026-11-25'},'予定を入力');
 assert.equal(step2.response.type,6);
 assert.match(step2.screen.content,/2\/2 分担の入力/);
 assert.match(step2.screen.content,/予定を受け付けました。次に支払った人と分担を入力してください。/);
 assert.ok(button(step2.screen,'分担を入力'));
 const confirm=await f.fill(step2.screen,{participants:['M-1','M-2']},'分担を入力');
 assert.equal(confirm.response.type,6);
 assert.equal(confirm.screen.embeds[0].title,'定期支払いの作成確認');
});

test('古い登録結果の編集が請求なしの編集より遅れても_次の定時処理で請求なしの投稿へ戻す',async t=>{
 const f=await fixture(t);await createVariable(f);await tick(f,'2026-11-25T09:00:00Z');
 let release,arrived,paused=false;
 const gate=new Promise(resolve=>{release=resolve;}),started=new Promise(resolve=>{arrived=resolve;});t.after(()=>release());
 f.fault.beforeRequestEdit=async payload=>{if(!paused && messageText(payload).includes('金額：')){paused=true;arrived();await gate;}};
 const registration=press(f,await amountDraft(f),'この内容で登録');
 await Promise.race([started,delay(5000).then(()=>{throw Error('登録結果のPATCHに到達しなかった');})]);
 const record=(await table(f,'ledger_records'))[0].record,reasons=await act(f,'v1:r:change:'+record+':cancel');
 const cancellation=await press(f,reasons,'誤登録');await act(f,cancellation.components.flatMap(r=>r.components).find(b=>b.custom_id.startsWith('v1:u:confirm:')).custom_id);
 await press(f,await act(f,requestCode('skip')),'請求なしにする');
 release();await registration;
 assert.equal((await table(f,'billing_requests'))[0].result_status,'pending');
 await tick(f,'2026-11-26T09:00:00Z');
 const request=(await table(f,'billing_requests'))[0],skip=(await table(f,'billing_skips'))[0];
 assert.equal(request.result_status,'sent');
 assert.deepEqual(f.edits.get('/api/v10/channels/'+accounting+'/messages/'+request.message_id),{
  embeds:[{color:0x94A3B8,title:'電気代（2026年11月分）',description:'今回は請求なし（<@'+actor+'> <t:'+Math.floor(skip.at/1000)+':f>）'}],content:'',components:[],allowed_mentions:{parse:[]},
 });
 assert.equal(f.posts.length,4);
});

for(const scenario of [
 {name:'固定型',create:f=>createRule(f,{title:'家賃',interval:'1',first_run:'2027-11-25'}),last:'2026-11',title:'終了：家賃',period:'2026年11月分'},
 {name:'変動型',create:f=>createVariable(f,{title:'水道代',interval:'2',first_run:'2027-11-25'}),last:'2026-11',title:'終了：水道代',period:'2026年11〜12月分'},
])test(`${scenario.name}を終了すると_作成投稿への返信で#会計へ1通だけ通知し_再送やCronで増やさない`,async t=>{
 const f=await fixture(t);await scenario.create(f);
 const createdPost=(await table(f,'billing_rule_posts'))[0];
 assert.equal(createdPost.status,'sent');assert.ok(createdPost.message_id);
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:scenario.last});
 const result=await press(f,screen,'この対象月までで終了');
 assert.equal(messageText(result),'✅ 定期支払いを終了しました');
 assert.equal(f.posts.length,2);
 const endingPost=f.posts[1];
 assert.equal(endingPost.embeds[0].color,0x94A3B8);
 assert.equal(endingPost.embeds[0].title,scenario.title);
 assert.match(endingPost.embeds[0].description,new RegExp(`^${scenario.period}までで終了しました。\\n\\n-# <@${actor}> ・ \\d{4}/\\d{2}/\\d{2}（[月火水木金土日]） \\d{2}:\\d{2} JST$`));
 assert.equal(button(endingPost,'詳細'),'v1:b:detail:1');
 assert.deepEqual(endingPost.message_reference,{message_id:createdPost.message_id,channel_id:accounting,guild_id:guild,fail_if_not_exists:true});
 assert.deepEqual(endingPost.allowed_mentions,{parse:[],replied_user:false});
 assert.deepEqual((await table(f,'billing_rule_ending_posts')).map(r=>[r.rule,r.status,Boolean(r.message_id)]),[[1,'sent',true]]);
 // 同じ終了確認の再送や次のCronでは二重投稿しない。
 assert.equal(messageText(await press(f,screen,'この対象月までで終了')),'✅ 定期支払いを終了しました');
 await tick(f,'2026-11-26T09:00:00Z');
 assert.equal(f.posts.length,2);
 assert.deepEqual((await f.db.prepare('PRAGMA foreign_key_check').all()).results,[]);
});

test('作成投稿が削除済みなら_終了通知は返信なしの通常投稿へフォールバックする',async t=>{
 const f=await fixture(t);await createRule(f,{first_run:'2027-11-25'});
 const createdPost=(await table(f,'billing_rule_posts'))[0];
 f.messages.delete(createdPost.message_id);
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});
 await press(f,screen,'この対象月までで終了');
 assert.equal(f.posts.length,2);
 assert.equal(f.posts[1].message_reference,undefined);
 assert.deepEqual(f.posts[1].allowed_mentions,{parse:[]});
 assert.equal(f.posts[1].embeds[0].title,'終了：家賃');
 assert.equal((await table(f,'billing_rule_ending_posts'))[0].status,'sent');
});

for(const status of [403,500])test(`終了時に#会計投稿が${status}で失敗しても_終了自体は保存し_1時間後に1回だけ再送する`,async t=>{
 const f=await fixture(t);await createRule(f,{first_run:'2027-11-25'});
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});
 f.fault.postStatus=status;
 const result=await press(f,screen,'この対象月までで終了');
 assert.equal(messageText(result),'✅ 定期支払いを終了しました');
 assert.equal((await table(f,'billing_rule_endings')).length,1);
 assert.deepEqual((await table(f,'billing_rule_ending_posts')).map(r=>[r.status,r.message_id]),[['failed',null]]);
 const before=f.posts.length;f.fault.postStatus=200;
 await tick(f,Date.now()+3600000);
 assert.equal(f.posts.length,before+1);
 assert.equal(f.posts.at(-1).embeds[0].title,'終了：家賃');
 assert.equal((await table(f,'billing_rule_ending_posts'))[0].status,'sent');
 await tick(f,Date.now()+7200000);
 assert.equal(f.posts.length,before+1);
});

test('終了通知の元投稿確認GETが一時失敗しても_pendingのまま保ち_次のCronで返信できる',async t=>{
 const f=await fixture(t);await createRule(f,{first_run:'2027-11-25'});
 const createdPost=(await table(f,'billing_rule_posts'))[0];
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});
 f.fault.getStatus=500;
 const result=await press(f,screen,'この対象月までで終了');
 assert.equal(messageText(result),'✅ 定期支払いを終了しました');
 assert.equal(f.posts.length,1);
 assert.equal((await table(f,'billing_rule_ending_posts'))[0].status,'pending');
 delete f.fault.getStatus;
 await tick(f,'2026-11-26T09:00:00Z');
 assert.equal(f.posts.length,2);
 assert.equal(f.posts[1].message_reference.message_id,createdPost.message_id);
 assert.equal((await table(f,'billing_rule_ending_posts'))[0].status,'sent');
});

test('終了通知が成否不明のsendingなら_1時間後に遅れた投稿として送り直す',async t=>{
 const f=await fixture(t);await createRule(f,{first_run:'2027-11-25'});
 const {screen}=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});
 await press(f,screen,'この対象月までで終了');
 await f.db.prepare("UPDATE billing_rule_ending_posts SET status='sending',message_id=NULL").run();
 const count=f.posts.length;
 for(const hours of [1,2])await tick(f,Date.now()+hours*3600000);
 assert.equal(f.posts.length,count+1);
 assert.equal(f.posts.at(-1).content,'-# 遅れて投稿');
 assert.equal((await table(f,'billing_rule_ending_posts'))[0].status,'sent');
});

test('移行前から終了済みの設定には_Cronで過去の終了通知を遡って送らない',async t=>{
 const f=await fixture(t);await createRule(f,{first_run:'2027-11-25'});
 await f.db.prepare('INSERT INTO billing_rule_endings(guild,rule,last_month,actor,at,request) VALUES(?,1,?,?,?,?)').bind(guild,'2026-11',actor,Date.parse('2026-11-20T09:00:00Z'),'pre-migration-ending').run();
 const count=f.posts.length;
 await tick(f,'2026-11-26T09:00:00Z');
 assert.equal(f.posts.length,count);
 assert.deepEqual(await table(f,'billing_rule_ending_posts'),[]);
});


test('壊れた定期フォームの起動と下書き操作は即時に拒否し保存も後続編集も行わない', async t => {
  const f = await fixture(t);
  const names = ['accounting_drafts', 'accounting_form_sessions', 'billing_sessions', 'ledger_events'];
  const before = await Promise.all(names.map(name => table(f, name)));
  for (const [custom_id, message, description] of [
    ['v1:b:o:broken', owned, '下書きが変更・終了したか、期限が切れています。'],
    ['v1:b:amountopen:broken', owned, '下書きが変更・終了したか、期限が切れています。'],
    ['v1:u:discard:broken', owned, 'この操作には対応していません。/menu から開いてください。'],
    ['v1:u:replace:broken', undefined, '/menu から開いてください。'],
  ]) {
    const response = await f.call(envelope(3, {component_type: 2, custom_id}, {message}));
    assert.deepEqual(response, {type: 4, data: {
      flags: 64, content: '', embeds: [{title: '⚠️ エラー', description, color: 0xEF4444}],
      components: [{type: 1, components: [{type: 2, style: 2, label: '共通メニューに戻る', custom_id: 'v1:n:home'}]}],
      allowed_mentions: {parse: []},
    }}, custom_id);
  }
  assert.deepEqual(await Promise.all(names.map(name => table(f, name))), before);
  assert.deepEqual(f.requests, []);
  assert.equal(f.edits.size, 0);
});
