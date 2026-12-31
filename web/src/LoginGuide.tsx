import { useEffect } from 'react';

/** `onReturn` は、別のタブでログインしてからこの画面に戻ったときに呼ぶ。 */
export function LoginGuide({ onReturn }: { onReturn: () => void }) {
  useEffect(() => {
    const returned = () => {
      if (document.visibilityState === 'visible') onReturn();
    };
    document.addEventListener('visibilitychange', returned);
    return () => document.removeEventListener('visibilitychange', returned);
  }, [onReturn]);

  return (
    <main className="center">
      <h1>Discord から開いてください</h1>
      <p>ログインしていないか、期限の24時間が過ぎています。</p>
      <ol>
        <li>Discord の #操作 で［Web で開く］を押す</li>
        <li>あなただけに見えるボタンを押す</li>
      </ol>
      <a className="primary" href="https://discord.com/channels/@me">Discord を開く</a>
      <p className="note">ボタンは5分だけ、1回だけ使えます。</p>
    </main>
  );
}
