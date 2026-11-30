import assert from 'node:assert/strict';
import test from 'node:test';
import {readFileSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture,event,click,button,buttons,owned,app,guild,actor,channel,tasks,other,path,assertCurrentTasks} from './task-worker-fixture.mjs';

const shown=v=>[v.content??'',...(v.embeds??[]).flatMap(e=>[e.title??'',e.description??''])].filter(Boolean).join('\n');
const options=v=>v.components[0].components[0].options;

test('task menu, two-stage modal, production columns, replays, edit and undo creation',async t=>{
  const f=await fixture(t);
  const home=await f.call(event(2,{name:'menu'}));assert.ok(button(home.data,'タスク'));const menu=await f.call(click(button(home.data,'タスク')));assert.ok(button(menu.data,'通常タスク'));assert.equal(buttons(menu.data).find(b=>b.label.includes('定期タスク')).disabled,true);
  const input={title:'風呂掃除',description:'洗剤は棚',deadline:'２０２７／１／５　９：００',assignees:[other,actor]};
  const c=await f.create(input);assert.match(shown(c.screen),/しました：/);assert.equal((await f.rows('tasks')).length,1);let task=(await f.rows('tasks'))[0];assert.equal(task.due,Date.parse('2027-01-05T00:00:00Z'));assert.deepEqual(JSON.parse(task.assignees),[other,actor]);assert.equal((await f.rows('accounting_drafts')).length,0);assert.equal((await f.rows('task_events')).length,1);assert.equal(f.messages.size,1);
  const publicPost=[...f.messages.values()][0];assert.deepEqual(publicPost.allowed_mentions,{parse:[]});assert.ok(shown(publicPost).includes(`<@${other}>`));assert.equal(shown(publicPost).includes('M-'),false);
  assert.equal(publicPost.embeds[0].title,'風呂掃除');assert.equal(shown(publicPost).includes(task.id),false);
  publicPost.embeds=[{footer:{text:task.id}}]; // Updating a post from the reviewed version also removes its old footer.
  await Promise.all([f.settled(c.event),f.settled(c.event)]);assert.equal((await f.rows('task_events')).length,1);assert.equal(f.messages.size,1);
  const d=await f.detail(task.id);const ready=await f.prepare(button(d,'変更'));const opened=await f.call(click(button(ready,'入力フォームを開く')));assert.equal(opened.data.components[0].component.value,input.title);assert.equal(opened.data.components[2].component.value,'2027/01/05 09:00');assert.deepEqual(opened.data.components[3].component.default_values.map(v=>v.id),input.assignees);
  const edit=await f.fill(ready,{title:'床掃除',description:'',deadline:'',assignees:[]});task=(await f.rows('tasks'))[0];assert.equal(task.description,'');assert.equal(task.due,null);assert.deepEqual(JSON.parse(task.assignees),[]);assert.equal(f.messages.size,1);assert.match(shown([...f.messages.values()][0]),/床掃除/);
  assert.deepEqual([...f.messages.values()][0].embeds,[{title:'床掃除',color:0x0EA5E9}]);
  await f.settled(click(button(edit.screen,'元に戻す')));task=(await f.rows('tasks'))[0];assert.equal(task.title,'風呂掃除');assert.equal(task.description,input.description);
  const c2=await f.create({title:'追加を戻す'});const undo=click(button(c2.screen,'元に戻す'));await f.settled(undo);await f.settled(undo);const all=await f.rows('tasks');assert.equal(all.length,2);assert.equal(all[1].state,'cancelled');assert.equal(f.messages.size,1);assert.equal((await f.rows('task_events')).at(-1).action,'undo_create');
  const hist=await f.settled(click('v1:t:history:0'));assert.match(shown(hist),/追加を元に戻した/);assert.equal((await f.rows('task_events')).filter(e=>e.task===all[1].id).length,2);
});

test('public description previews cover empty, short, long, multiline and mention text',async t=>{
  const f=await fixture(t);
  for(const [description,excerpt] of [['',''],['洗剤は棚','洗剤は棚'],['あ'.repeat(101),'あ'.repeat(100)+'…'],['洗剤は棚\r\n\r\n最後に換気する','洗剤は棚 最後に換気する'],[`@everyone <@${other}>`,`@everyone <@${other}>`]]){
    await f.create({description});const post=[...f.messages.values()].at(-1);
    assert.equal(shown(post),`風呂掃除${excerpt?'\n説明：'+excerpt:''}`);
    assert.deepEqual(post.allowed_mentions,{parse:[]});assert.deepEqual(buttons(post).map(b=>b.label),['完了','変更','詳細']);
  }
});

