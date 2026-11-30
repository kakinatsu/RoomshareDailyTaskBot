use super::*;
use chrono::{FixedOffset, TimeZone};

fn jst(y: i32, m: u32, d: u32, h: u32, mi: u32) -> Timestamp {
    let at = FixedOffset::east_opt(9 * 3600)
        .unwrap()
        .with_ymd_and_hms(y, m, d, h, mi, 0)
        .single()
        .unwrap();
    Timestamp::from_signed_unix_millis(at.timestamp_millis())
}

/// 2026/11/25 12:00（JST）。
fn now() -> Timestamp {
    jst(2026, 11, 25, 12, 0)
}

fn due(text: &str) -> Result<Option<Timestamp>, InputError> {
    Due::parse(text, now()).map(|d| d.map(Due::at))
}

fn user(id: &str) -> DiscordUserId {
    DiscordUserId::parse(id).unwrap()
}

const ME: &str = "123456789012345678";
const OTHER: &str = "999";

fn input(title: &str) -> TaskInput {
    TaskInput {
        title: title.into(),
        ..TaskInput::default()
    }
}

fn command(action: TaskAction) -> TaskCommand {
    TaskCommand {
        task: TaskId::parse("T-test").unwrap(),
        actor: user(ME),
        action,
    }
}

fn change(expected: Option<Revision>, change: TaskChange) -> TaskCommand {
    command(TaskAction::Change { expected, change })
}

fn changed(outcome: TaskOutcome) -> (TaskEventKind, Task) {
    match outcome {
        TaskOutcome::Changed { kind, task } => (kind, task),
        TaskOutcome::Unchanged => panic!("変更なしになった"),
    }
}

fn created() -> Task {
    let cmd = command(TaskAction::Create(input("  ゴミ出し  ")));
    changed(cmd.decide(None, None, now()).unwrap()).1
}

fn apply(task: &Task, action: TaskChange, at: Timestamp) -> Result<TaskOutcome, TaskError> {
    change(Some(task.revision()), action).decide(Some(task), None, at)
}

fn event(kind: TaskEventKind, before: Option<Task>, after: Task, at: Timestamp) -> TaskEvent {
    TaskEvent::restore(user(ME), kind, at, before, after).unwrap()
}

fn undo(task: &Task, original: &TaskEvent, at: Timestamp) -> Result<TaskOutcome, TaskError> {
    change(Some(task.revision()), TaskChange::Undo).decide(Some(task), Some(original), at)
}

#[test]
fn 期限が空なら期限なし() {
    assert_eq!(due(""), Ok(None));
    assert_eq!(due("  　 "), Ok(None));
}

#[test]
fn 年を省くと今日以降で最も近い年になり時刻を省くと23時59分() {
    assert_eq!(due("12/1"), Ok(Some(jst(2026, 12, 1, 23, 59))));
    // 今日は、今日のうち。
    assert_eq!(due("11/25"), Ok(Some(jst(2026, 11, 25, 23, 59))));
    // 今日より前の日付は、翌年。
    assert_eq!(due("11/24 9:00"), Ok(Some(jst(2027, 11, 24, 9, 0))));
}

#[test]
fn 年を省いた2月29日は次のうるう年になる() {
    assert_eq!(due("2/29"), Ok(Some(jst(2028, 2, 29, 23, 59))));
}

#[test]
fn 年を書いた期限は過去でも受ける() {
    assert_eq!(due("2020/1/2 03:04"), Ok(Some(jst(2020, 1, 2, 3, 4))));
}

#[test]
fn 全角の数字と区切りを受ける() {
    assert_eq!(due("１２／１ ９：３０"), Ok(Some(jst(2026, 12, 1, 9, 30))));
}

#[test]
fn 期限の誤った形を拒む() {
    for text in [
        "12",
        "12/",
        "/1",
        "1/2/3/4",
        "a/1",
        "12/1 9",
        "12/1 9:",
        "12/1 9:00 x",
        "2/30",
        "2027/2/29",
        "0/1/1",
        "10000/1/1",
        "12/1 24:00",
        "12/1 9:60",
        "１２/１ ９時",
        "99999999999/1",
    ] {
        assert_eq!(due(text), Err(InputError::Deadline), "{text}");
    }
}

