import assert from 'node:assert/strict';
import test from 'node:test';
import {fixture,envelope,button,owned,app,actor,guild} from './worker-fixture.mjs';

const operation='100000000000000099';
const base=`/api/v10/channels/${operation}/messages`;
const bot=id=>({id,author:{bot:true,id:app}});
const menuMessage=id=>({...bot(id),components:[{type:1,components:[{type:2,custom_id:'v1:t:menu',label:'旧タスク'}]}]});
const pin=(message,pinned_at='2026-11-28T00:00:00.000Z')=>({message,pinned_at});
const repair=(options=[])=>envelope(2,{name:'config-repair',options});
const screen=content=>({content,embeds:[],components:[],allowed_mentions:{parse:[]}});
async function setup(t,{pins=[],pages,failures={},bindings={},rolePermissions='68608',overwrites=[],discord}={}) {
  const calls=[],messages=new Map([...pins,...(pages??[]).flatMap(p=>p.items??[])].map(p=>[p.message.id,p.message]));
  let serial=500000000000000000n,page=0;
  const f=await fixture(t,{OPERATION_CHANNEL_ID:operation,...bindings},{discord:async(request,Response)=>{
    const url=new URL(request.url);
    const intercepted=await discord?.(request,Response);
    if(intercepted)return intercepted;
    const permissionStatus=failures[`${request.method} ${url.pathname}`];
    if(!url.pathname.startsWith(base)&&permissionStatus)return new Response('{}',{status:permissionStatus});
    if(url.pathname===`/api/v10/channels/${operation}`)return new Response(JSON.stringify({type:0,guild_id:guild,permission_overwrites:overwrites}));
    if(url.pathname===`/api/v10/guilds/${guild}/roles`)return new Response(JSON.stringify([{id:guild,permissions:rolePermissions}]));
    if(!url.pathname.startsWith(base))return;
    const raw=await request.text();
    const body=raw?JSON.parse(raw):null;
    calls.push({method:request.method,path:url.pathname,query:url.search,body});
    const status=failures[`${request.method} ${url.pathname}`];
    if(status)return new Response('{}',{status});
    if(request.method==='GET')return new Response(JSON.stringify(pages?.[page++]??{items:(BigInt(rolePermissions)&65536n)?pins:[],has_more:false}));
    if(request.method==='PATCH'){
      const id=url.pathname.split('/').at(-1),m=messages.get(id);
      Object.assign(m,body);
      return new Response(JSON.stringify(m));
    }
    if(request.method==='POST'){
      const m={...body,...bot(String(serial++))};messages.set(m.id,m);
      return new Response(JSON.stringify(m));
    }
    if(request.method==='PUT'){
      pins.push(pin(messages.get(url.pathname.split('/').at(-1))));
      return new Response(null,{status:204});
    }
    if(request.method==='DELETE'){
      const id=url.pathname.split('/').at(-1);
      const index=pins.findIndex(p=>p.message.id===id);
      if(index>=0)pins.splice(index,1);
      if(!url.pathname.includes('/pins/'))messages.delete(id);
      return new Response(null,{status:204});
    }
    return new Response('{}');
  }});
  return {...f,calls,pins,operationMessages:messages};
}
const actions=f=>f.calls.map(({method,path})=>`${method} ${path}`);

