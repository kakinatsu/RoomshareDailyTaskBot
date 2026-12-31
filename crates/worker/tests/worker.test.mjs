import {messageText} from './worker-fixture.mjs';
import assert from 'node:assert/strict';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {storedEvents,seedReceipt,receiptStatements,cloneGuild} from './accounting-fixture.mjs';
import {fixture,envelope,signed,button,owned,app,guild,actor,channel,accounting} from './worker-fixture.mjs';
import {jstDate} from './accounting-screens.mjs';
let serial=900000000000000010n;

async function settlementPlan(f, extra={}) {
  return (await f.settled(envelope(3,{component_type:2,custom_id:'v1:s:new'},{message:owned,...extra}))).screen;
}
async function settlementClick(f,screen,label,extra={}) {
  const id=button(screen,label);assert.ok(id,`${label}: ${JSON.stringify(screen)}`);
  return (await f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned,...extra}))).screen;
}
async function addExpense(f,values={}) {
  const {screen}=await f.fill(await f.prepare(),{amount:'1201',participants:['M-1','M-2'],...values});
  return (await f.settled(envelope(3,{component_type:2,custom_id:button(screen,'この内容で登録')},{message:owned}))).screen;
}
async function settlementCounts(f) {
  const queries=['SELECT COUNT(*) n FROM ledger_events','SELECT COUNT(*) n FROM settlements','SELECT COUNT(*) n FROM settlement_assignments',"SELECT COUNT(*) n FROM settlement_plans WHERE status='committed'","SELECT COUNT(*) n FROM ledger_posts p JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.kind='settlement_confirmed'"];
  return Promise.all(queries.map(async sql=>(await f.db.prepare(sql).first()).n));
}

test('settlement S01 fixes exact targets, concurrent confirmation creates one S-1 and L06, S02/P03/S03 work',async t=>{
  const f=await fixture(t);await addExpense(f);
  const p=await settlementPlan(f);assert.match(messageText(p),/精算案/);assert.match(messageText(p),/差引残高\*\*（＋受取／−支払）/);assert.match(messageText(p),/600¹⁄₂円/);assert.match(messageText(p),/600円/);assert.doesNotMatch(messageText(p),/帳簿上の相殺/);
  const targets=await settlementClick(f,p,'対象を確認');assert.match(messageText(targets),/登録 \*\*牛乳\*\*/);assert.doesNotMatch(messageText(targets),/E-1|seq /);assert.match(messageText(targets),/¹⁄₂円/);
  const id=button(p,'この案で精算を確定');
  const result=await Promise.all([1,2].map(()=>f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned}))));
  assert.match(messageText(result[0].screen),/ID: S-1/);assert.deepEqual(await settlementCounts(f),[2,1,1,1,1]);
  const posts=f.posts.filter(p=>p.embeds?.[0]?.title==='✅ 精算確定');assert.equal(posts.length,1);assert.deepEqual(posts[0].allowed_mentions,{parse:[]});assert.doesNotMatch(messageText(posts[0]),/送金・着金/);
  const cp=JSON.parse((await f.events()).find(e=>e.kind==='settlement_confirmed').body).plan;assert.deepEqual(cp.carry,[{id:'M-1',n:'1',d:'2'},{id:'M-2',n:'-1',d:'2'}]);
  const details=await settlementClick(f,posts[0],'詳細',{message:{id:'100000000000000040',application_id:app,flags:0,author:{bot:true,id:app}}});assert.match(messageText(details),/対象イベント/);
  const history=await f.settled(envelope(3,{component_type:2,custom_id:'v1:e:history:0'},{message:owned}));assert.match(messageText(history.screen),/✅ 精算確定/);assert.match(history.screen.components[0].components[0].options[0].value,/^v1:s:result:/);
  const adjust=await settlementClick(f,details,'残高を調整する');
  const submitted=await f.fill(adjust,{amount:'10',adjustment_reason:'精算の補正',increase:['M-1'],decrease:['M-2']});
  assert.match(messageText(submitted.screen),/S-1/);
  await f.settled(envelope(3,{component_type:2,custom_id:button(submitted.screen,'この内容で登録')},{message:owned}));
  assert.deepEqual(await settlementCounts(f),[3,1,1,1,1]);
  const next=await settlementPlan(f);assert.match(messageText(next),/10¹⁄₂円/);
  // Replaying S-1 does not inspect today's roster, create another close or send another L06.
  await f.db.prepare('ALTER TABLE accounting_members RENAME TO unavailable_members').run();
  const replay=await f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned}));assert.match(messageText(replay.screen),/ID: S-1/);assert.deepEqual(await settlementCounts(f),[3,1,1,1,1]);assert.equal(f.posts.filter(p=>p.embeds?.[0]?.title==='✅ 精算確定').length,1);
});
test('settlement rejects plans made stale by expense, correction, adjustment, another close and member binding',async t=>{
  for(const change of ['expense','correction','adjustment','settlement','member']) {
    const f=await fixture(t);await addExpense(f);const p=await settlementPlan(f);
    if(change==='expense')await addExpense(f,{amount:'2'});
    if(change==='member')await f.db.prepare("UPDATE accounting_members SET name='別名' WHERE member_no=1").run();
    if(change==='settlement')await settlementClick(f,await settlementPlan(f),'この案で精算を確定');
    if(change==='correction') {
      const record=await f.db.prepare("SELECT record AS id FROM ledger_records WHERE family='expense'").first();
      const ready=await f.settled(envelope(3,{component_type:2,custom_id:`v1:r:change:${record.id}:correct`},{message:owned}));
      const input=await f.fill(ready.screen,{amount:'1203'});await settlementClick(f,input.screen,'この内容で訂正');
    }
    if(change==='adjustment') {
      const ready=await f.settled(envelope(3,{component_type:2,custom_id:'v1:r:adjust'},{message:owned}));
      const input=await f.fill(ready.screen,{amount:'10',adjustment_reason:'残高の補正',increase:['M-1'],decrease:['M-2']});await settlementClick(f,input.screen,'この内容で登録');
    }
    const failed=await settlementClick(f,p,'この案で精算を確定');assert.match(messageText(failed),/再計算/,change);assert.equal((await settlementCounts(f))[1],change==='settlement'?1:0);
  }
});
test('settlement no targets cannot close; zero-transfer close, discard and expiration preserve ledger',async t=>{
  const f=await fixture(t);const empty=await settlementPlan(f);assert.match(messageText(empty),/新しい未精算イベントはありません/);assert.equal(button(empty,'この案で精算を確定'),undefined);
  await addExpense(f,{amount:'1'});const p=await settlementPlan(f);assert.match(messageText(p),/送金はありません/);
  const discarded=await settlementClick(f,p,'案を破棄');assert.match(messageText(discarded),/破棄しました/);assert.match(messageText((await settlementClick(f,p,'この案で精算を確定'))),/期限/);
  const q=await settlementPlan(f);const cid=button(q,'この案で精算を確定').split(':').at(-1);
  const expired='AAAAAAAAAAAAAAAAAAAAAA';
  await f.db.prepare("INSERT INTO settlement_plans SELECT guild,?,actor,1,'pending',rule_version,through_seq,previous_seq,previous_at,latest_expense_at,roster_version,NULL FROM settlement_plans WHERE id=?").bind(expired,cid).run();
  for(const table of ['plan_balances','plan_transfers','plan_targets']){
    const rows=(await f.db.prepare(`SELECT * FROM ${table} WHERE plan=?`).bind(cid).all()).results;
    if(rows.length)await f.db.batch(rows.map(row=>{row.plan=expired;return f.db.prepare(`INSERT INTO ${table} VALUES(${Object.keys(row).map(()=>'?').join(',')})`).bind(...Object.values(row));}));
  }
  const failed=await f.settled(envelope(3,{component_type:2,custom_id:`v1:s:confirm:${expired}`},{message:owned}));assert.match(messageText(failed.screen),/期限/);
  await settlementClick(f,q,'この案で精算を確定');assert.deepEqual(await settlementCounts(f),[2,1,1,1,1]);
  const after=await settlementPlan(f);assert.match(messageText(after),/繰越/);assert.equal(button(after,'この案で精算を確定'),undefined);
});
test('settlement failure at any saved component rolls back confirmation, numbering, ledger, assignments, checkpoint and delivery',async t=>{
  for(const table of ['settlements','ledger_events','settlement_assignments','ledger_posts']) {
    const f=await fixture(t);await addExpense(f);const p=await settlementPlan(f);const before=await settlementCounts(f);
    await f.db.prepare(`CREATE TRIGGER test_reject BEFORE INSERT ON ${table} BEGIN SELECT RAISE(ABORT,'injected failure'); END`).run();
    const failed=await settlementClick(f,p,'この案で精算を確定');assert.match(messageText(failed),/確認|保存/);assert.deepEqual(await settlementCounts(f),before,table);
    const c=await f.db.prepare("SELECT status FROM settlement_plans WHERE EXISTS(SELECT 1 FROM plan_targets WHERE plan=settlement_plans.id)").first();assert.equal(c.status,'pending');
    await f.db.prepare('DROP TRIGGER test_reject').run();await settlementClick(f,p,'この案で精算を確定');assert.deepEqual(await settlementCounts(f),[2,1,1,1,1]);
  }
});
test('settled expense correction and cancellation show notice, keep S-1 and assign only suffix to S-2',async t=>{
  const f=await fixture(t);await addExpense(f);await settlementClick(f,await settlementPlan(f),'この案で精算を確定');
  const original=(await f.events()).find(e=>e.kind==='settlement_confirmed');
  const record=await f.db.prepare("SELECT record AS id FROM ledger_records WHERE family='expense'").first();
  const ready=await f.settled(envelope(3,{component_type:2,custom_id:`v1:r:change:${record.id}:correct`},{message:owned}));
  const input=await f.fill(ready.screen,{amount:'1203'});assert.match(messageText(input.screen),/精算済みの明細/);
  await settlementClick(f,input.screen,'この内容で訂正');assert.match(messageText(f.posts.at(-1)),/差額は次回の精算/);
  const balances=await f.settled(envelope(3,{component_type:2,custom_id:'v1:e:balances'},{message:owned}));assert.match(messageText(balances.screen),/1\*\*¹⁄₂円/);
  const p=await settlementPlan(f);const target=await settlementClick(f,p,'対象を確認');assert.match(messageText(target),/訂正 \*\*牛乳\*\*/);assert.doesNotMatch(messageText(target),/seq |登録 \*\*牛乳\*\*/);assert.deepEqual((await f.db.prepare('SELECT seq FROM plan_targets WHERE plan=? ORDER BY position').bind(button(p,'この案で精算を確定').split(':').at(-1)).all()).results.map(r=>r.seq),[3]);
  await settlementClick(f,p,'この案で精算を確定');assert.equal((await f.events()).find(e=>e.seq===2).body,original.body);
  assert.deepEqual((await f.db.prepare('SELECT seq,settlement FROM settlement_assignments ORDER BY seq').all()).results.map(r=>r.seq),[1,3]);
  for(const table of ['settlements','settlement_assignments','plan_balances'])for(const sql of [`UPDATE ${table} SET guild=guild`,`DELETE FROM ${table}`])await assert.rejects(f.db.prepare(sql).run());
});

test('settlement checks again at SQL boundary; lost reply never duplicates the close and a failed L06 is posted again on recheck',async t=>{
  const raced=await fixture(t,{TEST_SETTLEMENT_RACE:'1'});await addExpense(raced);
  const failed=await settlementClick(raced,await settlementPlan(raced),'この案で精算を確定');assert.match(messageText(failed),/再計算/);assert.deepEqual(await settlementCounts(raced),[1,0,0,0,0]);
  const lost=await fixture(t,{TEST_SETTLEMENT_LOST_REPLY:'1'});await addExpense(lost);const p=await settlementPlan(lost);
  await settlementClick(lost,p,'この案で精算を確定');await settlementClick(lost,p,'この案で精算を確定');assert.deepEqual(await settlementCounts(lost),[2,1,1,1,1]);assert.equal(lost.posts.length,2);
  const delivery=await fixture(t);await addExpense(delivery);delivery.fault.postStatus=403;
  const q=await settlementPlan(delivery);const r=await settlementClick(delivery,q,'この案で精算を確定');assert.match(messageText(r),/精算は確定しています/);assert.deepEqual(await settlementCounts(delivery),[2,1,1,1,1]);
  delivery.fault.postStatus=200;for(let i=0;i<2;i++)await settlementClick(delivery,q,'この案で精算を確定');assert.equal(delivery.posts.length,3);assert.deepEqual(await settlementCounts(delivery),[2,1,1,1,1]);assert.equal((await delivery.db.prepare("SELECT p.status FROM ledger_posts p JOIN ledger_events e ON e.guild=p.guild AND e.seq=p.seq WHERE e.kind='settlement_confirmed'").first()).status,'sent');
  await observation(raced,'roster');await observation(lost,'settlement-reply');
});
test('settlement two actors confirm distinct snapshots concurrently; unrelated task write leaves plan valid',async t=>{
  const f=await fixture(t);await addExpense(f);const other='100000000000000008',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
  const a=await settlementPlan(f),b=await settlementPlan(f,extra);
  const results=await Promise.all([settlementClick(f,a,'この案で精算を確定'),settlementClick(f,b,'この案で精算を確定',extra)]);
  assert.equal(results.filter(s=>messageText(s).includes('ID: S-1')).length,1);assert.equal(results.filter(s=>messageText(s).includes('再計算')).length,1);assert.deepEqual(await settlementCounts(f),[2,1,1,1,1]);
  await addExpense(f,{amount:'2'});const p=await settlementPlan(f);
  // Task storage belongs to a separate sequence and must not invalidate accounting.
  const task={revision:1,title:'掃除',description:'',due:null,assignees:[],state:'open',creator:actor,created_at:Date.now(),updated_at:Date.now()};
  await f.db.batch([
    f.db.prepare("INSERT INTO task_operations(guild,source,source_id,undo,actor,task,action,created_at,status) VALUES(?,'interaction','test-task',0,?,'cleaning','create',?,'applied')").bind(guild,actor,task.created_at),
    f.db.prepare("INSERT INTO task_versions VALUES(?,'cleaning',1,'掃除','',NULL,'open',?)").bind(guild,task.updated_at),
    f.db.prepare("INSERT INTO task_events(guild,source,source_id,undo,task,revision,actor,action,at) VALUES(?,'interaction','test-task',0,'cleaning',1,?,'create',?)").bind(guild,actor,task.created_at),
    f.db.prepare("INSERT INTO tasks(guild,id,creator,created_at,created_seq,revision) SELECT ?,'cleaning',?,?,seq,1 FROM task_events WHERE guild=? AND source_id='test-task'").bind(guild,actor,task.created_at,guild),
    f.db.prepare("INSERT INTO task_posts(guild,task) VALUES(?,'cleaning')").bind(guild),
  ]);assert.equal((await f.db.prepare('SELECT title FROM task_versions').first()).title,'掃除');
  assert.match(messageText((await settlementClick(f,p,'この案で精算を確定'))),/ID: S-2/);
  const theft=await settlementClick(f,p,'この案で精算を確定',extra);assert.doesNotMatch(messageText(theft),/ID: S-2/);assert.deepEqual(await settlementCounts(f),[4,2,2,2,2]);
});
test('settlement recalculate invalidates old plan; S numbering is independently contiguous per guild',async t=>{
  const f=await fixture(t);await addExpense(f);const old=await settlementPlan(f);
  const next=await settlementClick(f,old,'再計算');assert.match(messageText((await settlementClick(f,old,'この案で精算を確定'))),/破棄済み/);
  const other='100000000000000099';
  await cloneGuild(f.db,guild,other);
  const cid=button(next,'この案で精算を確定').split(':').at(-1);
  await f.db.batch([
    f.db.prepare("INSERT INTO ledger_events(guild,seq,kind,actor,at,confirmation) VALUES(?,2,'settlement_confirmed',?,?,?)").bind(other,actor,Date.now(),cid),
    f.db.prepare('INSERT INTO settlements VALUES(?,1,2,?)').bind(other,cid),
    f.db.prepare("UPDATE settlement_plans SET status='committed',committed_at=? WHERE guild=? AND id=?").bind(Date.now(),other,cid)
  ]);
  await settlementClick(f,next,'この案で精算を確定');
  assert.deepEqual((await f.db.prepare('SELECT guild,no AS settlement_no FROM settlements ORDER BY guild').all()).results,[{guild,settlement_no:1},{guild:other,settlement_no:1}]);
  assert.deepEqual((await f.db.prepare('PRAGMA foreign_key_check').all()).results,[]);
  assert.match(messageText((await settlementClick(f,next,'案を破棄'))),/ID: S-1/);
});
test('settlement closes original adjustments; corrections and both kinds of cancellation only affect next plan',async t=>{
  for(const kind of ['adjustment','expense']) {
    const f=await fixture(t),c=adjustmentFlow(f);const first=kind==='adjustment'?await c.register():await changeFlow(f).register({amount:'1201',participants:['M-1','M-2']});
    const before=kind==='adjustment'?await c.correct(first.record_id):await f.fill(await changeFlow(f).start(first.record_id),{amount:'1203'});
    await settlementClick(f,await settlementPlan(f),'この案で精算を確定');
    const refused=await c.act(button(before.screen,'この内容で訂正'));assert.match(messageText(refused),/この明細が精算されました/);assert.deepEqual(await settlementCounts(f),[2,1,1,1,1]);
    // Discard the stale draft, then reopen so the confirmation carries the notice.
    await c.act(button(before.screen,'下書きを破棄'));
    const corrected=kind==='adjustment'?await c.correct(first.record_id):await f.fill(await changeFlow(f).start(first.record_id),{amount:'1203'});
    assert.match(messageText(corrected.screen),/精算済みの明細/);await c.act(button(corrected.screen,'この内容で訂正'));assert.match(messageText(f.posts.at(-1)),/差額は次回/);
    const pick=await c.act(`v1:r:change:${first.record_id}:cancel`),cancel=await c.act(button(pick,'誤登録'));assert.match(messageText(cancel),/精算済みの明細/);await c.act(button(cancel,'この明細を取り消す'));assert.match(messageText(f.posts.at(-1)),/差額は次回/);
    const next=await settlementPlan(f);const targets=await settlementClick(f,next,'対象を確認');assert.match(messageText(targets),/訂正/);assert.match(messageText(targets),/取消/);assert.doesNotMatch(messageText(targets),/seq /);assert.deepEqual((await f.db.prepare('SELECT seq FROM plan_targets WHERE plan=? ORDER BY position').bind(button(next,'この案で精算を確定').split(':').at(-1)).all()).results.map(r=>r.seq),[3,4]);
    assert.deepEqual(await settlementCounts(f),[4,1,1,1,1]);
    const original=(await f.events()).find(e=>e.seq===2);await settlementClick(f,next,'この案で精算を確定');assert.equal((await f.events()).find(e=>e.seq===2).body,original.body);
  }
});

