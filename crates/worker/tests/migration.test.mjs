import assert from 'node:assert/strict';
import {readdirSync,readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
const require=createRequire(import.meta.resolve('wrangler'));
const {Miniflare,convertV4MiniflareOptions}=require('miniflare');
const migrations=fileURLToPath(new URL('../../persistence/migrations/',import.meta.url));
const apply=(db,file)=>db.batch(readFileSync(migrations+file,'utf8').trim().split(/\r?\n\r?\n/).map(s=>db.prepare(s)));
const rows=async(db,sql)=>(await db.prepare(sql).all()).results;

test('登録し直しのマイグレーションは_今ある立替と請求なしを順番ごと残し_書き換えを禁止したままにする',async t=>{
  const mf=new Miniflare(convertV4MiniflareOptions({modules:true,script:'export default{fetch(){return new Response("")}}',d1Databases:['DB']}));
  t.after(()=>mf.dispose());
  const db=await mf.getD1Database('DB'),next='0007_billing_reregistration.sql';
  for(const file of readdirSync(migrations).filter(f=>f.endsWith('.sql') && f<next).sort())await apply(db,file);
  for(const sql of [
    "INSERT INTO billing_rules VALUES('g',1,'variable',1,'2026-10','2026-10-25','1',0,'作成')",
    "INSERT INTO billing_occurrences VALUES('g',1,'2026-10',0),('g',1,'2026-11',0),('g',1,'2026-12',0)",
    "INSERT INTO ledger_records VALUES('g','E','expense',1)",
    "INSERT INTO billing_occurrence_records VALUES('g',1,'2026-10','E')",
    "INSERT INTO billing_skips VALUES('g',1,'2026-12','1',5,'電気代','先',0)",
    "INSERT INTO billing_skips VALUES('g',1,'2026-11','1',5,'電気代','後',1)",
  ])await db.prepare(sql).run();
  const skips='SELECT month,actor,at,title,confirmation,through_seq FROM billing_skips ORDER BY ';
  const before=[await rows(db,'SELECT * FROM billing_occurrence_records'),await rows(db,skips+'rowid')];
  await apply(db,next);
  assert.deepEqual([await rows(db,'SELECT * FROM billing_occurrence_records'),await rows(db,skips+'ordinal')],before);
  assert.deepEqual(before.map(r=>r.length),[1,2]);
  assert.deepEqual(await rows(db,'PRAGMA foreign_key_check'),[]);
  for(const name of ['billing_occurrence_records','billing_skips']){
    await assert.rejects(db.prepare(`UPDATE ${name} SET month='2027-01'`).run(),/immutable/);
    await assert.rejects(db.prepare(`DELETE FROM ${name}`).run(),/immutable/);
  }
});