for(const options of [[],[{name:'target',type:3,value:'menu'}]])test(`ピン0件なら共通メニューを公開投稿してピン留めする target=${JSON.stringify(options)}`,async t=>{
  const f=await setup(t);
  const menu=await f.call(envelope(2,{name:'menu'}));delete menu.data.flags;
  const result=await f.settled(repair(options));
  assert.deepEqual(result,{response:{type:5,data:{flags:64}},screen:screen('共通メニューを新しく出しました。外して消した投稿：0件。')});
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`]);
  assert.deepEqual(f.calls[1].body,menu.data);
  assert.deepEqual(await f.events(),[]);
  assert.equal(await f.active(),null);
});

test('ピン1件なら古い埋め込みを消してテキストメニューと添付削除を毎回PATCHする',async t=>{
  const original={...menuMessage('99'),content:'古いメニュー',embeds:[{description:'未完了3件'}],attachments:[{id:'123',filename:'old.txt'}]};
  const f=await setup(t,{pins:[pin(original)]});
  const menu=await f.call(envelope(2,{name:'menu'}));delete menu.data.flags;
  for(let n=0;n<2;n++){
    assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを書き直しました。外して消した投稿：0件。'));
    assert.deepEqual(f.operationMessages.get('99'),{...bot('99'),...menu.data,attachments:[]});
  }
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`PATCH ${base}/99`,`GET ${base}/pins`,`PATCH ${base}/99`]);
  assert.deepEqual(f.calls[1].body,{...menu.data,attachments:[]});
  assert.equal(f.calls[1].body.content,'### 共通メニュー');
  assert.deepEqual(f.calls[1].body.embeds,[]);
  assert.deepEqual(f.calls[1].body.components.flatMap(r=>r.components).map(b=>b.custom_id),['v1:t:menu','v1:n:account','v1:r:resume']);
});

test('Botのメニューピン3件は数値IDが最大の1件を残し一般案内と人と他Botには触れない',async t=>{
  const untouched=[{...bot('400'),content:'Botの一般案内'},{...menuMessage('200'),author:{bot:false,id:app},application_id:app},{...menuMessage('300'),author:{bot:true,id:'other'}}];
  const before=structuredClone(untouched);
  const f=await setup(t,{pins:[pin({...menuMessage('99'),application_id:'other',content:'v0.9'}),pin({...menuMessage('100'),author:{bot:true,id:'other'},application_id:app}),pin(menuMessage('9')),...untouched.map(m=>pin(m))]});
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを書き直しました。外して消した投稿：2件。'));
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`PATCH ${base}/100`,`DELETE ${base}/9`,`DELETE ${base}/99`]);
  assert.deepEqual(before.map(m=>f.operationMessages.get(m.id)),before);
  assert.deepEqual(f.pins.map(p=>p.message.id),['100',...before.map(m=>m.id)]);
});

test('重複投稿の削除で404なら既に無いものとして進める',async t=>{
  const f=await setup(t,{pins:[pin(menuMessage('9')),pin(menuMessage('99'))],failures:{[`DELETE ${base}/9`]:404}});
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを書き直しました。外して消した投稿：1件。'));
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`PATCH ${base}/99`,`DELETE ${base}/9`]);
});

test('重複の削除が500ならピンを残し再実行で見つけて削除する',async t=>{
  const failures={[`DELETE ${base}/9`]:500};
  const f=await setup(t,{pins:[pin(menuMessage('9')),pin(menuMessage('99'))],failures});
  assert.deepEqual((await f.settled(repair())).screen,screen('削除で失敗しました。もう一度 /config-repair を試してください。'));
  assert.deepEqual(f.pins.map(p=>p.message.id),['9','99']);
  assert.deepEqual([...f.operationMessages.keys()],['9','99']);
  delete failures[`DELETE ${base}/9`];
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを書き直しました。外して消した投稿：1件。'));
  assert.deepEqual(f.pins.map(p=>p.message.id),['99']);
  assert.deepEqual([...f.operationMessages.keys()],['99']);
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`PATCH ${base}/99`,`DELETE ${base}/9`,`GET ${base}/pins`,`PATCH ${base}/99`,`DELETE ${base}/9`]);
});

for(const {name,rolePermissions,overwrites} of [
  {name:'送信はできるが履歴参照がない',rolePermissions:'3072',overwrites:[]},
  {name:'チャンネルで履歴参照を拒否',rolePermissions:'68608',overwrites:[{id:guild,type:0,allow:'0',deny:'65536'}]},
  {name:'履歴参照はあるが閲覧がない',rolePermissions:'67584',overwrites:[]},
])test(`${name}ならピン一覧を読まず投稿も変更しない`,async t=>{
  const original=menuMessage('99'),before=structuredClone(original);
  const f=await setup(t,{pins:[pin(original)],rolePermissions,overwrites});
  assert.deepEqual((await f.settled(repair())).screen,screen('履歴参照権限の確認で失敗しました。Botの権限が足りません。'));
  assert.deepEqual(actions(f),[]);
  assert.deepEqual([...f.operationMessages.values()],[before]);
  assert.deepEqual(f.pins,[pin(before)]);
});

test('操作チャンネルの履歴参照権限を確かめてからピン一覧を読む',async t=>{
  const f=await setup(t);
  await f.settled(repair());
  assert.deepEqual(f.requests.slice(0,4),[
    {method:'GET',path:`/api/v10/channels/${operation}`},
    {method:'GET',path:`/api/v10/guilds/${guild}/members/${app}`},
    {method:'GET',path:`/api/v10/guilds/${guild}/roles`},
    {method:'GET',path:`${base}/pins`},
  ]);
});

for(const path of [`/api/v10/channels/${operation}`,`/api/v10/guilds/${guild}/members/${app}`,`/api/v10/guilds/${guild}/roles`])for(const [status,reason] of [[403,'Botの権限が足りません。'],[500,'もう一度 /config-repair を試してください。']])test(`権限確認の ${path} がHTTP ${status}ならピン一覧を読まない`,async t=>{
  const f=await setup(t,{failures:{[`GET ${path}`]:status}});
  assert.deepEqual((await f.settled(repair())).screen,screen(`履歴参照権限の確認で失敗しました。${reason}`));
  assert.deepEqual(actions(f),[]);
});

const permissionPaths=[`/api/v10/channels/${operation}`,`/api/v10/guilds/${guild}/members/${app}`,`/api/v10/guilds/${guild}/roles`];
for(const path of permissionPaths)for(const {name,respond,reason,expectedPaths} of [
  {name:'不正JSON',respond:(_request,Response)=>new Response('{'),reason:'Botの権限が足りません。',expectedPaths:permissionPaths},
  {name:'通信失敗',respond:()=>{throw Error('Test-only Discord failure');},reason:'もう一度 /config-repair を試してください。',expectedPaths:permissionPaths.slice(0,permissionPaths.indexOf(path)+1)},
])test(`権限確認の ${path} が${name}なら既存の案内と取得順序を保ち投稿を変更しない`,async t=>{
  const f=await setup(t,{discord:(request,Response)=>new URL(request.url).pathname===path?respond(request,Response):undefined});
  assert.deepEqual((await f.settled(repair())).screen,screen(`履歴参照権限の確認で失敗しました。${reason}`));
  assert.deepEqual(f.requests.filter(r=>r.method==='GET'),expectedPaths.map(path=>({method:'GET',path})));
  assert.deepEqual(actions(f),[]);
});

for(const id of ['v1:t:menu','v1:n:account','v1:r:resume'])test(`Botのピンにメニューボタン ${id} が1つ残っていれば修復する`,async t=>{
  const m={...bot('99'),components:[{type:1,components:[{type:2,custom_id:id,label:'古い表示'}]}]};
  const f=await setup(t,{pins:[pin(m)]});
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを書き直しました。外して消した投稿：0件。'));
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`PATCH ${base}/99`]);
});

for(const m of [bot('99'),{...menuMessage('99'),components:[{type:1,components:[{type:2,custom_id:'v1:other',label:'タスク'}]}]},{...menuMessage('99'),components:[{type:1,components:[{type:3,custom_id:'v1:t:menu'}]}]}])test(`メニューボタンのないBotのピンは残し新しいメニューを投稿する ${JSON.stringify(m)}`,async t=>{
  const before=structuredClone(m),f=await setup(t,{pins:[pin(m)]});
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを新しく出しました。外して消した投稿：0件。'));
  assert.deepEqual(f.operationMessages.get('99'),before);
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`]);
});

