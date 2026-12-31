import { type MouseEvent, type ReactNode, createContext, useCallback, useContext, useEffect, useState } from 'react';

const Go = createContext<(to: string) => void>(() => {});

const here = () => window.location.pathname + window.location.search;

/** 今のアドレスと、画面を移る関数を配る。 */
export function Router({ children }: { children: (url: URL) => ReactNode }) {
  const [address, setAddress] = useState(here);
  useEffect(() => {
    const moved = () => setAddress(here());
    window.addEventListener('popstate', moved);
    return () => window.removeEventListener('popstate', moved);
  }, []);
  const go = useCallback((to: string) => {
    if (to !== here()) window.history.pushState(null, '', to);
    setAddress(to);
  }, []);
  return <Go value={go}>{children(new URL(address, window.location.origin))}</Go>;
}

export function Link(props: { to: string; current?: boolean; className?: string; children: ReactNode }) {
  const go = useContext(Go);
  const click = (event: MouseEvent) => {
    // 新しいタブで開く操作は、ブラウザーに任せる。
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    go(props.to);
  };
  return (
    <a href={props.to} className={props.className} aria-current={props.current ? 'page' : undefined} onClick={click}>
      {props.children}
    </a>
  );
}