test('public detail opens private latest T03 after edits, completion and cancellation without writing public posts or task data',async t=>{
  const f=await fixture(t);await f.create({description:'以前の説明'});const id=(await f.rows('tasks'))[0].id;
  const oldPost=structuredClone([...f.messages.values()][0]);assert.ok(button(oldPost,'詳細'));
  const full='洗剤は棚\n'+'あ'.repeat(101);
  await f.fill(await f.prepare(button(await f.detail(id),'変更')),{title:'最新の件名',description:full});
  async function verify(state,history){
    const before=structuredClone([...f.messages.values()]);
    const tables=['tasks','task_versions','task_assignees','task_events','task_operations','task_posts'];const saved=await Promise.all(tables.map(f.rows));
    const start=f.requests.length;
    const extra={channel_id:tasks,message:oldPost};
    const initial=await f.call(click(button(oldPost,'詳細'),other,extra));assert.equal(initial.type,5);assert.equal(initial.data.flags,64);
    const view=await f.settled(click(button(oldPost,'詳細'),other,extra));
    assert.ok(shown(view).includes(`状態：${state}`));assert.ok(shown(view).endsWith(`-# ID: ${id}`));assert.ok(shown(view).includes(`説明：${full}\n作成者：`));assert.doesNotMatch(shown(view),/通知：なし/);assert.ok(shown(view).includes(history));
    assert.deepEqual(view.allowed_mentions,{parse:[]});assert.deepEqual([...f.messages.values()],before);
    assert.deepEqual(await Promise.all(tables.map(f.rows)),saved);
    const requests=f.requests.slice(start);assert.ok(requests.length>0);assert.ok(requests.every(r=>r.method==='PATCH' && r.path.startsWith(`/api/v10/webhooks/${app}/`) && r.path.endsWith('/messages/@original')));
    return view;
  }
  await verify('未完了','変更：最新の件名');
  f.fault.deleteStatus=403;await f.settled(click(button(await f.detail(id),'完了')));
  const done=await verify('完了','完了：最新の件名');assert.ok(button(done,'再開'));assert.equal(button(done,'完了'),undefined);
  delete f.fault.deleteStatus;await f.settled(click(button(done,'再開')));
  f.fault.deleteStatus=403;const reason=await f.fill(await f.prepare(button(await f.detail(id),'スキップ')),{reason:'今回は不要'});
  await f.settled(click(button(reason.screen,'この理由で取り消す')));
  const cancelled=await verify('取消','今回は不要');assert.ok(button(cancelled,'再開'));
});

test('public detail rejects foreign authors, applications and channels',async t=>{
  const f=await fixture(t);await f.create();const post=[...f.messages.values()][0];assert.ok(button(post,'詳細'));
  const start=f.requests.length;
  for(const extra of [
    {channel_id:tasks,message:{...post,author:{id:other,bot:true}}},
    {channel_id:tasks,message:{...post,application_id:other}},
    {channel_id:channel,message:post},
  ]){
    const r=await f.call(click(button(post,'詳細'),other,extra));assert.equal(r.type,4);assert.equal(r.data.flags,64);assert.doesNotMatch(shown(r.data),/通常タスク：/);
  }
  assert.equal(f.requests.length,start);assert.equal((await f.rows('task_events')).length,1);
});

test('recheck and next edit upgrade old two-button posts in place without a bulk rewrite',async t=>{
  const f=await fixture(t);await f.create({description:'洗剤は棚'});const id=(await f.rows('tasks'))[0].id;
  const original=[...f.messages.values()][0];
  function oldShape(){
    const old=structuredClone(f.messages.get(original.id));old.content='### 風呂掃除\n担当：指定なし\n期限：なし';
    old.components.forEach(row=>row.components=row.components.filter(b=>b.label!=='詳細'));f.messages.set(old.id,old);
  }
  oldShape();const detail=await f.detail(id);assert.equal(button(f.messages.get(original.id),'詳細'),undefined);
  const history=await f.rows('task_events');assert.equal(button(detail,'投稿を再確認'),undefined);await f.settled(click(`v1:t:sync:${id}`));
  assert.equal(f.messages.size,1);assert.ok(button(f.messages.get(original.id),'詳細'));assert.match(shown(f.messages.get(original.id)),/説明：洗剤は棚/);assert.deepEqual(await f.rows('task_events'),history);
  oldShape();await f.fill(await f.prepare(button(await f.detail(id),'変更')),{description:'最後に換気する'});
  assert.equal(f.messages.size,1);assert.ok(button(f.messages.get(original.id),'詳細'));assert.match(shown(f.messages.get(original.id)),/説明：最後に換気する/);assert.equal((await f.rows('task_events')).length,2);
});

test('public completion deletes a post, undo/reopen keeps ID; old public buttons cannot overwrite edits',async t=>{
  const f=await fixture(t);const c=await f.create();const id=(await f.rows('tasks'))[0].id;const publicPost=[...f.messages.values()][0];
  const publicClick=click(button(publicPost,'完了'),other,{channel_id:tasks,message:publicPost});const done=await f.settled(publicClick);assert.ok(button(done,'完了を取り消す'));assert.equal(f.messages.size,0);assert.equal((await f.rows('tasks'))[0].state,'done');
  await f.settled(publicClick);assert.equal((await f.rows('task_events')).length,2);
  // Public result must be a new private message, never PATCH the original public post as an interaction response.
  const initial=await f.call(click(button(publicPost,'完了'),other,{channel_id:tasks,message:publicPost}));assert.equal(initial.type,5);assert.equal(initial.data.flags,64);
  await f.settled(click(button(done,'完了を取り消す'),other));assert.equal((await f.rows('tasks'))[0].id,id);assert.equal(f.messages.size,1);
  let d=await f.detail(id);const changed=await f.fill(await f.prepare(button(d,'変更')),{title:'Bの変更'});assert.match(shown(changed.screen),/Bの変更/);
  const stale=await f.settled(publicClick); // exact replay returns the old receipt, no new completion
  assert.match(shown(stale),/Bの変更/);assert.equal((await f.rows('tasks'))[0].state,'open');
  const old=await f.settled(click(button(publicPost,'完了'),other,{channel_id:tasks,message:publicPost}));assert.match(shown(old),/その後にタスクが変更/);assert.equal((await f.rows('tasks'))[0].title,'Bの変更');
  const staleUndo=await f.settled(click(button(c.screen,'元に戻す')));assert.match(shown(staleUndo),/その後にタスクが変更/);assert.equal((await f.rows('tasks'))[0].state,'open');
});