test('ピン留め403なら直前の投稿を削除し再実行もピン0件から投稿する',async t=>{
  const failures={[`PUT ${base}/pins/500000000000000000`]:403};
  const f=await setup(t,{failures});
  assert.deepEqual((await f.settled(repair())).screen,screen('ピン留めで失敗しました。Botの権限が足りません。'));
  assert.equal(f.operationMessages.size,0);assert.deepEqual(f.pins,[]);
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`,`DELETE ${base}/500000000000000000`]);
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを新しく出しました。外して消した投稿：0件。'));
  assert.deepEqual(f.pins.map(p=>p.message.id),['500000000000000001']);
});

for(const status of [404,500])test(`ピン失敗${status}でも直前の投稿を削除する`,async t=>{
  const f=await setup(t,{failures:{[`PUT ${base}/pins/500000000000000000`]:status}});
  assert.deepEqual((await f.settled(repair())).screen,screen('ピン留めで失敗しました。もう一度 /config-repair を試してください。'));
  assert.equal(f.operationMessages.size,0);
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`,`DELETE ${base}/500000000000000000`]);
});

test('ピン失敗後の削除が404なら手動削除の案内は出さない',async t=>{
  const f=await setup(t,{failures:{[`PUT ${base}/pins/500000000000000000`]:403,[`DELETE ${base}/500000000000000000`]:404}});
  assert.deepEqual((await f.settled(repair())).screen,screen('ピン留めで失敗しました。Botの権限が足りません。'));
});