test('signature covers original bytes, timestamp and signature; no PoC HTTP routes',async t=>{
  const f=await fixture(t); const body=' {"type":1}\n';
  let r=await fetch(f.url,signed(body)); assert.deepEqual(await r.json(),{type:1});
  for(const req of [{...signed(body),body:body+' '},signed(body,'1'),{method:'POST',body,headers:{}}]) {
    r=await fetch(f.url,req); assert.equal(r.status,401); await r.text();
  }
  for(const p of ['/save','/deliver','/tick','/receipt']) { r=await fetch(new URL(p,f.url)); assert.equal(r.status,404); await r.text(); }
  assert.equal(await f.state(),null); assert.equal(f.posts.length,0);
});
test('M1 menus, prepare, one-read opens, exact P02 and concurrent confirm produce one receipt and L01',async t=>{
  const f=await fixture(t);
  let r=await f.call(envelope(2,{name:'menu'})); assert.equal(r.type,4); assert.equal(r.data.flags,64);
  r=await f.click(button(r.data,'会計')); assert.equal(r.type,7); assert.match(messageText(r.data),/会計/); assert.ok(button(r.data,'共通メニューに戻る'));
  r=await f.click(button(r.data,'一時支払い')); assert.equal(r.type,7); assert.ok(button(r.data,'会計メニューに戻る'));
  const ready=await f.prepare(); const sid=button(ready,'入力フォームを開く');
  for(let i=0;i<2;i++) { r=await f.click(sid); assert.equal(r.type,9); assert.equal(r.data.components.length,5); }
  const submitted=await f.fill(ready); assert.equal(submitted.response.type,6); assert.match(messageText(submitted.screen),/333¹⁄₃円/); assert.match(messageText(submitted.screen),/＋666\*\*²⁄₃円/);
  const cid=button(submitted.screen,'この内容で登録'); assert.ok(cid);
  // Confirming and receipt replay must not depend on actor-name member lookups.
  await f.db.prepare('ALTER TABLE accounting_members RENAME TO unavailable_members').run();
  const confirmed=await Promise.all([1,2].map(()=>f.settled(envelope(3,{component_type:2,custom_id:cid},{message:owned}))));
  assert.equal(confirmed[0].response.type,6); assert.equal(f.posts.length,1);
  assert.equal(Object.keys((await f.state()).receipts).length,1);
  assert.equal((await f.state()).draft,null); assert.match(messageText(f.posts[0]),/牛乳/); assert.deepEqual(f.posts[0].allowed_mentions,{parse:[]});
  const receipt=Object.values((await f.state()).receipts)[0];
  assert.ok(!messageText(f.posts[0]).includes(receipt.id));
  assert.ok(messageText(f.posts[0]).startsWith('牛乳　1,000円\n'));
  assert.match(messageText(f.posts[0]),/> \*\*利用者1\*\*　333¹⁄₃円（\*\*＋666\*\*²⁄₃円）/);
  assert.ok(messageText(f.posts[0]).includes(`-# <@${actor}> ・ ${jstDate(receipt.at)}`));
  assert.doesNotMatch(messageText(f.posts[0]),/Fake/);
  assert.equal((await f.db.prepare('SELECT COUNT(*) AS n FROM ledger_events').first()).n,1);
  assert.match(messageText(submitted.screen),/支払：利用者1/);
  assert.ok(button(confirmed[0].screen,'共通メニューに戻る'));
  const rechecked=await f.settled(envelope(3,{component_type:2,custom_id:cid},{message:owned}));
  assert.match(messageText(rechecked.screen),/登録しました/); assert.equal(f.posts.length,1);
  const replay=await f.settled(submitted.event); assert.match(messageText(replay.screen),/登録しました/); assert.equal((await f.state()).draft,null);
});
test('session ownership, expiry, malformed submit and empty choices do not silently replace input',async t=>{
  const f=await fixture(t); const ready=await f.prepare(); const id=button(ready,'入力フォームを開く');
  const other=await f.call(envelope(3,{component_type:2,custom_id:id},{member:{user:{id:'100000000000000009'}}})); assert.equal(other.type,4); assert.doesNotMatch(messageText(other.data),/利用者/);
  for(const components of [null,[{type:1,component:{type:4,custom_id:'title',value:'x'}}],[{type:18,component:{type:4,custom_id:'title',value:null}}]]) {
    const bad=envelope(5,{custom_id:id.replace('v1:o:','v1:m:'),components},{message:owned}); const response=await fetch(f.url,signed(JSON.stringify(bad))); assert.equal(response.status,400); await response.text();
  }
  const {screen}=await f.fill(ready,{participants:[]}); assert.match(messageText(screen),/1人以上/); assert.deepEqual((await f.state()).draft.input.participants,[]);
  const f2=await fixture(t,{FORM_SESSION_TTL_MS:'1'}); const ready2=await f2.prepare(); await delay(10);
  const expired=await f2.click(button(ready2,'入力フォームを開く')); assert.equal(expired.type,4); assert.match(messageText(expired.data),/期限/);
});
test('posting failure retains a real ledger event and receipt',async t=>{
  const f=await fixture(t,{POST_STATUS:'403'}); const s=await f.fill(await f.prepare());
  const result=await f.settled(envelope(3,{component_type:2,custom_id:button(s.screen,'この内容で登録')},{message:owned}));
  assert.match(messageText(result.screen),/投稿できませんでした/);
  assert.equal(Object.keys((await f.state()).receipts).length,1);
  assert.equal((await f.db.prepare('SELECT COUNT(*) AS n FROM ledger_events').first()).n,1);
});

test('slow open responds once with retry and never a late Modal; prepare progress and leave need no DB',async t=>{
  for(const ms of ['1900','2000','2100']) {
    const f=await fixture(t,{TEST_SESSION_READ_DELAY_MS:ms}); const ready=await f.prepare();
    const result=await f.click(button(ready,'入力フォームを開く'));
    assert.equal(result.type,Number(ms)<2000?9:4);
    if(result.type===4) assert.ok(button(result.data,'もう一度開く'));
    assert.equal(f.posts.length,0);
  }
  const f=await fixture(t,{TEST_PREPARE_DELAY_MS:'5000'});
  const e=envelope(3,{component_type:2,custom_id:'v1:r:new'},{message:owned}); const start=Date.now();
  const target=`/api/v10/webhooks/${app}/${e.token}/messages/@original`;
  const initial=await f.call(e); assert.equal(initial.type,4); assert.ok(Date.now()-start<2000); assert.equal(await f.state(),null);
  const left=await f.click('v1:n:home'); assert.equal(left.type,7); assert.match(messageText(left.data),/共通メニュー/);
  assert.equal(f.edits.has(target),false);
  for(let n=0;n<300 && !f.edits.has(target);n++) await delay(20);
  assert.match(messageText(f.edits.get(target)),/\*\*立替登録\*\*/); assert.ok(Date.now()-start>=5000); assert.equal(await f.state(),null);
});
test('permission denial prevents preparing or committing a new receipt',async t=>{
  const f=await fixture(t,{DENY_POST:'1'}); const result=await f.prepare(); assert.match(messageText(result),/権限/); assert.equal(await f.state(),null);
});

const postingPermissionPaths=[`/api/v10/channels/${accounting}`,`/api/v10/guilds/${guild}/members/${app}`,`/api/v10/guilds/${guild}/roles`];
for(const path of postingPermissionPaths)for(const {name,respond,text} of [
  {name:'HTTP 403',respond:(_request,Response)=>new Response('{}',{status:403}),text:'Botの投稿権限を確認できませんでした。再確認してください。'},
  {name:'HTTP 500',respond:(_request,Response)=>new Response('{}',{status:500}),text:'Botの投稿権限を確認できませんでした。再確認してください。'},
  {name:'通信失敗',respond:()=>{throw Error('Test-only Discord failure');},text:'Botの投稿権限を確認できませんでした。再確認してください。'},
  {name:'不正JSON',respond:(_request,Response)=>new Response('{'),text:'Botの投稿権限を確認できませんでした。'},
])test(`投稿前の ${path} が${name}なら既存の案内で停止し下書きを保存しない`,async t=>{
  const f=await fixture(t,{}, {discord:(request,Response)=>new URL(request.url).pathname===path?respond(request,Response):undefined});
  const result=await f.settled(envelope(3,{component_type:2,custom_id:'v1:r:new'},{message:owned}));
  assert.deepEqual(result.screen,{
    content:'',embeds:[{color:15680580,description:`⏳ 準備中...\n**立替登録**\n${text}`,title:'⚠️ エラー'}],
    components:[{type:1,components:[{type:2,style:2,label:'再確認',custom_id:'v1:r:new'},{type:2,style:2,label:'準備をやめる',custom_id:'v1:n:home'}]}],
    allowed_mentions:{parse:[]},
  });
  assert.deepEqual(f.requests.filter(r=>r.method==='GET'),postingPermissionPaths.slice(0,postingPermissionPaths.indexOf(path)+1).map(path=>({method:'GET',path})));
  assert.equal(await f.active(),null);
  assert.deepEqual(await f.events(),[]);
  assert.deepEqual(f.posts,[]);
});

test('フォーム準備後に投稿権限を外すと_会計は未確定で下書きが残り_権限復旧後に同じ確認から登録できる', async t => {
  const f = await fixture(t);
  const ready = await f.prepare();
  f.fault.rolePermissions = '0';
  const submitted = await f.fill(ready);
  const draft = (await f.state()).draft;
  const confirm = envelope(3, {component_type: 2, custom_id: button(submitted.screen, 'この内容で登録')}, {message: owned});
  const denied = await f.settled(confirm);
  assert.equal(messageText(denied.screen), 'Botに#会計の閲覧・送信・履歴参照の権限が必要です。登録していません。');
  assert.deepEqual((await f.state()).draft, draft);
  assert.equal((await f.db.prepare('SELECT COUNT(*) AS n FROM ledger_events').first()).n, 0);
  assert.equal((await f.db.prepare("SELECT COUNT(*) AS n FROM accounting_confirmations WHERE status='committed'").first()).n, 0);
  assert.equal(f.posts.length, 0);

  f.fault.rolePermissions = '68608';
  const recovered = await f.settled(confirm);
  assert.match(messageText(recovered.screen), /\*\*牛乳\*\*（1,000円）を登録しました/);
  assert.equal((await f.state()).draft, null);
  assert.equal((await f.events()).length, 1);
  assert.equal(f.posts.length, 1);
});

test('M2 ratio and amount inputs open directly, retain values by method, reject mismatch and confirm exact shares',async t=>{
  const f=await fixture(t);
  const p06=await f.fill(await f.prepare(),{split:['ratio']});
  assert.match(messageText(p06.screen),/未入力/); assert.ok(button(p06.screen,'比率を入力')); assert.equal(button(p06.screen,'この内容で登録'),undefined);
  const ratios=await f.fill(p06.screen,{share0:'1',share1:'2',share2:'3'},'比率を入力');
  assert.equal(ratios.opened.type,9); assert.equal(ratios.opened.data.components.length,3); assert.match(messageText(ratios.screen),/166²⁄₃円/); assert.ok(button(ratios.screen,'負担の数値を修正'));
  const amounts=await f.fill(ratios.screen,{split:['amounts']},'戻って修正');
  assert.ok(button(amounts.screen,'個別金額を入力'));
  const wrong=await f.fill(amounts.screen,{share0:'0',share1:'200',share2:'799'},'個別金額を入力');
  assert.match(messageText(wrong.screen),/合計が総額と一致しません/); assert.equal(button(wrong.screen,'この内容で登録'),undefined);
  const correct=await f.fill(wrong.screen,{share0:'0',share1:'200',share2:'800'},'個別金額を入力');
  assert.ok(button(correct.screen,'この内容で登録')); assert.match(messageText(correct.screen),/＋1,000円/);
  const ratioAgain=await f.fill(correct.screen,{split:['ratio']},'戻って修正');
  assert.ok(button(ratioAgain.screen,'この内容で登録')); assert.match(messageText(ratioAgain.screen),/166²⁄₃円/);
  const state=await f.state(); assert.deepEqual(state.draft.input.ratios,{'M-1':'1','M-2':'2','M-3':'3'}); assert.deepEqual(state.draft.input.amounts,{'M-1':'0','M-2':'200','M-3':'800'});
  const done=await f.settled(envelope(3,{component_type:2,custom_id:button(ratioAgain.screen,'この内容で登録')},{message:owned})); assert.match(messageText(done.screen),/登録しました/); assert.equal(f.posts.length,1);
});