#[test]
fn 期限はフォームに戻して打ち直すと同じになる() {
    let at = due("2/29 7:05").unwrap().unwrap();
    let text = Due::from_timestamp(at).to_input();
    assert_eq!(text, "2028/02/29 07:05");
    assert_eq!(due(&text), Ok(Some(at)));
}

#[test]
fn 件名は前後の空白を除いて保存し空なら拒む() {
    assert_eq!(created().content().title.as_str(), "ゴミ出し");
    assert_eq!(input(" 　").validate(now()), Err(InputError::Title));
}

#[test]
fn 文字数の上限はutf16で数える() {
    // 絵文字は UTF-16 で 2 単位。
    assert!(input(&"😀".repeat(50)).validate(now()).is_ok());
    assert_eq!(
        input(&format!("{}a", "😀".repeat(50))).validate(now()),
        Err(InputError::Title)
    );
    let mut long = input("t");
    long.description = "a".repeat(TEXT_MAX_UNITS);
    assert!(long.validate(now()).is_ok());
    long.description.push('a');
    assert_eq!(long.validate(now()), Err(InputError::Description));
}

#[test]
fn 担当者は25人までで重複と誤ったidを拒む() {
    let ids: Vec<String> = (1..=26).map(|n| n.to_string()).collect();
    let mut i = input("t");
    i.assignees = ids[..25].to_vec();
    assert!(i.validate(now()).is_ok());
    i.assignees = ids.clone();
    assert_eq!(i.validate(now()), Err(InputError::Assignees));
    for bad in [
        vec!["1", "1"],
        vec!["0"],
        vec!["0123"],
        vec!["abc"],
        vec![""],
    ] {
        i.assignees = bad.iter().map(|s| s.to_string()).collect();
        assert_eq!(i.validate(now()), Err(InputError::Assignees), "{bad:?}");
    }
}

#[test]
fn 誤りは件名_説明_担当者_期限の順に一つだけ返す() {
    let all_bad = TaskInput {
        title: String::new(),
        description: "a".repeat(TEXT_MAX_UNITS + 1),
        deadline: "x".into(),
        assignees: vec!["x".into()],
    };
    assert_eq!(all_bad.validate(now()), Err(InputError::Title));
    let i = TaskInput {
        title: "t".into(),
        ..all_bad
    };
    assert_eq!(i.validate(now()), Err(InputError::Description));
    let i = TaskInput {
        description: String::new(),
        ..i
    };
    assert_eq!(i.validate(now()), Err(InputError::Assignees));
    let i = TaskInput {
        assignees: vec![],
        ..i
    };
    assert_eq!(i.validate(now()), Err(InputError::Deadline));
}

#[test]
fn 作成すると版1の未完了で作成者と時刻が入る() {
    let t = created();
    assert_eq!(t.revision(), Revision::FIRST);
    assert_eq!(t.state(), TaskState::Open);
    assert_eq!(t.creator(), user(ME));
    assert_eq!((t.created_at(), t.updated_at()), (now(), now()));
}

#[test]
fn すでにあるタスクは作成できない() {
    let t = created();
    let cmd = command(TaskAction::Create(input("x")));
    assert_eq!(cmd.decide(Some(&t), None, now()), Err(TaskError::Stale));
}

#[test]
fn ないタスクは操作できない() {
    let cmd = change(Some(Revision::FIRST), TaskChange::Complete);
    assert_eq!(cmd.decide(None, None, now()), Err(TaskError::Missing));
}

#[test]
fn 完了すると版が上がり再開で戻る() {
    let t = created();
    let later = jst(2026, 11, 25, 13, 0);
    let (kind, done) = changed(apply(&t, TaskChange::Complete, later).unwrap());
    assert_eq!(kind, TaskEventKind::Complete);
    assert_eq!(done.state(), TaskState::Done);
    assert_eq!(done.revision(), Revision::new(2).unwrap());
    assert_eq!((done.created_at(), done.updated_at()), (now(), later));
    let (kind, open) = changed(apply(&done, TaskChange::Reopen, later).unwrap());
    assert_eq!(kind, TaskEventKind::Reopen);
    assert_eq!(open.state(), TaskState::Open);
}

