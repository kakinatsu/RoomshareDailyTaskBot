import { useEffect } from 'react';

/** `resuming` は、使っている途中で期限が切れたとき。`onReturn` は、別のタブでログインしてからこの画面に戻ったときに呼ぶ。 */
export function LoginGuide({ resuming, onReturn }: { resuming: boolean; onReturn: () => void }) {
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
      {resuming && <p>この画面を閉じずに、同じブラウザーでログインし直すと、続きから使えます。</p>}
      <p className="note">ボタンは5分だけ、1回だけ使えます。</p>
    </main>
  );
}
