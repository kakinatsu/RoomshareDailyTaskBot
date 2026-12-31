import { LedgerPage } from './LedgerPage.tsx';
import { RecurringPage } from './RecurringPage.tsx';
import { Link, Router } from './route.tsx';

const PAGES = [
  { path: '/', name: '台帳', under: ['/record', '/settlement'] },
  { path: '/recurring', name: '定期支払い', under: [] },
  { path: '/tasks', name: 'タスク', under: [] },
] as const;

export function Pages() {
  return (
    <Router>
      {(url) => {
        const current =
          PAGES.find(({ path, under }) => [path, ...under].some((known) => known === url.pathname)) ?? PAGES[0];
        return (
          <div className="frame">
            <nav aria-label="メニュー">
              {PAGES.map((page) => (
                <Link key={page.path} to={page.path} current={page === current}>
                  {page.name}
                </Link>
              ))}
            </nav>
            <Page path={current.path} name={current.name} url={url} />
          </div>
        );
      }}
    </Router>
  );
}

function Page({ path, name, url }: { path: (typeof PAGES)[number]['path']; name: string; url: URL }) {
  switch (path) {
    case '/':
      return <LedgerPage url={url} />;
    case '/recurring':
      return <RecurringPage url={url} />;
    case '/tasks':
      return (
        <main className="empty">
          <h1>{name}</h1>
          <p className="note">この画面は、これから作ります。</p>
        </main>
      );
  }
}
