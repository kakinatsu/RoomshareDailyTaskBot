import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
const require=createRequire(import.meta.resolve('wrangler'));
const {Miniflare,convertV4MiniflareOptions}=require('miniflare');
const migrations=fileURLToPath(new URL('../../persistence/migrations/',import.meta.url));

async function database(t){
  const mf=new Miniflare(convertV4MiniflareOptions({modules:true,script:'export default{fetch(){return new Response("")}}',d1Databases:['DB']}));
  t.after(()=>mf.dispose());
  const db=await mf.getD1Database('DB');
  await db.batch(readFileSync(migrations+'0001_schema.sql','utf8').trim().split(/\r?\n\r?\n/).map(s=>db.prepare(s)));
  await db.prepare("CREATE TABLE probe(key TEXT PRIMARY KEY, version INTEGER NOT NULL, note TEXT NOT NULL)").run();
  await db.prepare("INSERT INTO probe VALUES('a',1,'最初')").run();
  return db;
}

const guard=(db,version)=>db.prepare('INSERT INTO write_guards(ok) SELECT NULL WHERE NOT EXISTS(SELECT 1 FROM probe WHERE key=?1 AND version=?2)').bind('a',version);
const state=async db=>({
  probe:(await db.prepare('SELECT key,version,note FROM probe').all()).results,
  guards:(await db.prepare('SELECT COUNT(*) AS n FROM write_guards').first()).n,
});

test('前提が保たれていれば_照合は何も書かず_batch の残りが書かれる',async t=>{
  const db=await database(t);
  await db.batch([guard(db,1),db.prepare("UPDATE probe SET version=2,note='直した' WHERE key='a'")]);
  assert.deepEqual(await state(db),{probe:[{key:'a',version:2,note:'直した'}],guards:0});
});

test('前提が崩れていれば_照合より前の書き込みも含めて_batch 全体が取り消される',async t=>{
  const db=await database(t);
  await db.prepare("UPDATE probe SET version=2 WHERE key='a'").run();
  await assert.rejects(
    db.batch([db.prepare("UPDATE probe SET note='前' WHERE key='a'"),guard(db,1),db.prepare("UPDATE probe SET note='後' WHERE key='a'")]),
    /NOT NULL constraint failed: write_guards\.ok/,
  );
  assert.deepEqual(await state(db),{probe:[{key:'a',version:2,note:'最初'}],guards:0});
});
