//! 会計メンバーの手順の試験。保存先と Discord はメモリの上に置く。
#![allow(
    clippy::wildcard_enum_match_arm,
    reason = "試験では期待しない分岐をその場で落とす"
)]
use super::*;
use roomshare_domain::member::Participation;
use std::cell::RefCell;

fn user(id: &str) -> DiscordUserId {
    DiscordUserId::parse(id).unwrap()
}

fn no(n: u64) -> MemberNo {
    MemberNo::new(n).unwrap()
}

fn member(n: u64, name: &str, account: &str, participation: Participation) -> Member {
    Member {
        no: no(n),
        name: DisplayName::parse(name).unwrap(),
        account: user(account),
        participation,
    }
}

fn roster() -> Roster {
    Roster::new([
        member(1, "なつ", "1001", Participation::Active),
        member(2, "ゆき", "1002", Participation::Inactive),
    ])
    .unwrap()
}

/// 名簿と変更の記録。`conflicts` 回だけ、書くときにほかの変更が先に入ったことにする。
struct Memory {
    roster: RefCell<VersionedRoster>,
    changes: RefCell<Vec<(InteractionId, MemberChange, u64)>>,
    conflicts: RefCell<usize>,
    reads: RefCell<usize>,
}

impl Memory {
    fn new(roster: Roster) -> Self {
        Self {
            roster: RefCell::new(VersionedRoster { roster, version: 4 }),
            changes: RefCell::new(vec![]),
            conflicts: RefCell::new(0),
            reads: RefCell::new(0),
        }
    }
}

impl MemberStore for Memory {
    async fn roster(&self) -> AppResult<VersionedRoster> {
        *self.reads.borrow_mut() += 1;
        Ok(self.roster.borrow().clone())
    }
    async fn recorded(&self, request: InteractionId) -> AppResult<Option<MemberNo>> {
        Ok(self
            .changes
            .borrow()
            .iter()
            .find(|(r, ..)| *r == request)
            .map(|(_, c, _)| c.no()))
    }
    async fn write(
        &self,
        request: InteractionId,
        _actor: DiscordUserId,
        version: u64,
        change: &MemberChange,
        _at: Timestamp,
    ) -> AppResult<Write> {
        if *self.conflicts.borrow() > 0 {
            *self.conflicts.borrow_mut() -= 1;
            return Ok(Write::Conflict);
        }
        let mut current = self.roster.borrow_mut();
        assert_eq!(current.version, version);
        current.roster = current.roster.apply(change).unwrap();
        current.version += 1;
        self.changes
            .borrow_mut()
            .push((request, change.clone(), version + 1));
        Ok(Write::Done)
    }
}

/// Discord の名前。`None` は読めない。
struct Directory(Option<Option<DiscordProfile>>);

impl MemberDirectory for Directory {
    async fn profile(
        &self,
        _account: DiscordUserId,
    ) -> Result<Option<DiscordProfile>, ProfileUnavailable> {
        self.0.clone().ok_or(ProfileUnavailable)
    }
}

struct Clock;

impl MemberRuntime for Clock {
    fn now(&self) -> AppResult<Timestamp> {
        Ok(Timestamp::from_unix_millis(1_000).unwrap())
    }
}

fn profile(nick: &str) -> DiscordProfile {
    DiscordProfile {
        nick: Some(nick.into()),
        global_name: None,
        username: "user".into(),
        bot: false,
    }
}

fn run(
    store: &Memory,
    directory: Option<Option<DiscordProfile>>,
    request: &str,
    command: MemberCommand,
) -> Result<MemberScreen, MemberFailure> {
    let directory = Directory(directory);
    let members = Members {
        store,
        directory: &directory,
        runtime: &Clock,
        request: InteractionId::parse(request).unwrap(),
        actor: user("1001"),
    };
    block_on(members.run(&command))
}

/// 試験の中の非同期を、その場で最後まで進める（メモリの保存先は待たない）。
fn block_on<T>(f: impl std::future::Future<Output = T>) -> T {
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("メモリの保存先は待たない"),
    }
}

fn join(account: &str) -> MemberCommand {
    MemberCommand::Change(ChangeCommand::Join(Target::User(user(account))))
}

#[test]
fn 一覧は名簿を読むだけで書かない() {
    let store = Memory::new(roster());
    let screen = run(&store, None, "9001", MemberCommand::List(ListState::All)).unwrap();
    assert_eq!(
        screen,
        MemberScreen::List {
            roster: roster(),
            state: ListState::All
        }
    );
    assert!(store.changes.borrow().is_empty());
}

