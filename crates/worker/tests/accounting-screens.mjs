import assert from 'node:assert/strict';
import {envelope, button, owned} from './worker-fixture.mjs';

export const act = async (f, id) => (await f.settled(envelope(3, {component_type:2, custom_id:id}, {message:owned}))).screen;
export const press = (f, screen, label) => { const id=button(screen,label); assert.ok(id,JSON.stringify(screen)); return act(f,id); };
export const select = async (f, value) => (await f.settled(envelope(3, {component_type:3, custom_id:'v1:e:history:pick', values:[value]}, {message:owned}))).screen;
export const options = screen => screen.components[0].components[0].options;
export const rows = screen => screen.components.map(row => row.components.map(c => [c.label,c.style]));
export async function register(f,amount='1201') {
  const {screen}=await f.fill(await f.prepare(),{amount,participants:['M-1','M-2']});
  return press(f,screen,'この内容で登録');
}

/** 日本時間の日付。例：2026/12/28（月） */
export function jstDate(at) {
  const parts = Object.fromEntries(new Intl.DateTimeFormat('ja-JP', {timeZone:'Asia/Tokyo', year:'numeric', month:'2-digit', day:'2-digit', weekday:'short'}).formatToParts(at).map(p => [p.type, p.value]));
  return `${parts.year}/${parts.month}/${parts.day}（${parts.weekday}）`;
}
