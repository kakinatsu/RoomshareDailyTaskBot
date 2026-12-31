const num=id=>Number(id.slice(2));
const mid=no=>`M-${no}`;
const gcd=(a,b)=>b?gcd(b,a%b):a<0n?-a:a;
const rational=(n,d=1n)=>{n=BigInt(n);d=BigInt(d);const g=gcd(n,d);return [n/g,d/g];};
const plus=(a,b)=>rational(a[0]*b[1]+b[0]*a[1],a[1]*b[1]);
const minus=(a,b)=>plus(a,[-b[0],b[1]]);
const exact=(id,a)=>({id,delta_n:String(a[0]),delta_d:String(a[1])});
const byPosition=rows=>rows.sort((a,b)=>a.position-b.position);
async function rows(db,table,guild){return (await db.prepare(`SELECT * FROM ${table} WHERE guild=? ORDER BY rowid`).bind(guild).all()).results;}

export async function storedEvents(db,guild){
  const names=['ledger_events','ledger_records','accounting_confirmations','expense_versions','expense_people','expense_shares','adjustment_versions','record_changes','ledger_posts','settlements','settlement_plans','plan_balances','plan_transfers','plan_targets'];
  const data=Object.fromEntries(await Promise.all(names.map(async name=>[name,await rows(db,name,guild)])));
  const result=[];
  for(const e of data.ledger_events.sort((a,b)=>a.seq-b.seq)){
    let body;
    if(e.kind==='settlement_confirmed'){
      const s=data.settlements.find(s=>s.seq===e.seq),p=data.settlement_plans.find(p=>p.id===e.confirmation);
      const balances=byPosition(data.plan_balances.filter(b=>b.plan===p.id));
      const amounts=prefix=>balances.filter(b=>b[`${prefix}_position`]!==null).sort((a,b)=>a[`${prefix}_position`]-b[`${prefix}_position`]).map(b=>({id:mid(b.member),n:b[`${prefix}_n`],d:b[`${prefix}_d`]}));
      const previous=data.settlements.find(s=>s.seq===p.previous_seq);
      body={id:`S-${s.no}`,confirmation:p.id,actor:e.actor,at:e.at,seq:e.seq,plan:{rule_version:p.rule_version,previous:previous?[`S-${previous.no}`,previous.seq]:null,through:p.through_seq,targets:byPosition(data.plan_targets.filter(t=>t.plan===p.id)).map(t=>t.seq),before:amounts('before'),carry:amounts('carry'),transfers:byPosition(data.plan_transfers.filter(t=>t.plan===p.id)).map(t=>({sender:mid(t.sender),receiver:mid(t.receiver),amount:t.amount})),members:balances.map(b=>({id:mid(b.member),name:b.name,discord_user_id:b.discord_user_id??'',active:!!b.active})),previous_at:p.previous_at,latest_expense_at:p.latest_expense_at}};
    }else{
      const c=data.accounting_confirmations.find(c=>c.id===e.confirmation),r=data.ledger_records.find(r=>r.record===e.record);
      let preview;
      if(c.family==='expense'){
        const v=data.expense_versions.find(v=>v.confirmation===c.id),people=byPosition(data.expense_people.filter(p=>p.confirmation===c.id)),shares=byPosition(data.expense_shares.filter(s=>s.confirmation===c.id));
        const input={title:v.title,description:v.description,amount:v.amount,payer:mid(v.payer),participants:shares.map(s=>mid(s.member)),split:v.split,ratios:{},amounts:{}};
        for(const s of shares){if(s.weight_n!==null)input.ratios[mid(s.member)]=s.weight_d==='1'?s.weight_n:`${s.weight_n}/${s.weight_d}`;if(s.amount!==null)input.amounts[mid(s.member)]=s.amount;}
        const values=people.map(p=>{
          const s=shares.find(s=>s.member===p.member),share=s?rational(s.share_n,s.share_d):[0n,1n];
          const delta=minus(p.member===v.payer?rational(v.amount):[0n,1n],share);
          return {id:mid(p.member),share_n:String(share[0]),share_d:String(share[1]),delta_n:String(delta[0]),delta_d:String(delta[1])};
        });
        preview={input,payer_name:v.payer_name,people:people.map(p=>({id:mid(p.member),name:p.name})),exact:values};
      }else{
        const v=data.adjustment_versions.find(v=>v.confirmation===c.id);
        const reference=v.reference_seq===null?null:{id:JSON.parse(result.find(e=>e.seq===v.reference_seq).body).id,original:v.reference_seq};
        preview={input:{title:'',description:'',amount:v.amount,payer:'',participants:[],split:'equal',ratios:{},amounts:{},adjustment:{increase:mid(v.increase),decrease:mid(v.decrease),reason:v.reason,reference}},payer_name:'',people:[{id:mid(v.increase),name:v.increase_name},{id:mid(v.decrease),name:v.decrease_name}],exact:[{id:mid(v.increase),share_n:'0',share_d:'1',delta_n:v.amount,delta_d:'1'},{id:mid(v.decrease),share_n:'0',share_d:'1',delta_n:`-${v.amount}`,delta_d:'1'}]};
      }
      const ch=data.record_changes.find(ch=>ch.confirmation===c.id);
      let change=null,delta=null;
      if(ch){
        const prior=JSON.parse(result.find(e=>e.seq===ch.previous_seq).body),original=result.find(e=>e.record===ch.record);
        change={record_id:ch.record,id:prior.id,original:original.seq,previous:ch.previous_seq,before:prior.preview,settled:!!ch.settled,cancel:c.kind==='cancel',reason_id:ch.reason_preset,reason:ch.reason_text};
        const ids=[...new Set([...prior.preview.exact,...preview.exact].map(p=>p.id))].sort();
        delta=ids.map(id=>{const old=prior.preview.exact.find(p=>p.id===id),next=preview.exact.find(p=>p.id===id);return exact(id,minus(c.kind==='cancel'||!next?[0n,1n]:rational(next.delta_n,next.delta_d),old?rational(old.delta_n,old.delta_d):[0n,1n]));});
      }
      body={id:`${c.family==='expense'?'E':'A'}-${r.no}`,record_id:r.record,confirmation:c.id,guard:{draft_id:c.draft_id,revision:c.revision},preview,at:e.at,delivery:data.ledger_posts.find(p=>p.seq===e.seq)?.status,change,delta};
    }
    result.push({...e,recorded_at:e.at,occurred_at:e.at,expense_id:e.kind.startsWith('expense_')?e.record:null,adjustment_id:e.kind.startsWith('adjustment_')?e.record:null,record_id:e.record,record_no:data.ledger_records.find(r=>r.record===e.record)?.no??null,body:JSON.stringify(body)});
  }
  return result;
}