test('parallel edits have one winner, duplicate state clicks add one event, and undo never overwrites B',async t=>{
  const f=await fixture(t);await f.create();const id=(await f.rows('tasks'))[0].id;const d=await f.detail(id);
  const a=await f.prepare(button(d,'変更'));const b=await f.prepare(button(d,'変更'),other);
  const results=await Promise.all([f.fill(a,{title:'A'},actor),f.fill(b,{title:'B'},other)]);assert.equal(results.filter(r=>shown(r.screen).includes('しました：')).length,1);assert.equal((await f.rows('task_events')).length,2);
  const current=await f.detail(id);const done=await Promise.all([f.settled(click(button(current,'完了'))),f.settled(click(button(current,'完了'),other))]);assert.equal((await f.rows('task_events')).length,3);
  const completed=done.find(s=>button(s,'完了を取り消す'));const actorOfCompletion=(await f.rows('task_events')).at(-1).actor;
  const reopened=await f.settled(click(button(await f.detail(id),'再開'),other));assert.equal((await f.rows('tasks'))[0].state,'open');
  const rejected=await f.settled(click(button(completed,'完了を取り消す'),actorOfCompletion));assert.match(shown(rejected),/その後にタスクが変更/);assert.equal((await f.rows('tasks'))[0].state,'open');
  const undoReopen=await f.settled(click(button(reopened,'元に戻す'),other));assert.equal((await f.rows('tasks'))[0].state,'done');assert.equal(f.messages.size,0);assert.match(shown(undoReopen),/元に戻しました/);
});

test('invalid date retains all fields, no business draft; skip requires reason confirmation and checks version',async t=>{
  const f=await fixture(t);const bad=await f.create({title:'入力を保持',description:'説明',deadline:'２／３０',assignees:[other]});assert.match(shown(bad.screen),/期限を読めません/);assert.equal((await f.rows('tasks')).length,0);
  const valid=await f.fill(bad.screen,{deadline:'１１／２５'});assert.equal(valid.opened.data.components[2].component.value,'２／３０');assert.match(shown(valid.screen),/入力を保持/);const id=(await f.rows('tasks'))[0].id;
  const d=await f.detail(id);const reason=await f.fill(await f.prepare(button(d,'スキップ')),{reason:'旅行中'});assert.ok(button(reason.screen,'この理由で取り消す'));assert.equal((await f.rows('tasks'))[0].state,'open');
  assert.equal((await f.rows('task_operations')).at(-1).status,'awaiting');
  await f.settled(reason.event);assert.equal((await f.rows('tasks'))[0].state,'open');assert.equal((await f.rows('task_events')).length,1);
  const cancelled=await f.settled(click(button(reason.screen,'この理由で取り消す')));assert.match(shown(cancelled),/しました：/);assert.equal((await f.rows('tasks'))[0].state,'cancelled');assert.equal((await f.rows('task_events')).at(-1).reason,'旅行中');assert.equal(f.messages.size,0);
  await f.settled(click(button(reason.screen,'この理由で取り消す')));assert.equal((await f.rows('task_events')).length,2);
  await f.settled(click(button(await f.detail(id),'再開')));
  const before=await f.detail(id);const confirmation=await f.fill(await f.prepare(button(before,'スキップ')),{reason:'古い理由'});await f.fill(await f.prepare(button(before,'変更')),{title:'更新後'});
  const stale=await f.settled(click(button(confirmation.screen,'この理由で取り消す')));assert.match(shown(stale),/その後にタスクが変更/);assert.equal((await f.rows('tasks'))[0].state,'open');
  const events=await f.rows('task_events');const detail=await f.detail(id);const reasonView=await f.settled(click(button(detail,'取消の理由を見る')));assert.match(shown(reasonView),/旅行中/);assert.equal((await f.rows('accounting_drafts')).length,0);
});

test('failed post, edit, deletion and repost stay pending; retries use current state without duplicate events',async t=>{
  const f=await fixture(t);f.fault.postStatus=403;const c=await f.create();assert.match(shown(c.screen),/投稿の整理待ち/);assert.equal(f.messages.size,0);const id=(await f.rows('tasks'))[0].id;
  delete f.fault.postStatus;await f.settled(click(button(c.screen,'投稿を再確認')));assert.equal(f.messages.size,1);assert.equal((await f.rows('task_events')).length,1);
  f.fault.patchStatus=429;const edit=await f.fill(await f.prepare(button(await f.detail(id),'変更')),{title:'最新'});assert.match(shown(edit.screen),/整理待ち/);delete f.fault.patchStatus;
  f.fault.deleteStatus=403;const done=await f.settled(click(button(await f.detail(id),'完了')));assert.match(shown(done),/整理待ち/);assert.equal((await f.rows('tasks'))[0].state,'done');assert.equal(f.messages.size,1);
  delete f.fault.deleteStatus;await f.settled(click(button(done,'投稿を再確認')));assert.equal(f.messages.size,0);assert.equal((await f.rows('task_events')).length,3);
  f.fault.postStatus=429;const reopen=await f.settled(click(button(await f.detail(id),'再開')));assert.match(shown(reopen),/整理待ち/);delete f.fault.postStatus;
  await Promise.all([f.settled(click(button(reopen,'投稿を再確認'))),f.settled(click(button(reopen,'投稿を再確認')))]);assert.equal(f.messages.size,1);assert.match(shown([...f.messages.values()][0]),/最新/);assert.equal((await f.rows('task_events')).length,4);
  f.messages.clear();const edited=await f.fill(await f.prepare(button(await f.detail(id),'変更')),{title:'削除から回復'});assert.equal(f.messages.size,1);assert.match(shown(edited.screen),/変更しました：/);
});

