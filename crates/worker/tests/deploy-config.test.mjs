import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {deployConfig} from '../deploy-config.mjs';

const template = await readFile(new URL('../wrangler.toml', import.meta.url), 'utf8');
const values = {
  WORKER_NAME:'example-worker',
  D1_DATABASE_NAME:'example-db',
  D1_DATABASE_ID:'11111111-2222-4333-8444-555555555555',
  DISCORD_APPLICATION_ID:'100000000000000001',
  DISCORD_GUILD_ID:'100000000000000002',
  ACCOUNTING_CHANNEL_ID:'100000000000000003',
  TASK_CHANNEL_ID:'100000000000000004',
  OPERATION_CHANNEL_ID:'100000000000000005',
  DISCORD_PUBLIC_KEY:'ab'.repeat(32),
};

test('デプロイ用の設定は、環境ごとの値だけがひな形と違う', () => {
  const before = template.split('\n');
  const changed = deployConfig(template, values).split('\n').filter((line, i) => line !== before[i]);
  assert.deepEqual(changed, [
    'name = "example-worker"',
    'DISCORD_APPLICATION_ID = "100000000000000001"',
    'DISCORD_GUILD_ID = "100000000000000002"',
    'ACCOUNTING_CHANNEL_ID = "100000000000000003"',
    'TASK_CHANNEL_ID = "100000000000000004"',
    'OPERATION_CHANNEL_ID = "100000000000000005"',
    `DISCORD_PUBLIC_KEY = "${'ab'.repeat(32)}"`,
    'database_name = "example-db"',
    'database_id = "11111111-2222-4333-8444-555555555555"',
  ]);
});

test('値が足りない・形が違うときは、値を出さずに止まる', () => {
  for (const [variable, value, message] of [
    ['DISCORD_GUILD_ID', undefined, 'DISCORD_GUILD_ID が設定されていません。'],
    ['DISCORD_GUILD_ID', '', 'DISCORD_GUILD_ID が設定されていません。'],
    ['DISCORD_GUILD_ID', 'secret-value', 'DISCORD_GUILD_ID の形が正しくありません。'],
    ['D1_DATABASE_ID', 'example-db', 'D1_DATABASE_ID の形が正しくありません。'],
    ['WORKER_NAME', 'a"\nmain = "x', 'WORKER_NAME の形が正しくありません。'],
  ]) {
    assert.throws(() => deployConfig(template, {...values, [variable]:value}), {message}, `${variable}=${value}`);
  }
});

test('ひな形に、値の決まっていない項目が増えたら止まる', () => {
  assert.throws(() => deployConfig(`${template}NEW_ID = "REPLACE_NEW_ID"\n`, values),
    {message:'wrangler.toml の REPLACE_NEW_ID を置き換える値が決まっていません。'});
});

test('WebUI は、open を渡した環境でだけ開き、画面のファイルを載せる', () => {
  for (const WEB_UI of [undefined, '', 'closed', 'true']) {
    assert.equal(deployConfig(template, {...values, WEB_UI}), deployConfig(template, values), String(WEB_UI));
  }
  const closed = deployConfig(template, values);
  assert.ok(!closed.includes('[assets]'));
  const [before, assets] = deployConfig(template, {...values, WEB_UI:'open'}).split('\n[assets]\n');
  assert.equal(before, closed.replace('WEB_UI = "closed"', 'WEB_UI = "open"'));
  assert.equal(assets, `directory = "../../web/dist"
not_found_handling = "single-page-application"
run_worker_first = ["/api/*", "/interactions", "/health"]
`);
});