export async function activeState(db,guild,actor){
  const r=await db.prepare('SELECT * FROM accounting_drafts WHERE guild=? AND actor=?').bind(guild,actor).first();
  if(!r)return null;
  const events=await storedEvents(db,guild);
  const draft=r.draft_id===null?null:await decodeDraft(JSON.parse(r.form),r,events);
  return {...r,body:JSON.stringify({draft,confirmation:r.confirmation})};
}
async function decodeDraft(form,r,events){
  let change=null;
  if(r.change_record){const previous=JSON.parse(events.find(e=>e.seq===r.change_previous_seq).body);change={record_id:r.change_record,id:previous.id,original:events.find(e=>e.record===r.change_record).seq,previous:r.change_previous_seq,before:previous.preview,settled:!!r.change_settled,cancel:r.change_intent==='cancel',reason_id:form.reason_preset,reason:form.reason_text};}
  const input=structuredClone(form.input);
  if(input.adjustment && form.reference_seq!==null)input.adjustment.reference={id:JSON.parse(events.find(e=>e.seq===form.reference_seq).body).id,original:form.reference_seq};
  return {guard:{draft_id:r.draft_id,revision:r.revision},input,edited_at:r.edited_at,change};
}

export function receiptStatements(db,guild,actor,r,seq){
  const family=r.id.startsWith('E-')?'expense':'adjustment',kind=r.change?(r.change.cancel?'cancel':'correct'):'register',id=r.confirmation;
  const batch=[db.prepare('INSERT INTO accounting_confirmations VALUES(?,?,?,?,?,?,?,?,?,?)').bind(guild,id,actor,kind,family,r.guard.draft_id,r.guard.revision,r.record_id,Date.now()+600000,'committed')];
  if(!r.change)batch.push(db.prepare('INSERT INTO ledger_records VALUES(?,?,?,?)').bind(guild,r.record_id,family,Number(r.id.slice(2))));
  const p=r.preview,input=p.input;
  if(family==='expense'){
    batch.push(db.prepare('INSERT INTO expense_versions(guild,confirmation,title,description,amount,payer,payer_name,split) VALUES(?,?,?,?,?,?,?,?)').bind(guild,id,input.title,input.description,input.amount,num(input.payer),p.payer_name,input.split));
    p.people.forEach((p,i)=>batch.push(db.prepare('INSERT INTO expense_people VALUES(?,?,?,?,?)').bind(guild,id,num(p.id),i,p.name)));
    input.participants.forEach((pid,i)=>{const pRow=p.people.find(p=>p.id===pid),s=p.exact.find(s=>s.id===pid),weight=input.ratios[pid];let n=null,d=null;if(weight){const v=weight.includes('/')?weight.split('/'):weight.includes('.')?[weight.replace('.',''),`1${'0'.repeat(weight.split('.')[1].length)}`]:[weight,'1'];[n,d]=rational(...v).map(String);}
      batch.push(db.prepare('INSERT INTO expense_shares VALUES(?,?,?,?,?,?,?,?,?,?)').bind(guild,id,num(pid),i,pRow.name,n,d,input.amounts[pid]??null,s.share_n,s.share_d));});
  }else{const a=input.adjustment;batch.push(db.prepare('INSERT INTO adjustment_versions VALUES(?,?,?,?,?,?,?,?,?)').bind(guild,id,num(a.increase),p.people[0].name,num(a.decrease),p.people[1].name,input.amount,a.reason,a.reference?.original??null));}
  if(r.change){const ch=r.change;batch.push(db.prepare('INSERT INTO record_changes VALUES(?,?,?,?,?,?,?)').bind(guild,id,ch.record_id,ch.previous,ch.reason_id,ch.reason,Number(ch.settled)));}
  batch.push(db.prepare('INSERT INTO ledger_events VALUES(?,?,?,?,?,?,?)').bind(guild,seq,`${family}_${kind==='register'?'registered':kind==='correct'?'corrected':'cancelled'}`,actor,r.at,id,r.record_id));
  batch.push(db.prepare('INSERT INTO ledger_posts(guild,seq,status) VALUES(?,?,?)').bind(guild,seq,r.delivery??'pending'));
  return batch;
}

export async function seedReceipt(db,guild,actor,r,seq){return db.batch(receiptStatements(db,guild,actor,r,seq));}

export async function cloneGuild(db,from,to){
  const tables=['accounting_members','accounting_member_changes','accounting_confirmations','ledger_records','ledger_events','expense_versions','expense_people','expense_shares','adjustment_versions','record_changes','ledger_posts','settlement_plans','plan_balances','plan_transfers','plan_targets','settlements','settlement_assignments'];
  const batch=[];
  for(const table of tables)for(const row of await rows(db,table,from)){row.guild=to;batch.push(db.prepare(`INSERT INTO ${table}(${Object.keys(row).join(',')}) VALUES(${Object.keys(row).map(()=>'?').join(',')})`).bind(...Object.values(row)));}
  return db.batch(batch);
}
