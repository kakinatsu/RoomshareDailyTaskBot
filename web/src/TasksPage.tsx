import { useEffect, useRef } from 'react';
import type { FinishedMonth, FinishedTask, OpenTask, TaskBoard } from './api-types.ts';
import { deadlineText, monthName, shortDay, whoName } from './format.ts';
import { Loaded } from './LedgerPage.tsx';
import { useRemote } from './remote.ts';
import { Link } from './route.tsx';
import { TaskView } from './TaskView.tsx';
import { TwoPane } from './TwoPane.tsx';

const TASKS = '/tasks';
const FINISHED = '/tasks/finished';

/** 一覧 `list` で、そのタスクを開くアドレス。 */
const address = (list: string, id: string) => `${list}?${new URLSearchParams({ id })}`;

export function TasksPage({ url }: { url: URL }) {
  const id = url.searchParams.get('id');
  const all = url.pathname === FINISHED;
  const shown = useRef(url.pathname);
  // 押したリンクが消える移動なので、キーボードと読み上げの位置を、移った先の一覧へ移す。
  useEffect(() => {
    if (shown.current !== url.pathname && !id) document.querySelector('main')?.focus();
    shown.current = url.pathname;
  }, [url.pathname, id]);
  return (
    <TwoPane
      opened={id && url.pathname + url.search}
      back={all ? { to: FINISHED, name: '終わったものへ戻る' } : { to: TASKS, name: 'タスクへ戻る' }}
      detail={id && <TaskView id={id} />}
    >
      {all ? <AllFinished opened={id} /> : <Board opened={id} />}
    </TwoPane>
  );
}

function Board({ opened }: { opened: string | null }) {
  const { remote, reload } = useRemote<TaskBoard>('/api/tasks');
  return (
    <>
      <h1>タスク</h1>
      <Loaded remote={remote} reload={reload}>
        {({ open, finished }) => (
          <>
            {open.length === 0 && <p className="note">未完了のタスクはありません。</p>}
            <ul>
              {open.map((task) => (
                <li key={task.task}>
                  <OpenRow task={task} current={task.task === opened} />
                </li>
              ))}
            </ul>
            {finished.length > 0 && (
              <section className="month">
                <header>
                  <h2>最近終わったもの</h2>
                </header>
                <FinishedRows rows={finished} list={TASKS} opened={opened} />
                <Link to={FINISHED} className="back">
                  終わったものをすべて見る
                </Link>
              </section>
            )}
          </>
        )}
      </Loaded>
    </>
  );
}

function AllFinished({ opened }: { opened: string | null }) {
  const { remote, reload } = useRemote<FinishedMonth[]>('/api/tasks/finished');
  return (
    <>
      <Link to={TASKS} className="back">
        タスクへ戻る
      </Link>
      <h1>終わったもの</h1>
      <Loaded remote={remote} reload={reload}>
        {(months) => (
          <>
            {months.length === 0 && <p className="note">終わったタスクは、まだありません。</p>}
            {months.map(({ month, rows }) => (
              <section key={month} className="month">
                <header>
                  <h2>{monthName(month)}</h2>
                </header>
                <FinishedRows rows={rows} list={FINISHED} opened={opened} />
              </section>
            ))}
          </>
        )}
      </Loaded>
    </>
  );
}

function OpenRow({ task: { task, title, deadline, assignees, added }, current }: { task: OpenTask; current: boolean }) {
  const people = assignees.map(whoName).join('・');
  const about = people || (deadline ? '' : `${shortDay(added.at.day)} に${whoName(added.actor)}が追加`);
  return (
    <Link to={address(TASKS, task)} current={current} className="row">
      <span className="what">
        <span className="title">{title}</span>
        <span className="note">
          {deadline && (
            <span className={deadline.nearness === 'overdue' ? 'overdue' : undefined}>{deadlineText(deadline)}</span>
          )}
          {deadline && about && '・'}
          {about}
        </span>
      </span>
    </Link>
  );
}

function FinishedRows({ rows, list, opened }: { rows: FinishedTask[]; list: string; opened: string | null }) {
  return (
    <ul>
      {rows.map(({ task, title, cancelled, ended }) => (
        <li key={task}>
          <Link to={address(list, task)} current={task === opened} className="row ended">
            <span className="what">
              <span className="title">{title}</span>
              <span className="note">
                {shortDay(ended.at.day)} に{whoName(ended.actor)}が{cancelled ? '取りやめ' : '完了'}
              </span>
            </span>
          </Link>
        </li>
      ))}
    </ul>
  );
}
