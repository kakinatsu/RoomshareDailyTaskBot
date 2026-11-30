import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture,event,click,button,app,guild,actor} from './task-worker-fixture.mjs';
const text=v=>[v.content??'',...(v.embeds??[]).flatMap(e=>[e.title??'',e.description??''])].join('\n');
const pick=(id,values)=>event(3,{component_type:3,custom_id:id,values});
const options=v=>v.components[0].components[0].options;
const tables=['tasks','task_versions','task_assignees','task_events','task_operations','task_posts','task_form_sessions'];

test('未完了一覧と履歴は0件10件11件のページ数を示し選択で最新詳細へ移る',async t=>{
  const f=await fixture(t);
  for(const [count,titleSuffix,optionCount] of [[0,'',0],[10,'（1/1ページ）',10],[11,'（1/2ページ）',10]]){
    while((await f.rows('tasks')).length<count)await f.create({title:`掃除${(await f.rows('tasks')).length}`,deadline:'2027/1/5 9:00',assignees:[actor]});
    for(const [route,heading,picker] of [['list','未完了の通常タスク','v1:t:list:pick'],['history','タスク履歴','v1:t:history:pick']]){
      const v=await f.settled(click(`v1:t:${route}:0`));assert.equal(v.embeds[0].title,heading+titleSuffix);assert.equal(v.embeds[0].color,0x0EA5E9);
      const choices=optionCount?options(v):[];assert.equal(choices.length,optionCount);
      for(const o of choices){assert.doesNotMatch(o.description,/<[@t]:?/);assert.ok(o.label.length<=100);}
      if(count){
        const before=await Promise.all(tables.map(f.rows));const posts=structuredClone([...f.messages.values()]);
        const target=await f.settled(pick(picker,[choices[0].value]));assert.equal(target.embeds[0].color,0x0EA5E9);assert.match(text(target),/-# ID: T-[\w-]{22}$/);
        assert.deepEqual(await Promise.all(tables.map(f.rows)),before);assert.deepEqual([...f.messages.values()],posts);
      }
      if(count===11){const second=await f.settled(click(button(v,'次のページ')));assert.equal(options(second).length,1);assert.equal(second.embeds[0].title,heading+'（2/2ページ）');assert.ok(button(second,'前のページ'));assert.equal(button(second,'次のページ'),undefined);}
    }
  }
});

test('選択メニューは破壊的操作と他経路と不正な値を400で拒み保存と公開投稿を変えない',async t=>{
  const f=await fixture(t);await f.create();const task=(await f.rows('tasks'))[0];const seq=(await f.rows('task_events'))[0].seq;
  const detail=`v1:t:detail:${task.id}:0`,history=`v1:t:from:${seq}`;
  const cases=[];
  for(const picker of ['v1:t:list:pick','v1:t:history:pick']){
    for(const values of [[],[''],[null],[1],[true],[{}],undefined,['a','b'],null,'bad',[`v1:t:a:complete:${task.id}:1`],[`v1:t:cancel:AAAAAAAAAAAAAAAAAAAAAA`],[`v1:t:undo:i:1`],['v1:t:prepare:new'],['v1:t:sync:'+task.id],['v1:e:balances'],['v1:e:detail:record:1'],['v1:s:result:AAAAAAAAAAAAAAAAAAAAAA:0'],['v1:b:occurrence:1:2026-11:1'],[detail+':extra'],[`v1:t:detail:${task.id}:1`],['v1:t:detail:T-short:0'],['v1:t:detail:T-AAAAAAAAAAAAAAAAAAAAAB:0'],['v1:t:detail:AAAAAAAAAAAAAAAAAAAAAA:0'],['v1:t:detail:T-AAAAAAAAAAAAAAAAAAAAA!:0'],['v1:t:from:01'],['v1:t:from:0'],['v1:t:from:-1'],['v1:t:from:18446744073709551616'],['v1:t:from:1:0'],['v1:t:from:１']])cases.push([picker,values]);
  }
  cases.push([null,[detail]],[1,[history]],['',[detail]],['v1:t:list:pick',[history]],['v1:t:history:pick',[detail]],['v1:t:list:pick:extra',[detail]],['v1:t:detail:pick',[detail]],['v1:t:history:pick:extra',[history]],['v1:e:history:pick',[detail]]);
  const before=await Promise.all(tables.map(f.rows)),posts=structuredClone([...f.messages.values()]),start=f.requests.length;
  for(const [id,values] of cases){const r=await f.rawCall(pick(id,values));assert.equal(r.status,400,JSON.stringify([id,values,await r.text()]));}
  assert.deepEqual(await Promise.all(tables.map(f.rows)),before);assert.deepEqual([...f.messages.values()],posts);assert.equal(f.requests.length,start);
});

test('総件数はguildと未完了状態と対象タスクで絞り履歴の理由は同じ詳細へ戻る',async t=>{
  const f=await fixture(t);await f.create({title:'対象'});const id=(await f.rows('tasks'))[0].id;
  const cancel=await f.fill(await f.prepare(button(await f.detail(id),'スキップ')),{reason:'旅行中'});assert.equal(cancel.screen.embeds[0].color,0xEF4444);await f.settled(click(button(cancel.screen,'この理由で取り消す')));
  const detail=await f.detail(id);assert.equal(detail.embeds[0].title,'❌ 対象');assert.equal(detail.embeds[0].color,0xEF4444);assert.match(text(detail),/タスク履歴（1\/1ページ）/);assert.equal(button(detail,'投稿を再確認'),undefined);
  const reason=await f.settled(click(button(detail,'取消の理由を見る')));assert.match(text(reason),/旅行中/);assert.equal(button(reason,'詳細に戻る'),`v1:t:detail:${id}:0`);
  const list=await f.settled(click('v1:t:list:0'));assert.equal(list.embeds[0].title,'未完了の通常タスク');assert.match(text(list),/未完了のタスクはありません/);
  for(let n=0;n<8;n++)await f.create({title:`別${n}`});
  // 別サーバーのイベントを混ぜても履歴10件は1ページ。未完了10件も別Guildを数えない。
  await f.db.prepare("INSERT INTO tasks(guild,id,creator,created_at,created_seq,revision,state) VALUES(?,'T-AAAAAAAAAAAAAAAAAAAAAA',?,0,999,1,'open')").bind('999',actor).run();
  await f.db.prepare("INSERT INTO task_versions(guild,task,revision,title,description,due,state,updated_at) VALUES('999','T-AAAAAAAAAAAAAAAAAAAAAA',1,'別サーバー','',NULL,'open',0)").run();
  await f.db.prepare("INSERT INTO task_operations(guild,source,source_id,undo,actor,task,action,input,created_at,status) VALUES('999','interaction','9',0,?,'T-AAAAAAAAAAAAAAAAAAAAAA','create',?,0,'applied')").bind(actor,JSON.stringify({title:'別サーバー',description:'',deadline:'',assignees:[]})).run();
  await f.db.prepare("INSERT INTO task_events(guild,source,source_id,undo,task,revision,actor,action,at) VALUES('999','interaction','9',0,'T-AAAAAAAAAAAAAAAAAAAAAA',1,?,'create',0)").bind(actor).run();
  assert.equal((await f.settled(click('v1:t:history:0'))).embeds[0].title,'タスク履歴（1/1ページ）');
  await f.create({title:'補足1'});await f.create({title:'補足2'});
  assert.equal((await f.settled(click('v1:t:list:0'))).embeds[0].title,'未完了の通常タスク（1/1ページ）');
  const all=await f.settled(click('v1:t:history:0'));assert.equal(all.embeds[0].title,'タスク履歴（1/2ページ）');
  assert.equal((await f.detail(id)).embeds[0].description.match(/タスク履歴（1\/1ページ）/)[0],'タスク履歴（1/1ページ）');
});
