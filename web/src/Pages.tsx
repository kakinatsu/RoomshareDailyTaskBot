import type { Menu } from './api-types.ts';
import { entryAddress, EntryKeeper, NEW_EXPENSE, NEW_RULE } from './entry.tsx';
import { LedgerPage } from './LedgerPage.tsx';
import { RecurringPage } from './RecurringPage.tsx';
import { useRemote } from './remote.ts';
import { Link, Router } from './route.tsx';
import { TasksPage } from './TasksPage.tsx';

const PAGES = [
  { path: '/', name: '台帳', under: ['/record', '/settlement', NEW_EXPENSE, '/expense/correct', '/expense/cancel'] },
  { path: '/recurring', name: '定期支払い', under: [NEW_RULE, '/recurring/end'] },
  { path: '/tasks', name: 'タスク', under: ['/tasks/finished'] },
] as const;

export function Pages() {
  return (
    <Router>
      {(url) => {
        const current =
          PAGES.find(({ path, under }) => [path, ...under].some((known) => known === url.pathname)) ?? PAGES[0];
        return (
          <EntryKeeper address={entryAddress(url)}>
            <div className="frame">
              <Navigation current={current.path} />
              <Page path={current.path} url={url} />
            </div>
          </EntryKeeper>
        );
      }}
    </Router>
  );
}

type Path = (typeof PAGES)[number]['path'];

function Navigation({ current }: { current: Path }) {
  const { remote } = useRemote<Menu>('/api/menu', { moment: current });
  const open = remote.state === 'ready' ? remote.content.openTasks : 0;
  return (
    <nav aria-label="メニュー">
      {PAGES.map(({ path, name }) => (
        <Link key={path} to={path} current={path === current}>
          {name}
          {path === '/tasks' && open > 0 && ` ${open}件`}
        </Link>
      ))}
    </nav>
  );
}

function Page({ path, url }: { path: Path; url: URL }) {
  switch (path) {
    case '/':
      return <LedgerPage url={url} />;
    case '/recurring':
      return <RecurringPage url={url} />;
    case '/tasks':
      return <TasksPage url={url} />;
  }
}