#[test]
fn すでに求めた状態なら古い版でも変更なし() {
    let t = created();
    let done = changed(apply(&t, TaskChange::Complete, now()).unwrap()).1;
    // 版1を見ていた人が、もう一度「完了」を押した。
    let again = change(Some(Revision::FIRST), TaskChange::Complete);
    assert_eq!(
        again.decide(Some(&done), None, now()),
        Ok(TaskOutcome::Unchanged)
    );
    // 再開済み（未完了）のタスクを、古い版や版なしで再開した。
    let reopened = changed(apply(&done, TaskChange::Reopen, now()).unwrap()).1;
    for expected in [Some(Revision::FIRST), None] {
        let reopen = change(expected, TaskChange::Reopen);
        assert_eq!(
            reopen.decide(Some(&reopened), None, now()),
            Ok(TaskOutcome::Unchanged)
        );
    }
    // 取消済みのタスクを、古い版で取り消した。理由は確かめない。
    let cancelled = changed(apply(&t, TaskChange::Cancel("不要".into()), now()).unwrap()).1;
    let cancel = change(Some(Revision::FIRST), TaskChange::Cancel(String::new()));
    assert_eq!(
        cancel.decide(Some(&cancelled), None, now()),
        Ok(TaskOutcome::Unchanged)
    );
}

#[test]
fn 古い版を見ていた操作は拒む() {
    let t = created();
    let edited = changed(apply(&t, TaskChange::Edit(input("新しい件名")), now()).unwrap()).1;
    let stale = change(Some(Revision::FIRST), TaskChange::Complete);
    assert_eq!(
        stale.decide(Some(&edited), None, now()),
        Err(TaskError::Stale)
    );
}

#[test]
fn 同じ中身への編集は変更なし() {
    let t = created();
    assert_eq!(
        apply(&t, TaskChange::Edit(input("ゴミ出し")), now()),
        Ok(TaskOutcome::Unchanged)
    );
}

#[test]
fn 未完了でないタスクは編集_完了_取消できない() {
    let done = changed(apply(&created(), TaskChange::Complete, now()).unwrap()).1;
    assert_eq!(
        apply(&done, TaskChange::Edit(input("x")), now()),
        Err(TaskError::Stale)
    );
    assert_eq!(
        apply(&done, TaskChange::Cancel("理由".into()), now()),
        Err(TaskError::Stale)
    );
}

#[test]
fn 取消には理由が要る() {
    let t = created();
    assert_eq!(
        apply(&t, TaskChange::Cancel(" ".into()), now()),
        Err(TaskError::Reason)
    );
    assert_eq!(
        apply(
            &t,
            TaskChange::Cancel("a".repeat(TEXT_MAX_UNITS + 1)),
            now()
        ),
        Err(TaskError::Reason)
    );
    let (kind, c) = changed(apply(&t, TaskChange::Cancel("不要".into()), now()).unwrap());
    assert_eq!(
        (kind, c.state()),
        (TaskEventKind::Cancel, TaskState::Cancelled)
    );
}

#[test]
fn 作成を戻すと取消になる() {
    let t = created();
    let e = event(TaskEventKind::Create, None, t.clone(), now());
    let (kind, back) = changed(undo(&t, &e, now()).unwrap());
    assert_eq!(kind, TaskEventKind::UndoCreate);
    assert_eq!(back.state(), TaskState::Cancelled);
    assert_eq!(back.revision(), Revision::new(2).unwrap());
}

