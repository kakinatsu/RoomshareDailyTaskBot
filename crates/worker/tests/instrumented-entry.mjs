// Local tests only. This module is never used by wrangler.toml or entry.mjs.
import worker from '../entry.mjs';
import {entropy} from '../random.mjs';
const systemBytes = entropy.bytes;
const idCalls = new Map();
let failedStore=false;
let lostDiscard=false;
let taskWriteFailed=false;
let taskRaced=false;
let taskReplayed=false;
let taskOperationSettled=false;
let taskPostIdFailed=false;
let accountingReplyLost=false;
let settlementReplyLost=false;
let settlementRaced=false;
let accountingRaced=false;
let cancellationArrivals=0;
let releaseCancellations;
const cancellationBarrier=new Promise(resolve=>{releaseCancellations=resolve;});
let correctionPaused=false;
export default {
  async fetch(request, env, ctx) {
    entropy.bytes = purpose => {
      const occurrence = (idCalls.get(purpose) ?? 0) + 1;
      idCalls.set(purpose, occurrence);
      if (env.TEST_ID_FAILURE === `${purpose}:${occurrence}`) throw Error('Test-only entropy failure');
      return systemBytes(purpose);
    };
    let reads=0;
    const original=env.DB;
    const statements=new WeakMap();
    const snapshot=async()=>{
      const result={};
      for(const table of ['tasks','task_versions','task_assignees','task_events','task_posts','task_operations','write_guards'])result[table]=(await original.prepare(`SELECT * FROM ${table} ORDER BY rowid`).all()).results;
      return result;
    };
    const database=new Proxy(original,{
      get(target,key) {
        if(key==='batch')return async batch=>{
          const entries=batch.map(s=>statements.get(s));
          if(env.TEST_ACCOUNTING_QUERY_COUNTS && entries[0]?.sql.startsWith('SELECT seq,kind,actor,at,confirmation,record FROM ledger_events')){
            const result=await target.batch(batch);
            await target.prepare('CREATE TABLE IF NOT EXISTS test_accounting_reads(queries INTEGER,events INTEGER)').run();
            await target.prepare('INSERT INTO test_accounting_reads VALUES(?,?)').bind(entries.length,result[0].results.length).run();
            return result;
          }
          if(env.TEST_ACCOUNTING_BATCH_SQL && entries.every(e=>e?.sql.startsWith('SELECT'))){
            await target.prepare('CREATE TABLE IF NOT EXISTS test_accounting_batch_sql(sql TEXT)').run();
            for(const e of entries)await target.prepare('INSERT INTO test_accounting_batch_sql VALUES(?)').bind(e.sql).run();
          }
          const accountEvent=entries.find(e=>e?.sql.startsWith('INSERT INTO ledger_events'));
          const accountGuard=entries.find(e=>e?.sql.startsWith('INSERT INTO write_guards(ok)') && e.sql.includes('accounting_drafts'));
          const settlementGuard=entries.find(e=>e?.sql.startsWith('INSERT INTO write_guards(ok)') && e.sql.includes('settlement_plans'));
          const savingPlan=entries.some(e=>e?.sql.startsWith('INSERT INTO settlement_plans'));
          const cancelling=entries.some(e=>e?.sql.startsWith('INSERT INTO accounting_confirmations') && e.args[3]==='cancel');
          if(cancelling && env.TEST_CANCELLATION_RACE){
            cancellationArrivals++;
            if(cancellationArrivals===2)releaseCancellations();
            await cancellationBarrier;
          }
          if(accountEvent && accountGuard && env.TEST_ACCOUNTING_WRITE_COUNTS){
            await target.prepare('CREATE TABLE IF NOT EXISTS test_accounting_writes(kind TEXT)').run();
            await target.prepare('INSERT INTO test_accounting_writes VALUES(?)').bind(accountEvent.args[2]).run();
          }
          const discarding=entries.some(e=>e?.sql.startsWith('INSERT OR IGNORE INTO draft_requests') && e.args[2]==='discard');
          if(env.TEST_SKIP_ACCOUNTING_GUARD)batch=batch.filter((stmt,i)=>{
            const sql=entries[i]?.sql??'';
            if(!sql.startsWith('INSERT INTO write_guards(ok)'))return true;
            if(env.TEST_SKIP_ACCOUNTING_GUARD==='draft')return !sql.includes('accounting_drafts');
            if(env.TEST_SKIP_ACCOUNTING_GUARD==='change')return !sql.includes('settlement_assignments');
            if(env.TEST_SKIP_ACCOUNTING_GUARD==='settlement')return !sql.includes('settlement_plans');
            if(env.TEST_SKIP_ACCOUNTING_GUARD==='plan')return !savingPlan;
            return true;
          });

          const accountingSnapshot=async()=>{
            const state={};
            for(const table of ['accounting_members','accounting_member_changes','accounting_form_sessions','accounting_drafts','accounting_confirmations','ledger_records','expense_versions','expense_people','expense_shares','adjustment_versions','record_changes','ledger_events','ledger_posts','draft_requests','settlement_plans','plan_balances','plan_transfers','plan_targets','settlements','settlement_assignments','write_guards'])state[table]=(await target.prepare(`SELECT * FROM ${table} ORDER BY rowid`).all()).results;
            return state;
          };
          const observe=async(kind,before,after,error)=>{
            await target.prepare('CREATE TABLE IF NOT EXISTS test_accounting_observations(kind TEXT,before_state TEXT,after_state TEXT,error TEXT)').run();
            await target.prepare('INSERT INTO test_accounting_observations VALUES(?,?,?,?)').bind(kind,before===null?null:JSON.stringify(before),JSON.stringify(after),String(error??'')).run();
          };
          if(accountEvent?.args[2]==='expense_corrected' && accountGuard && env.TEST_CORRECTION_SETTLEMENT_RACE && !correctionPaused){
            correctionPaused=true;
            await target.prepare('CREATE TABLE test_correction_paused(released INTEGER)').run();
            await target.prepare('INSERT INTO test_correction_paused VALUES(0)').run();
            while(!(await target.prepare('SELECT released FROM test_correction_paused').first()).released)await new Promise(resolve=>setTimeout(resolve,10));
            const before=await accountingSnapshot();
            try{const result=await target.batch(batch);await observe('correction-settlement',before,await accountingSnapshot(),'');return result;}
            catch(error){await observe('correction-settlement',before,await accountingSnapshot(),error);throw error;}
          }
          const rosterRace=(settlementGuard && env.TEST_SETTLEMENT_RACE || savingPlan && env.TEST_PLAN_ROSTER_RACE) && !settlementRaced;
          const accountRace=accountEvent && accountGuard && env.TEST_ACCOUNTING_RACE && !accountingRaced && (!['correction','settled'].includes(env.TEST_ACCOUNTING_RACE) || accountEvent.args[2]==='expense_corrected');
          const ledgerRace=settlementGuard && env.TEST_SETTLEMENT_LEDGER_RACE && !accountingRaced;
          if(rosterRace || accountRace || ledgerRace){
            if(rosterRace){
              settlementRaced=true;
              const guild=(settlementGuard??entries.find(e=>e?.sql.startsWith('INSERT INTO settlement_plans'))).args[0];
              await target.batch([
                target.prepare("INSERT INTO accounting_member_changes(guild,request,roster_version,member_no,kind,actor,old_name,new_name,at) SELECT ?, 'injected-rename',COALESCE(MAX(roster_version),0)+1,1,'rename','100000000000000009','利用者1','境界で改名',1234 FROM accounting_member_changes WHERE guild=?").bind(guild,guild),
                target.prepare("UPDATE accounting_members SET name='境界で改名' WHERE guild=? AND member_no=1").bind(guild),
              ]);
            }else if(ledgerRace){
              accountingRaced=true;
              const guild=settlementGuard.args[0];
              // 0円差分の訂正をもう一つの確認で確定し、台帳の版を進める。
              const source=await target.prepare("SELECT * FROM accounting_confirmations WHERE guild=? AND status='committed' AND family='expense' ORDER BY rowid LIMIT 1").bind(guild).first();
              await target.batch([
                target.prepare("INSERT INTO accounting_confirmations SELECT guild,'injected-record',actor,'correct',family,'injected-draft',1,record_key,expires,'committed' FROM accounting_confirmations WHERE guild=? AND id=?").bind(guild,source.id),
                target.prepare("INSERT INTO expense_versions(guild,confirmation,title,description,amount,payer,payer_name,split) SELECT guild,'injected-record',title||'改訂',description,amount,payer,payer_name,split FROM expense_versions WHERE guild=? AND confirmation=?").bind(guild,source.id),
                target.prepare("INSERT INTO expense_people SELECT guild,'injected-record',member,position,name FROM expense_people WHERE guild=? AND confirmation=?").bind(guild,source.id),
                target.prepare("INSERT INTO expense_shares SELECT guild,'injected-record',member,position,name,weight_n,weight_d,amount,share_n,share_d FROM expense_shares WHERE guild=? AND confirmation=?").bind(guild,source.id),
                target.prepare("INSERT INTO record_changes SELECT guild,'injected-record',record,seq,NULL,'',0 FROM ledger_events WHERE guild=? AND confirmation=?").bind(guild,source.id),
                target.prepare("INSERT INTO ledger_events SELECT guild,(SELECT MAX(seq)+1 FROM ledger_events WHERE guild=?),'expense_corrected',actor,at+1,'injected-record',record FROM ledger_events WHERE guild=? AND confirmation=?").bind(guild,guild,source.id),
                target.prepare("INSERT INTO ledger_posts(guild,seq,status) SELECT guild,seq,'pending' FROM ledger_events WHERE guild=? AND confirmation='injected-record'").bind(guild),
              ]);
            }else{
              accountingRaced=true;
              if(env.TEST_ACCOUNTING_RACE==='draft'){
                const current=await target.prepare('SELECT form FROM accounting_drafts WHERE guild=? AND actor=?').bind(accountGuard.args[0],accountGuard.args[1]).first();
                const form=JSON.parse(current.form);form.input.title='確認後に編集した件名';
                await target.prepare('UPDATE accounting_drafts SET version=version+1,revision=revision+1,form=? WHERE guild=? AND actor=?').bind(JSON.stringify(form),accountGuard.args[0],accountGuard.args[1]).run();
              }else if(env.TEST_ACCOUNTING_RACE==='number'){
                // 同じ最大値から採番した別の確認を先に保存する。
                const rival=batch.map((stmt,i)=>{
                  const e=entries[i];if(!e)return stmt;
                  let args=[...e.args];
                  if(e.sql.startsWith('INSERT INTO ledger_records'))args[1]='injected-other-record';
                  if(e.sql.startsWith('INSERT INTO ledger_events')){args[3]='100000000000000008';args[5]='injected-other-confirmation';args[6]='injected-other-record';}
                  return target.prepare(e.sql).bind(...args);
                }).filter((stmt,i)=>entries[i]?.sql.startsWith('INSERT INTO ledger_records') || entries[i]?.sql.startsWith('INSERT INTO ledger_events') || entries[i]?.sql.startsWith('INSERT INTO ledger_posts'));
                const guild=accountGuard.args[0],source=accountEvent.args[5];
                await target.batch([
                  target.prepare("INSERT INTO accounting_confirmations SELECT guild,'injected-other-confirmation','100000000000000008',kind,family,'injected-other-draft',revision,'injected-other-record',expires,'committed' FROM accounting_confirmations WHERE guild=? AND id=?").bind(guild,source),
                  target.prepare("INSERT INTO expense_versions(guild,confirmation,title,description,amount,payer,payer_name,split) SELECT guild,'injected-other-confirmation',title,description,amount,payer,payer_name,split FROM expense_versions WHERE guild=? AND confirmation=?").bind(guild,source),
                  target.prepare("INSERT INTO expense_people SELECT guild,'injected-other-confirmation',member,position,name FROM expense_people WHERE guild=? AND confirmation=?").bind(guild,source),
                  target.prepare("INSERT INTO expense_shares SELECT guild,'injected-other-confirmation',member,position,name,weight_n,weight_d,amount,share_n,share_d FROM expense_shares WHERE guild=? AND confirmation=?").bind(guild,source),...rival]);
              }else if(env.TEST_ACCOUNTING_RACE==='settled'){
                const guild=accountGuard.args[0];
                const plan=await target.prepare("SELECT id FROM settlement_plans WHERE guild=? AND status='pending' ORDER BY rowid DESC LIMIT 1").bind(guild).first();
                await target.batch([
                  target.prepare("UPDATE settlement_plans SET status='committed',committed_at=? WHERE guild=? AND id=?").bind(accountEvent.args[4],guild,plan.id),
                  target.prepare("INSERT INTO ledger_events VALUES(?,?,'settlement_confirmed',?,?,?,NULL)").bind(guild,accountEvent.args[1],accountEvent.args[3],accountEvent.args[4],plan.id),
                  target.prepare('INSERT INTO settlements VALUES(?,1,?,?)').bind(guild,accountEvent.args[1],plan.id),
                  target.prepare('INSERT INTO settlement_assignments SELECT guild,seq,1 FROM plan_targets WHERE guild=? AND plan=?').bind(guild,plan.id),
                  target.prepare("INSERT INTO ledger_posts(guild,seq,status) VALUES(?,?,'pending')").bind(guild,accountEvent.args[1]),
                ]);
              }else{
                // もう一人の、既に確認済みの訂正を先に確定する。
                const guild=accountGuard.args[0],source=accountEvent.args[5];
                const change=await target.prepare('SELECT record FROM record_changes WHERE guild=? AND confirmation=?').bind(guild,source).first();
                const rival=await target.prepare("SELECT c.id,c.actor,c.draft_id,c.revision FROM accounting_confirmations c JOIN record_changes r ON r.guild=c.guild AND r.confirmation=c.id WHERE c.guild=? AND c.id!=? AND c.status='pending' AND r.record=? ORDER BY c.rowid DESC LIMIT 1").bind(guild,source,change.record).first();
                await target.batch([
                  target.prepare("INSERT INTO ledger_events(guild,seq,kind,actor,at,confirmation,record) VALUES(?,?,'expense_corrected',?,?,?,?)").bind(guild,accountEvent.args[1],rival.actor,accountEvent.args[4],rival.id,change.record),
                  target.prepare("INSERT INTO ledger_posts(guild,seq,status) VALUES(?,?,'pending')").bind(guild,accountEvent.args[1]),
                  target.prepare("UPDATE accounting_confirmations SET status='committed' WHERE guild=? AND id=?").bind(guild,rival.id),
                  target.prepare('UPDATE accounting_drafts SET version=version+1,draft_id=NULL,revision=NULL,edited_at=NULL,form=NULL,change_record=NULL,change_previous_seq=NULL,change_intent=NULL,change_settled=NULL,confirmation=NULL WHERE guild=? AND actor=?').bind(guild,rival.actor),
                ]);
              }
            }
            const before=await accountingSnapshot();
            try{const result=await target.batch(batch);await observe(rosterRace?'roster':ledgerRace?'ledger':env.TEST_ACCOUNTING_RACE,before,await accountingSnapshot(),'');return result;}
            catch(error){await observe(rosterRace?'roster':ledgerRace?'ledger':env.TEST_ACCOUNTING_RACE,before,await accountingSnapshot(),error);throw error;}
          }
          if(accountEvent && accountGuard && env.TEST_ACCOUNTING_LOST_REPLY && !accountingReplyLost){accountingReplyLost=true;await target.batch(batch);await observe('accounting-reply',null,await accountingSnapshot(),'reply lost');throw Error('Test-only accounting reply lost');}
          if(accountEvent && settlementGuard && env.TEST_SETTLEMENT_LOST_REPLY && !settlementReplyLost){settlementReplyLost=true;await target.batch(batch);await observe('settlement-reply',null,await accountingSnapshot(),'reply lost');throw Error('Test-only settlement reply lost');}
          if(discarding && env.TEST_DISCARD_LOST_REPLY && !lostDiscard){lostDiscard=true;await target.batch(batch);await observe('discard-reply',null,await accountingSnapshot(),'reply lost');throw Error('Test-only discard reply lost');}
          const guard=entries.find(e=>e?.sql.startsWith('INSERT INTO write_guards(ok)') && e.sql.includes('task_operations'));
          const applying=entries.some(e=>e?.sql.startsWith('INSERT INTO task_versions'));
          if(applying && env.TEST_TASK_NON_PENDING && !taskOperationSettled &&
            (guard.args[5]===null?'create':'edit')===env.TEST_TASK_NON_PENDING){
            taskOperationSettled=true;
            await target.prepare("UPDATE task_operations SET status='noop' WHERE guild=?1 AND source=?2 AND source_id=?3 AND undo=?4").bind(...guard.args.slice(0,4)).run();
            const before=await snapshot();
            const writing=env.TEST_TASK_GUARD_WITHOUT_PENDING?batch.map(s=>{
              if(statements.get(s)!==guard)return s;
              return target.prepare(guard.sql.replace(" AND status='pending'",'')).bind(...guard.args);
            }):batch;
            let result,failure='';
            try{result=await target.batch(writing);}catch(error){failure=String(error);}
            const after=await snapshot();
            await target.prepare('CREATE TABLE test_task_non_pending(before_state TEXT,after_state TEXT,expected_revision INTEGER,error TEXT)').run();
            await target.prepare('INSERT INTO test_task_non_pending VALUES(?,?,?,?)').bind(JSON.stringify(before),JSON.stringify(after),guard.args[5],failure).run();
            if(failure)throw Error(failure);
            return result;
          }
          if(applying && env.TEST_TASK_REPLAY && !taskReplayed){
            taskReplayed=true;
            const pending=await snapshot();
            await target.batch(batch);
            const before=await snapshot();
            const replay=env.TEST_SKIP_TASK_GUARD?batch.filter(s=>statements.get(s)!==guard):batch;
            let failure='';
            try{await target.batch(replay);}catch(error){failure=String(error);}
            const after=await snapshot();
            await target.prepare('CREATE TABLE test_task_replay(pending_state TEXT,before_state TEXT,after_state TEXT,error TEXT)').run();
            await target.prepare('INSERT INTO test_task_replay VALUES(?,?,?,?)').bind(JSON.stringify(pending),JSON.stringify(before),JSON.stringify(after),failure).run();
            if(failure)throw Error(failure);
            throw Error('Test-only replay unexpectedly applied');
          }
          if(applying && env.TEST_TASK_WRITE_FAIL && !taskWriteFailed){
            taskWriteFailed=true;
            if(env.TEST_TASK_WRITE_FAIL==='before')throw Error('Test-only task batch refused');
            await target.batch(batch);throw Error('Test-only task batch reply lost');
          }
          const racing=guard && !taskRaced && guard.args[5]!==null && ((applying && env.TEST_TASK_RACE) || (!applying && env.TEST_TASK_SETTLE_RACE));
          if(racing){
            taskRaced=true;
            const [guild,,,,task,revision]=guard.args;
            await target.batch([
              target.prepare("INSERT INTO task_operations(guild,source,source_id,undo,actor,task,action,expected_revision,created_at,status) VALUES(?,'interaction','299999999999999999',0,'100000000000000009',?,'complete',?,1234,'applied')").bind(guild,task,revision),
              target.prepare("INSERT INTO task_versions SELECT guild,task,revision+1,title,description,due,'done',1234 FROM task_versions WHERE guild=? AND task=? AND revision=?").bind(guild,task,revision),
              target.prepare('INSERT INTO task_assignees SELECT guild,task,revision+1,position,user FROM task_assignees WHERE guild=? AND task=? AND revision=?').bind(guild,task,revision),
              target.prepare("INSERT INTO task_events(guild,source,source_id,undo,task,revision,actor,action,at) VALUES(?,'interaction','299999999999999999',0,?,?,'100000000000000009','complete',1234)").bind(guild,task,revision+1),
              target.prepare("UPDATE tasks SET revision=revision+1,state='done' WHERE guild=? AND id=?").bind(guild,task),
              target.prepare('UPDATE task_posts SET dirty=1 WHERE guild=? AND task=?').bind(guild,task),
            ]);
            const before=await snapshot();
            try { return await target.batch(batch); }
            catch(error){
              const after=await snapshot();
              await target.prepare('CREATE TABLE test_task_batch_observations(before_state TEXT,after_state TEXT,error TEXT)').run();
              await target.prepare('INSERT INTO test_task_batch_observations VALUES(?,?,?)').bind(JSON.stringify(before),JSON.stringify(after),String(error)).run();
              throw error;
            }
          }
          return target.batch(batch);
        };
        if(key!=='prepare') return Reflect.get(target,key,target);
        return sql=>{
          const raw=target.prepare(sql);
          const track=s=>{
            if(!env.TEST_TASK_QUERY_COUNTS || !/^(SELECT|WITH)\b/.test(sql))return s;
            return new Proxy(s,{get(t,k){
              if(k==='bind')return (...args)=>track(t.bind(...args));
              if(k==='all' || k==='first')return async (...args)=>{
                const result=await t[k](...args);
                await target.prepare('CREATE TABLE IF NOT EXISTS test_task_reads(sql TEXT,result TEXT)').run();
                await target.prepare('INSERT INTO test_task_reads VALUES(?,?)').bind(sql,JSON.stringify(result)).run();
                return result;
              };
              const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;
            }});
          };
          const statement=new Proxy(raw,{get(t,k){
            if(k==='bind')return (...args)=>{const bound=track(t.bind(...args));statements.set(bound,{sql,args});return bound;};
            const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;
          }});

          // 同じ請求回の複数履歴は現行DDLの主キーでは保存できないため、読込結果だけを模擬する。
          if(env.TEST_DUPLICATE_BILLING_SKIP_HISTORY && sql.startsWith('SELECT s.rule,s.month,s.title,s.actor,s.at,s.through_seq,s.rowid AS ordinal')) {
            const wrap=s=>new Proxy(s,{get(t,k){
              if(k==='bind')return (...args)=>wrap(t.bind(...args));
              if(k==='all')return async (...args)=>{
                const result=await t.all(...args);
                if(result.results.length!==1)throw Error('Test-only skip history requires exactly one stored row');
                return {...result,results:[...result.results,{...result.results[0],ordinal:result.results[0].ordinal+1}]};
              };
              const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;
            }});
            return wrap(statement);
          }

          if(sql.startsWith('UPDATE task_posts SET message=?1,uncertain=0') && env.TEST_TASK_POST_ID_LOST_REPLY && !taskPostIdFailed) {
            return new Proxy(statement,{get(t,k){
              if(k==='bind')return (...args)=>{
                const bound=t.bind(...args);
                return new Proxy(bound,{get(b,key){
                  if(key==='run')return async (...a)=>{taskPostIdFailed=true;await b.run(...a);throw Error('Test-only task post-ID reply lost');};
                  const v=Reflect.get(b,key,b);return typeof v==='function'?v.bind(b):v;
                }});
              };
              const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;
            }});
          }
          if(sql.startsWith('SELECT body FROM task_form_sessions')) {
            reads++;
            const wrap=s=>new Proxy(s,{get(t,k){
              if(k==='bind')return (...args)=>wrap(t.bind(...args));
              if(k==='first')return async (...args)=>{if(env.TEST_TASK_FORM_READ_DELAY_MS)await new Promise(r=>setTimeout(r,Number(env.TEST_TASK_FORM_READ_DELAY_MS)));return t.first(...args);};
              const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;
            }});return wrap(statement);
          }

          // Record preparation saves its session in ctx.wait_until. Delay this D1 write,
          // leaving the initial accounting_drafts read and Discord publishing checks alone.
          if(sql.startsWith('INSERT INTO accounting_form_sessions') && env.TEST_PREPARE_DELAY_MS) {
            const wrap=s=>new Proxy(s,{get(t,k){
              if(k==='bind')return (...args)=>wrap(t.bind(...args));
              if(k==='run')return async (...args)=>{
                await new Promise(r=>setTimeout(r,Number(env.TEST_PREPARE_DELAY_MS)));
                return t.run(...args);
              };
              const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;
            }});return wrap(statement);
          }

          if(sql.startsWith('INSERT INTO accounting_form_sessions') && env.TEST_SESSION_SAVE_FAIL) {
            return new Proxy(statement,{
              get(t,k) {
                if(k==='bind') return (...args)=>{
                  const bound=t.bind(...args),session=JSON.parse(args[1]);
                  if(session.guard && !failedStore) {
                    failedStore=true;
                    return new Proxy(bound,{get(b,key){if(key==='run') return async ()=>{throw Error('Test-only session save failure');}; const v=Reflect.get(b,key,b); return typeof v==='function'?v.bind(b):v;}});
                  }
                  return bound;
                };
                const v=Reflect.get(t,k,t); return typeof v==='function'?v.bind(t):v;
              }
            });
          }
          if(!sql.startsWith('SELECT body FROM accounting_form_sessions')) return statement;
          reads++;
          const wrap=s=>new Proxy(s,{
            get(t,k) {
              if(k==='bind') return (...args)=>wrap(t.bind(...args));
              if(k==='first') return async (...args)=>{
                if(env.TEST_SESSION_READ_DELAY_MS) await new Promise(r=>setTimeout(r,Number(env.TEST_SESSION_READ_DELAY_MS)));
                return t.first(...args);
              };
              const v=Reflect.get(t,k,t); return typeof v==='function'?v.bind(t):v;
            }
          });
          return wrap(statement);
        };
      }
    });
    const response=await worker.fetch(request,{...env,DB:database},ctx);
    const result=new Response(response.body,response);
    result.headers.set('X-Test-Session-Reads',String(reads));
    return result;
  }
};