test('lost POST response is recovered by marker before deleting; unknown delivery never blindly reposts',async t=>{
  const f=await fixture(t);f.fault.losePostReply=true;const c=await f.create();assert.match(shown(c.screen),/整理待ち/);assert.equal(f.messages.size,1);assert.equal((await f.rows('task_posts'))[0].uncertain,1);
  const recovered=await f.settled(click(button(c.screen,'投稿を再確認')));assert.equal(f.messages.size,1);assert.equal((await f.rows('task_posts'))[0].uncertain,0);assert.doesNotMatch(shown(recovered),/整理待ち/);assert.equal(f.requests.filter(r=>r.method==='POST' && r.path.includes('/channels/')).length,1);
  const f2=await fixture(t);f2.fault.postStatus=502;const unknown=await f2.create();delete f2.fault.postStatus;await f2.settled(click(button(unknown.screen,'投稿を再確認')));assert.equal(f2.messages.size,0);assert.equal(f2.requests.filter(r=>r.method==='POST' && r.path.includes('/channels/')).length,1);assert.equal((await f2.rows('task_posts'))[0].dirty,1);
});

test('recovers an unlabelled task post from button IDs while excluding other authors, tasks and malformed versions',async t=>{
  const f=await fixture(t);f.fault.losePostReply=true;const c=await f.create();const task=(await f.rows('tasks'))[0];const actual=[...f.messages.values()][0];
  delete actual.embeds;delete actual.nonce;
  const decoys=[
    {...structuredClone(actual),id:'400000000000000001',author:{id:other,bot:true}},
    {...structuredClone(actual),id:'400000000000000002'},
    {...structuredClone(actual),id:'400000000000000003'},
  ];
  for(const b of buttons(decoys[1]))b.custom_id=b.custom_id.replace(task.id,task.id+'suffix');
  for(const b of buttons(decoys[2]))b.custom_id=b.custom_id.replace(/:1$/,':0');
  f.messages.clear();for(const m of [...decoys,actual])f.messages.set(m.id,m);
  const latest=await f.fill(await f.prepare(button(await f.detail(task.id),'変更')),{title:'最新版'});assert.doesNotMatch(shown(latest.screen),/整理待ち/);
  const post=(await f.rows('task_posts'))[0];assert.equal(post.message,actual.id);assert.equal(post.uncertain,0);assert.equal(post.dirty,0);
  assert.equal(post.published_revision,2);assert.match(shown(f.messages.get(actual.id)),/最新版/);
  assert.equal(f.messages.size,4);assert.equal(f.requests.filter(r=>r.method==='POST'&&r.path.includes('/channels/')).length,1);assert.equal((await f.rows('task_events')).length,2);
});

test('task listing sorts deadlines then creation, history has ten rows and opens current detail',async t=>{
  const f=await fixture(t);for(let i=0;i<12;i++)await f.create({title:`掃除${String(i).padStart(2,'0')}`,deadline:i<2?'':i===2?'2027/1/1':'2027/1/2'});
  const list=await f.settled(click('v1:t:list:0'));assert.ok(shown(list).indexOf('掃除02')<shown(list).indexOf('掃除03'));assert.equal(shown(list).includes('掃除00'),false);assert.ok(button(list,'次のページ'));assert.equal(options(list).length,10);
  const second=await f.settled(click(button(list,'次のページ')));assert.ok(shown(second).indexOf('掃除00')<shown(second).indexOf('掃除01'));assert.equal(button(second,'次のページ'),undefined);assert.ok(button(second,'前のページ'));
  const hist=await f.settled(click('v1:t:history:0'));assert.equal(options(hist).length,10);assert.ok(shown(hist).indexOf('掃除11')<shown(hist).indexOf('掃除10'));
  const selected=options(hist)[0];const current=await f.settled(event(3,{component_type:3,custom_id:'v1:t:history:pick',values:[selected.value]}));assert.equal(current.embeds[0].title,'掃除11');
});