test('M2 expired continuation and failed session save reprepare the same draft, revision and stage',async t=>{
  const f=await fixture(t,{FORM_SESSION_TTL_MS:'1500'});
  const p06=await f.fill(await f.prepare(),{split:['ratio']}); const saved=(await f.state()).draft;
  await delay(1600);
  const expired=envelope(3,{component_type:2,custom_id:button(p06.screen,'比率を入力')},{message:owned});
  const reprepare=await f.settled(expired); assert.equal(reprepare.response.type,7); assert.match(messageText(reprepare.response.data),/同じ下書き/);
  const opened=await f.click(button(reprepare.screen,'入力フォームを開く')); assert.equal(opened.type,9); assert.equal(opened.data.title,'比率を入力');
  assert.deepEqual((await f.state()).draft,saved);
  const formFields=opened.data.components.map((label,index)=>({type:18,component:{type:4,custom_id:label.component.custom_id,value:String(index+1)}}));
  const p02=await f.settled(envelope(5,{custom_id:opened.data.custom_id,components:formFields},{message:owned}));
  const beforeEdit=(await f.state()).draft; await delay(1600);
  const basicRetry=await f.settled(envelope(3,{component_type:2,custom_id:button(p02.screen,'戻って修正')},{message:owned}));
  assert.equal(basicRetry.response.type,7); const basic=await f.click(button(basicRetry.screen,'入力フォームを開く')); assert.equal(basic.type,9); assert.equal(basic.data.title,'立替の入力'); assert.deepEqual((await f.state()).draft,beforeEdit);

  const f2=await fixture(t,{TEST_SESSION_SAVE_FAIL:'1'}); const failed=await f2.fill(await f2.prepare(),{split:['ratio']});
  assert.ok(button(failed.screen,'再確認')); assert.equal(button(failed.screen,'比率を入力'),undefined);
  const before=(await f2.state()).draft;
  const retry=await f2.settled(envelope(3,{component_type:2,custom_id:button(failed.screen,'再確認')},{message:owned}));
  const form=await f2.click(button(retry.screen,'入力フォームを開く')); assert.equal(form.type,9); assert.equal(form.data.title,'比率を入力'); assert.deepEqual((await f2.state()).draft,before);
});

test('M2 resume and P00 preserve one draft; stale P00 and stale edit cannot change a new revision',async t=>{
  const f=await fixture(t); const initial=await f.fill(await f.prepare()); const first=(await f.state()).draft;
  const p00=await f.prepare(); assert.ok(button(p00,'下書きを再開')); assert.ok(button(p00,'破棄して新しく始める'));
  const resumed=await f.settled(envelope(3,{component_type:2,custom_id:'v1:r:resume'},{message:owned}));
  assert.deepEqual((await f.state()).draft,first);
  const changed=await f.fill(resumed.screen,{title:'変更済み'}); assert.match(messageText(changed.screen),/変更済み/);
  const stale=await f.settled(envelope(3,{component_type:2,custom_id:button(p00,'破棄して新しく始める')},{message:owned})); assert.match(messageText(stale.screen),/変更・終了/);
  const staleEdit=await f.fill(initial.screen,{title:'古い画面'},'戻って修正'); assert.match(messageText(staleEdit.screen),/変更・終了/); assert.equal((await f.state()).draft.input.title,'変更済み');
  const newP00=await f.prepare(); const replaceEvent=envelope(3,{component_type:2,custom_id:button(newP00,'破棄して新しく始める')},{message:owned});
  const replacement=await f.settled(replaceEvent); const newDraft=(await f.state()).draft; assert.notEqual(newDraft.guard.draft_id,first.guard.draft_id); assert.equal(newDraft.input.title,'');
  await f.settled(replaceEvent); assert.deepEqual((await f.state()).draft,newDraft);
  const rejected=await f.settled(envelope(3,{component_type:2,custom_id:button(changed.screen,'この内容で登録')},{message:owned})); assert.doesNotMatch(messageText(rejected.screen),/登録しました/); assert.equal(f.posts.length,0);
  assert.ok(button(replacement.screen,'入力フォームを開く'));
});

test('M2 discard versus confirm and replacement versus confirm have one atomic winner',async t=>{
  for(const action of ['discard','replace']) {
    const f=await fixture(t); const p02=await f.fill(await f.prepare());
    const confirmEvent=envelope(3,{component_type:2,custom_id:button(p02.screen,'この内容で登録')},{message:owned});
    const actionId=action==='discard'?button(p02.screen,'下書きを破棄'):button(await f.prepare(),'破棄して新しく始める');
    await Promise.all([f.settled(confirmEvent),f.settled(envelope(3,{component_type:2,custom_id:actionId},{message:owned}))]);
    const state=await f.state(); const count=Object.keys(state.receipts).length;
    assert.equal((await f.db.prepare('SELECT COUNT(*) AS n FROM ledger_events').first()).n,count);
    assert.ok(count===0 || count===1); assert.equal(f.posts.length,count);
    if(count===1) assert.equal(state.draft,null);
    else if(action==='replace') assert.equal(state.draft.input.title,'');
    else assert.equal(state.draft,null);
  }
});

test('M2 lost discard reply recovers with the original request key and leaves confirmation invalid',async t=>{
  const f=await fixture(t,{TEST_DISCARD_LOST_REPLY:'1'}); const p02=await f.fill(await f.prepare());
  const lost=await f.settled(envelope(3,{component_type:2,custom_id:button(p02.screen,'下書きを破棄')},{message:owned}));
  assert.match(messageText(lost.screen),/成否を確認できません/); assert.equal((await f.state()).draft,null);
  const recovered=await f.settled(envelope(3,{component_type:2,custom_id:button(lost.screen,'結果を再確認')},{message:owned}));
  assert.match(messageText(recovered.screen),/下書きを破棄しました/); assert.equal(Object.keys((await f.state()).discarded).length,1);
  const rejected=await f.settled(envelope(3,{component_type:2,custom_id:button(p02.screen,'この内容で登録')},{message:owned})); assert.doesNotMatch(messageText(rejected.screen),/登録しました/); assert.equal(f.posts.length,0);
  await observation(f,'discard-reply');
});


test('残高は空から始まり_公開投稿の詳細は開いた本人に返る',async t=>{
  const f=await fixture(t);
  const clickEvent=(id,extra={})=>envelope(3,{component_type:2,custom_id:id},{message:owned,...extra});
  const empty=await f.settled(clickEvent('v1:e:balances'));
  for(let i=1;i<=3;i++)assert.ok(messageText(empty.screen).includes(`**利用者${i}**　**＋0円**`));
  assert.equal(button(empty.screen,'精算案を見る'),'v1:s:new');
  assert.equal(empty.screen.components[0].components[0].disabled,undefined);
  const draft=await f.fill(await f.prepare(),{amount:'1',participants:['M-1','M-2']});
  const done=await f.settled(clickEvent(button(draft.screen,'この内容で登録')));
  assert.match(messageText(done.screen),/\*\*牛乳\*\*（1円）を登録しました/);assert.equal(JSON.parse((await f.events())[0].body).id,'E-1');
  const balances=await f.settled(clickEvent('v1:e:balances'));
  assert.match(messageText(balances.screen),/利用者1\*\*　\*\*＋\*\*¹⁄₂円/);
  assert.match(messageText(balances.screen),/利用者2\*\*　\*\*−\*\*¹⁄₂円/);
  const publicMessage={id:'100000000000000099',application_id:app,flags:0,author:{id:app,bot:true}};
  const detail=await f.settled(clickEvent(button(f.posts[0],'詳細'),{message:publicMessage,member:{user:{id:'100000000000000009'}}}));
  assert.equal(detail.response.type,5);assert.equal(detail.response.data.flags,64);
  assert.match(messageText(detail.screen),/ID: E-1/);assert.match(messageText(detail.screen),/牛乳　1円/);assert.match(messageText(detail.screen),/¹⁄₂円/);
  assert.ok(messageText(detail.screen).includes(`-# ID: E-1 ・ <@${actor}> ・ ${jstDate(Date.now())}`));
  assert.ok(button(detail.screen,'訂正'));assert.ok(button(detail.screen,'取消'));
  assert.deepEqual(detail.screen.allowed_mentions,{parse:[]});
  const old=await f.click('v1:o:AAAAAAAAAAAAAAAAAAAAAA');assert.notEqual(old.type,9);
  const reverse=await f.fill(await f.prepare(),{amount:'1',payer:['M-2'],participants:['M-1','M-2']});
  const second=await f.settled(clickEvent(button(reverse.screen,'この内容で登録')));assert.match(messageText(second.screen),/\*\*牛乳\*\*（1円）を登録しました/);assert.equal(JSON.parse((await f.events())[1].body).id,'E-2');
  const zero=await f.settled(clickEvent('v1:e:balances'));assert.equal((messageText(zero.screen).match(/＋0円/g)??[]).length,3);
  await assert.rejects(f.db.prepare('UPDATE ledger_events SET actor=?').bind('changed').run(),/immutable/);
  await assert.rejects(f.db.prepare('DELETE FROM ledger_events').run(),/immutable/);
});

test('ledger trigger failure rolls back draft consumption and receipt; retry records once',async t=>{
  for(const stage of ['ledger','operation']) {
  const f=await fixture(t);const draft=await f.fill(await f.prepare());const before=await f.state();
  await f.db.prepare(stage==='ledger'
    ? "CREATE TRIGGER test_refuse BEFORE INSERT ON ledger_events BEGIN SELECT RAISE(ABORT,'test-only ledger refusal'); END"
    : "CREATE TRIGGER test_refuse BEFORE UPDATE ON accounting_confirmations WHEN NEW.status='committed' BEGIN SELECT RAISE(ABORT,'test-only operation refusal'); END").run();
  const event=envelope(3,{component_type:2,custom_id:button(draft.screen,'この内容で登録')},{message:owned});
  const failed=await f.settled(event);assert.match(messageText(failed.screen),/成否を確認できません/);
  assert.deepEqual((await f.state()).draft,before.draft);assert.deepEqual((await f.state()).confirmations,before.confirmations);
  for(const table of ['ledger_records','ledger_posts'])assert.equal((await f.db.prepare(`SELECT COUNT(*) n FROM ${table}`).first()).n,0);

  const operation=await f.db.prepare('SELECT status FROM accounting_confirmations').first();assert.equal(operation.status,'pending');assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM expense_versions').first()).n,1);
  assert.equal(Object.keys((await f.state()).receipts).length,0);assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,0);
  await f.db.prepare('DROP TRIGGER test_refuse').run();
  const retry=await f.settled(envelope(3,{component_type:2,custom_id:button(failed.screen,'結果を再確認')},{message:owned}));
  assert.match(messageText(retry.screen),/\*\*牛乳\*\*（1,000円）を登録しました/);assert.equal(JSON.parse((await f.events())[0].body).id,'E-1');assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,1);
  }
});

test('lost commit reply recovers original ledger event without a second number or posting',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_LOST_REPLY:'1'});const draft=await f.fill(await f.prepare());
  const first=await f.settled(envelope(3,{component_type:2,custom_id:button(draft.screen,'この内容で登録')},{message:owned}));
  assert.match(messageText(first.screen),/成否を確認できません/);assert.equal((await f.state()).draft,null);assert.equal(f.posts.length,0);
  const recovered=await f.settled(envelope(3,{component_type:2,custom_id:button(first.screen,'結果を再確認')},{message:owned}));
  assert.match(messageText(recovered.screen),/\*\*牛乳\*\*（1,000円）を登録しました/);assert.equal(JSON.parse((await f.events())[0].body).id,'E-1');assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,1);assert.equal(f.posts.length,1);
  await observation(f,'accounting-reply');
});

test('different actors share a guild sequence while another guild and actor cannot confirm',async t=>{
  const f=await fixture(t);const other='100000000000000008';
  const otherExtra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
  const one=await f.fill(await f.prepare());
  const two=await f.fill(await f.prepare(otherExtra),{amount:'2'},'入力フォームを開く',otherExtra);
  const ownId=button(one.screen,'この内容で登録');
  const denied=await f.settled(envelope(3,{component_type:2,custom_id:ownId},otherExtra));assert.doesNotMatch(messageText(denied.screen),/登録しました/);
  await Promise.all([
    f.settled(envelope(3,{component_type:2,custom_id:ownId},{message:owned})),
    f.settled(envelope(3,{component_type:2,custom_id:button(two.screen,'この内容で登録')},otherExtra))
  ]);
  const rows=await f.events();
  assert.deepEqual(rows.map(r=>r.seq),[1,2]);assert.equal(new Set(rows.map(r=>r.actor)).size,2);
  // Numbering and internal keys are scoped to a Guild, even in the same database.
  const otherGuild='100000000000000099';
  const receipt=Object.values((await f.state()).receipts)[0];
  await f.db.prepare('INSERT INTO accounting_members SELECT ?,member_no,name,discord_user_id,active FROM accounting_members WHERE guild=?').bind(otherGuild,guild).run();
  await seedReceipt(f.db,otherGuild,actor,receipt,1);
  const separate=(await storedEvents(f.db,otherGuild))[0];assert.equal(separate.seq,1);assert.equal(JSON.parse(separate.body).id,'E-1');
  const foreign=envelope(3,{component_type:2,custom_id:button(f.posts[0],'詳細')},{guild_id:'100000000000000099'});
  const r=await fetch(f.url,signed(JSON.stringify(foreign)));assert.equal(r.status,400);await r.text();
});

test('old confirmed button restores its result after a new draft starts',async t=>{
  const f=await fixture(t);const first=await f.fill(await f.prepare());
  const id=button(first.screen,'この内容で登録');
  await f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned}));
  await f.fill(await f.prepare(),{title:'次の立替'});const next=(await f.state()).draft;
  const replay=await f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned}));
  assert.match(messageText(replay.screen),/\*\*牛乳\*\*（1,000円）を登録しました/);assert.equal(JSON.parse((await f.events())[0].body).id,'E-1');assert.deepEqual((await f.state()).draft,next);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,1);assert.equal(f.posts.length,1);
});


test('saved ratio and individual amounts produce exact accumulated balances',async t=>{
  const f=await fixture(t);
  const finish=screen=>f.settled(envelope(3,{component_type:2,custom_id:button(screen,'この内容で登録')},{message:owned}));
  const input=await f.fill(await f.prepare(),{amount:'1',participants:['M-1','M-2'],split:['ratio']});
  const ratio=await f.fill(input.screen,{share0:'0.5',share1:'1.5'},'比率を入力');await finish(ratio.screen);
  let balance=await f.settled(envelope(3,{component_type:2,custom_id:'v1:e:balances'},{message:owned}));assert.match(messageText(balance.screen),/利用者1\*\*　\*\*＋\*\*³⁄₄円/);
  const individual=await f.fill(await f.prepare(),{amount:'1',payer:['M-2'],participants:['M-1','M-2'],split:['amounts']});
  const amounts=await f.fill(individual.screen,{share0:'1',share1:'0'},'個別金額を入力');await finish(amounts.screen);
  balance=await f.settled(envelope(3,{component_type:2,custom_id:'v1:e:balances'},{message:owned}));
  assert.match(messageText(balance.screen),/利用者1\*\*　\*\*−\*\*¹⁄₄円/);assert.match(messageText(balance.screen),/利用者2\*\*　\*\*＋\*\*¹⁄₄円/);
  const rows=await f.events();
  assert.deepEqual(JSON.parse(rows[0].body).preview.exact.map(p=>[p.share_n,p.share_d]),[['1','4'],['3','4']]);
});

