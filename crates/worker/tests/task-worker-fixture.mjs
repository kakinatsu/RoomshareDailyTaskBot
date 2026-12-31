import assert from 'node:assert/strict';
import {generateKeyPairSync,sign} from 'node:crypto';
import {readFileSync,readdirSync} from 'node:fs';
import {createRequire} from 'node:module';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {setTimeout as delay} from 'node:timers/promises';
const require=createRequire(import.meta.resolve('wrangler'));
const {Miniflare,Response:MockResponse,convertV4MiniflareOptions}=require('miniflare');
const path=p=>fileURLToPath(new URL(p,new URL('../',import.meta.url)));
const {privateKey,publicKey}=generateKeyPairSync('ed25519');
const key=Buffer.from(publicKey.export({format:'jwk'}).x,'base64url').toString('hex');
const app='100000000000000001',guild='100000000000000002',actor='100000000000000003',channel='100000000000000004',tasks='100000000000000005',other='100000000000000009';
let serial=200000000000000010n;
const owned=user=>({id:'100000000000000006',application_id:app,flags:64,author:{bot:true,id:app},interaction_metadata:{user:{id:user}}});
const buttons=screen=>screen.components.flatMap(r=>r.components);
const button=(screen,label)=>buttons(screen).find(b=>b.label===label || b.label?.endsWith(` ${label}`))?.custom_id;
function event(type,data,user=actor,extra={}){return {id:String(serial++),type,application_id:app,guild_id:guild,channel_id:channel,member:{user:{id:user}},token:`task_test_${serial}`,data,message:owned(user),...extra};}
const click=(id,user=actor,extra={})=>event(3,{component_type:2,custom_id:id},user,extra);
async function assertCurrentTasks(db){
  const rows=(await db.prepare('SELECT t.guild,t.id,t.revision,t.state,t.due,v.revision AS current_revision,v.state AS current_state,v.due AS current_due FROM tasks t LEFT JOIN task_versions v ON v.guild=t.guild AND v.task=t.id AND v.revision=t.revision ORDER BY t.guild,t.id').all()).results;
  assert.deepEqual(rows.map(r=>[r.guild,r.id,r.revision,r.state,r.due]),rows.map(r=>[r.guild,r.id,r.current_revision,r.current_state,r.current_due]));
}
async function fixture(t,bindings={},migrations=readdirSync(path('../persistence/migrations')).filter(f=>f.endsWith('.sql')).sort()){
  const edits=new Map(),messages=new Map(),requests=[],fault={},profiles=new Map();let messageSerial=300000000000000000n;
  const mf=new Miniflare(convertV4MiniflareOptions({
    modulesRoot:path('.'),modules:[{type:'ESModule',path:path('tests/instrumented-entry.mjs')},{type:'ESModule',path:path('entry.mjs')},{type:'ESModule',path:path('random.mjs')},{type:'ESModule',path:path('build/worker.js')},{type:'CompiledWasm',path:path('build/worker_bg.wasm')},...readdirSync(path('build/snippets'),{recursive:true}).filter(f=>f.endsWith('.js')).map(f=>({type:'ESModule',path:join(path('build/snippets'),f)}))],
    compatibilityDate:'2026-11-04',host:'127.0.0.1',d1Databases:['DB'],bindings:{DISCORD_PUBLIC_KEY:key,DISCORD_APPLICATION_ID:app,DISCORD_GUILD_ID:guild,TASK_CHANNEL_ID:tasks,DISCORD_BOT_TOKEN:'test-only',FORM_SESSION_TTL_MS:'600000',...bindings},
    outboundService:async request=>{
      const url=new URL(request.url);assert.equal(url.origin,'https://discord.com');
      const body=request.method==='POST'||request.method==='PATCH'?await request.json():null;
      requests.push({method:request.method,path:url.pathname,body});
      if(url.pathname.startsWith('/api/v10/webhooks/')){edits.set(url.pathname,body);return new MockResponse('{}');}
      const [,user]=url.pathname.split(`/api/v10/guilds/${guild}/members/`);
      if(user)return new MockResponse(JSON.stringify(profiles.get(user)??{}),{status:profiles.has(user)?200:404});
      assert.ok(url.pathname.startsWith(`/api/v10/channels/${tasks}/messages`));
      if(request.method==='GET')return new MockResponse(JSON.stringify([...messages.values()]),{status:fault.historyStatus??200});
      if(request.method==='POST'){
        if(fault.postStatus)return new MockResponse('{}',{status:fault.postStatus});
        if(fault.postDelay)await delay(fault.postDelay);
        const existing=[...messages.values()].find(m=>m.nonce===body.nonce);
        const m=existing??{...body,id:String(messageSerial++),author:{id:app,bot:true},flags:0};messages.set(m.id,m);
        if(fault.losePostReply){fault.losePostReply=false;return new MockResponse('{}',{status:502});}
        return new MockResponse(JSON.stringify(m));
      }
      const id=url.pathname.split('/').at(-1);
      if(request.method==='DELETE'){
        if(fault.deleteStatus)return new MockResponse('{}',{status:fault.deleteStatus});
        const had=messages.delete(id);return had?new MockResponse(null,{status:204}):new MockResponse('{}',{status:404});
      }
      if(request.method==='PATCH'){
        if(fault.patchStatus)return new MockResponse('{}',{status:fault.patchStatus});
        if(!messages.has(id))return new MockResponse('{}',{status:404});messages.set(id,{...messages.get(id),...body});return new MockResponse('{}');
      }
      throw Error(`Unexpected ${request.method} ${url}`);
    }
  }));t.after(()=>mf.dispose());
  const db=await mf.getD1Database('DB');
  for(const migration of migrations)
    await db.batch(readFileSync(path('../persistence/migrations/'+migration),'utf8').trim().split(/\r?\n\r?\n/).map(s=>db.prepare(s)));
  const url=new URL('/interactions',await mf.ready);
  async function rawCall(e){const body=JSON.stringify(e),timestamp=String(Math.floor(Date.now()/1000));return fetch(url,{method:"POST",body,headers:{"X-Signature-Timestamp":timestamp,"X-Signature-Ed25519":sign(null,Buffer.from(timestamp+body),privateKey).toString("hex")}});}
  async function call(e){const r=await rawCall(e);assert.equal(r.status,200,await r.clone().text());if(e.data.custom_id?.startsWith('v1:t:open:'))assert.equal(r.headers.get('X-Test-Session-Reads'),'1');return r.json();}
  async function settled(e, observe = () => {}){edits.delete(`/api/v10/webhooks/${app}/${e.token}/messages/@original`);const r=await call(e);observe(r);const target=`/api/v10/webhooks/${app}/${e.token}/messages/@original`;for(let n=0;n<400;n++){if(edits.has(target)){await assertCurrentTasks(db);return edits.get(target);}await delay(10);}throw Error(`No edit ${JSON.stringify(r)} ${JSON.stringify(e)}`);}
  async function prepare(id='v1:t:prepare:new',user=actor,extra={}){const e=click(id,user,extra);const r=await settled(e);assert.ok(button(r,'入力フォームを開く'),JSON.stringify(r));return r;}
  async function fill(screen,values={},user=actor){const opened=await call(click(button(screen,'入力フォームを開く'),user));assert.equal(opened.type,9,JSON.stringify(opened));const components=opened.data.components.map(l=>({type:18,component:{type:l.component.type,custom_id:l.component.custom_id,...(l.component.type===4?{value:values[l.component.custom_id]??l.component.value??(l.component.custom_id==='title'?'風呂掃除':'')}:{values:values.assignees??l.component.default_values.map(v=>v.id)})}}));const e=event(5,{custom_id:opened.data.custom_id,components},user);return {opened,event:e,screen:await settled(e)};}
  const rows=async(table)=> {
    if(table==='tasks'){
      const result=(await db.prepare('SELECT t.*,v.title,v.description,v.due,v.state,v.updated_at FROM tasks t JOIN task_versions v ON v.guild=t.guild AND v.task=t.id AND v.revision=t.revision ORDER BY t.rowid').all()).results;
      for(const row of result)row.assignees=JSON.stringify((await db.prepare('SELECT user FROM task_assignees WHERE guild=? AND task=? AND revision=? ORDER BY position').bind(row.guild,row.id,row.revision).all()).results.map(r=>r.user));
      return result;
    }
    return (await db.prepare(`SELECT * FROM ${table} ORDER BY rowid`).all()).results;
  };
  async function detail(id,user=actor){return settled(click(`v1:t:detail:${id}:0`,user));}
  async function create(values={}){return fill(await prepare(),values);}
  return {mf,db,url,profiles,fault,messages,requests,rawCall,call,settled,prepare,fill,rows,detail,create};
}

export {fixture, event, click, button, buttons, owned, app, guild, actor, channel, tasks, other, path, assertCurrentTasks};