for(const {name,pins,failure,expected} of [
  {name:'ピン一覧の取得',pins:[],failure:`GET ${base}/pins`,expected:[`GET ${base}/pins`]},
  {name:'投稿',pins:[],failure:`POST ${base}`,expected:[`GET ${base}/pins`,`POST ${base}`]},
  {name:'書き直し',pins:[pin(menuMessage('99'))],failure:`PATCH ${base}/99`,expected:[`GET ${base}/pins`,`PATCH ${base}/99`]},
  {name:'削除',pins:[pin(menuMessage('9')),pin(menuMessage('99'))],failure:`DELETE ${base}/9`,expected:[`GET ${base}/pins`,`PATCH ${base}/99`,`DELETE ${base}/9`]},
])for(const [status,reason] of [[403,'Botの権限が足りません。'],[500,'もう一度 /config-repair を試してください。']])test(`${name}のHTTP ${status}は段階を示して後続処理を止める`,async t=>{
  const f=await setup(t,{pins:structuredClone(pins),failures:{[failure]:status}});
  assert.deepEqual((await f.settled(repair())).screen,screen(`${name}で失敗しました。${reason}`));
  assert.deepEqual(actions(f),expected);
});

for(const page of [{},{items:[],has_more:true},{items:[pin(menuMessage('99'))],has_more:'false'}])test(`ピン一覧の応答が不正なら投稿を変更しない ${JSON.stringify(page)}`,async t=>{
  const f=await setup(t,{pages:[page]});
  assert.deepEqual((await f.settled(repair())).screen,screen('ピン一覧の取得で失敗しました。もう一度 /config-repair を試してください。'));
  assert.deepEqual(actions(f),[`GET ${base}/pins`]);
});

test('ページ送りのカーソルが繰り返されたら投稿を変更せず失敗する',async t=>{
  const page={items:[pin(menuMessage('99'))],has_more:true};
  const f=await setup(t,{pages:[page,page]});
  assert.deepEqual((await f.settled(repair())).screen,screen('ピン一覧の取得で失敗しました。もう一度 /config-repair を試してください。'));
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`GET ${base}/pins`]);
});

test('ピンのないBot投稿は数えず履歴を検索せず新規投稿する',async t=>{
  const f=await setup(t);f.operationMessages.set('99',bot('99'));
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを新しく出しました。外して消した投稿：0件。'));
  assert.deepEqual([...f.operationMessages.keys()],['99','500000000000000000']);
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`]);
});

test('修復の成功と失敗はD1のどのアプリ用の表にも記録を加えず変更しない',async t=>{
  const failures={},f=await setup(t,{failures});
  const tables=(await f.db.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT GLOB '_cf_*' AND name NOT GLOB 'sqlite_*' ORDER BY name").all()).results;
  const snapshot=()=>Promise.all(tables.map(async({name})=>(await f.db.prepare(`SELECT * FROM "${name.replaceAll('"','""')}" ORDER BY rowid`).all()).results));
  const before=await snapshot();
  await f.settled(repair());
  failures[`PATCH ${base}/500000000000000000`]=403;
  await f.settled(repair());
  assert.deepEqual(await snapshot(),before);
});