test('an inconsistent stored ledger blocks balances, details and new commits',async t=>{
  const f=await fixture(t);const first=await f.fill(await f.prepare());
  await f.settled(envelope(3,{component_type:2,custom_id:button(first.screen,'この内容で登録')},{message:owned}));
  const row=(await f.events())[0];
  const body=JSON.parse(row.body);body.id='E-2';body.confirmation='bad-record';body.record_id='bad-expense';body.guard.draft_id='bad-draft';
  body.preview.exact[0].share_n='999';
  await seedReceipt(f.db,guild,actor,body,2);
  for(const id of ['v1:e:balances',button(f.posts[0],'詳細')]) {
    const result=await f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned}));assert.match(messageText(result.screen),/保存内容を読めません/);
  }
  const next=await f.fill(await f.prepare());
  const result=await f.settled(envelope(3,{component_type:2,custom_id:button(next.screen,'この内容で登録')},{message:owned}));assert.match(messageText(result.screen),/保存内容を読めません/);
  assert.notEqual((await f.state()).draft,null);assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,2);
});


test('expense number and stable detail identity are independent of event sequencing',async t=>{
  const f=await fixture(t);const first=await f.fill(await f.prepare());
  await f.settled(envelope(3,{component_type:2,custom_id:button(first.screen,'この内容で登録')},{message:owned}));
  const row=(await f.events())[0];
  const saved=JSON.parse(row.body);
  const detail=button(f.posts[0],'詳細');
  assert.equal(detail,`v1:e:detail:${saved.record_id}`);assert.notEqual(saved.record_id,saved.confirmation);
  const operationDetail=await f.settled(envelope(3,{component_type:2,custom_id:`v1:e:detail:${saved.confirmation}`},{message:owned}));
  assert.match(messageText(operationDetail.screen),/登録結果を読めません/);
  const flow=changeFlow(f),corrected=await f.fill(await flow.start(saved.record_id),{amount:'900'});
  await flow.act(button(corrected.screen,'この内容で訂正'));
  const nextDraft=await f.fill(await f.prepare());await flow.act(button(nextDraft.screen,'この内容で登録'));
  const next=JSON.parse((await f.events())[2].body);
  assert.notEqual(next.record_id,saved.record_id);assert.equal(next.id,'E-2');
  assert.equal((await f.db.prepare('SELECT no FROM ledger_records WHERE record=?').bind(saved.record_id).first()).no,1);
  assert.equal(detail,`v1:e:detail:${saved.record_id}`);
  await assert.rejects(f.db.prepare('UPDATE ledger_records SET no=99').run(),/immutable/);

});

test('many archived records leave active state bounded and old replays preserve a new draft',async t=>{
  const f=await fixture(t);const basic=await f.fill(await f.prepare(),{title:'あ'.repeat(100),amount:'1'+'0'.repeat(99)});
  const first=await f.fill(basic.screen,{description:'あ'.repeat(1000)},'詳しく設定');
  const cid=button(first.screen,'この内容で登録');
  const confirmed=await f.settled(envelope(3,{component_type:2,custom_id:cid},{message:owned}));
  const initial=await f.active();const original=JSON.parse((await f.events())[0].body);assert.equal(original.id,'E-1');
  const count=700;
  for(let base=0;base<count;base+=100){
    const batch=[];
    for(let i=base;i<Math.min(count,base+100);i++){
      const id=`archive-${i}`,r={...original,id:`E-${i+2}`,confirmation:id,record_id:`expense-${i}`,guard:{draft_id:id,revision:1}};
      batch.push(...receiptStatements(f.db,guild,actor,r,i+2));
    }
    await f.db.batch(batch);
  }
  const bytes=(await f.db.prepare('SELECT SUM(length(CAST(amount||title||description AS BLOB))) AS n FROM expense_versions').first()).n;
  assert.ok(bytes>2000000);
  t.diagnostic(`Archived ${count+1} receipts; expense text ${bytes} bytes; active form ${Buffer.byteLength(initial.body)} bytes`);
  assert.equal((await f.active()).body,initial.body);
  assert.deepEqual(Object.keys(JSON.parse(initial.body)).sort(),['confirmation','draft']);
  const receiptCount=(await f.db.prepare('SELECT COUNT(*) n FROM ledger_posts').first()).n;assert.equal(receiptCount,count+1);
  assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM accounting_confirmations WHERE status='committed'").first()).n,count+1);
  await f.fill(await f.prepare(),{title:'次の立替',amount:'1'});const active=await f.active();assert.ok(Buffer.byteLength(active.body)<4096);
  t.diagnostic(`Active new draft: ${Buffer.byteLength(active.body)} bytes`);
  // Use fresh Interaction tokens, preserving the same business operation and original Session.
  const replay=await f.settled(envelope(3,{component_type:2,custom_id:cid},{message:owned}));assert.deepEqual(replay.screen,confirmed.screen);
  const submitted=await f.settled(envelope(5,first.event.data,{message:owned}));assert.deepEqual(submitted.screen,confirmed.screen);
  assert.equal((await f.active()).body,active.body);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_posts').first()).n,receiptCount);
  assert.equal(f.posts.length,1);
  assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM accounting_confirmations WHERE status='pending'").first()).n,1);
});

test('editing and discarding trim old confirmation payloads while retaining replay guards',async t=>{
  const f=await fixture(t);const old=await f.fill(await f.prepare());const oldId=button(old.screen,'この内容で登録').slice(13);
  const edited=await f.fill(old.screen,{title:'新しい入力'},'戻って修正');
  const invalid=await f.db.prepare('SELECT status FROM accounting_confirmations WHERE id=?').bind(oldId).first();assert.deepEqual(invalid,{status:'invalid'});
  const event=envelope(3,{component_type:2,custom_id:button(edited.screen,'下書きを破棄')},{message:owned});
  await f.settled(event);assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM accounting_confirmations WHERE status='pending'").first()).n,0);
  await f.fill(await f.prepare(),{title:'別の下書き'});const active=(await f.active()).body;
  const replay=await f.settled(envelope(3,event.data,{...{message:owned},id:event.id}));assert.match(messageText(replay.screen),/下書きを破棄しました/);
  assert.equal((await f.active()).body,active);
});


function changeFlow(f) {
  const act=async(id,extra={})=>(await f.settled(envelope(3,{component_type:2,custom_id:id},{message:owned,...extra}))).screen;
  const rows=async()=> await f.events();
  async function register(values={}){const p=await f.fill(await f.prepare(),values);await act(button(p.screen,'この内容で登録'));return JSON.parse((await rows()).at(-1).body);}
  async function start(id,extra={}){return act(`v1:r:change:${id}:correct`,extra);}
  return {act,rows,register,start};
}

test('Issue 79 correction records exact differences, retains original identity, and replies to the unchanged parent',async t=>{
  const f=await fixture(t),c=changeFlow(f);
  const first=await c.register({participants:['M-1','M-2']});
  const original=(await c.rows())[0],parent=structuredClone(f.posts[0]),parentId=[...f.messages.keys()][0];
  const basic=await f.fill(await c.start(first.record_id),{amount:'900',payer:['M-2'],participants:['M-1','M-2'],split:['ratio']});
  assert.equal(button(basic.screen,'この内容で訂正'),undefined);
  const ratio=await f.fill(basic.screen,{share0:'1',share1:'2'},'比率を入力');
  assert.match(messageText(ratio.screen),/利用者1：−800円/);assert.match(messageText(ratio.screen),/利用者2：＋800円/);
  assert.ok(button(ratio.screen,'理由を入力・変更'));
  const reason=await f.fill(ratio.screen,{reason:'一部返金 @everyone'},'理由を入力・変更');
  const confirm=button(reason.screen,'この内容で訂正');assert.ok(confirm);
  await Promise.all([c.act(confirm),c.act(confirm)]);
  const events=await c.rows();assert.equal(events.length,2);assert.deepEqual(events[0],original);
  const r=JSON.parse(events[1].body);assert.equal(r.id,first.id);assert.equal(r.record_id,first.record_id);
  assert.equal(r.change.previous,1);assert.equal(r.change.original,1);assert.equal(r.change.reason_id,null);assert.equal(r.change.reason,'一部返金 @everyone');
  assert.deepEqual(r.delta.map(p=>[p.delta_n,p.delta_d]),[['-800','1'],['800','1']]);
  assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM ledger_records WHERE family='expense'").first()).n,1);
  assert.equal(f.posts.length,2);assert.deepEqual(f.posts[0],parent);assert.equal(f.posts[1].message_reference.message_id,parentId);
  assert.deepEqual(f.posts[1].allowed_mentions,{parse:[],replied_user:false});assert.match(messageText(f.posts[1]),/一部返金 @everyone/);
  assert.match(messageText(f.posts[1]),/^訂正：牛乳\n金額：1,000円 → 900円\n/);
  assert.match(messageText(f.posts[1]),/分け方：均等 → 比率 1:2/);
  assert.match(messageText(f.posts[1]),/\n\n各人の負担\n> 利用者1：500円 → 300円/);
  assert.match(messageText(f.posts[1]),/\n\n残高の変化\n> 利用者1：−800円/);
  assert.doesNotMatch(messageText(f.posts[1]),/変更前|変更後/);

  let b=await c.act('v1:e:balances');assert.match(messageText(b),/利用者1\*\*　\*\*−300円/);assert.match(messageText(b),/利用者2\*\*　\*\*＋300円/);
  const detail=await c.act(`v1:e:detail:${first.record_id}`);assert.match(messageText(detail),/900円/);assert.match(messageText(detail),/関連イベント/);assert.ok(button(detail,'訂正'));
  const history=await c.act('v1:e:history:0');assert.ok(messageText(history).indexOf('訂正')<messageText(history).indexOf('登録'));assert.match(messageText(history),/訂正 \*\*牛乳\*\*　900円/);
  const replay=await f.settled(reason.event);assert.match(messageText(replay.screen),/\*\*牛乳\*\*（900円）を訂正しました/);assert.equal((await f.state()).draft,null);
  const changed=structuredClone(reason.event);changed.data.components[0].component.value='書き換え';changed.token=`changed_${serial++}`;
  assert.match(messageText((await f.settled(changed)).screen),/提出済み/);assert.equal((await c.rows()).length,2);
  const eventDetail=await c.act(button(f.posts[1],'変更の詳細'));assert.match(messageText(eventDetail),/変更前/);assert.match(messageText(eventDetail),/一部返金/);assert.match(messageText(eventDetail),/900円/);assert.equal(button(eventDetail,'この内容で訂正'),undefined);
});

test('Issue 79 no-op is blocked; title and description corrections have zero delta and optional reasons',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register({amount:'1'});
  const same=await f.fill(await c.start(first.record_id));assert.match(messageText(same.screen),/変更がありません/);assert.equal(button(same.screen,'この内容で訂正'),undefined);
  const title=await f.fill(same.screen,{title:'訂正した件名'},'戻って修正');assert.ok(button(title.screen,'この内容で訂正'));
  await c.act(button(title.screen,'この内容で訂正'));
  let r=JSON.parse((await c.rows()).at(-1).body);assert.equal(r.change.reason,'');assert.ok(r.delta.every(p=>p.delta_n==='0'));
  const p=await f.fill(await c.start(first.record_id));
  const description=await f.fill(p.screen,{description:'保存する説明'},'詳しく設定');await c.act(button(description.screen,'この内容で訂正'));
  r=JSON.parse((await c.rows()).at(-1).body);assert.equal(r.preview.input.description,'保存する説明');assert.ok(r.delta.every(p=>p.delta_n==='0'));
  assert.doesNotMatch(messageText(f.posts[1]),/理由：/);assert.doesNotMatch(messageText((await c.act('v1:e:history:0'))),/理由：/);
});

test('Issue 79 cancellation requires other text, preserves an existing draft, and never recancels an expense',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register({amount:'1',participants:['M-1','M-2']});
  const unrelated=await f.fill(await f.prepare(),{title:'残す下書き'});const draft=(await f.state()).draft;
  const choose=await c.act(`v1:r:change:${first.record_id}:cancel`);assert.equal(button(choose,'今回は請求がなかった'),undefined);
  const invalid=await f.fill(choose,{reason:''},'その他');assert.match(messageText(invalid.screen),/記入が必要/);assert.equal((await c.rows()).length,1);
  const valid=await f.fill(choose,{reason:'店の都合で返金'},'その他');assert.match(messageText(valid.screen),/−¹⁄₂円/);assert.ok(button(valid.screen,'この明細を取り消す'));
  const confirm=button(valid.screen,'この明細を取り消す');await c.act(confirm);await c.act(confirm);
  const r=JSON.parse((await c.rows()).at(-1).body);assert.equal(r.id,'E-1');assert.equal(r.change.reason_id,'other');assert.equal(r.change.reason,'店の都合で返金');
  assert.deepEqual((await f.state()).draft,draft);assert.equal((await c.rows()).length,2);
  const detail=await c.act(`v1:e:detail:${first.record_id}`);assert.match(messageText(detail),/取消済み/);assert.equal(button(detail,'訂正'),undefined);assert.equal(button(detail,'取消'),undefined);
  const balance=await c.act('v1:e:balances');assert.doesNotMatch(messageText(balance),/[−＋]1/);
  const again=await c.act(`v1:r:change:${first.record_id}:correct`);assert.match(messageText(again),/取消済み/);
  await c.act(button(unrelated.screen,'この内容で登録'));assert.equal(JSON.parse((await c.rows()).at(-1).body).id,'E-2');
});

test('Issue 79 stale concurrent corrections and correction versus cancellation have one winner and keep losing input',async t=>{
  for(const cancel of [false,true]) {
    const f=await fixture(t),c=changeFlow(f),first=await c.register();
    const other='100000000000000008',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
    const a=await f.fill(await c.start(first.record_id),{amount:'900'});
    let b;
    if(cancel){const choose=await c.act(`v1:r:change:${first.record_id}:cancel`,extra);b=await c.act(button(choose,'誤登録'),extra);}
    else {b=(await f.fill(await c.start(first.record_id,extra),{amount:'800'},'入力フォームを開く',extra)).screen;}
    const old=cancel?null:JSON.parse((await f.active(other)).body).draft;
    const result=await Promise.all([c.act(button(a.screen,'この内容で訂正')),c.act(button(b,cancel?'この明細を取り消す':'この内容で訂正'),extra)]);
    assert.equal((await c.rows()).length,2);assert.equal(result.filter(s=>messageText(s).includes('他の操作で変更')).length,1);
    if((await c.rows())[1].actor!==other && old){assert.deepEqual(JSON.parse((await f.active(other)).body).draft,old);}
    await assert.rejects(f.db.prepare('UPDATE ledger_events SET kind=? WHERE seq=1').bind('expense_corrected').run(),/immutable/);
  }
});