test('一覧と全体履歴とタスク履歴は_担当順と各版を保って本文1回と総件数1回で読む',async t=>{
  const f=await fixture(t,{TEST_TASK_QUERY_COUNTS:'1'});
  for(let i=0;i<12;i++)await f.create({title:`掃除${i}`,description:`説明${i}`,deadline:i<2?'':i===2?'2027/1/1':'2027/1/2',assignees:i%2?[actor]:[other,actor]});
  const first=(await f.rows('tasks'))[0];
  await f.fill(await f.prepare(button(await f.detail(first.id),'変更')),{title:'変更後',deadline:'2026/12/1',assignees:[actor,other]});
  const done=(await f.rows('tasks'))[1];
  await f.settled(click(button(await f.detail(done.id),'完了')));
  const tasks=await f.rows('tasks'),versions=await f.rows('task_versions'),assignees=await f.rows('task_assignees'),events=await f.rows('task_events');
  const snapshot=(id,revision)=>{
    const t=tasks.find(t=>t.id===id),v=versions.find(v=>v.task===id && v.revision===revision);
    return {id,creator:t.creator,created_at:t.created_at,revision,title:v.title,description:v.description,due:v.due,state:v.state,updated_at:v.updated_at,assignees:assignees.filter(a=>a.task===id && a.revision===revision).sort((a,b)=>a.position-b.position).map(({position,user})=>({position,user}))};
  };
  const open=tasks.filter(t=>t.state==='open').sort((a,b)=>(a.due===null)-(b.due===null) || a.due-b.due || a.created_seq-b.created_seq);
  for(const page of [0,1,2]){
    await f.db.prepare('DELETE FROM test_task_reads').run();
    await f.settled(click(`v1:t:list:${page}`));
    const allReads=await f.rows('test_task_reads');assert.equal(allReads.filter(r=>r.sql.startsWith('SELECT COUNT(*)')).length,1);const reads=allReads.filter(r=>!r.sql.startsWith('SELECT COUNT(*)'));assert.equal(reads.length,1);
    assert.deepEqual(JSON.parse(reads[0].result).results.map(r=>JSON.parse(r.body)),open.slice(page*10,page*10+11).map(t=>snapshot(t.id,t.revision)));
    const plan=(await f.db.prepare('EXPLAIN QUERY PLAN '+reads[0].sql).bind(guild,page*10).all()).results.map(r=>r.detail);
    assert.ok(plan.some(detail=>detail.includes('SEARCH t USING INDEX tasks_open_order (guild=? AND state=?)')),JSON.stringify(plan));
    assert.deepEqual(plan.filter(detail=>detail.includes('USE TEMP B-TREE FOR ORDER BY')),[]);
    t.diagnostic(`一覧 page=${page}: ${JSON.stringify(plan)}`);
  }
  const history=events.toSorted((a,b)=>b.at-a.at || b.seq-a.seq);
  for(const page of [0,1,2]){
    await f.db.prepare('DELETE FROM test_task_reads').run();
    await f.settled(click(`v1:t:history:${page}`));
    const allReads=await f.rows('test_task_reads');assert.equal(allReads.filter(r=>r.sql.startsWith('SELECT COUNT(*)')).length,1);const reads=allReads.filter(r=>!r.sql.startsWith('SELECT COUNT(*)'));assert.equal(reads.length,1);
    assert.deepEqual(JSON.parse(reads[0].result).results.map(({before_body,after_body,...event})=>({event,before:before_body===null?null:JSON.parse(before_body),after:JSON.parse(after_body)})),history.slice(page*10,page*10+11).map(event=>({event,before:event.revision===1?null:snapshot(event.task,event.revision-1),after:snapshot(event.task,event.revision)})));
  }
  await f.db.prepare('DELETE FROM test_task_reads').run();
  await f.detail(first.id);
  const reads=(await f.rows('test_task_reads')).filter(r=>r.sql.includes('before_body'));
  assert.equal(reads.length,1);
  assert.deepEqual(JSON.parse(reads[0].result).results.map(r=>[JSON.parse(r.after_body).title,JSON.parse(r.after_body).assignees]),[['変更後',[{position:0,user:actor},{position:1,user:other}]],['掃除0',[{position:0,user:other},{position:1,user:actor}]]]);
});

test('期限と状態の列は_変更と戻しと取消と再開の各段階で現在の版に一致する',async t=>{
  const f=await fixture(t);
  await f.create({deadline:'2027/1/5'});const id=(await f.rows('tasks'))[0].id;
  const verify=async(state,due)=>{
    await assertCurrentTasks(f.db);
    assert.deepEqual((await f.db.prepare('SELECT state,due FROM tasks WHERE id=?').bind(id).all()).results,[{state,due}]);
  };
  const due=Date.parse('2027-01-05T14:59:00Z');
  await verify('open',due);
  const edited=await f.fill(await f.prepare(button(await f.detail(id),'変更')),{deadline:''});
  await verify('open',null);
  await f.settled(click(button(edited.screen,'元に戻す')));await verify('open',due);
  const done=await f.settled(click(button(await f.detail(id),'完了')));await verify('done',due);
  await f.settled(click(button(done,'完了を取り消す')));await verify('open',due);
  await f.settled(click(button(await f.detail(id),'完了')));await verify('done',due);
  const reopened=await f.settled(click(button(await f.detail(id),'再開')));await verify('open',due);
  await f.settled(click(button(reopened,'元に戻す')));await verify('done',due);
  await f.settled(click(button(await f.detail(id),'再開')));await verify('open',due);
  const reason=await f.fill(await f.prepare(button(await f.detail(id),'スキップ')),{reason:'今回は不要'});
  await f.settled(click(button(reason.screen,'この理由で取り消す')));await verify('cancelled',due);
  await f.settled(click(button(await f.detail(id),'再開')));await verify('open',due);
  const second=await f.create({deadline:''});
  await f.settled(click(button(second.screen,'元に戻す')));
  await assertCurrentTasks(f.db);
  assert.deepEqual((await f.db.prepare('SELECT state,due FROM tasks WHERE id<>?').bind(id).all()).results,[{state:'cancelled',due:null}]);
});