#[test]
fn 編集_完了_再開を戻すと前の中身と状態に戻り版は上がる() {
    let t = created();
    let edited = changed(apply(&t, TaskChange::Edit(input("新")), now()).unwrap()).1;
    let e = event(TaskEventKind::Edit, Some(t.clone()), edited.clone(), now());
    let (kind, back) = changed(undo(&edited, &e, now()).unwrap());
    assert_eq!(kind, TaskEventKind::Undo);
    assert_eq!(back.content(), t.content());
    assert_eq!(back.revision(), Revision::new(3).unwrap());

    let done = changed(apply(&t, TaskChange::Complete, now()).unwrap()).1;
    let e = event(
        TaskEventKind::Complete,
        Some(t.clone()),
        done.clone(),
        now(),
    );
    assert_eq!(
        changed(undo(&done, &e, now()).unwrap()).1.state(),
        TaskState::Open
    );

    let reopened = changed(apply(&done, TaskChange::Reopen, now()).unwrap()).1;
    let e = event(
        TaskEventKind::Reopen,
        Some(done.clone()),
        reopened.clone(),
        now(),
    );
    assert_eq!(
        changed(undo(&reopened, &e, now()).unwrap()).1.state(),
        TaskState::Done
    );
}

#[test]
fn 戻せるのは本人だけで10分まで() {
    let t = created();
    let e = event(TaskEventKind::Create, None, t.clone(), now());
    let other = TaskCommand {
        actor: user(OTHER),
        ..change(Some(t.revision()), TaskChange::Undo)
    };
    assert_eq!(
        other.decide(Some(&t), Some(&e), now()),
        Err(TaskError::Owner)
    );
    let just_before = now().checked_add(Duration::from_millis(599_999)).unwrap();
    assert!(undo(&t, &e, just_before).is_ok());
    let end = now().checked_add(UNDO_WINDOW).unwrap();
    assert_eq!(undo(&t, &e, end), Err(TaskError::Expired));
}

#[test]
fn 後から変わったタスクや取消は戻せない() {
    let t = created();
    let e = event(TaskEventKind::Create, None, t.clone(), now());
    let edited = changed(apply(&t, TaskChange::Edit(input("新")), now()).unwrap()).1;
    assert_eq!(undo(&edited, &e, now()), Err(TaskError::Stale));

    let c = changed(apply(&t, TaskChange::Cancel("不要".into()), now()).unwrap()).1;
    let e = event(TaskEventKind::Cancel, Some(t.clone()), c.clone(), now());
    assert_eq!(undo(&c, &e, now()), Err(TaskError::Stale));
}

#[test]
fn 戻す記録がなければ戻せない() {
    let t = created();
    assert_eq!(
        change(Some(t.revision()), TaskChange::Undo).decide(Some(&t), None, now()),
        Err(TaskError::Missing)
    );
}

#[test]
fn 件名の長さは前後の空白を除く前の値で数える() {
    assert_eq!(
        input(&format!(" {}", "a".repeat(TITLE_MAX_UNITS))).validate(now()),
        Err(InputError::Title)
    );
}

#[test]
fn 版のない変更の依頼は古い版として拒む() {
    let t = created();
    let cmd = change(None, TaskChange::Complete);
    assert_eq!(cmd.decide(Some(&t), None, now()), Err(TaskError::Stale));
}

#[test]
fn 未完了かどうかは入力や理由より先に確かめる() {
    let done = changed(apply(&created(), TaskChange::Complete, now()).unwrap()).1;
    assert_eq!(
        apply(&done, TaskChange::Edit(input("")), now()),
        Err(TaskError::Stale)
    );
    let reopened = changed(apply(&done, TaskChange::Reopen, now()).unwrap()).1;
    let done_again = changed(apply(&reopened, TaskChange::Complete, now()).unwrap()).1;
    assert_eq!(
        apply(&done_again, TaskChange::Cancel(" ".into()), now()),
        Err(TaskError::Stale)
    );
}

#[test]
fn 元に戻すときは本人_時間_版の順に確かめる() {
    let t = created();
    let e = event(TaskEventKind::Create, None, t.clone(), now());
    let edited = changed(apply(&t, TaskChange::Edit(input("新")), now()).unwrap()).1;
    let late = now().checked_add(UNDO_WINDOW).unwrap();
    let other = TaskCommand {
        actor: user(OTHER),
        ..change(Some(edited.revision()), TaskChange::Undo)
    };
    // 他人で、時間も過ぎて、版も古い → 本人でない。
    assert_eq!(
        other.decide(Some(&edited), Some(&e), late),
        Err(TaskError::Owner)
    );
    // 本人で、時間が過ぎて、版も古い → 時間切れ。
    assert_eq!(undo(&edited, &e, late), Err(TaskError::Expired));
}