test('Issue 79 P00 resumes the original purpose or replaces with the selected expense correction',async t=>{
  const f=await fixture(t),c=changeFlow(f),one=await c.register(),two=await c.register({title:'別の明細'});
  const newDraft=await f.fill(await f.prepare(),{title:'新規下書き'});
  let p00=await c.start(one.record_id);assert.ok(button(p00,'下書きを再開'));assert.equal((await f.state()).draft.change,null);
  const replaceSid=button(p00,'破棄して新しく始める').split(':').at(-1);
  assert.notEqual((await f.click(`v1:o:${replaceSid}`)).type,9);
  const forged=envelope(5,{custom_id:`v1:m:${replaceSid}`,components:newDraft.event.data.components},{message:owned});
  assert.match(messageText((await f.settled(forged)).screen),/確認が一致しません/);assert.equal((await f.state()).draft.change,null);

  let resumed=await c.act(button(p00,'下書きを再開'));let opened=await f.click(button(resumed,'入力フォームを開く'));assert.equal(opened.data.components[0].component.value,'新規下書き');
  const replace=await c.act(button(p00,'破棄して新しく始める'));const corrected=await f.fill(replace,{title:'明細1の訂正'});
  assert.equal((await f.state()).draft.change.record_id,one.record_id);
  p00=await c.start(two.record_id);assert.equal((await f.state()).draft.change.record_id,one.record_id);
  resumed=await c.act(button(p00,'下書きを再開'));opened=await f.click(button(resumed,'入力フォームを開く'));assert.equal(opened.data.components[0].component.value,'明細1の訂正');
  const next=await c.act(button(p00,'破棄して新しく始める'));assert.equal((await f.state()).draft.change.record_id,two.record_id);
  await c.act(button(corrected.screen,'この内容で訂正'));assert.equal((await c.rows()).length,2);assert.equal((await f.state()).draft.change.record_id,two.record_id);
});

test('Issue 79 amount correction keeps individual amounts and reason until re-entry makes the sum match',async t=>{
  const f=await fixture(t),c=changeFlow(f);
  const basic=await f.fill(await f.prepare(),{amount:'1000',participants:['M-1','M-2'],split:['amounts']});
  const split=await f.fill(basic.screen,{share0:'400',share1:'600'},'個別金額を入力');await c.act(button(split.screen,'この内容で登録'));
  const r=JSON.parse((await c.rows())[0].body);
  const edit=await f.fill(await c.start(r.record_id),{amount:'900'});assert.match(messageText(edit.screen),/一致しません/);
  const reason=await f.fill(edit.screen,{reason:'返金'},'理由を入力・変更');assert.equal((await f.state()).draft.change.reason,'返金');
  const opened=await f.click(button(reason.screen,'個別金額を入力'));assert.deepEqual(opened.data.components.map(l=>l.component.value),['400','600']);
  const updated=await f.fill(reason.screen,{share0:'400',share1:'500'},'個別金額を入力');await c.act(button(updated.screen,'この内容で訂正'));
  assert.equal(JSON.parse((await c.rows())[1].body).change.reason,'返金');
});

test('親投稿が未送信なら訂正より先に配送し新しい親投稿へ返信する',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_LOST_REPLY:'1'}),c=changeFlow(f),first=await c.register();
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'});
  await c.act(button(edit.screen,'この内容で訂正'));
  assert.equal((await c.rows()).length,2);
  assert.equal(f.posts.length,2);
  assert.match(messageText(f.posts[1]),/訂正：牛乳/);
  assert.equal(f.posts[1].message_reference.message_id,[...f.messages.keys()][0]);
  await observation(f,'accounting-reply');
});

test('親投稿の削除が確認できたら訂正は返信ではない関連投稿にする',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register();
  const parentId=[...f.messages.keys()][0];
  f.messages.delete(parentId);
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'});
  await c.act(button(edit.screen,'この内容で訂正'));
  assert.equal((await c.rows()).length,2);
  assert.equal(f.posts.length,2);
  assert.match(messageText(f.posts[1]),/訂正：牛乳/);
  assert.equal(f.posts[1].message_reference,undefined);
});

test('親投稿の確認が権限不足なら訂正を未配送に保ち権限が戻れば返信する',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register();
  const parentId=[...f.messages.keys()][0];
  f.fault.getStatus=403;
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'});
  const confirm=button(edit.screen,'この内容で訂正');
  await c.act(confirm);
  assert.equal((await c.rows()).length,2);
  assert.equal(f.posts.length,1);
  assert.deepEqual(await f.db.prepare('SELECT status FROM ledger_posts WHERE seq=2').first(),{status:'pending'});
  f.fault.getStatus=undefined;
  await c.act(confirm);
  assert.equal((await c.rows()).length,2);
  assert.equal(f.posts.length,2);
  assert.equal(f.posts[1].message_reference.message_id,parentId);
});

test('親投稿を送った直後で応答待ちなら訂正も送らず_1分たてば再確認で親から順に送る',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register();
  await f.db.prepare("UPDATE ledger_posts SET status='sending',message_id=NULL WHERE seq=1").run();
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'});
  const confirm=button(edit.screen,'この内容で訂正');
  const firstResult=await c.act(confirm);
  assert.deepEqual(await c.act(confirm),firstResult);
  assert.equal((await c.rows()).length,2);
  assert.equal(f.posts.length,1);
  const statuses=await f.db.prepare('SELECT status,message_id FROM ledger_posts ORDER BY seq').all();
  assert.deepEqual(statuses.results,[{status:'sending',message_id:null},{status:'pending',message_id:null}]);
  await f.db.prepare('UPDATE ledger_posts SET first_tried=first_tried-60000,tried=tried-60000 WHERE seq=1').run();
  await c.act(confirm);
  assert.deepEqual(f.posts[1],f.posts[0]);
  assert.match(messageText(f.posts[2]),/訂正：牛乳/);
  assert.equal(f.posts.length,3);
});

test('送信済みの親投稿に保存済みのIDがなければ履歴を取得せず独立した訂正を投稿する',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register();
  await f.db.prepare('UPDATE ledger_posts SET message_id=NULL WHERE seq=1').run();
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'});
  await c.act(button(edit.screen,'この内容で訂正'));
  assert.equal((await c.rows()).length,2);
  assert.equal(f.posts.length,2);
  assert.match(messageText(f.posts[1]),/訂正：牛乳/);
  assert.equal(f.posts[1].message_reference,undefined);
  assert.deepEqual(await f.db.prepare('SELECT status,message_id FROM ledger_posts WHERE seq=1').first(),{status:'sent',message_id:null});
  const messagesPath=`/api/v10/channels/${accounting}/messages`;
  assert.deepEqual(f.requests.filter(r=>r.method==='GET'&&(r.path===messagesPath||r.path.startsWith(messagesPath+'/'))),[]);
});

test('新規投稿が成功し応答にIDがない場合も後続の訂正を独立して投稿する',async t=>{
  const messagesPath=`/api/v10/channels/${accounting}/messages`;
  let previousPosts=0;
  const f=await fixture(t,{},{
    discord(request,Response){
      if(request.method==='POST'&&new URL(request.url).pathname===messagesPath){
        previousPosts+=1;
        if(previousPosts===1)return new Response('{}',{status:200});
      }
    }
  });
  const c=changeFlow(f),first=await c.register();
  assert.deepEqual(await f.db.prepare('SELECT status,message_id FROM ledger_posts WHERE seq=1').first(),{status:'sent',message_id:null});
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'});
  await c.act(button(edit.screen,'この内容で訂正'));
  assert.equal((await c.rows()).length,2);
  assert.equal(previousPosts,2);
  assert.equal(f.posts.length,1);
  assert.match(messageText(f.posts[0]),/訂正：牛乳/);
  assert.equal(f.posts[0].message_reference,undefined);
  assert.deepEqual(await f.db.prepare('SELECT status FROM ledger_posts WHERE seq=2').first(),{status:'sent'});
  assert.deepEqual(f.requests.filter(r=>r.method==='GET'&&(r.path===messagesPath||r.path.startsWith(messagesPath+'/'))),[]);
});


test('Issue 79 history has ten events per page ordered by recorded time then sequence and opens current detail',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register();
  for(let i=0;i<12;i++) {
    const id=`seed-${i}`,r={...first,id:`E-${i+2}`,record_id:`seed-expense-${i}`,confirmation:id,at:first.at+1000*(i%3),guard:{draft_id:id,revision:1}};
    await seedReceipt(f.db,guild,actor,r,i+2);
  }
  const all=await c.rows(),expected=[...all].sort((a,b)=>b.at-a.at||b.seq-a.seq);
  const page=await c.act('v1:e:history:0');
  const detailButtons=page.components[0].components[0].options;
  assert.equal(detailButtons.length,10);assert.deepEqual(detailButtons.map(b=>Number(b.value.split(':').at(-1))),expected.slice(0,10).map(e=>e.seq));
  const next=await c.act(button(page,'次のページ'));assert.equal(next.components[0].components[0].options.length,3);
  const clamped=await c.act('v1:e:history:999');assert.match(messageText(clamped),/2\/2ページ/);assert.ok(button(clamped,'前のページ'));assert.equal(button(clamped,'次のページ'),undefined);
  const view=await c.act(detailButtons[0].value);assert.match(messageText(view),/ID: E-/);
});


test('Issue 79 correction write refusal rolls back everything and old cancellation forms cannot overwrite a newer choice',async t=>{
  const f=await fixture(t),c=changeFlow(f),first=await c.register();
  const edit=await f.fill(await c.start(first.record_id),{amount:'900'}),before=await f.active();
  await f.db.prepare("CREATE TRIGGER test_change_refuse BEFORE INSERT ON ledger_events WHEN NEW.kind='expense_corrected' BEGIN SELECT RAISE(ABORT,'test change refused'); END").run();
  const cid=button(edit.screen,'この内容で訂正');const failed=await c.act(cid);assert.match(messageText(failed),/成否を確認できません/);assert.equal((await c.rows()).length,1);assert.equal((await f.active()).body,before.body);
  await f.db.prepare('DROP TRIGGER test_change_refuse').run();await c.act(cid);assert.equal((await c.rows()).length,2);
  const choose=await c.act(`v1:r:change:${first.record_id}:cancel`);
  const old=await c.act(button(choose,'誤登録'));
  const next=await c.act(button(choose,'全額返金'));
  assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM accounting_confirmations WHERE kind='cancel' AND status='pending'").first()).n,1);
  assert.match(messageText((await c.act(button(old,'この明細を取り消す')))),/確認/);assert.equal((await c.rows()).length,2);
  await c.act(button(next,'この明細を取り消す'));const r=JSON.parse((await c.rows()).at(-1).body);assert.equal(r.change.reason_id,'full_refund');assert.equal(r.change.reason,'全額返金');
  const replay=await f.fill(choose,{reason:'異なる理由'},'その他');assert.doesNotMatch(messageText(replay.screen),/取消しました/);
});


function adjustmentFlow(f) {
  const c=changeFlow(f);
  const start=(origin,extra={})=>c.act(origin?`v1:r:adjust:${origin}`:'v1:r:adjust',extra);
  const values={increase:['M-1'],decrease:['M-2'],amount:'100',adjustment_reason:'導入前の貸し借り'};
  const fill=(screen,changes={},label='入力フォームを開く',extra={})=>f.fill(screen,{...values,...changes},label,extra);
  const register=async(changes={},origin)=>{const p=await fill(await start(origin),changes);await c.act(button(p.screen,'この内容で登録'));return JSON.parse((await c.rows()).at(-1).body);};
  const correct=async(id,amount='150',extra={})=>fill(await c.start(id,extra),{amount},'入力フォームを開く',extra);
  const cancel=async(id,extra={})=>{const pick=await c.act(`v1:r:change:${id}:cancel`,extra);assert.equal(button(pick,'全額返金'),undefined);return c.act(button(pick,'誤登録'),extra);};
  return {...c,start,fill,register,correct,cancel};
}

test('Issue 86 adjustment 100 to 150 to cancel replays zero, preserves A-1 and original event, replies to L07',async t=>{
  const f=await fixture(t),c=adjustmentFlow(f),first=await c.register();
  assert.equal(first.id,'A-1');assert.equal(first.preview.input.adjustment.reference,null);
  const original=(await c.rows())[0],parent=structuredClone(f.posts[0]),parentId=[...f.messages.keys()][0];
  assert.equal(original.expense_id,null);assert.equal(original.adjustment_id,first.record_id);
  assert.match(messageText(parent),/^残高調整　100円/);assert.match(messageText(parent),/参照元：なし/);
  assert.match(messageText((await c.act('v1:e:balances'))),/利用者1\*\*　\*\*＋100円/);
  const corrected=await c.correct(first.record_id);assert.equal(corrected.opened.data.components.length,2);
  assert.match(messageText(corrected.screen),/利用者1：＋50円/);
  const withReason=await c.fill(corrected.screen,{reason:'合意した差額 @everyone'},'理由を入力・変更');
  const cid=button(withReason.screen,'この内容で訂正');
  await Promise.all([c.act(cid),c.act(cid)]);
  assert.equal((await c.rows()).length,2);assert.match(messageText((await c.act('v1:e:balances'))),/利用者1\*\*　\*\*＋150円/);
  assert.match(messageText(f.posts[1]),/金額：100円 → 150円/);assert.doesNotMatch(messageText(f.posts[1]),/増やす人/);
  assert.match(messageText(f.posts[1]),/合意した差額 @everyone/);
  const cancelling=await c.cancel(first.record_id);assert.match(messageText(cancelling),/利用者1：−150円/);
  const done=await c.act(button(cancelling,'この明細を取り消す'));assert.match(messageText(done),/\*\*残高調整\*\*（150円）を取消しました/);
  const events=await c.rows();assert.equal(events.length,3);assert.deepEqual(events[0],original);
  assert.deepEqual(events.map(e=>e.kind),['adjustment_registered','adjustment_corrected','adjustment_cancelled']);
  assert.deepEqual(events.map(e=>JSON.parse(e.body).id),['A-1','A-1','A-1']);
  assert.deepEqual(JSON.parse(events[2].body).delta.map(p=>p.delta_n),['-150','150']);
  const balance=await c.act('v1:e:balances');assert.match(messageText(balance),/利用者1\*\*　\*\*＋0円/);assert.match(messageText(balance),/利用者2\*\*　\*\*＋0円/);
  const detail=await c.act(`v1:e:detail:${first.record_id}`);assert.match(messageText(detail),/取消済み/);assert.equal(button(detail,'訂正'),undefined);assert.equal(button(detail,'取消'),undefined);
  assert.deepEqual(f.posts[0],parent);assert.equal(f.posts.length,3);
  for(const post of f.posts.slice(1)) {assert.equal(post.message_reference.message_id,parentId);assert.deepEqual(post.allowed_mentions,{parse:[],replied_user:false});}
  assert.match(messageText(f.posts[2]),/取り消した内容/);assert.match(messageText(f.posts[2]),/取り消した内容：150円／＋利用者1／−利用者2/);
  const history=await c.act('v1:e:history:0');assert.match(messageText(history),/❌ 取消 残高調整/);
  const historyDetail=await c.act(history.components[0].components[0].options[0].value);assert.match(messageText(historyDetail),/ID: A-1/);assert.match(messageText(historyDetail),/取消済み/);
  const next=await c.register({amount:'2'});assert.equal(next.id,'A-2');
  const expense=await changeFlow(f).register({amount:'1'});assert.equal(expense.id,'E-1');
  const mixed=await c.act('v1:e:history:0');assert.match(messageText(mixed),/登録 \*\*牛乳\*\*/);assert.match(messageText(mixed),/残高調整　100円/);
  assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM ledger_records WHERE family='adjustment'").first()).n,2);
  await assert.rejects(f.db.prepare("UPDATE ledger_records SET no=999 WHERE family='adjustment'").run(),/immutable/);
});

