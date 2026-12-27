import {readFile, writeFile} from 'node:fs/promises';
import {argv, env} from 'node:process';
import {pathToFileURL} from 'node:url';

const TEMPLATE = new URL('wrangler.toml', import.meta.url);
const OUTPUT = new URL('wrangler.deploy.toml', import.meta.url);

const SNOWFLAKE = /^\d{17,20}$/;
const RESOURCE_NAME = /^[a-z0-9][a-z0-9-]*$/;

// [設定ファイルの項目, 値を渡す環境変数, 値の形]
const REPLACEMENTS = [
  ['name', 'WORKER_NAME', RESOURCE_NAME],
  ['database_name', 'D1_DATABASE_NAME', RESOURCE_NAME],
  ['database_id', 'D1_DATABASE_ID', /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/],
  ['DISCORD_APPLICATION_ID', 'DISCORD_APPLICATION_ID', SNOWFLAKE],
  ['DISCORD_GUILD_ID', 'DISCORD_GUILD_ID', SNOWFLAKE],
  ['ACCOUNTING_CHANNEL_ID', 'ACCOUNTING_CHANNEL_ID', SNOWFLAKE],
  ['TASK_CHANNEL_ID', 'TASK_CHANNEL_ID', SNOWFLAKE],
  ['OPERATION_CHANNEL_ID', 'OPERATION_CHANNEL_ID', SNOWFLAKE],
  ['DISCORD_PUBLIC_KEY', 'DISCORD_PUBLIC_KEY', /^[0-9a-f]{64}$/],
];

// エラーには値を含めない。公開リポジトリの Actions のログは誰でも読める。
export function deployConfig(template, values) {
  let config = template;
  for (const [key, variable, shape] of REPLACEMENTS) {
    const value = values[variable];
    if (!value) throw Error(`${variable} が設定されていません。`);
    if (!shape.test(value)) throw Error(`${variable} の形が正しくありません。`);
    const line = new RegExp(`^${key} = ".*"$`, 'gm');
    if (config.match(line)?.length !== 1) throw Error(`wrangler.toml に ${key} の行がちょうど1つ必要です。`);
    config = config.replace(line, `${key} = "${value}"`);
  }
  const left = config.match(/REPLACE_\w+/);
  if (left) throw Error(`wrangler.toml の ${left[0]} を置き換える値が決まっていません。`);
  return config;
}

if (import.meta.url === pathToFileURL(argv[1]).href) {
  await writeFile(OUTPUT, deployConfig(await readFile(TEMPLATE, 'utf8'), env));
}