test('追加マイグレーションは_各Guildの現在の版から期限と状態を写し更新トリガーを作らない',async t=>{
  const f=await fixture(t,{},['0001_schema.sql']);
  const expected=[['a','same',2,'done',1234],['b','same',1,'cancelled',null],['a','other',1,'open',5678]];
  for(const [g,id,revision] of expected){
    await f.db.prepare('INSERT INTO tasks(guild,id,creator,created_at,created_seq,revision) VALUES(?,?,?,0,1,?)').bind(g,id,actor,revision).run();
  }
  for(const [g,id,revision,state,due] of [['a','same',1,'open',null],...expected])
    await f.db.prepare("INSERT INTO task_versions VALUES(?,?,?,'件名','',?,?,0)").bind(g,id,revision,due,state).run();
  await f.db.batch(readFileSync(path('../persistence/migrations/0002_task_query.sql'),'utf8').trim().split(/\r?\n\r?\n/).map(s=>f.db.prepare(s)));
  await assertCurrentTasks(f.db);
  assert.deepEqual((await f.db.prepare('SELECT guild,id,revision,state,due FROM tasks ORDER BY rowid').all()).results.map(r=>[r.guild,r.id,r.revision,r.state,r.due]),expected);
  assert.deepEqual((await f.db.prepare("SELECT name FROM sqlite_schema WHERE type='trigger' AND tbl_name='tasks'").all()).results,[]);
});

test('Session ownership, channel, expiry, foreign undo and forged public buttons are rejected',async t=>{
  const f=await fixture(t);const ready=await f.prepare();const sid=button(ready,'入力フォームを開く');
  await assert.rejects(f.call(click(sid,actor,{guild_id:other})),/Invalid envelope/);
  const foreign=await f.call(click(sid,other));assert.equal(foreign.type,4);assert.match(shown(foreign.data),/操作できません/);
  const wrongChannel=await f.call(click(sid,actor,{channel_id:tasks}));assert.match(shown(wrongChannel.data),/操作できません/);
  const c=await f.fill(ready);const id=(await f.rows('tasks'))[0].id;const foreignUndo=await f.settled(click(button(c.screen,'元に戻す'),other));assert.match(shown(foreignUndo),/操作できません/);assert.equal((await f.rows('task_events')).length,1);
  const publicPost=[...f.messages.values()][0];const forged=await f.call(click(button(publicPost,'完了'),actor,{channel_id:tasks,message:{...publicPost,author:{id:other,bot:true}}}));assert.equal(forged.type,4);assert.equal((await f.rows('tasks'))[0].state,'open');
  const f2=await fixture(t,{FORM_SESSION_TTL_MS:'1'});const expiredReady=await f2.prepare();await delay(5);const expired=await f2.call(click(button(expiredReady,'入力フォームを開く')));assert.match(shown(expired.data),/期限/);assert.equal((await f2.rows('tasks')).length,0);
  assert.ok(id);
});

test('a refused or lost D1 task write recovers using the original operation, preserving one event',async t=>{
  for(const mode of ['before','after']){
    const f=await fixture(t,{TEST_TASK_WRITE_FAIL:mode});const c=await f.create({title:'DB応答の確認'});assert.ok(button(c.screen,'保存結果を再確認'));
    assert.equal((await f.rows('tasks')).length,mode==='before'?0:1);assert.equal(f.messages.size,0);
    const recovered=await f.settled(click(button(c.screen,'保存結果を再確認')));assert.match(shown(recovered),/しました：/);assert.equal((await f.rows('task_events')).length,1);assert.equal(f.messages.size,1);
    await f.settled(c.event);assert.equal((await f.rows('tasks')).length,1);assert.equal((await f.rows('task_events')).length,1);
  }
});

test('trigger failure rolls back task, event, post and outcome together, retaining only the pending operation',async t=>{
  const f=await fixture(t);await f.db.prepare("CREATE TRIGGER fail_post BEFORE INSERT ON task_posts BEGIN SELECT RAISE(ABORT,'test failure'); END").run();
  const c=await f.create();assert.ok(button(c.screen,'保存結果を再確認'));assert.equal((await f.rows('tasks')).length,0);assert.equal((await f.rows('task_events')).length,0);assert.equal((await f.rows('task_posts')).length,0);assert.equal((await f.rows('task_operations'))[0].status,'pending');
  await f.db.prepare('DROP TRIGGER fail_post').run();await f.settled(click(button(c.screen,'保存結果を再確認')));assert.equal((await f.rows('tasks')).length,1);assert.equal((await f.rows('task_events')).length,1);assert.equal(f.messages.size,1);
});

test('現在の期限を書いた後にbatchが失敗すると_版と期限をまとめて戻し再確認で一度だけ保存する',async t=>{
  const f=await fixture(t);await f.create({deadline:'2027/1/5'});
  const id=(await f.rows('tasks'))[0].id;
  const tables=['tasks','task_versions','task_assignees','task_events','task_posts'];
  const before=await Promise.all(tables.map(f.rows));
  await f.db.prepare("CREATE TRIGGER fail_post_update BEFORE UPDATE OF dirty ON task_posts BEGIN SELECT RAISE(ABORT,'test failure after current columns'); END").run();
  const edited=await f.fill(await f.prepare(button(await f.detail(id),'変更')),{deadline:'',assignees:[other,actor]});
  assert.ok(button(edited.screen,'保存結果を再確認'));
  assert.deepEqual(await Promise.all(tables.map(f.rows)),before);
  assert.deepEqual((await f.rows('task_operations')).map(r=>r.status),['applied','pending']);
  await f.db.prepare('DROP TRIGGER fail_post_update').run();
  await f.settled(click(button(edited.screen,'保存結果を再確認')));
  assert.deepEqual((await f.db.prepare('SELECT revision,state,due FROM tasks').all()).results,[{revision:2,state:'open',due:null}]);
  assert.equal((await f.rows('task_events')).length,2);
});