test('Issue 86 deterministic winners reject stale correction/cancel in both orders and retain losing draft',async t=>{
  const other='100000000000000008',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
  for(const firstKind of ['correct','cancel']) {
    const f=await fixture(t),c=adjustmentFlow(f),first=await c.register();
    const a=await c.correct(first.record_id,'150');
    const b=await c.cancel(first.record_id,extra);
    const before=await f.active();
    const correction=()=>c.act(button(a.screen,'この内容で訂正'));
    const cancellation=()=>c.act(button(b,'この明細を取り消す'),extra);
    await (firstKind==='correct'?correction():cancellation());
    const rejected=await (firstKind==='correct'?cancellation():correction());
    assert.match(messageText(rejected),/他の操作で変更/);assert.equal((await c.rows()).length,2);
    assert.equal((await c.rows())[1].kind,firstKind==='correct'?'adjustment_corrected':'adjustment_cancelled');
    if(firstKind==='cancel')assert.equal((await f.active()).body,before.body);
  }
});

test('Issue 86 simultaneous corrections have one winner and replaying either confirmation cannot append again',async t=>{
  const other='100000000000000008',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
  const f=await fixture(t),c=adjustmentFlow(f),first=await c.register();
  const a=await c.correct(first.record_id,'150'),b=await c.correct(first.record_id,'900',extra);
  const ids=[button(a.screen,'この内容で訂正'),button(b.screen,'この内容で訂正')];
  const beforeA=(await f.active()).body,beforeB=(await f.active(other)).body;
  const results=await Promise.all([c.act(ids[0]),c.act(ids[1],extra)]);
  assert.equal(results.filter(s=>messageText(s).includes('他の操作で変更')).length,1);
  const events=await c.rows();assert.equal(events.length,2);
  if(events[1].actor===actor) assert.equal((await f.active(other)).body,beforeB);
  else assert.equal((await f.active()).body,beforeA);
  await c.act(ids[0]);await c.act(ids[1],extra);assert.equal((await c.rows()).length,2);
});

test('Issue 86 write refusal at registration, correction and cancellation rolls back actor, identity, event, receipt and confirmation',async t=>{
  const f=await fixture(t),c=adjustmentFlow(f);
  let preview=(await c.fill(await c.start())).screen;
  for(const kind of ['adjustment_registered','adjustment_corrected','adjustment_cancelled']) {
    if(kind==='adjustment_corrected')preview=(await c.correct(JSON.parse((await c.rows())[0].body).record_id)).screen;
    if(kind==='adjustment_cancelled')preview=await c.cancel(JSON.parse((await c.rows())[0].body).record_id);
    const tables=['accounting_drafts','ledger_records','ledger_events','ledger_posts','accounting_confirmations'];
    const snapshot=async()=>Promise.all(tables.map(async name=>(await f.db.prepare(`SELECT * FROM ${name}`).all()).results));
    const before=await snapshot();
    await f.db.prepare(`CREATE TRIGGER test_adjustment_refusal BEFORE INSERT ON ledger_events WHEN NEW.kind='${kind}' BEGIN SELECT RAISE(ABORT,'test write refusal'); END`).run();
    const id=button(preview,kind==='adjustment_registered'?'この内容で登録':kind==='adjustment_corrected'?'この内容で訂正':'この明細を取り消す');
    const failure=await c.act(id);assert.match(messageText(failure),/成否を確認できません/);assert.deepEqual(await snapshot(),before);
    await f.db.prepare('DROP TRIGGER test_adjustment_refusal').run();
    await c.act(id);await c.act(id);
    assert.equal((await f.db.prepare("SELECT COUNT(*) n FROM ledger_records WHERE family='adjustment'").first()).n,1);
  }
  assert.equal((await c.rows()).length,3);assert.equal(f.posts.length,3);
});

test('Issue 86 lost commit response recovers original A-number without consuming a subsequent draft',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_LOST_REPLY:'1'}),c=adjustmentFlow(f);
  const p=await c.fill(await c.start()),id=button(p.screen,'この内容で登録');
  const failure=await c.act(id);assert.match(messageText(failure),/成否を確認できません/);assert.equal((await c.rows()).length,1);assert.equal(f.posts.length,0);
  await f.fill(await f.prepare(),{title:'保存結果の確認中に作った立替'});const draft=(await f.state()).draft;
  const recovered=await c.act(id);assert.match(messageText(recovered),/\*\*残高調整\*\*（100円）を登録しました/);assert.equal(JSON.parse((await c.rows())[0].body).id,'A-1');assert.deepEqual((await f.state()).draft,draft);assert.equal(f.posts.length,1);
  await c.act(id);await f.settled(p.event);assert.equal((await c.rows()).length,1);assert.equal(f.posts.length,1);
  await observation(f,'accounting-reply');
});

test('Issue 86 origin from P04 and P03 survives replace/resume and rejects forged origin and changed people',async t=>{
  const f=await fixture(t),c=adjustmentFlow(f),e=await changeFlow(f).register({amount:'1',participants:['M-1','M-2']});
  const history=await c.act('v1:e:history:0'),detail=await c.act(history.components[0].components[0].options[0].value);
  const ready=await c.act(button(detail,'残高調整'));
  const original=await f.click(button(ready,'入力フォームを開く'));assert.equal(original.data.components.length,4);
  const p=await c.fill(ready);assert.match(messageText(p.screen),/参照元：E-1/);
  const saved=(await f.state()).draft;
  let conflict=await c.start();assert.ok(button(conflict,'下書きを再開'));
  const resumed=await c.act(button(conflict,'下書きを再開'));const input=await f.click(button(resumed,'入力フォームを開く'));assert.equal(input.data.components.length,4);
  assert.deepEqual((await f.state()).draft,saved);
  const forged=structuredClone(p.event);forged.token=`forged_${serial++}`;forged.data.components.push({type:18,component:{type:4,custom_id:'reference',value:'A-999'}});
  assert.match(messageText((await f.settled(forged)).screen),/項目/);assert.deepEqual((await f.state()).draft,saved);
  await c.act(button(p.screen,'この内容で登録'));
  const a=JSON.parse((await c.rows()).at(-1).body);assert.deepEqual(a.preview.input.adjustment.reference,{id:'E-1',original:1});
  assert.match(messageText((await c.act('v1:e:balances'))),/利用者1\*\*　\*\*＋100\*\*¹⁄₂円/);
  const correction=await c.correct(a.record_id);assert.match(messageText(correction.screen),/参照元：E-1/);
  const tampered=structuredClone(correction.event);tampered.token=`forged_${serial++}`;tampered.data.components.push({type:18,component:{type:3,custom_id:'increase',values:['M-3']}});
  assert.match(messageText((await f.settled(tampered)).screen),/項目/);
  await c.act(button(correction.screen,'下書きを破棄'));
  await f.fill(await f.prepare(),{title:'新規立替下書き'});
  conflict=await c.start(e.record_id);const replacement=await c.act(button(conflict,'破棄して新しく始める'));
  const replaced=await c.fill(replacement);assert.match(messageText(replaced.screen),/参照元：E-1/);
  await c.act(button(replaced.screen,'下書きを破棄'));
  const standalone=await c.register();assert.equal(standalone.preview.input.adjustment.reference,null);
});

test('Issue 86 inconsistent pending confirmation is rejected before it can poison the immutable ledger',async t=>{
  for(const field of ['reference','people']) {
    const f=await fixture(t),c=adjustmentFlow(f),first=await c.register();
    const p=await c.correct(first.record_id),id=button(p.screen,'この内容で訂正'),cid=id.slice(13);
    const op=await f.db.prepare('SELECT * FROM adjustment_versions WHERE confirmation=?').bind(cid).first();
    await f.db.prepare('DROP TRIGGER adjustment_versions_no_update').run();
    const sql=field==='reference'?'UPDATE adjustment_versions SET reference_seq=1 WHERE confirmation=?':'UPDATE adjustment_versions SET increase=3 WHERE confirmation=?';
    await f.db.prepare(sql).bind(cid).run();
    const draft=(await f.state()).draft;
    assert.match(messageText((await c.act(id))),/保存内容を読めません/);
    assert.equal((await c.rows()).length,1);assert.deepEqual((await f.state()).draft,draft);
    assert.match(messageText((await c.act('v1:e:balances'))),/利用者1\*\*　\*\*＋100円/);
    await f.db.prepare('UPDATE adjustment_versions SET increase=?,reference_seq=? WHERE confirmation=?').bind(op.increase,op.reference_seq,cid).run();
    await c.act(id);assert.equal((await c.rows()).length,2);
  }
});

test('Issue 86 unchanged correction is blocked and reason-only correction keeps zero delta and optional operation reason',async t=>{
  const f=await fixture(t),c=adjustmentFlow(f),first=await c.register();
  const same=await c.correct(first.record_id,'0100');assert.match(messageText(same.screen),/変更がありません/);
  assert.equal(button(same.screen,'この内容で訂正'),undefined);
  const reason=await c.fill(same.screen,{amount:'100',adjustment_reason:'免除の合意'},'戻って修正');
  await c.act(button(reason.screen,'この内容で訂正'));
  const receipt=JSON.parse((await c.rows())[1].body);assert.equal(receipt.change.reason,'');assert.ok(receipt.delta.every(d=>d.delta_n==='0'));
  assert.match(messageText(f.posts[1]),/調整の理由：導入前の貸し借り → 免除の合意/);assert.doesNotMatch(messageText(f.posts[1]),/金額：|支払った人|分け方/);
  const choose=await c.act(`v1:r:change:${first.record_id}:cancel`);
  const blank=await c.fill(choose,{reason:''},'その他');assert.match(messageText(blank.screen),/記入が必要/);
  const withReason=await c.fill(choose,{reason:'相手と合意して取消 @everyone'},'その他');
  await c.act(button(withReason.screen,'この明細を取り消す'));
  assert.match(messageText(f.posts[2]),/相手と合意して取消 @everyone/);
  assert.deepEqual(f.posts[2].allowed_mentions,{parse:[],replied_user:false});
});

test('Issue 86 A-n numbering is per guild and independent of E-n even when events interleave',async t=>{
  const f=await fixture(t),c=adjustmentFlow(f),first=await c.register();
  assert.equal((await changeFlow(f).register()).id,'E-1');assert.equal((await c.register()).id,'A-2');
  const otherGuild='100000000000000099',r=structuredClone(first);
  r.record_id='other-guild-adjustment';r.confirmation='other-guild-confirm';r.guard={draft_id:'other-draft',revision:1};
  const confirmation={id:r.confirmation,guard:r.guard,preview:r.preview,expires:Date.now()+600000,failed:false};
  await f.db.prepare('INSERT INTO accounting_members SELECT ?,member_no,name,discord_user_id,active FROM accounting_members WHERE guild=?').bind(otherGuild,guild).run();
  await seedReceipt(f.db,otherGuild,actor,r,1);
  const other=(await storedEvents(f.db,otherGuild))[0];assert.equal(other.seq,1);assert.equal(JSON.parse(other.body).id,'A-1');
  assert.equal((await c.register()).id,'A-3');
});


test('Issue 86 confirming and replaying a captured adjustment never need a fresh roster lookup',async t=>{
  const f=await fixture(t),c=adjustmentFlow(f),p=await c.fill(await c.start()),id=button(p.screen,'この内容で登録');
  await f.db.prepare('ALTER TABLE accounting_members RENAME TO unavailable_members').run();
  assert.match(messageText((await c.act(id))),/\*\*残高調整\*\*（100円）を登録しました/);assert.equal(JSON.parse((await c.rows())[0].body).id,'A-1');
  assert.match(messageText((await c.act(id))),/\*\*残高調整\*\*（100円）を登録しました/);assert.equal(JSON.parse((await c.rows())[0].body).id,'A-1');
  assert.equal((await c.rows()).length,1);assert.equal(f.posts.length,1);
});


test('Issue 86 pending L07 is sent before its reply, deletion falls back and transient lookup waits for explicit recheck',async t=>{
  for(const mode of ['pending','deleted','forbidden']) {
    const f=await fixture(t,mode==='pending'?{TEST_ACCOUNTING_LOST_REPLY:'1'}:{}),c=adjustmentFlow(f),first=await c.register();
    const parentId=[...f.messages.keys()][0];
    if(mode==='deleted')f.messages.delete(parentId);
    if(mode==='forbidden')f.fault.getStatus=403;
    const edit=await c.correct(first.record_id);const id=button(edit.screen,'この内容で訂正');
    await c.act(id);assert.equal((await c.rows()).length,2);
    if(mode==='forbidden') {
      assert.equal(f.posts.length,1);
      assert.equal((await f.db.prepare('SELECT status AS delivery FROM ledger_posts WHERE seq=2').first()).delivery,'pending');
      f.fault.getStatus=undefined;await c.act(id);
    }
    assert.equal(f.posts.length,2);assert.match(messageText(f.posts[0]),/^残高調整　100円/);assert.match(messageText(f.posts[1]),/^訂正：残高調整/);
    assert.equal(f.posts[1].message_reference?.message_id,mode==='deleted'?undefined:mode==='pending'?[...f.messages.keys()][0]:parentId);
    await c.act(id);assert.equal(f.posts.length,2);
    if(mode==='pending')await observation(f,'accounting-reply');
  }
});


const member2='100000000000000008', member3='100000000000000009', newcomer='100000000000000077';
function command(name,options={}) {
  return envelope(2,{name,type:1,options:Object.entries(options).map(([k,v])=>({name:k,type:k==='user'?6:3,value:v}))});
}
async function run(f,name,options) { const r=await f.settled(command(name,options)); assert.equal(r.response.type,5); return messageText(r.screen); }
async function roster(f) { return (await f.db.prepare('SELECT member_no,name,discord_user_id,active FROM accounting_members WHERE guild=? ORDER BY member_no').bind(guild).all()).results; }
async function changes(f) { return (await f.db.prepare('SELECT request,roster_version,member_no,kind,reason,old_name,new_name FROM accounting_member_changes WHERE guild=? ORDER BY roster_version').bind(guild).all()).results; }

test('Issue 89 W-01 accounting member fixture keeps identities and rejects deletion',async t=>{
  const f=await fixture(t);
  assert.deepEqual(await roster(f),[
    {member_no:1,name:'利用者1',discord_user_id:actor,active:1},
    {member_no:2,name:'利用者2',discord_user_id:member2,active:1},
    {member_no:3,name:'利用者3',discord_user_id:member3,active:1}]);
  await assert.rejects(f.db.prepare("UPDATE accounting_members SET discord_user_id='1' WHERE member_no=1").run(),/fixed member identity/);
  await assert.rejects(f.db.prepare('DELETE FROM accounting_members').run(),/never deleted/);
});

