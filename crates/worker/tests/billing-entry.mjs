import worker from '../entry.mjs';
const SystemDate=Date;let scheduledClock,requestClock;
globalThis.Date=class extends SystemDate{
 constructor(...args){super(...(args.length?args:(scheduledClock??requestClock)===undefined?[]:[scheduledClock??requestClock]));}
 static now(){return scheduledClock??requestClock??SystemDate.now();}
};
let arrivals=0,faulted=false,settings={},executed=[];
let variableArrivals=0,variableWinnerCommitted=false;
async function waitForVariableRace(condition){
 const deadline=SystemDate.now()+5000;
 while(!condition()){
  if(SystemDate.now()>deadline)throw Error('Test-only variable billing race timed out');
  await new Promise(resolve=>setTimeout(resolve,1));
 }
}
function database(env){
  const original=env.DB,queries=new WeakMap();
  const db=new Proxy(original,{get(target,key){
   if(key==='prepare')return sql=>{
    const wrap=s=>new Proxy(s,{get(t,k){if(k==='bind')return(...args)=>{const b=wrap(t.bind(...args));queries.set(b,{sql,args});return b;};const v=Reflect.get(t,k,t);if(['first','all','run','raw'].includes(k))return(...args)=>{executed.push(sql);return v.apply(t,args);};return typeof v==='function'?v.bind(t):v;}});
    const s=wrap(target.prepare(sql));queries.set(s,{sql,args:[]});return s;
   };
   if(key==='batch')return async batch=>{
    const entries=batch.map(s=>queries.get(s));
    executed.push(...entries.map(e=>e?.sql));
    const duplicate=entries.find(e=>e?.sql.startsWith(env.TEST_BILLING_DUPLICATE==='end'?'INSERT INTO billing_rule_endings':'INSERT INTO draft_requests'));
    if(env.TEST_BILLING_DUPLICATE && duplicate && !faulted){
     faulted=true;await target.batch(batch);
    }
    const submission=entries.find(e=>e?.sql.startsWith('INSERT INTO billing_submissions'));
    if(env.TEST_BILLING_DRAFT_FAILURE==='reply' && submission && !faulted){
     faulted=true;await target.batch(batch);throw Error('Test-only billing draft reply lost');
    }
    const create=entries.find(e=>e?.sql.startsWith('INSERT INTO billing_rules'));
    if(env.TEST_BILLING_ROSTER_RACE && create && !faulted){
     faulted=true;
     await target.prepare("INSERT INTO accounting_member_changes(guild,request,roster_version,member_no,kind,actor,at) VALUES(?,'injected-roster',1,1,'leave',?,0)").bind(create.args[0],create.args[5]).run();
    }
    const registration=entries.find(e=>e?.sql.startsWith('INSERT INTO billing_occurrence_records'));
    const skip=entries.find(e=>e?.sql.startsWith('INSERT INTO billing_skips'));
    const variable=skip??(registration&&!entries.some(e=>e?.sql.startsWith('INSERT INTO billing_occurrences'))?registration:undefined);
    if(variable && env.TEST_VARIABLE_RACE){
     const kind=skip?'skip':'register';
     await target.prepare('CREATE TABLE IF NOT EXISTS test_variable_race(kind TEXT,phase TEXT)').run();
     const record=phase=>target.prepare('INSERT INTO test_variable_race VALUES(?,?)').bind(kind,phase).run();
     await record('ready');variableArrivals++;
     await waitForVariableRace(()=>variableArrivals===2);
     if(kind!==env.TEST_VARIABLE_RACE)await waitForVariableRace(()=>variableWinnerCommitted);
     try{
      const result=await target.batch(batch);
      await record('committed');
      if(kind===env.TEST_VARIABLE_RACE)variableWinnerCommitted=true;
      return result;
     }catch(error){await record('rejected');throw error;}
    }
    if(variable && !faulted && env.TEST_VARIABLE_FAILURE) {
     faulted=true;
     if(env.TEST_VARIABLE_FAILURE==='middle')return target.batch([...batch,target.prepare("INSERT INTO ledger_records VALUES('fault','fault','invalid',0)")]);
     if(env.TEST_VARIABLE_FAILURE==='reply'){await target.batch(batch);throw Error('Test-only variable billing reply lost');}
     if(env.TEST_VARIABLE_FAILURE==='end')await target.prepare('INSERT INTO billing_rule_endings VALUES(?,?,?,?,?,?)').bind(variable.args[0],variable.args[1],'2026-11','100000000000000003',Date.now(),'injected-ending').run();
    }
    const occurrence=entries.find(e=>e?.sql.startsWith('INSERT INTO billing_occurrences'));
    if(env.TEST_BILLING_AUTO_RENAME && occurrence && !faulted){
     faulted=true;
     await target.batch([
      target.prepare("UPDATE accounting_members SET name='保存直前の新名' WHERE guild=? AND member_no=1").bind(occurrence.args[0]),
      target.prepare("INSERT INTO accounting_member_changes(guild,request,roster_version,member_no,kind,actor,old_name,new_name,at) VALUES(?,'injected-rename',1,1,'rename','100000000000000003','利用者1','保存直前の新名',0)").bind(occurrence.args[0])
     ]);
    }
    if(env.TEST_BILLING_BARRIER && occurrence){
     arrivals++;
     await target.prepare('CREATE TABLE IF NOT EXISTS test_billing_barrier(arrival INTEGER)').run();
     await target.prepare('INSERT INTO test_billing_barrier VALUES(?)').bind(arrivals).run();
     while(arrivals<2)await new Promise(resolve=>setTimeout(resolve,1));
    }
    if(occurrence && !faulted && env.TEST_BILLING_FAILURE){
     faulted=true;
     if(env.TEST_BILLING_FAILURE==='middle')return target.batch([...batch.slice(0,4),target.prepare("INSERT INTO ledger_records VALUES('fault','fault','invalid',0)"),...batch.slice(4)]);
     if(env.TEST_BILLING_FAILURE==='reply'){await target.batch(batch);throw Error('Test-only billing reply lost');}
     if(env.TEST_BILLING_FAILURE==='number'){
      const rival=entries.map(e=>{
       const args=e.args.map(v=>typeof v==='string'?v.replace('billing:1:','billing:2:').replace('billing_1_','billing_2_'):v);
       if(e.sql.includes('billing_occurrences') || e.sql.includes('billing_occurrence_records'))args[1]=2;
       return target.prepare(e.sql).bind(...args);
      });
      await target.batch(rival);
     }
    }
    if(occurrence && env.TEST_BILLING_ENDING_RACE && occurrence.args[2]>env.TEST_BILLING_ENDING_RACE && !faulted){
     faulted=true;
     await target.prepare('INSERT INTO billing_rule_endings VALUES(?,?,?,?,?,?)').bind(occurrence.args[0],occurrence.args[1],env.TEST_BILLING_ENDING_RACE,'100000000000000003',occurrence.args[3],'injected-ending').run();
    }
    return target.batch(batch);
   };
   return Reflect.get(target,key,target);
  }});
  return db;
}
function configured(env){
 const applied={...env,...settings};if(settings.DISCORD_BOT_TOKEN===null)delete applied.DISCORD_BOT_TOKEN;
 return applied;
}
export default {
 async fetch(request,env,ctx){
  const path=new URL(request.url).pathname;
  if(path==='/__test/settings'){settings=await request.json();return Response.json({});}
  if(path==='/__test/clock'){requestClock=(await request.json()).at;return Response.json({});}
  if(path==='/__test/queries'){const result=executed;executed=[];return Response.json(result);}
  return worker.fetch(request,{...configured(env),DB:database(env)},ctx);
 },
 async scheduled(event,env,ctx){
  scheduledClock=event.scheduledTime;try{return await worker.scheduled(event,{...configured(env),DB:database(env)},ctx);}finally{scheduledClock=undefined;}
 }
};
