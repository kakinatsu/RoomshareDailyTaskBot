import assert from 'node:assert/strict';
import test from 'node:test';
import {BEFORE_FIRST_RUN,fixture,envelope,signed,button,owned,app,guild,actor,accounting} from './billing-worker-fixture.mjs';
import {messageText} from './worker-fixture.mjs';
const click=id=>envelope(3,{component_type:2,custom_id:id},{message:owned});
const pick=(id,values)=>envelope(3,{component_type:3,custom_id:id,values},{message:owned});
const act=async(f,id)=>(await f.settled(click(id))).screen;
const choose=async(f,id,value)=>(await f.settled(pick(id,[value]))).screen;
const press=async(f,v,label)=>{assert.ok(button(v,label),JSON.stringify(v));return act(f,button(v,label));};
const options=v=>v.components.flatMap(r=>r.components).find(c=>c.type===3)?.options??[];
const table=async(f,name)=>(await f.db.prepare(`SELECT * FROM ${name} ORDER BY rowid`).all()).results;
async function snapshot(f){
  const tables=(await f.db.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%' ORDER BY name").all()).results;
  return Promise.all(tables.map(async({name})=>[name,await table(f,name)]));
}
async function create(f,kind='variable',title='電気代'){
  const ready=await act(f,'v1:b:'+kind);
  assert.equal(ready.embeds.length,0);assert.equal(ready.components[0].components[0].style,1);
  const schedule=await f.fill(ready,{title,amount:'1000',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
  for(const c of schedule.opened.data.components.map(f=>f.component).filter(c=>c.custom_id!=='title'))assert.match(c.placeholder,/^例：/);
  const confirmation=await f.fill(schedule.screen,{participants:['M-1','M-2']});
  assert.equal(confirmation.screen.embeds[0].color,0xF59E0B);
  assert.deepEqual(confirmation.screen.components.map(r=>r.components.map(b=>b.style)),[[3],[2,2],[4]]);
  const result=await f.at(BEFORE_FIRST_RUN,()=>press(f,confirmation.screen,'作成する'));
  assert.equal(result.content,'✅ 定期支払いを作成しました');assert.deepEqual(result.embeds,[]);
  return result;
}
async function tick(f,date){assert.deepEqual(await(await f.mf.getWorker()).scheduled({cron:'0 * * * *',scheduledTime:Date.parse(date)}),{outcome:'ok',noRetry:false});}
function check(v){
  assert.ok(v.components.length<=5);assert.deepEqual(v.allowed_mentions,{parse:[]});
  for(const c of messageText(v)){
    assert.ok(!/[\u{1f300}-\u{1faff}]/u.test(c),c);
    assert.ok(!/[\u2600-\u27bf]/u.test(c)||['✅','⚠','❌'].includes(c),c);
  }
  for(const c of v.components.flatMap(r=>r.components).filter(c=>c.type===2))assert.doesNotMatch(c.label,/✅/);
}

test('定期一覧は0件10件11件の総ページ数を示しSelectから設定詳細を読むだけで保存を変えない',async t=>{
  const f=await fixture(t);
  for(const [count,title,n] of [[0,'定期支払い',0],[10,'定期支払い（1/1ページ）',10],[11,'定期支払い（1/2ページ）',10]]){
    while((await table(f,'billing_rules')).length<count)await create(f,'fixed',`家賃${(await table(f,'billing_rules')).length+1}`);
    const v=await act(f,'v1:b:list:0');check(v);
    assert.equal(v.embeds[0].title,title);assert.equal(v.embeds[0].color,0x3B82F6);assert.equal(options(v).length,n);
    assert.doesNotMatch(messageText(v),/R-\d|有効/);
    for(const o of options(v))assert.doesNotMatch(JSON.stringify(o),/<t:|<@/);
    if(n){
      assert.equal(v.embeds[0].description.split('\n').length,n);
      const before=await snapshot(f),posts=structuredClone(f.posts);
      const detail=await choose(f,'v1:b:list:pick',options(v)[0].value);check(detail);assert.match(messageText(detail),/-# ID: R-\d+$/);
      assert.deepEqual(await snapshot(f),before);assert.deepEqual(f.posts,posts);
    }
    if(count===11){const second=await press(f,v,'次のページ');assert.equal(second.embeds[0].title,'定期支払い（2/2ページ）');assert.equal(options(second).length,1);assert.equal(button(second,'次のページ'),undefined);}
  }
  const created=f.posts[0];assert.equal(created.embeds[0].title,'定期支払い：家賃1　1,000円');assert.equal(created.embeds[0].color,0x3B82F6);assert.equal(created.content,'');assert.deepEqual(created.allowed_mentions,{parse:[]});assert.doesNotMatch(messageText(created),/R-\d/);
});

test('設定詳細と請求回一覧のSelectは請求回と関連明細へ遷移し業務データと公開投稿を変えない',async t=>{
  const f=await fixture(t);await create(f);await tick(f,'2027-04-25T09:00:00Z');
  const ready=await act(f,'v1:b:register:1:2026-11');
  const confirmation=await f.fill(ready,{amount:'1200'});await press(f,confirmation.screen,'この内容で登録');
  const detail=await act(f,'v1:b:detail:1');check(detail);assert.equal(detail.embeds[0].title,'電気代');assert.match(messageText(detail),/-# ID: R-1$/);
  const choices=options(detail);assert.equal(choices.length,6);
  const before=await snapshot(f),posts=structuredClone(f.posts);
  for(const o of choices){
    assert.doesNotMatch(JSON.stringify(o),/<t:|<@|R-\d|E-\d/);
    const selected=await choose(f,'v1:b:detail:pick',o.value);check(selected);
    assert.match(messageText(selected),o.value.startsWith('v1:e:')?/-# ID: E-1 ・/ : /-# ID: R-1$/);
  }
  const list=await press(f,detail,'請求回を見る');check(list);assert.equal(list.embeds[0].title,'電気代の請求回（1/2ページ）');assert.equal(options(list).length,5);
  const selected=await choose(f,'v1:b:occurrences:pick',options(list)[0].value);check(selected);assert.equal(selected.embeds[0].title,'電気代（2027年4月分）');
  const second=await press(f,list,'次のページ');assert.equal(second.embeds[0].title,'電気代の請求回（2/2ページ）');assert.equal(options(second).length,1);
  assert.deepEqual(await snapshot(f),before);assert.deepEqual(f.posts,posts);
});

test('三種の定期Selectは破壊的操作と他メニューと不正な値を400で拒みDBもDiscordも変えない',async t=>{
  const f=await fixture(t);await create(f);await tick(f,'2026-11-25T09:00:00Z');
  const ids=['v1:b:list:pick','v1:b:detail:pick','v1:b:occurrences:pick'];
  const destructive=['create','end_confirm','skipconfirm','discard','end','register','skip','skipdetail','o','amountopen','amountsubmit','resume','schedule','people'];
  const badRoutes=[...destructive.map(a=>`v1:b:${a}:AAAAAAAAAAAAAAAAAAAAAA`),'v1:r:change:record:cancel','v1:n:account','v1:b:new','v1:b:fixed','v1:b:variable','v1:e:balances','v1:t:detail:T-AAAAAAAAAAAAAAAAAAAAAA:0',
    'v1:b:detail:0','v1:b:detail:01','v1:b:detail:-1','v1:b:detail:+1','v1:b:detail:１','v1:b:detail:18446744073709551616','v1:b:detail:1:0',
    'v1:b:occurrence:01:2026-11','v1:b:occurrence:0:2026-11','v1:b:occurrence:18446744073709551616:2026-11','v1:b:occurrence:1:2026-1','v1:b:occurrence:1:2026-00','v1:b:occurrence:1:2026-13','v1:b:occurrence:1:0000-11','v1:b:occurrence:1:2026-１１','v1:b:occurrence:1:2026-11:1',
    'v1:e:detail:','v1:e:detail:record:1','v1:e:detail:a/b','v1:e:detail:日本語','v1:e:detail:'+ 'a'.repeat(257),'','x'];
  const cases=ids.flatMap(id=>[...badRoutes.map(route=>[id,[route]]),...[[],[null],[true],[1],[{}],['a','b'],undefined,null,'bad',{}].map(values=>[id,values])]);
  cases.push(['v1:b:detail:pick',['v1:b:detail:1']],['v1:b:detail:pick',['v1:b:occurrence:1:2026-11','v1:e:detail:record']],['v1:b:list:pick',['v1:b:occurrence:1:2026-11']],['v1:b:list:pick',['v1:e:detail:record']],['v1:b:occurrences:pick',['v1:b:detail:1']],['v1:b:occurrences:pick',['v1:e:detail:record']]);
  for(const id of [null,1,{},[],'','v1:b:list:pick:extra','v1:b:detail:pick:extra','v1:b:occurrences:pick:extra','v1:b:unknown:pick','v1:e:history:pick','v1:t:list:pick'])cases.push([id,['v1:b:detail:1']]);
  const before=await snapshot(f),posts=structuredClone(f.posts),messages=structuredClone([...f.messages]),requests=f.requests.length,edits=structuredClone([...f.edits]);
  for(const [id,values] of cases){const r=await fetch(f.url,signed(JSON.stringify(pick(id,values))));assert.equal(r.status,400,JSON.stringify([id,values,await r.text()]));}
  assert.deepEqual(await snapshot(f),before);assert.deepEqual(f.posts,posts);assert.deepEqual([...f.messages],messages);assert.deepEqual([...f.edits],edits);assert.equal(f.requests.length,requests);
});

test('L05はEmbed外の支払者だけに通知し登録後は緑のEmbedに更新して通知先とボタンを消す',async t=>{
  const f=await fixture(t);await create(f);await tick(f,'2026-11-25T09:00:00Z');
  const request=f.posts[1];assert.equal(request.content,`<@${actor}>`);assert.deepEqual(request.allowed_mentions,{parse:[],users:[actor]});assert.equal(request.embeds[0].color,0x3B82F6);assert.equal(request.embeds[0].title,'金額の登録をお願いします：電気代');assert.doesNotMatch(request.embeds[0].description,/R-\d|<@/);assert.equal(request.components[0].components[0].style,1);assert.equal(request.components[0].components[1].style,2);
  const ready=await act(f,'v1:b:register:1:2026-11');const confirmation=await f.fill(ready,{amount:'1200'});await press(f,confirmation.screen,'この内容で登録');
  const row=(await table(f,'billing_requests'))[0];const patch=f.edits.get(`/api/v10/channels/${accounting}/messages/${row.message_id}`);check(patch);
  assert.equal(patch.embeds[0].title,'✅ 電気代（2026年11月分）');assert.equal(patch.embeds[0].color,0x22C55E);assert.match(patch.embeds[0].description,/金額：1,200円\n登録した人：/);assert.doesNotMatch(messageText(patch),/R-\d/);assert.equal(patch.content,'');assert.deepEqual(patch.components,[]);
});

test('L05を請求なしにすると灰色のEmbedに更新し通知先とボタンを消す',async t=>{
  const f=await fixture(t);await create(f);await tick(f,'2026-11-25T09:00:00Z');
  const confirmation=await act(f,'v1:b:skip:1:2026-11');check(confirmation);assert.equal(confirmation.embeds[0].color,0xF59E0B);assert.deepEqual(confirmation.components.map(r=>r.components.map(c=>c.style)),[[4],[2]]);
  const result=await press(f,confirmation,'請求なしにする');assert.equal(result.content,'✅ 今回は請求なしにしました');assert.deepEqual(result.embeds,[]);
  const row=(await table(f,'billing_requests'))[0];const patch=f.edits.get(`/api/v10/channels/${accounting}/messages/${row.message_id}`);check(patch);assert.equal(patch.embeds[0].title,'電気代（2026年11月分）');assert.equal(patch.embeds[0].color,0x94A3B8);assert.match(patch.embeds[0].description,/今回は請求なし/);assert.equal(patch.content,'');assert.deepEqual(patch.components,[]);
});

test('下書き選択と終了確認と終了境界後の案内とエラーを役割別の色で示す',async t=>{
  const f=await fixture(t);
  const schedule=await f.fill(await act(f,'v1:b:variable'),{title:'電気代',interval:'1',first_month:'2026-11',first_run:'2026-11-25'});
  const choice=await act(f,'v1:b:new');check(choice);assert.equal(choice.embeds[0].title,'入力途中の下書きがあります');assert.equal(choice.embeds[0].color,0xF59E0B);assert.deepEqual(choice.components.map(r=>r.components.map(c=>c.style)),[[1],[4]]);
  const discarded=await press(f,choice,'下書きを破棄');check(discarded);assert.equal(discarded.embeds.length,0);
  await create(f);await tick(f,'2026-12-25T09:00:00Z');
  const confirmation=await f.fill(await act(f,'v1:b:end:1'),{last_month:'2026-11'});check(confirmation.screen);assert.equal(confirmation.screen.embeds[0].title,'⚠️ 定期支払いの終了確認');assert.equal(confirmation.screen.embeds[0].color,0xEF4444);assert.deepEqual(confirmation.screen.components.map(r=>r.components.map(c=>c.style)),[[4],[2]]);
  const result=await press(f,confirmation.screen,'この対象月までで終了');assert.equal(result.content,'✅ 定期支払いを終了しました');assert.deepEqual(result.embeds,[]);
  const detail=await act(f,'v1:b:detail:1');check(detail);assert.equal(detail.embeds[0].color,0x94A3B8);assert.equal(button(detail,'終了する'),undefined);
  const occurrence=await act(f,'v1:b:occurrence:1:2026-12');check(occurrence);assert.equal(button(occurrence,'金額を登録'),undefined);assert.ok(button(occurrence,'今回は請求なし'));
  const blocked=await act(f,'v1:b:register:1:2026-12');check(blocked);assert.equal(blocked.embeds[0].color,0xF59E0B);assert.match(messageText(blocked),/終了しています/);
  const error=await act(f,'v1:b:detail:999');check(error);assert.equal(error.embeds[0].color,0xEF4444);
});