#[test]
fn 未登録の人は今の_discord_の名前で登録する() {
    let store = Memory::new(roster());
    let screen = run(&store, Some(Some(profile("はる"))), "9001", join("1003")).unwrap();
    let MemberScreen::Decided { before, outcome } = screen else {
        panic!("{screen:?}")
    };
    assert_eq!(before, roster());
    let expected = MemberChange::Register(member(3, "はる", "1003", Participation::Active));
    assert_eq!(outcome, MemberOutcome::Changed(expected.clone()));
    assert_eq!(
        *store.changes.borrow(),
        vec![(InteractionId::parse("9001").unwrap(), expected, 5)]
    );
}

#[test]
fn 変える必要がなければ書かない() {
    let store = Memory::new(roster());
    let screen = run(&store, None, "9001", join("1001")).unwrap();
    assert_eq!(
        screen,
        MemberScreen::Decided {
            before: roster(),
            outcome: MemberOutcome::AlreadyActive(no(1))
        }
    );
    assert!(store.changes.borrow().is_empty());
}

#[test]
fn 同じ指示の再送は今の名簿で示し_書き直さない() {
    let store = Memory::new(roster());
    run(&store, None, "9001", join("1002")).unwrap();
    let again = run(&store, None, "9001", join("1002")).unwrap();
    assert_eq!(
        again,
        MemberScreen::Replayed(Some(member(2, "ゆき", "1002", Participation::Active)))
    );
    assert_eq!(store.changes.borrow().len(), 1);
}

#[test]
fn ほかの変更と重なれば読み直して判定し直す() {
    let store = Memory::new(roster());
    *store.conflicts.borrow_mut() = 2;
    run(&store, None, "9001", join("1002")).unwrap();
    assert_eq!(*store.reads.borrow(), 3);
    assert_eq!(store.changes.borrow().len(), 1);
}

#[test]
fn 三回重なり続ければあきらめる() {
    let store = Memory::new(roster());
    *store.conflicts.borrow_mut() = 3;
    assert_eq!(
        run(&store, None, "9001", join("1002")),
        Err(MemberFailure::Busy)
    );
    assert!(store.changes.borrow().is_empty());
}

#[test]
fn discord_の名前を読めなければ書かない() {
    let store = Memory::new(roster());
    assert_eq!(
        run(&store, None, "9001", join("1003")),
        Err(MemberFailure::Profile(ProfileUnavailable))
    );
    assert!(store.changes.borrow().is_empty());
}

#[test]
fn 名前の指定は対象がいることを確かめてから検証する() {
    let store = Memory::new(roster());
    let rename = |n: u64, name: &str| {
        MemberCommand::Change(ChangeCommand::Rename(
            Target::Member(no(n)),
            Some(name.into()),
        ))
    };
    assert_eq!(
        run(&store, None, "9001", rename(9, "")),
        Err(MemberFailure::Rejected {
            roster: roster(),
            error: MemberError::UnknownMember(no(9))
        })
    );
    assert!(matches!(
        run(&store, None, "9002", rename(1, "")),
        Err(MemberFailure::Rejected {
            error: MemberError::InvalidName(_),
            ..
        })
    ));
}

#[test]
fn 名前を省いた改名はサーバーにいなければ断る() {
    let store = Memory::new(roster());
    let command = MemberCommand::Change(ChangeCommand::Rename(Target::Member(no(2)), None));
    assert_eq!(
        run(&store, Some(None), "9001", command),
        Err(MemberFailure::Rejected {
            roster: roster(),
            error: MemberError::NotInServer(no(2))
        })
    );
}

#[test]
fn 停止中の人の脱退は書かずに停止中と答える() {
    let store = Memory::new(roster());
    let command = MemberCommand::Change(ChangeCommand::Leave(Target::Member(no(2)), None));
    assert_eq!(
        run(&store, None, "9001", command).unwrap(),
        MemberScreen::Decided {
            before: roster(),
            outcome: MemberOutcome::AlreadyInactive(no(2))
        }
    );
}

#[test]
fn 再送は判定より先に答える() {
    let store = Memory::new(roster());
    run(&store, None, "9001", join("1002")).unwrap();
    let unknown = MemberCommand::Change(ChangeCommand::Leave(Target::Member(no(9)), None));
    assert!(matches!(
        run(&store, None, "9001", unknown).unwrap(),
        MemberScreen::Replayed(Some(_))
    ));
}
