import type { Deadline, TaskChange, TaskDetail, TaskStepAction } from './api-types.ts';
import { longDay, whoName } from './format.ts';
import { Loaded } from './LedgerPage.tsx';
import { type Difference, Fact, StepView, words } from './RecordView.tsx';
import { useRemote } from './remote.ts';

const ACTIONS: Record<TaskStepAction, string> = {
  added: '追加',
  changed: '変更',
  completed: '完了',
  reopened: '未完了に戻した',
  cancelled: '取りやめ',
  addUndone: '追加を元に戻した',
  changeUndone: '変更を元に戻した',
  completionUndone: '完了を元に戻した',
  reopeningUndone: '未完了に戻したのを元に戻した',
};

export function TaskView({ id }: { id: string }) {
  const { remote, reload } = useRemote<TaskDetail>(`/api/task?${new URLSearchParams({ id })}`);
  return (
    <Loaded remote={remote} reload={reload} missing="このタスクは見つかりませんでした。">
      {({ title, state, deadline, assignees, memo, steps }) => (
        <article className="detail">
          <h1>{title}</h1>
          {state !== 'open' && <p className="badge">{state === 'done' ? '完了' : '取りやめ'}</p>}
          <dl className="facts">
            <Fact name="期限">
              {deadline ? (
                <span className={deadline.nearness === 'overdue' ? 'overdue' : undefined}>
                  {exact(deadline)}
                  {deadline.nearness === 'overdue' && '（過ぎています）'}
                </span>
              ) : (
                'なし'
              )}
            </Fact>
            <Fact name="担当">{assignees.map(whoName).join('・') || 'なし'}</Fact>
            {memo && <Fact name="メモ">{memo}</Fact>}
          </dl>
          <section>
            <h2>このタスクの変更</h2>
            <ol className="steps">
              {steps.map(({ at, actor, action, reason, changes }, index) => (
                <li key={index}>
                  <StepView
                    at={at}
                    actor={actor}
                    action={ACTIONS[action]}
                    reason={reason}
                    differences={changes.map(describe)}
                  />
                </li>
              ))}
            </ol>
          </section>
        </article>
      )}
    </Loaded>
  );
}

const exact = ({ day, time }: Deadline) => [longDay(day), time].filter(Boolean).join(' ');

function describe(change: TaskChange): Difference {
  switch (change.field) {
    case 'title':
      return words('件名', change);
    case 'deadline':
      return words('期限', {
        before: change.before ? exact(change.before) : '',
        after: change.after ? exact(change.after) : '',
      });
    case 'assignees':
      return words('担当', {
        before: change.before.map(whoName).join('・'),
        after: change.after.map(whoName).join('・'),
      });
    case 'memo':
      return words('メモ', change);
  }
}
