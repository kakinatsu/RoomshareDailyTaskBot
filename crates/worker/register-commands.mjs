import {writeFile} from 'node:fs/promises';
// 対象は user（Discord のユーザー）か member（固定ID M-n）のどちらか一方。Discord では両方を任意にし、Bot が検査する。
const target=[
  {type:6,name:'user',description:'対象の Discord ユーザー',required:false},
  {type:3,name:'member',description:'対象の固定ID（例：M-3）。停止中やサーバーにいない人はこちら',required:false,max_length:24},
];
const commands=[
  {name:'menu',type:1,description:'共通メニューを開く'},
  {name:'task',type:1,description:'タスクメニューを開く'},
  {name:'pay',type:1,description:'会計メニューを開く'},
  {name:'config-repair',type:1,description:'#操作 の共通メニューを1つに直す',options:[
    {type:3,name:'target',description:'直す対象（省略すると直せるもの全部）',required:false,choices:[
      {name:'メニュー',value:'menu'}]}]},
  {name:'member',type:1,description:'会計メンバーの一覧を見る',options:[
    {type:3,name:'state',description:'どの人を出すか（初期値：参加中）',required:false,choices:[
      {name:'参加中',value:'active'},{name:'参加停止中',value:'inactive'},{name:'全員',value:'all'}]}]},
  {name:'member-join',type:1,description:'会計に新しく登録する、または再参加させる',options:target},
  {name:'member-leave',type:1,description:'会計への参加を止める（残高は残る）',options:[...target,
    {type:3,name:'reason',description:'理由（任意）',required:false,max_length:100}]},
  {name:'member-rename',type:1,description:'会計の表示名を変える',options:[...target,
    {type:3,name:'name',description:'新しい表示名。省くと今の Discord の名前にする',required:false,max_length:32}]},
  {name:'web-logout',type:1,description:'全員の WebUI のログインを無効にする（確認が出る）'},
];
const names=commands.map(c=>`/${c.name}`).join('・');
if(process.argv.includes('--apply')) {
  const token=process.env.DISCORD_BOT_TOKEN,app=process.env.DISCORD_APPLICATION_ID,guild=process.env.DISCORD_GUILD_ID;
  if(!token || !/^\d{1,20}$/.test(app??'') || !/^\d{1,20}$/.test(guild??'')) throw Error('テスト用のToken・Application ID・Guild IDを設定してください。');
  const r=await fetch(`https://discord.com/api/v10/applications/${app}/guilds/${guild}/commands`,{method:'PUT',headers:{Authorization:`Bot ${token}`,'Content-Type':'application/json'},body:JSON.stringify(commands)});
  if(!r.ok) throw Error(`登録失敗 HTTP ${r.status}`);
  console.log(`Specified test guild commands replaced with ${names}.`);
} else {
  await writeFile(new URL('commands.discord.json',import.meta.url),JSON.stringify(commands,null,2)+'\n');
  console.log(`Exported ${names}. No Discord changes made.`);
}