test('lost message-ID save and a completion during a slow POST converge to the latest saved state',async t=>{
  const f=await fixture(t,{TEST_TASK_POST_ID_LOST_REPLY:'1'});const c=await f.create();assert.match(shown(c.screen),/整理待ち/);assert.equal(f.messages.size,1);await f.settled(click(button(c.screen,'投稿を再確認')));assert.equal(f.messages.size,1);assert.equal(f.requests.filter(r=>r.method==='POST'&&r.path.includes('/channels/')).length,1);
  const f2=await fixture(t);f2.fault.postDelay=250;const creating=f2.create();let task;
  for(let i=0;i<100;i++){task=(await f2.rows('tasks'))[0];if(task)break;await delay(5);}assert.ok(task);
  const completing=f2.settled(click(`v1:t:a:complete:${task.id}:1`,other));await Promise.all([creating,completing]);assert.equal((await f2.rows('tasks'))[0].state,'done');assert.equal(f2.messages.size,0);assert.equal((await f2.rows('task_events')).length,2);assert.equal((await f2.rows('task_posts'))[0].dirty,0);
});

test('expired undo makes no event; same-time history is in record order; deleted public posts can be rebuilt',async t=>{
  const f=await fixture(t);const c=await f.create();const first=(await f.rows('task_events'))[0];await f.db.prepare('UPDATE task_events SET at=? WHERE seq=?').bind(Date.now()-600001,first.seq).run();
  const expired=await f.settled(click(button(c.screen,'元に戻す')));assert.match(shown(expired),/期限/);assert.equal((await f.rows('task_events')).length,1);
  const id=(await f.rows('tasks'))[0].id;f.messages.clear();const d=await f.detail(id);assert.equal(button(d,'投稿を再確認'),undefined);await f.settled(click(`v1:t:sync:${id}`));assert.equal(f.messages.size,1);assert.equal((await f.rows('task_events')).length,1);
  await f.create({title:'後の記録'});await f.db.prepare('UPDATE task_events SET at=1234').run();const hist=await f.settled(click('v1:t:history:0'));assert.ok(shown(hist).indexOf('後の記録')<shown(hist).indexOf('風呂掃除'));
});

test('a slow task Session read sends one retry response and never a late modal',async t=>{
  const f=await fixture(t,{TEST_TASK_FORM_READ_DELAY_MS:'2100'});const ready=await f.prepare();const opened=await f.call(click(button(ready,'入力フォームを開く')));assert.equal(opened.type,4);assert.ok(button(opened.data,'もう一度開く'));assert.equal((await f.rows('tasks')).length,0);assert.equal(f.messages.size,0);
});