#[test]
fn 時計が戻っていても元に戻せて_その版を読み戻せる() {
    let t = created();
    let e = event(TaskEventKind::Create, None, t.clone(), now());
    let earlier = jst(2026, 11, 25, 11, 59);
    let back = changed(undo(&t, &e, earlier).unwrap()).1;
    assert!(back.updated_at() < back.created_at());
    let restored = Task::restore(
        back.id().clone(),
        back.revision(),
        back.content().clone(),
        back.state(),
        back.creator(),
        back.created_at(),
        back.updated_at(),
    );
    assert_eq!(restored, back);
}

#[test]
fn 元に戻す操作そのものは戻せない() {
    let t = created();
    let e = event(TaskEventKind::Create, None, t.clone(), now());
    let (_, back) = changed(undo(&t, &e, now()).unwrap());
    let e = event(
        TaskEventKind::UndoCreate,
        Some(t.clone()),
        back.clone(),
        now(),
    );
    assert_eq!(undo(&back, &e, now()), Err(TaskError::Stale));

    let edited = changed(apply(&t, TaskChange::Edit(input("新")), now()).unwrap()).1;
    let e = event(TaskEventKind::Edit, Some(t.clone()), edited.clone(), now());
    let (_, back) = changed(undo(&edited, &e, now()).unwrap());
    let e = event(
        TaskEventKind::Undo,
        Some(edited.clone()),
        back.clone(),
        now(),
    );
    assert_eq!(undo(&back, &e, now()), Err(TaskError::Stale));
}

#[test]
fn 戻すと作成者と作成時刻を保ち更新時刻を今にする() {
    let t = created();
    let later = jst(2026, 11, 25, 12, 5);
    let done = changed(apply(&t, TaskChange::Complete, now()).unwrap()).1;
    let e = event(
        TaskEventKind::Complete,
        Some(t.clone()),
        done.clone(),
        now(),
    );
    let back = changed(undo(&done, &e, later).unwrap()).1;
    assert_eq!(back.state(), TaskState::Open);
    assert_eq!(back.creator(), t.creator());
    assert_eq!((back.created_at(), back.updated_at()), (now(), later));
}

#[test]
fn 矛盾した記録は読み戻せない() {
    let t = created();
    let edited = changed(apply(&t, TaskChange::Edit(input("新")), now()).unwrap()).1;
    // 作成以外なのに前の版がない。
    assert!(
        TaskEvent::restore(user(ME), TaskEventKind::Edit, now(), None, edited.clone()).is_none()
    );
    // 作成なのに前の版がある。
    assert!(TaskEvent::restore(
        user(ME),
        TaskEventKind::Create,
        now(),
        Some(t.clone()),
        edited.clone()
    )
    .is_none());
    // 前の版が1つ前でない。
    assert!(TaskEvent::restore(
        user(ME),
        TaskEventKind::Edit,
        now(),
        Some(edited.clone()),
        edited.clone()
    )
    .is_none());
}

#[test]
fn 担当者の並びだけを変えた編集は変更になる() {
    let mut i = input("t");
    i.assignees = vec!["1".into(), "2".into()];
    let cmd = command(TaskAction::Create(i.clone()));
    let t = changed(cmd.decide(None, None, now()).unwrap()).1;
    i.assignees.reverse();
    let (kind, _) = changed(apply(&t, TaskChange::Edit(i), now()).unwrap());
    assert_eq!(kind, TaskEventKind::Edit);
}

#[test]
fn 期限の境界() {
    // 年 9999 は受ける。
    assert_eq!(due("9999/12/31"), Ok(Some(jst(9999, 12, 31, 23, 59))));
    // 今日のうちの過ぎた時刻は、今年のまま（年を進めるのは日付が過ぎたときだけ）。
    assert_eq!(due("11/25 9:00"), Ok(Some(jst(2026, 11, 25, 9, 0))));
    // 区切りの空白は、いくつあってもよい。
    assert_eq!(due("12/1 　 9:30"), Ok(Some(jst(2026, 12, 1, 9, 30))));
}
