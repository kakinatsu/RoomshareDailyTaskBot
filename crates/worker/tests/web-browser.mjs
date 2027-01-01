import assert from 'node:assert/strict';

/** ログインのリンクの鍵で、ログインしたブラウザーとして読む。 */
export async function browser(link, base) {
  const origin = new URL(base).origin;
  const key = new URL(link.data.components[0].components[0].url).hash.slice(1);
  const login = await fetch(new URL('/api/login', base), {method: 'POST', headers: {Origin: origin}, body: key});
  const Cookie = login.headers.get('Set-Cookie').split(';')[0];
  return async (path, status = 200) => {
    const response = await fetch(new URL(path, base), {headers: {Cookie}});
    assert.equal(response.status, status, path);
    if (status !== 200) return null;
    assert.equal(response.headers.get('Content-Type'), 'application/json; charset=utf-8');
    assert.equal(response.headers.get('Cache-Control'), 'no-store');
    return response.json();
  };
}
