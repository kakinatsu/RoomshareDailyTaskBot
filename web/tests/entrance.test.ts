import assert from 'node:assert/strict';
import test from 'node:test';
import { enter, takeLinkKey } from '../src/entrance.ts';

type Answer = number | Error;
function server(answers: Record<string, Answer>) {
  const asked: string[] = [];
  return {
    asked,
    send: async (path: string, init?: RequestInit) => {
      asked.push(`${init?.method ?? 'GET'} ${path} ${init?.body ?? ''}`.trim());
      const answer = answers[path];
      if (answer === undefined) throw Error(`想定していない要求：${path}`);
      if (answer instanceof Error) throw answer;
      return { status: answer };
    },
  };
}

test('リンクの鍵は、取り出すときにアドレス欄から消す', () => {
  const open = (address: string) => {
    const location = { pathname: '', hash: '' };
    const move = (to: string) => {
      const { pathname, hash } = new URL(to, 'https://web.example');
      Object.assign(location, { pathname, hash });
    };
    move(address);
    const history = { replaceState: (_state: unknown, _title: string, to?: string | URL | null) => move(String(to)) };
    return { key: takeLinkKey(location, history), address: location.pathname + location.hash };
  };
  assert.deepEqual(open('/login#secret'), { key: 'secret', address: '/' });
  assert.deepEqual(open('/login'), { key: null, address: '/' });
  assert.deepEqual(open('/tasks#secret'), { key: null, address: '/tasks#secret' });
});

for (const [name, key, answers, expected, asked] of [
  ['リンクでログインできる', 'k', { '/api/login': 204 }, 'open', ['POST /api/login k']],
  ['使えないリンクでも、ログイン中ならそのまま使える', 'k', { '/api/login': 401, '/api/session': 204 }, 'open', ['POST /api/login k', 'GET /api/session']],
  ['使えないリンクで、ログインもしていない', 'k', { '/api/login': 401, '/api/session': 401 }, 'closed', ['POST /api/login k', 'GET /api/session']],
  ['ブックマークから開く', null, { '/api/session': 204 }, 'open', ['GET /api/session']],
  ['期限が切れている', null, { '/api/session': 401 }, 'closed', ['GET /api/session']],
  ['通信が切れたら、ログインしていないとは言わない', 'k', { '/api/login': Error('offline') }, 'unknown', ['POST /api/login k']],
  ['サーバーが応えられないときも同じ', null, { '/api/session': 503 }, 'unknown', ['GET /api/session']],
] as const) {
  test(name, async () => {
    const s = server(answers);
    assert.equal(await enter(key, s.send), expected);
    assert.deepEqual(s.asked, asked);
  });
}