test('Issue 89 W-02 join, leave and rename follow the core decisions and record each change once',async t=>{
  const f=await fixture(t);
  f.profiles.set(newcomer,{nick:null,user:{id:newcomer,username:'hana',global_name:'はな'}});
  assert.match(await run(f,'member-join',{user:newcomer}),/はな（M-4）を会計メンバーに登録しました。残高は0円から始まります。/);
  assert.match(await run(f,'member-join',{member:'M-4'}),/はな（M-4）は、すでに参加中です。変更していません。/);
  assert.match(await run(f,'member-leave',{member:'M-3',reason:' 引っ越し '}),/利用者3（M-3）を参加停止にしました。残高はそのまま残ります。精算したことにはなりません。/);
  assert.match(await run(f,'member-leave',{user:member3}),/すでに参加停止中です/);
  assert.match(await run(f,'member-leave',{user:'100000000000000055'}),/会計メンバーではありません/);
  assert.match(await run(f,'member-join',{member:'M-9'}),/M-9 は登録されていません/);
  assert.match(await run(f,'member-join',{member:'M-03'}),/M-3 の形で指定してください/);
  assert.match(await run(f,'member-join',{}),/どちらか一方を指定してください/);
  assert.match(await run(f,'member-join',{user:member3,member:'M-3'}),/どちらか一方を指定してください/);
  assert.match(await run(f,'member-rename',{member:'M-3',name:' 山田たろう '}),/表示名を変えました：利用者3 → 山田たろう（M-3）。過去の投稿の名前は変わりません。/);
  assert.match(await run(f,'member-rename',{member:'M-3',name:'山田たろう'}),/今と同じです/);
  assert.match(await run(f,'member-rename',{member:'M-3',name:'あ'.repeat(33)}),/32文字までにしてください/);
  assert.match(await run(f,'member-join',{member:'M-3'}),/山田たろう（M-3）が会計に再参加しました。残高はそのままです。/);
  assert.deepEqual((await changes(f)).map(c=>[c.roster_version,c.member_no,c.kind,c.reason,c.old_name,c.new_name]),[
    [1,4,'register',null,null,'はな'],[2,3,'leave','引っ越し',null,null],[3,3,'rename',null,'利用者3','山田たろう'],[4,3,'rejoin',null,null,null]]);
  assert.deepEqual((await roster(f)).map(m=>[m.member_no,m.name,m.active]),[[1,'利用者1',1],[2,'利用者2',1],[3,'山田たろう',1],[4,'はな',1]]);
  const all=await run(f,'member',{state:'all'});
  assert.match(all,/参加中の会計メンバー（4人）/);assert.match(all,/参加停止中の会計メンバー（0人）/);
});

test('Issue 89 W-03 a resent interaction changes the roster once and answers the same way',async t=>{
  const f=await fixture(t),event=command('member-leave',{member:'M-2'});
  const first=await f.settled(event),again=await f.settled(event);
  assert.match(messageText(first.screen),/利用者2（M-2）を参加停止にしました/);
  assert.match(messageText(again.screen),/処理済み/);
  assert.equal((await changes(f)).length,1);
});

test('Issue 89 W-06 rename without name reads Discord, and asks for a name when the person left the server',async t=>{
  const f=await fixture(t);
  f.profiles.set(member2,{nick:'にっく',user:{id:member2,username:'u2',global_name:'グローバル'}});
  assert.match(await run(f,'member-rename',{user:member2}),/利用者2 → にっく（M-2）/);
  assert.match(await run(f,'member-rename',{member:'M-3'}),/利用者3（M-3）はサーバーにいないので、今の名前を取り込めません。name に新しい名前を指定してください。/);
  assert.equal((await roster(f))[2].name,'利用者3');
  f.profiles.set(newcomer,{user:{id:newcomer,username:'bot',bot:true}});
  assert.match(await run(f,'member-join',{user:newcomer}),/Bot は会計メンバーにできません/);
  assert.match(await run(f,'member-join',{user:'100000000000000066'}),/サーバーにいないので、会計メンバーに登録できません/);
  assert.equal((await roster(f)).length,3);
});

test('Issue 89 M-04/M-05 a member who left keeps the balance in settlement, is not a default participant, and can still be chosen',async t=>{
  const f=await fixture(t);
  await addExpense(f,{amount:'1200',participants:['M-1','M-2','M-3']});
  await run(f,'member-leave',{member:'M-1'});
  const p=await settlementPlan(f);assert.match(messageText(p),/利用者1/);assert.match(messageText(p),/800円/);
  const ready=await f.prepare(),opened=await f.click(button(ready,'入力フォームを開く'));
  const people=opened.data.components.find(c=>c.component.custom_id==='participants').component.options;
  assert.deepEqual(people.map(o=>[o.value,o.label,!!o.default]),[['M-2','利用者2',true],['M-3','利用者3',true],['M-1','利用者1（停止中）',false]]);
  const payer=opened.data.components.find(c=>c.component.custom_id==='payer').component.options;
  assert.equal(payer.at(-1).label,'利用者1（停止中）');
  assert.ok(payer.every(o=>!o.default),'a member who left is not the default payer');
  // 操作者 M-1 は脱退したので支払者の初期値はない。支払者を選んで登録する。
  await addExpense(f,{amount:'300',payer:['M-2'],participants:['M-1','M-2','M-3']});
  const balances=await f.settled(envelope(3,{component_type:2,custom_id:'v1:e:balances'},{message:owned}));
  // M-1：＋1200−400−100、M-2：＋300−400−100、M-3：−400−100。
  assert.match(messageText(balances.screen),/利用者1\*\*　\*\*＋700円/);
  assert.match(messageText(balances.screen),/利用者2\*\*　\*\*−200円/);
  assert.match(messageText(balances.screen),/利用者3\*\*　\*\*−500円/);
  // 停止中の人を含む精算も確定できる。
  const done=await settlementClick(f,await settlementPlan(f),'この案で精算を確定');
  assert.match(messageText(done),/ID: S-1/);
});

test('Issue 89 W-04/W-05 a member change after opening a form or a settlement plan asks to start again',async t=>{
  const f=await fixture(t);
  const ready=await f.prepare();
  await run(f,'member-leave',{member:'M-3'});
  const submitted=await f.fill(ready);
  assert.match(messageText(submitted.screen),/会計候補が変わりました/);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,0);
  await addExpense(f);
  const plan=await settlementPlan(f);
  await run(f,'member-rename',{member:'M-2',name:'別名'});
  const result=await settlementClick(f,plan,'この案で精算を確定');
  assert.doesNotMatch(messageText(result),/ID: S-1/);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM settlements').first()).n,0);
  // 参加の状態の変化（ここでは M-3 の再参加）も、開いていた精算案を古くする。
  const again=await settlementPlan(f);
  assert.match(await run(f,'member-join',{member:'M-3'}),/再参加しました/);
  assert.doesNotMatch(messageText((await settlementClick(f,again,'この案で精算を確定'))),/ID: S-1/);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM settlements').first()).n,0);

});

test('Issue 89 eleven members stop the expense form with an explicit message instead of a broken Modal',async t=>{
  const f=await fixture(t);
  await f.db.batch(Array.from({length:8},(_,i)=>f.db.prepare('INSERT INTO accounting_members VALUES(?,?,?,?,0)').bind(guild,i+4,`人${i+4}`,`2000000000000000${10+i}`)));
  const ready=await f.prepare();
  assert.equal(button(ready,'入力フォームを開く'),undefined);
  assert.match(messageText(ready),/10人を超えると/);
  await assert.rejects(f.db.prepare("INSERT INTO accounting_members VALUES(?,99,'　なつ','300000000000000001',1)").bind(guild).run(),/CHECK/);
  await assert.rejects(f.db.prepare("INSERT INTO accounting_members VALUES(?,98,'なつ','0300000000000001',1)").bind(guild).run(),/CHECK/);
});

test('envelope ids follow the Discord snowflake shape: a leading zero is refused before any work',async t=>{
  const f=await fixture(t);
  for(const id of ['0','0'+actor]){
    const bad=command('settlement');bad.member={user:{id}};
    const r=await fetch(f.url,signed(JSON.stringify(bad)));assert.equal(r.status,400);assert.match(await r.text(),/Invalid envelope/);
  }
  assert.equal((await f.db.prepare('SELECT COUNT(*) AS n FROM accounting_confirmations').first()).n,0);
});


test('署名が正しくても形が不正な操作トークンは受付で拒む',async t=>{
  const f=await fixture(t);
  for(const token of ['', 'a'.repeat(257), '空白を含まない日本語', 'a b']){
    const input=envelope(2,{name:'menu'},{token});
    const response=await fetch(f.url,signed(JSON.stringify(input)));
    assert.deepEqual([response.status,await response.text()],[400,'Invalid envelope']);
  }
});


async function observation(f,kind){
  const rows=(await f.db.prepare('SELECT * FROM test_accounting_observations WHERE kind=?').bind(kind).all()).results;
  assert.equal(rows.length,1,`injection ${kind} must run exactly once`);
  const row=rows[0];
  if(row.before_state!==null)assert.deepEqual(JSON.parse(row.after_state),JSON.parse(row.before_state));
  return row;
}

test('確定の前に下書きが書き換わっていたら_確定のbatchは何も書かない',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_RACE:'draft'}),p=await f.fill(await f.prepare());
  const result=await settlementClick(f,p.screen,'この内容で登録');
  assert.doesNotMatch(messageText(result),/登録しました/);
  const row=await observation(f,'draft');assert.match(row.error,/write_guards/);
  assert.deepEqual(await f.events(),[]);
  assert.equal((await f.state()).draft.input.title,'確認後に編集した件名');
});

test('訂正の確認のあとに別の訂正が確定していたら_古い訂正は確定せず台帳も番号も変わらない',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_RACE:'correction'}),c=changeFlow(f),r=await c.register();
  const a=await f.fill(await c.start(r.record_id),{amount:'900'});
  const other='100000000000000008',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
  const b=await f.fill(await c.start(r.record_id,extra),{amount:'700'},'入力フォームを開く',extra);
  assert.ok(button(b.screen,'この内容で訂正'));
  const result=await c.act(button(a.screen,'この内容で訂正'));
  assert.match(messageText(result),/他の操作で変更/);
  const row=await observation(f,'correction');assert.match(row.error,/write_guards/);
  assert.deepEqual((await f.events()).map(e=>[e.seq,JSON.parse(e.body).id]),[[1,'E-1'],[2,'E-1']]);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_records').first()).n,1);
});

test('訂正の確定直前に精算されたら_書き込みは1回で精算済みの変化を返す',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_RACE:'settled',TEST_ACCOUNTING_WRITE_COUNTS:'1'}),c=changeFlow(f),r=await c.register();
  await settlementPlan(f);
  const edit=await f.fill(await c.start(r.record_id),{amount:'900'});
  await f.db.prepare('DELETE FROM test_accounting_writes').run();
  const result=await c.act(button(edit.screen,'この内容で訂正'));
  assert.equal(messageText(result),'この明細が精算されました。詳細から開き直し、差額が次回の精算に入ることを確認してください。');
  assert.deepEqual((await f.db.prepare('SELECT kind FROM test_accounting_writes').all()).results,[{kind:'expense_corrected'}]);
  await observation(f,'settled');
});

test('同じ訂正が先に確定して精算されても_競合した確定は同じ成功結果へ戻り追加記帳しない',async t=>{
  const f=await fixture(t,{TEST_CORRECTION_SETTLEMENT_RACE:'1'}),c=changeFlow(f),r=await c.register();
  const edit=await f.fill(await c.start(r.record_id),{amount:'900'});
  const id=button(edit.screen,'この内容で訂正');
  const pending=c.act(id);
  let first,before,posts;
  try{
    for(let n=0;n<300;n++){
      const ready=await f.db.prepare("SELECT name FROM sqlite_master WHERE name='test_correction_paused'").first();
      if(ready && (await f.db.prepare('SELECT * FROM test_correction_paused').all()).results.length)break;
      await delay(10);
    }
    assert.deepEqual((await f.db.prepare('SELECT * FROM test_correction_paused').all()).results,[{released:0}]);
    first=await c.act(id);
    assert.match(messageText(first),/訂正しました/);
    const closed=await settlementClick(f,await settlementPlan(f),'この案で精算を確定');
    assert.match(messageText(closed),/ID: S-1/);
    assert.deepEqual((await f.db.prepare('SELECT seq,settlement FROM settlement_assignments ORDER BY seq').all()).results,[{seq:1,settlement:1},{seq:2,settlement:1}]);
    before=await f.events();posts=[...f.posts];
  }finally{
    await f.db.prepare('UPDATE test_correction_paused SET released=1').run();
  }
  assert.deepEqual(await pending,first);
  assert.deepEqual(await f.events(),before);
  assert.deepEqual(f.posts,posts);
  const row=await observation(f,'correction-settlement');assert.match(row.error,/write_guards/);
});

test('同じ取消確認が保存直前まで同時に進んでも_両方に同じ確認画面を返す',async t=>{
  const f=await fixture(t,{TEST_CANCELLATION_RACE:'1'}),c=changeFlow(f),r=await c.register();
  const pick=await c.act(`v1:r:change:${r.record_id}:cancel`);
  const event=envelope(3,{component_type:2,custom_id:button(pick,'誤登録')},{message:owned});
  const other={...event,id:String(serial++),token:`test_${serial}`};
  const results=await Promise.all([f.settled(event),f.settled(other)]);
  assert.ok(button(results[0].screen,'この明細を取り消す'));
  assert.deepEqual(results[1].screen,results[0].screen);
  assert.deepEqual((await f.db.prepare("SELECT status FROM accounting_confirmations WHERE kind='cancel'").all()).results,[{status:'pending'}]);
});

test('同じ確認の確定を2回送っても_イベントは1件で番号も1つだけ進む',async t=>{
  const f=await fixture(t),p=await f.fill(await f.prepare()),id=button(p.screen,'この内容で登録');
  const first=await changeFlow(f).act(id);const before=await f.events();
  const second=await changeFlow(f).act(id);
  assert.equal(messageText(second),messageText(first));assert.deepEqual(await f.events(),before);
  assert.deepEqual((await f.db.prepare('SELECT family,no FROM ledger_records').all()).results,[{family:'expense',no:1}]);
});

test('二人が同時に新しい立替を確定しても_番号は重ならず_両方とも確定する',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_RACE:'number'}),p=await f.fill(await f.prepare());
  const result=await settlementClick(f,p.screen,'この内容で登録');assert.match(messageText(result),/\*\*牛乳\*\*（1,000円）を登録しました/);
  const row=await observation(f,'number');assert.match(row.error,/UNIQUE/);
  assert.deepEqual((await f.events()).map(e=>[e.seq,e.actor,JSON.parse(e.body).id]),[[1,'100000000000000008','E-1'],[2,actor,'E-2']]);
});

test('精算の案のあとに記録が増えていたら_精算は確定しない',async t=>{
  const f=await fixture(t,{TEST_SETTLEMENT_LEDGER_RACE:'1'});await addExpense(f);
  const result=await settlementClick(f,await settlementPlan(f),'この案で精算を確定');assert.match(messageText(result),/再計算/);
  const row=await observation(f,'ledger');assert.match(row.error,/write_guards/);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM settlements').first()).n,0);
});

test('精算の案のあとに名簿が変わっていたら_精算は確定しない',async t=>{
  const f=await fixture(t,{TEST_SETTLEMENT_RACE:'1'});await addExpense(f);
  const result=await settlementClick(f,await settlementPlan(f),'この案で精算を確定');assert.match(messageText(result),/再計算/);
  const row=await observation(f,'roster');assert.match(row.error,/write_guards/);
  assert.equal((await f.db.prepare('SELECT MAX(roster_version) version FROM accounting_member_changes').first()).version,1);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM settlements').first()).n,0);
});

test('名簿読込後に改名されたら_古い内容に新しい版を付けた精算案を保存しない',async t=>{
  const f=await fixture(t,{TEST_PLAN_ROSTER_RACE:'1'});await addExpense(f);
  const result=await settlementPlan(f);assert.match(messageText(result),/境界で改名/);
  const row=await observation(f,'roster');assert.match(row.error,/write_guards/);
  assert.deepEqual((await f.db.prepare('SELECT roster_version FROM settlement_plans').all()).results,[{roster_version:1}]);
  assert.deepEqual((await f.db.prepare('SELECT name FROM plan_balances WHERE member=1').all()).results,[{name:'境界で改名'}]);
});