test('初期スキーマは使わない3表を作らず_write_guardsを残す',async t=>{
  const f=await fixture(t);
  const tables=(await f.db.prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name").all()).results.map(r=>r.name);
  assert.deepEqual(tables.filter(name=>['fake_members','fake_actors','form_sessions'].includes(name)),[]);
  assert.deepEqual(tables.filter(name=>name==='write_guards'),['write_guards']);
});

for(const [name,bindings,operate] of [
  ['読んだ後にタスクの版が進んでいたら_反映の batch は何も書かない',{TEST_TASK_RACE:'1'},async f=>{const row=(await f.rows('tasks'))[0];return f.settled(click(button(await f.detail(row.id),'完了')));}],
  ['読んだ後にタスクの版が進んでいたら_拒否を記録する batch は何も書かない',{TEST_TASK_SETTLE_RACE:'1'},async f=>{const row=(await f.rows('tasks'))[0];return f.settled(click(`v1:t:a:complete:${row.id}:999`));}],
])test(name,async t=>{
  const f=await fixture(t,bindings);await f.create({assignees:[other,actor]});
  const result=await operate(f);
  assert.match(shown(result),/既に同じ状態・内容です。記録は増やしていません。/);
  const observations=await f.rows('test_task_batch_observations');
  assert.equal(observations.length,1);
  const observation=observations[0],before=JSON.parse(observation.before_state),after=JSON.parse(observation.after_state);
  assert.match(observation.error,/NOT NULL constraint failed: write_guards\.ok/);
  assert.deepEqual(after,before);
  assert.deepEqual(before.tasks.map(r=>r.revision),[2]);
  assert.deepEqual(before.task_versions.map(r=>r.revision),[1,2]);
  assert.deepEqual(before.task_events.map(r=>r.revision),[1,2]);
  assert.deepEqual(before.task_posts.map(r=>r.dirty),[1]);
  assert.equal(before.task_operations.find(r=>r.source_id!=='299999999999999999' && r.action!=='create').status,'pending');
  assert.deepEqual(before.write_guards,[]);
});

for(const [operation,revision,savedRevisions,operate] of [
  ['create',null,[],async f=>f.create({assignees:[other,actor]})],
  ['edit',1,[1],async f=>{
    await f.create({deadline:'2027/1/5',assignees:[actor]});
    const id=(await f.rows('tasks'))[0].id;
    return f.fill(await f.prepare(button(await f.detail(id),'変更')),{deadline:'',assignees:[other,actor]});
  }],
])test(`保存直前に操作だけが非pendingになったら_${operation}のbatchは何も書かない`,async t=>{
  const f=await fixture(t,{TEST_TASK_NON_PENDING:operation,TEST_TASK_GUARD_WITHOUT_PENDING:process.env.TEST_TASK_GUARD_WITHOUT_PENDING??''});
  await operate(f);
  const observations=await f.rows('test_task_non_pending');
  assert.equal(observations.length,1);
  const observation=observations[0],before=JSON.parse(observation.before_state);
  assert.equal(observation.expected_revision,revision);
  assert.deepEqual(before.tasks.map(r=>r.revision),savedRevisions);
  assert.equal(before.task_operations.at(-1).status,'noop');
  assert.deepEqual(before.write_guards,[]);
  assert.match(observation.error,/NOT NULL constraint failed: write_guards\.ok/);
  assert.deepEqual(JSON.parse(observation.after_state),before);
});

test('同じ操作の再送は_履歴を1件だけ残す',async t=>{
  const f=await fixture(t,{TEST_TASK_REPLAY:'1',TEST_SKIP_TASK_GUARD:process.env.TEST_SKIP_TASK_GUARD??''});const created=await f.create({assignees:[other,actor]});
  const observations=await f.rows('test_task_replay');
  assert.equal(observations.length,1);
  const observation=observations[0],saved=JSON.parse(observation.before_state);
  const pending=JSON.parse(observation.pending_state);
  assert.deepEqual(pending.task_operations.map(r=>r.status),['pending']);
  assert.deepEqual(pending.task_events,[]);
  assert.match(observation.error,/NOT NULL constraint failed: write_guards\.ok/);
  assert.match(shown(created.screen),/しました：/);
  assert.deepEqual(JSON.parse(observation.after_state),saved);
  assert.deepEqual(saved.task_operations.map(r=>r.status),['applied']);
  const snapshot=async()=>Object.fromEntries(await Promise.all(['tasks','task_versions','task_assignees','task_events','task_operations'].map(async table=>[table,await f.rows(table)])));
  const before=await snapshot();
  await Promise.all([f.settled(created.event),f.settled(created.event)]);
  assert.deepEqual(await snapshot(),before);
  assert.equal(before.task_events.length,1);
  assert.deepEqual(before.task_assignees.map(r=>({position:r.position,user:r.user})),[{position:0,user:other},{position:1,user:actor}]);
  assert.deepEqual((await f.db.prepare("SELECT name FROM sqlite_master WHERE type='trigger' AND name='task_events_apply'").all()).results,[]);
});


test('初期スキーマのタスクとフォームと会計は_空の状態で始まる',async t=>{
  const f=await fixture(t);
  const tables=['tasks','task_versions','task_assignees','task_events','task_operations','task_posts','task_form_sessions','accounting_drafts'];
  assert.deepEqual(await Promise.all(tables.map(table=>f.rows(table))),tables.map(()=>[]));
});

const taskBusinessTables = ['tasks', 'task_versions', 'task_assignees', 'task_events',
  'task_operations', 'task_posts', 'task_form_sessions'];
const taskPublicWrites = requests => requests.filter(r =>
  ['POST', 'PATCH', 'DELETE'].includes(r.method) && r.path.startsWith('/api/v10/channels/'));

for (const occurrence of [1, 2]) {
  test(`通常タスク準備の${occurrence}回目のID発行に失敗すると保存も公開投稿もせず本人向けに失敗を返す`, async t => {
    const f = await fixture(t, {TEST_ID_FAILURE: `task_session:${occurrence}`});
    const before = await Promise.all(taskBusinessTables.map(f.rows));
    const e = click('v1:t:prepare:new');
    let initial;
    const failed = await f.settled(e, r => { initial = r; });
    assert.equal(initial.type, 7);
    assert.equal(e.message.flags, 64);
    assert.equal(failed.embeds[0].description, '一時的に処理できませんでした。もう一度試してください。');
    assert.equal(button(failed, '入力フォームを開く'), undefined);
    assert.deepEqual(await Promise.all(taskBusinessTables.map(f.rows)), before);
    assert.deepEqual(taskPublicWrites(f.requests), []);
    assert.ok(button(await f.prepare(), '入力フォームを開く'));
  });
}

for (const [purpose, label] of [['task_lock', '排他'], ['task_post_attempt', '投稿試行']]) {
  test(`タスク反映後の${label}用IDだけに失敗すると保存済みの整理待ちを返し再送で履歴を増やさず投稿を回復する`, async t => {
    const f = await fixture(t, {TEST_ID_FAILURE: `${purpose}:1`});
    const created = await f.create();
    assert.match(shown(created.screen), /保存済み、公開投稿の整理待ちです/);
    assert.equal((await f.rows('tasks')).length, 1);
    assert.equal((await f.rows('task_events')).length, 1);
    assert.equal((await f.rows('task_operations')).length, 1);
    const posts = await f.rows('task_posts');
    assert.equal(posts[0].dirty, 1);
    assert.equal(posts[0].message, null);
    assert.equal(posts[0].uncertain, 0);
    assert.deepEqual(taskPublicWrites(f.requests), []);
    const stable = ['tasks', 'task_versions', 'task_assignees', 'task_events', 'task_operations'];
    const before = await Promise.all(stable.map(f.rows));
    const recovered = await f.settled(created.event);
    assert.doesNotMatch(shown(recovered), /投稿の整理待ち/);
    assert.deepEqual(await Promise.all(stable.map(f.rows)), before);
    assert.equal((await f.rows('task_posts'))[0].dirty, 0);
    assert.equal(f.messages.size, 1);
    await f.settled(created.event);
    assert.deepEqual(await Promise.all(stable.map(f.rows)), before);
    assert.equal(taskPublicWrites(f.requests).filter(r => r.method === 'POST').length, 1);
  });
}
