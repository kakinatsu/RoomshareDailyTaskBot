//! 画面が使う TypeScript の型を、この crate の型から作る。

use crate::bill::{BillEntry, BillToPreview, RegisterBill, SeenBill, SkipBill};
use crate::entry::{
    BalanceChange, CancelExpense, Candidate, CorrectExpense, CorrectionToPreview, ExpenseInput,
    ExpensePreview, ExpenseToChange, InputProblem, NewExpense, NotRecorded, PastExpense,
    PreviewRow, Recorded, RegisterExpense, Rest, SeenExpense, ShareInput, TermsInput,
};
use crate::ledger::{
    Action, Balance, Change, Content, Found, Included, Ledger, Line, LineItem, Month, Occurrence,
    Reason, ReasonChoice, RecordDetail, SettlementDetail, SettlementState, Share, Split, Step,
    Transfer,
};
use crate::recurring::{
    Cell, Column, LastTime, OccurrenceDetail, OccurrenceStatus, Planned, RecurringRow,
    RecurringTable, RuleDetail, SkipStep, TermShare, Terms, WaitingBill,
};
use crate::setup::{
    CreateRule, EndRule, Left, NewRule, RuleInput, RulePreview, RuleSaved, RuleToEnd,
};
use crate::tasks::{
    Deadline, DeadlineNearness, Done, FinishedMonth, FinishedTask, Menu, OpenTask, TaskBoard,
    TaskChange, TaskDetail, TaskStanding, TaskStep, TaskStepAction,
};
use crate::value::{Amount, Fraction, Moment, Months, Sign, Who};
use ts_rs::{Config, TS};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/src/api-types.ts");

macro_rules! declarations {
    ($config:expr, $($type:ty),* $(,)?) => {
        [$(format!("export {}\n", <$type>::decl($config))),*].join("\n")
    };
}

#[test]
fn 画面の型は_この窓口の型と同じ() {
    let config = Config::new().with_large_int("number");
    let expected = format!(
        "// crates/web の型から作るファイル。直すときは Rust の型を直し、\n// UPDATE_TYPES=1 cargo test -p roomshare-web で作り直す。\n\n{}",
        declarations!(
            &config, Sign, Fraction, Amount, Moment, Months, Who, Balance, Ledger, Found, Month,
            Line, LineItem, Transfer, RecordDetail, Content, Share, Split, SettlementState, Step,
            Action, Reason, ReasonChoice, Change, Occurrence, SettlementDetail, Included,
            WaitingBill, RecurringTable, Column, RecurringRow, Cell, OccurrenceStatus, LastTime,
            OccurrenceDetail, SkipStep, RuleDetail, Planned, Terms, TermShare, Menu, TaskBoard,
            OpenTask, FinishedTask, Done, FinishedMonth, Deadline, DeadlineNearness, TaskDetail,
            TaskStanding, TaskStep, TaskStepAction, TaskChange, ExpenseInput, TermsInput,
            ShareInput, NewExpense, Candidate, ExpensePreview, PreviewRow, Rest, InputProblem,
            PastExpense, RegisterExpense, ExpenseToChange, SeenExpense, BalanceChange,
            CorrectionToPreview, CorrectExpense, CancelExpense, BillEntry, SeenBill, BillToPreview, RegisterBill, SkipBill, RuleInput, NewRule, RulePreview, CreateRule, Left, RuleToEnd, EndRule, RuleSaved, Recorded, NotRecorded,
        )
    );
    if std::env::var_os("UPDATE_TYPES").is_some() {
        std::fs::write(FILE, &expected).unwrap();
    }
    assert_eq!(std::fs::read_to_string(FILE).unwrap_or_default(), expected);
}