test('訂正の下書きを捨てて新しい立替を書き始めたあとに_古い訂正の送信が再び届いたら_下書きが変わったと案内する',async t=>{
  const f=await fixture(t),c=changeFlow(f),r=await c.register({amount:'1000'});
  const a=await f.fill(await c.start(r.record_id),{amount:'900'});
  await f.fill(await c.act(button(await f.prepare(),'破棄して新しく始める')),{title:'パン'});
  const again=await f.settled(envelope(5,a.event.data,{message:owned}));
  assert.match(messageText(again.screen),/下書きが変更・終了したか/);
  assert.equal((await f.state()).draft.input.title,'パン');
});

test('訂正を確定したあとに同じ訂正の送信が再び届いても_確定した結果を返す',async t=>{
  const f=await fixture(t),c=changeFlow(f),r=await c.register({amount:'1000'});
  const a=await f.fill(await c.start(r.record_id),{amount:'900'});await c.act(button(a.screen,'この内容で訂正'));
  await f.fill(await f.prepare(),{title:'パン'});
  const before=await f.events(),again=await f.settled(envelope(5,a.event.data,{message:owned}));
  assert.match(messageText(again.screen),/\*\*牛乳\*\*（900円）を訂正しました/);
  assert.deepEqual(await f.events(),before);
});

test('訂正の記録には訂正前の中身を写さず_直前の版から読み直す',async t=>{
  const f=await fixture(t),c=changeFlow(f),r=await c.register({amount:'1000'});
  const a=await f.fill(await c.start(r.record_id),{amount:'900'});await c.act(button(a.screen,'この内容で訂正'));
  const b=await f.fill(await c.start(r.record_id),{amount:'700'});await c.act(button(b.screen,'この内容で訂正'));
  const changes=(await f.db.prepare('SELECT confirmation,record,previous_seq,reason_preset,reason_text,settled FROM record_changes ORDER BY previous_seq').all()).results;
  assert.deepEqual(changes.map(c=>c.previous_seq),[1,2]);
  assert.deepEqual((await f.db.prepare('PRAGMA table_info(record_changes)').all()).results.map(c=>c.name),['guild','confirmation','record','previous_seq','reason_preset','reason_text','settled']);
  const detail=await c.act(`v1:e:event:${changes[1].confirmation}:0`);
  assert.match(messageText(detail),/900円/);assert.match(messageText(detail),/700円/);
});

test('保存した負担額が計算し直した額と違えば_保存内容の誤りとして読まない',async t=>{
  const f=await fixture(t);await addExpense(f,{amount:'1000'});
  await f.db.prepare('DROP TRIGGER expense_shares_no_update').run();
  await f.db.prepare("UPDATE expense_shares SET share_n='999' WHERE member=1").run();
  const result=await changeFlow(f).act('v1:e:balances');assert.match(messageText(result),/保存内容を読めません/);
});

test('個別金額が0円の負担者も_確定後に読み戻せる',async t=>{
  const f=await fixture(t),basic=await f.fill(await f.prepare(),{amount:'1000',payer:['M-3'],participants:['M-2','M-1'],split:['amounts']});
  const p=await f.fill(basic.screen,{share0:'0',share1:'1000'},'個別金額を入力');
  await settlementClick(f,p.screen,'この内容で登録');
  const shares=(await f.db.prepare('SELECT member,position,amount FROM expense_shares ORDER BY position').all()).results;
  assert.deepEqual(shares,[{member:2,position:0,amount:'0'},{member:1,position:1,amount:'1000'}]);
  const r=JSON.parse((await f.events())[0].body),correct=await f.fill(await changeFlow(f).start(r.record_id));
  assert.match(messageText(correct.screen),/変更がありません/);
});

test('総額0円や負数や数字でない個別金額は_保存で拒否される',async t=>{
  const f=await fixture(t),basic=await f.fill(await f.prepare(),{amount:'1000',participants:['M-1','M-2'],split:['amounts']});
  await f.fill(basic.screen,{share0:'0',share1:'1000'},'個別金額を入力');
  const e=await f.db.prepare('SELECT * FROM expense_versions').first();
  for(const amount of ['0','-1','abc'])await assert.rejects(f.db.prepare('INSERT INTO expense_versions(guild,confirmation,title,description,amount,payer,payer_name,split) SELECT guild,confirmation||?,title,description,?,payer,payer_name,split FROM expense_versions WHERE confirmation=?').bind(amount,amount,e.confirmation).run(),/CHECK/);
  const s=await f.db.prepare('SELECT * FROM expense_shares WHERE amount IS NOT NULL LIMIT 1').first();
  await f.db.prepare('DROP TRIGGER expense_shares_no_update').run();
  for(const amount of ['-1','abc'])await assert.rejects(f.db.prepare('UPDATE expense_shares SET amount=? WHERE confirmation=? AND member=?').bind(amount,s.confirmation,s.member).run(),/CHECK/);
});

test('残高調整の金額が0や負数や数字でなければ_金額のCHECKで保存を拒否する',async t=>{
  const f=await fixture(t);await adjustmentFlow(f).register();
  const row=await f.db.prepare('SELECT confirmation FROM adjustment_versions').first();
  for(const amount of ['0','-1','abc']){
    await assert.rejects(f.db.prepare('INSERT INTO adjustment_versions SELECT guild,confirmation||?,increase,increase_name,decrease,decrease_name,?,reason,reference_seq FROM adjustment_versions WHERE confirmation=?').bind(amount,amount,row.confirmation).run(),/CHECK constraint failed:.*amount/);
  }
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM adjustment_versions').first()).n,1);
});

test('会計移行後には業務判断のトリガーとJSONを読むSQLが残らない',async t=>{
  const f=await fixture(t),triggers=(await f.db.prepare("SELECT name,sql FROM sqlite_master WHERE type='trigger' AND tbl_name NOT LIKE 'fake_%' AND tbl_name NOT LIKE 'task_%'").all()).results;
  for(const trigger of triggers){assert.doesNotMatch(trigger.sql,/json_extract|json_each/i);assert.match(trigger.sql,/BEFORE (UPDATE|DELETE)/);assert.match(trigger.sql,/RAISE\(ABORT/);}
  const old=['accounting_actors','accounting_operations','accounting_adoptions','accounting_draft_actions','accounting_expenses','accounting_adjustments','accounting_events','accounting_receipts','settlement_confirmations','accounting_settlements','settlement_checkpoints','settlement_deliveries'];
  const names=(await f.db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all()).results.map(r=>r.name);assert.deepEqual(old.filter(t=>names.includes(t)),[]);
  assert.deepEqual((await f.db.prepare('PRAGMA foreign_key_check').all()).results,[]);
});


test('一覧と履歴は_1行ごとに人や版の問い合わせを増やさない',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_QUERY_COUNTS:'1'}),c=changeFlow(f),r=await c.register();
  const measured=async()=>{
    await f.db.prepare('DELETE FROM test_accounting_reads').run();
    const screen=await c.act('v1:e:history:0');assert.match(messageText(screen),/登録 \*\*牛乳\*\*/);
    return (await f.db.prepare('SELECT queries FROM test_accounting_reads ORDER BY rowid').all()).results;
  };
  const one=await measured();
  await f.db.batch(Array.from({length:12},(_,i)=>receiptStatements(f.db,guild,actor,{...r,id:`E-${i+2}`,record_id:`bulk-${i}`,confirmation:`bulk-${i}`,guard:{draft_id:`bulk-${i}`,revision:1}},i+2)).flat());
  const many=await measured();
  assert.ok(one.length>0);assert.deepEqual(many,one);assert.deepEqual([...new Set(many.map(r=>r.queries))],[14]);
});

test('新しい立替の下書きの保存は_台帳や精算を読まず_立替の明細は今の確認の分だけを読む',async t=>{
  const f=await fixture(t,{TEST_ACCOUNTING_BATCH_SQL:'1'}),c=changeFlow(f);await c.register();
  const reads=async save=>{
    await f.db.prepare('DELETE FROM test_accounting_batch_sql').run();
    const saved=await save();
    return {saved,sql:(await f.db.prepare('SELECT sql FROM test_accounting_batch_sql ORDER BY rowid').all()).results.map(r=>r.sql)};
  };
  const details=/(FROM|JOIN) (expense_versions|expense_people|expense_shares|adjustment_versions|record_changes)\b/;
  const history=/(FROM|JOIN) (ledger_|settlement|plan_)/;
  const prepared=await f.prepare();
  const first=await reads(()=>f.fill(prepared));
  assert.ok(button(first.saved.screen,'この内容で登録'));
  assert.ok(first.sql.length>0);
  assert.deepEqual(first.sql.filter(q=>history.test(q)||details.test(q)),[]);
  const second=await reads(()=>f.fill(first.saved.screen,{title:'卵'},'戻って修正'));
  assert.match(messageText(second.saved.screen),/卵/);
  assert.deepEqual(second.sql.filter(q=>history.test(q)),[]);
  const read=second.sql.filter(q=>details.test(q));
  assert.ok(read.length>0);
  assert.deepEqual(read.filter(q=>!/confirmation=\?2$/.test(q)),[]);
});

async function accountingSnapshot(f) {
  const names = ['accounting_drafts','accounting_form_sessions','accounting_confirmations','draft_requests','ledger_events','ledger_posts','ledger_records','expense_versions','expense_people','expense_shares','adjustment_versions','record_changes','settlement_plans','plan_balances','plan_transfers','plan_targets','settlements','settlement_assignments'];
  return Object.fromEntries(await Promise.all(names.map(async name =>
    [name, (await f.db.prepare(`SELECT * FROM ${name} ORDER BY rowid`).all()).results])));
}
const temporaryFailure = '一時的に処理できませんでした。もう一度試してください。';
const publicWrites = requests => requests.filter(r =>
  ['POST', 'PATCH', 'DELETE'].includes(r.method) && r.path.startsWith('/api/v10/channels/'));

test('立替準備のID発行に失敗すると保存も公開投稿もせず本人向けに失敗を返し再準備できる', async t => {
  const f = await fixture(t, {TEST_ID_FAILURE: 'record_session:1'});
  const before = await accountingSnapshot(f);
  const result = await f.settled(envelope(3, {component_type: 2, custom_id: 'v1:r:new'}, {message: owned}));
  assert.equal(result.response.data.flags, 64);
  assert.ok(messageText(result.screen).includes(temporaryFailure));
  assert.equal(button(result.screen, '入力フォームを開く'), undefined);
  assert.deepEqual(await accountingSnapshot(f), before);
  assert.deepEqual(publicWrites(f.requests), []);
  assert.ok(button(await f.prepare(), '入力フォームを開く'));
});

test('確認作成のID発行に失敗すると保存済み下書きを保ち_再準備後は固定したIDで一度だけ登録する', async t => {
  const f = await fixture(t, {TEST_ID_FAILURE: 'record_key:1'});
  const submitted = await f.fill(await f.prepare(),{title:'保存した牛乳'});
  assert.ok(messageText(submitted.screen).includes(temporaryFailure));
  assert.equal(button(submitted.screen,'この内容で登録'),undefined);
  const before=await f.state();assert.equal(before.draft.input.title,'保存した牛乳');
  assert.deepEqual(before.confirmations,{});assert.deepEqual(before.receipts,{});
  assert.deepEqual(publicWrites(f.requests),[]);
  const recovered=await f.settled(submitted.event);
  const after=await f.state();assert.deepEqual(after.draft,before.draft);
  const confirmation=envelope(3,{component_type:2,custom_id:button(recovered.screen,'この内容で登録')},{message:owned});
  const key=(await f.db.prepare('SELECT record_key FROM accounting_confirmations').first()).record_key;
  const result=await f.settled(confirmation);assert.match(messageText(result.screen),/登録しました/);
  await f.settled(confirmation);
  assert.deepEqual((await f.db.prepare('SELECT record FROM ledger_records').all()).results,[{record:key}]);
  assert.equal((await f.db.prepare('SELECT COUNT(*) n FROM ledger_events').first()).n,1);
  assert.equal(f.posts.length,1);
});
test('精算案のID発行に失敗すると保存も公開投稿もせず本人向けに失敗を返し再作成できる', async t => {
  const f = await fixture(t, {TEST_ID_FAILURE: 'settlement_plan:1'});
  await addExpense(f);
  const before = await accountingSnapshot(f), start = f.requests.length;
  const result = await settlementPlan(f);
  assert.equal(result.embeds[0].description, temporaryFailure);
  assert.equal(result.embeds[0].color,0xEF4444);
  assert.deepEqual(await accountingSnapshot(f), before);
  assert.deepEqual(publicWrites(f.requests.slice(start)), []);
  assert.ok(button(await settlementPlan(f), 'この案で精算を確定'));
});

for (const [occurrence, stage] of [[2, '基本'], [3, '説明']]) {
  test(`下書き保存後の${stage}フォームIDだけに失敗しても入力と確認を残し使えないボタンを出さず同じ下書きを再準備できる`, async t => {
    const f = await fixture(t, {TEST_ID_FAILURE: `record_session:${occurrence}`});
    const submitted = await f.fill(await f.prepare(), {title: '保存した牛乳', amount: '1201'});
    const state = await f.state();
    assert.ok(messageText(submitted.screen).includes(temporaryFailure));
    assert.equal(button(submitted.screen, '入力フォームを開く'), undefined);
    assert.equal(button(submitted.screen, '説明を変更'), undefined);
    assert.equal(button(submitted.screen, 'この内容で登録'), undefined);
    assert.equal(Object.keys(state.confirmations).length, 1);
    assert.deepEqual(publicWrites(f.requests), []);
    const ready = (await f.settled(envelope(3, {component_type: 2, custom_id: 'v1:r:resume'}, {message: owned}))).screen;
    const modal = await f.click(button(ready, '入力フォームを開く'));
    assert.equal(modal.type, 9);
    assert.equal(modal.data.components[0].component.value, '保存した牛乳');
    assert.deepEqual(await f.state(), state);
    const recovered = await f.settled(submitted.event);
    assert.ok(button(recovered.screen, 'この内容で登録'));
    assert.deepEqual(await f.state(), state);
    assert.deepEqual(publicWrites(f.requests), []);
  });
}

for (const [state, prepareState, expected] of [
  ['未確定', async () => {}, 'この操作には対応していません。/menu から開いてください。'],
  ['確定済み', async (f, plan) => {
    const committed = await settlementClick(f, plan, 'この案で精算を確定');
    assert.match(messageText(committed), /ID: S-1/);
  }, 'この精算案では確定できません。破棄済み、または確認期限が切れています。再計算してください。'],
]) {
  test(`${state}の精算案への未知操作は拒否し台帳と公開投稿を変えない`, async t => {
    const f = await fixture(t);
    await addExpense(f);
    const plan = await settlementPlan(f);
    const sid = button(plan, 'この案で精算を確定').split(':').at(-1);
    await prepareState(f, plan);
    const before = await accountingSnapshot(f), start = f.requests.length;
    const result = await f.settled(envelope(3, {
      component_type: 2, custom_id: `v1:s:unknown:${sid}`,
    }, {message: owned}));
    assert.equal(result.screen.embeds[0].description, expected);
    assert.equal(result.screen.embeds[0].color,0xEF4444);
    assert.deepEqual(await accountingSnapshot(f), before);
    assert.deepEqual(publicWrites(f.requests.slice(start)), []);
  });
}
