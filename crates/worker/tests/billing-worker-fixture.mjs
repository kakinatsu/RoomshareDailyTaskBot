import assert from 'node:assert/strict';
import {generateKeyPairSync, sign} from 'node:crypto';
import {readdirSync, readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {storedEvents,activeState} from './accounting-fixture.mjs';
import {setTimeout as delay} from 'node:timers/promises';
import {messageText} from './worker-fixture.mjs';
const require = createRequire(import.meta.resolve('wrangler'));
const {Miniflare, Response: MockResponse, convertV4MiniflareOptions} = require('miniflare');
const path = p => fileURLToPath(new URL(p, new URL('../', import.meta.url)));
const {privateKey, publicKey} = generateKeyPairSync('ed25519');
const key = Buffer.from(publicKey.export({format:'jwk'}).x,'base64url').toString('hex');
const app='100000000000000001', guild='100000000000000002', actor='100000000000000003', channel='100000000000000004', accounting='100000000000000005';
let serial=100000000000000010n;
const button = (screen,label) => screen.components.flatMap(r=>r.components).find(c=>c.label===label || c.label?.endsWith(` ${label}`))?.custom_id;
function envelope(type,data,extra={}) {
  return {id:String(serial++),type,application_id:app,guild_id:guild,channel_id:channel,member:{user:{id:actor}},token:`test_${serial}`,data,...extra};
}
const owned={id:'100000000000000006',application_id:app,flags:64,author:{bot:true,id:app},interaction_metadata:{user:{id:actor}}};
/** 試験の設定の、初回の予定日より前。作った直後に回が処理されないようにする。 */
const BEFORE_FIRST_RUN='2025-01-01T00:00:00Z';
function signed(body,timestamp=String(Math.floor(Date.now()/1000))) {
  return {method:'POST',body,headers:{'X-Signature-Timestamp':timestamp,'X-Signature-Ed25519':sign(null,Buffer.from(timestamp+body),privateKey).toString('hex')}};
}
async function fixture(t,bindings={}) {
  const requests=[],edits=new Map(),posts=[],messages=new Map(),fault={},clock={},profiles=new Map();let messageSerial=400000000000000000n;
  const mf=new Miniflare(convertV4MiniflareOptions({
    modulesRoot:path('.'),modules:[{type:'ESModule',path:path('tests/billing-entry.mjs')},{type:'ESModule',path:path('entry.mjs')},{type:'ESModule',path:path('random.mjs')},{type:'ESModule',path:path('build/worker.js')},{type:'CompiledWasm',path:path('build/worker_bg.wasm')},
      ...readdirSync(path('build/snippets'),{recursive:true}).filter(f=>f.endsWith('.js')).map(f=>({type:'ESModule',path:join(path('build/snippets'),f)}))],
    compatibilityDate:'2026-11-04',host:'127.0.0.1',d1Databases:['DB'],
    bindings:{DISCORD_PUBLIC_KEY:key,DISCORD_APPLICATION_ID:app,DISCORD_GUILD_ID:guild,ACCOUNTING_CHANNEL_ID:accounting,DISCORD_BOT_TOKEN:'test-only',FORM_SESSION_TTL_MS:'600000',TEST_SKIP_ACCOUNTING_GUARD:process.env.ISSUE119_SKIP_GUARD??'',...bindings},
    outboundService:async request=>{
      const url=new URL(request.url);
      assert.equal(url.origin,'https://discord.com');
      requests.push({method:request.method,path:url.pathname});
      if(request.method==='PATCH') {
        const payload=await request.json();
        if(url.pathname.startsWith('/api/v10/channels/') && fault.beforeRequestEdit)await fault.beforeRequestEdit(payload);
        edits.set(url.pathname,payload);
        if(url.pathname.startsWith('/api/v10/channels/') && fault.requestEditResponse !== undefined)
          return new MockResponse(JSON.stringify(fault.requestEditResponse),{status:fault.requestEditStatus??200});
        return new MockResponse('{}',{status:url.pathname.startsWith('/api/v10/channels/')?(fault.requestEditStatus??200):200});
      }
      if(request.method==='POST') {
        if(fault.noAnswer){await delay(2500);return new MockResponse('{}',{status:504});}
        const {nonce,enforce_nonce,...payload}=await request.json();
        assert.ok(enforce_nonce && nonce.length<=25);
        // 同じ nonce なら、Discord は新しく投稿せずに前の投稿を返す。
        const existing=[...messages.values()].find(m=>m.nonce===nonce);
        if(existing)return new MockResponse(JSON.stringify(existing));
        posts.push(payload);
        const status=fault.postStatus??(bindings.POST_STATUS?Number(bindings.POST_STATUS):200);
        if(fault.postResponse !== undefined)return new MockResponse(JSON.stringify(fault.postResponse),{status});
        if(status!==200)return new MockResponse('{}',{status});
        const m={...payload,nonce,id:fault.messageId??String(messageSerial++),author:{id:app,bot:true}};messages.set(m.id,m);
        if(fault.postReplyDelayMs)await new Promise(done=>setTimeout(done,fault.postReplyDelayMs));
        return new MockResponse(JSON.stringify(m));
      }
      if(url.pathname===`/api/v10/channels/${accounting}/messages`)return new MockResponse(JSON.stringify([...messages.values()].reverse()));
      if(url.pathname.startsWith(`/api/v10/channels/${accounting}/messages/`)) {
        if(fault.getStatus)return new MockResponse('{}',{status:fault.getStatus});
        const m=messages.get(url.pathname.split('/').at(-1));return new MockResponse(JSON.stringify(m??{}),{status:m?200:404});
      }
      if(url.pathname===`/api/v10/channels/${accounting}`) return new MockResponse(JSON.stringify({type:0,guild_id:guild,permission_overwrites:[]}));
      if(url.pathname===`/api/v10/guilds/${guild}/members/${app}`) return new MockResponse(JSON.stringify({user:{id:app},roles:[]}));
      if(url.pathname.startsWith(`/api/v10/guilds/${guild}/members/`) && profiles.has(url.pathname.split('/').at(-1))) return new MockResponse(JSON.stringify(profiles.get(url.pathname.split('/').at(-1))));
      if(url.pathname===`/api/v10/guilds/${guild}/roles`) return new MockResponse(JSON.stringify([{id:guild,permissions:bindings.DENY_POST?'0':'68608'}]));
      return new MockResponse('{}',{status:404});
    }
  }));
  t.after(()=>mf.dispose());
  const db=await mf.getD1Database('DB');
  for(const migration of readdirSync(path('../persistence/migrations')).filter(f=>f.endsWith('.sql')).sort())
    await db.batch(readFileSync(path('../persistence/migrations/'+migration),'utf8').trim().split(/\r?\n\r?\n/).map(s=>db.prepare(s)));
  await db.batch([1,2,3].map(i=>db.prepare('INSERT INTO accounting_members VALUES(?,?,?,?,1)').bind(guild,i,`利用者${i}`,i===1?actor:`10000000000000000${i+6}`)));
  const url=new URL('/interactions',await mf.ready);
  async function call(event) {
    const r=await fetch(url,signed(JSON.stringify(event),String(Math.floor((clock.at??Date.now())/1000)))); assert.equal(r.status,200,await r.clone().text());
    const parsed=await r.json();
    return parsed;
  }
  async function setClock(time) {
    clock.time=time;clock.at=time&&Date.parse(time);
    await (await mf.getWorker()).fetch('http://test/__test/clock',{method:'POST',body:JSON.stringify(clock)});
  }
  /** Worker の時計を `time` にして `action` を行う。 */
  async function at(time,action) {
    const before=clock.time;
    await setClock(time);
    try{return await action();}finally{await setClock(before);}
  }
  async function click(id,extra={}) { return call(envelope(3,{component_type:2,custom_id:id},{message:owned,...extra})); }
  async function settled(event) {
    const key=`/api/v10/webhooks/${app}/${event.token}/messages/@original`;
    edits.delete(key);
    const r=await call(event);
    for(let n=0;n<300;n++) { if(edits.has(key)) return {response:r,screen:edits.get(key)}; await delay(20); }
    throw Error(`No edit: ${JSON.stringify(r)}`);
  }
  async function prepare(extra={}) {
    const event=envelope(3,{component_type:2,custom_id:'v1:r:new'},{message:owned,...extra});
    const r=await settled(event); assert.equal(r.response.type,4); assert.match(messageText(r.response.data),/⏳ 準備中\.\.\./);
    return r.screen;
  }
  async function fill(screen,values={},label,extra={}) {
    const id=label?button(screen,label):['入力フォームを開く','予定を入力','分担を入力','比率を入力','個別金額を入力','終了月を入力'].map(l=>button(screen,l)).find(Boolean);
    const opened=await click(id,extra); assert.equal(opened.type,9);
    const fields=opened.data.components.map(f=>{
      const c=f.component;
      return {type:18,component:{type:c.type,custom_id:c.custom_id,...(c.type===4?{value:values[c.custom_id]??c.value??(c.custom_id==='title'?'牛乳':c.custom_id==='amount'?'1000':'')}:{values:values[c.custom_id]??c.options.filter(o=>o.default).map(o=>o.value)})}};
    });
    const event=envelope(5,{custom_id:opened.data.custom_id,components:fields},{message:owned,...extra});
    return {event,opened,...await settled(event)};
  }
  async function active(who=actor) {return activeState(db,guild,who);}
  async function events(){return storedEvents(db,guild);}
  async function state() {
    const r=await active();if(!r)return null;
    const result={...JSON.parse(r.body),receipts:{},confirmations:{},discarded:{}};
    for(const row of (await db.prepare('SELECT id,status FROM accounting_confirmations WHERE guild=? AND actor=?').bind(guild,actor).all()).results) result.confirmations[row.id]={status:row.status};
    for(const row of await events())if(row.actor===actor && row.record) {const r=JSON.parse(row.body);result.receipts[r.confirmation]=r;}
    for(const row of (await db.prepare("SELECT request,replaced_draft_id,replaced_revision FROM draft_requests WHERE guild=? AND actor=? AND kind='discard'").bind(guild,actor).all()).results) result.discarded[row.request]={draft_id:row.replaced_draft_id,revision:row.replaced_revision};
    return result;
  }
  return {mf,db,url,requests,edits,posts,messages,fault,at,profiles,call,click,settled,prepare,fill,state,active,events};
}

export {BEFORE_FIRST_RUN,fixture,envelope,signed,button,owned,app,guild,actor,channel,accounting};