test('ピン失敗後の削除も失敗したときだけ投稿へのリンクで手動削除を案内する',async t=>{
  const f=await setup(t,{failures:{[`PUT ${base}/pins/500000000000000000`]:403,[`DELETE ${base}/500000000000000000`]:500}});
  const result=await f.settled(repair());
  assert.deepEqual(result.screen,screen('ピン留めで失敗しました。Botの権限が足りません。\n投稿の削除にも失敗しました。次の投稿を手で削除してください：https://discord.com/channels/100000000000000002/100000000000000099/500000000000000000'));
  assert.equal(f.operationMessages.size,1);
});

for(const value of ['', 'REPLACE_OPERATION_CHANNEL_ID','01','18446744073709551616','../messages'])test(`操作チャンネル設定が不正ならDiscordを呼ばない ${value}`,async t=>{
  const f=await setup(t,{bindings:{OPERATION_CHANNEL_ID:value}});
  assert.deepEqual(await f.call(repair()),{type:4,data:{...screen('OPERATION_CHANNEL_ID に #操作 のチャンネルIDを設定してください。'),flags:64}});
  assert.deepEqual(f.requests,[]);
});

test('未知のtargetは直せる対象全体とみなさず案内する',async t=>{
  const f=await setup(t);
  assert.deepEqual(await f.call(repair([{name:'target',type:3,value:'unknown'}])),{type:4,data:{...screen('target は「メニュー」を選ぶか、省略してください。'),flags:64}});
  assert.deepEqual(f.requests,[]);
});

test('ピン一覧の次ページも調べてから最新のBot投稿を選ぶ',async t=>{
  const f=await setup(t,{pages:[{items:[pin(menuMessage('99'))],has_more:true},{items:[pin(menuMessage('100'),'2026-11-27T00:00:00.000Z')],has_more:false}]});
  assert.deepEqual((await f.settled(repair())).screen,screen('共通メニューを書き直しました。外して消した投稿：1件。'));
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`GET ${base}/pins`,`PATCH ${base}/100`,`DELETE ${base}/99`]);
  assert.equal(new URLSearchParams(f.calls[1].query).get('before'),'2026-11-28T00:00:00.000Z');
});

for(const [command,route] of [['task','v1:t:menu'],['pay','v1:n:account']])test(`/${command} は対応するボタンと同じ本人向け画面を開く`,async t=>{
  const f=await setup(t);
  const fromButton=await f.click(route);
  assert.deepEqual(await f.call(envelope(2,{name:command})),{...fromButton,type:4,data:{...fromButton.data,flags:64}});
});

test('公開メニューのタスクと会計ボタンは押した人だけに新しい画面を開く',async t=>{
  const f=await setup(t);await f.settled(repair());
  const message={...f.calls[1].body,...bot('500000000000000000'),flags:0};
  const other='100000000000000008';
  for(const [label,command] of [['タスク','task'],['会計','pay']]){
    const actual=await f.click(button(message,label),{message,member:{user:{id:other}}});
    assert.deepEqual(actual,await f.call(envelope(2,{name:command},{member:{user:{id:other}}})));
    assert.equal(actual.type,4);assert.equal(actual.data.flags,64);
  }
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`]);
});

test('公開メニューからの下書き再開は投稿者でなく押した人の下書きを本人向けに開く',async t=>{
  const f=await setup(t);await f.fill(await f.prepare(),{title:'投稿者の下書き'});
  const other='100000000000000008',extra={member:{user:{id:other}},message:{...owned,interaction_metadata:{user:{id:other}}}};
  await f.fill(await f.prepare(extra),{title:'押した人の下書き'},'入力フォームを開く',extra);
  await f.settled(repair());
  const message={...f.calls[1].body,...bot('500000000000000000'),flags:0};
  const opened=await f.settled(envelope(3,{component_type:2,custom_id:button(message,'下書きから再開')},{...extra,message}));
  assert.equal(opened.response.type,4);assert.equal(opened.response.data.flags,64);
  const modal=await f.click(button(opened.screen,'入力フォームを開く'),extra);
  assert.equal(modal.type,9);
  assert.equal(modal.data.components.find(c=>c.component.custom_id==='title').component.value,'押した人の下書き');
  assert.equal((await f.active(actor)).actor,actor);
  assert.deepEqual(actions(f),[`GET ${base}/pins`,`POST ${base}`,`PUT ${base}/pins/500000000000000000`]);
});
