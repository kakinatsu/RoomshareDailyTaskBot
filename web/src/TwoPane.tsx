import { type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef } from 'react';
import { Link } from './route.tsx';

/** 一覧と、選んだ1件の中身。広い画面では左右に並べ、狭い画面では1つずつ出す。 */
export function TwoPane(props: {
  /** 開いている1件のアドレス。開いていなければ `null`。 */
  opened: string | null;
  back: { to: string; name: string };
  detail: ReactNode;
  children: ReactNode;
}) {
  const { opened, back, detail, children } = props;
  const list = useKeptScroll(opened !== null);
  const pane = useMovedFocus(opened, list);
  return (
    <div className={opened === null ? 'panes' : 'panes selected'}>
      <main ref={list} tabIndex={-1}>{children}</main>
      {opened !== null && (
        <aside ref={pane} tabIndex={-1} aria-label="選んだもの" key={opened}>
          <Link to={back.to} className="back">
            {back.name}
          </Link>
          {detail}
        </aside>
      )}
    </div>
  );
}

/** 1件を開いて一覧が隠れる幅の画面でも、戻ったときに元の位置から見られるようにする。 */
function useKeptScroll(selected: boolean) {
  const list = useRef<HTMLElement>(null);
  const kept = useRef(0);
  const hidden = useRef(false);
  useLayoutEffect(() => {
    if (selected) {
      hidden.current = list.current?.offsetParent === null;
      if (hidden.current) window.scrollTo(0, 0);
      return;
    }
    if (hidden.current) window.scrollTo(0, kept.current);
    const scrolled = () => {
      kept.current = window.scrollY;
    };
    window.addEventListener('scroll', scrolled, { passive: true });
    return () => window.removeEventListener('scroll', scrolled);
  }, [selected]);
  return list;
}

/** 1件を開いたらその中身へ、閉じたら元の行（なければ一覧の先頭）へ、キーボードと読み上げの位置を移す。 */
function useMovedFocus(opened: string | null, list: RefObject<HTMLElement | null>) {
  const detail = useRef<HTMLElement>(null);
  const last = useRef<string | null>(null);
  useEffect(() => {
    if (opened === last.current) return;
    // 画面の幅によって隠している行は、選ばない。
    const row = [...(list.current?.querySelectorAll('a') ?? [])].find(
      (link) => link.getAttribute('href') === last.current && link.offsetParent !== null,
    );
    (opened === null ? (row ?? list.current) : detail.current)?.focus({ preventScroll: true });
    last.current = opened;
  }, [opened, list]);
  return detail;
}
