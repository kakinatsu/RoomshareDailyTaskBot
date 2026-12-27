//! 定期支払いの公開投稿。
use super::occurrence::occurrence_buttons;
use super::route::BillingRoute;
use super::schedule::{format_jst_datetime, occurrence_period, schedule_summary};
use super::terms::{split_text, terms_details};
use super::{checked, unavailable};
use crate::amount::grouped_number;
use crate::discord::{
    actor, button, embed_message, seconds, COLOR_ACCOUNTING, COLOR_MUTED, COLOR_SUCCESS,
};
use crate::error::{Problem, UiResult};
use roomshare_application::billing::*;
use roomshare_domain::billing::*;
use serde_json::{json, Value};

pub fn request(
    rule: &BillingRule,
    o: BillingOccurrence,
    members: &[roomshare_application::record::Member],
) -> UiResult<Value> {
    let form = rule.terms.form();
    let payer = members
        .iter()
        .find(|m| m.id().as_str() == form.payer)
        .ok_or(Problem::Ui(ja!("form.invalid_field")))?;
    let displayed = members
        .iter()
        .filter(|m| {
            m.id().as_str() == form.payer
                || form.participants.iter().any(|id| id == m.id().as_str())
        })
        .map(|m| roomshare_application::record::Person::new(m.id().clone(), m.name().clone()))
        .collect::<Vec<_>>();
    let name = |id: &str| {
        displayed
            .iter()
            .find(|p| p.id().as_str() == id)
            .map(|p| {
                crate::member_display::name(
                    p.id(),
                    p.name().as_str(),
                    displayed.iter().map(|p| (p.id(), p.name().as_str())),
                )
            })
            .unwrap_or_else(|| id.to_owned())
    };
    let mut v = embed_message(
        &ja!("billing.request_title", title = form.title),
        &ja!(
            "billing.request",
            payer = name(&form.payer),
            people = form
                .participants
                .iter()
                .map(|id| name(id))
                .collect::<Vec<_>>()
                .join("、"),
            period = occurrence_period(o)?,
            split = split_text(&form, &displayed)
        ),
        COLOR_ACCOUNTING,
        vec![occurrence_buttons(o, true, false)],
    );
    v["content"] = json!(payer
        .discord()
        .map(|id| format!("<@{id}>"))
        .unwrap_or_default());
    v["allowed_mentions"] = json!({"parse":[],"users":payer.discord().map(|id|vec![id.to_string()]).unwrap_or_default()});
    checked(v)
}

/// 定期設定作成の公開投稿。照合用IDは詳細画面だけに置く。
pub fn created(rule: &BillingRule) -> UiResult<Value> {
    let form = rule.terms.form();
    let title = match rule.terms.kind() {
        BillingKind::Fixed => ja!(
            "billing.created_fixed",
            amount = grouped_number(&form.amount),
            title = form.title
        ),
        BillingKind::Variable => ja!("billing.created_variable", title = form.title),
    };
    checked(embed_message(
        &title,
        &format!(
            "{}\n\n{}",
            terms_details(&rule.terms)?,
            schedule_summary(&rule.terms)?
        ),
        COLOR_ACCOUNTING,
        vec![vec![button(
            ja!("expense.detail"),
            &BillingRoute::Detail(rule.no, None).custom_id(),
        )]],
    ))
}

/// 定期設定終了の公開投稿。照合用IDは詳細画面だけに置く。
pub fn ended(rule: &BillingRule, post: &BillingEndingPost) -> UiResult<Value> {
    if post.rule != rule.no {
        return Err(Problem::Ui(ja!("confirmation.mismatch")));
    }
    let occurrence = rule
        .occurrence(post.last_month)
        .map_err(|_| Problem::Ui(ja!("billing.invalid_schedule")))?;
    let period = occurrence_period(occurrence)?;
    checked(embed_message(
        &ja!("billing.ended_post_title", title = rule.terms.form().title),
        &ja!(
            "billing.ended_post_body",
            actor = actor(roomshare_domain::Actor::Member(post.actor)),
            at = format_jst_datetime(post.at)?,
            period = period
        ),
        COLOR_MUTED,
        vec![vec![button(
            ja!("expense.detail"),
            &BillingRoute::Detail(rule.no, None).custom_id(),
        )]],
    ))
}

/// L05の解決後は通知先と操作部品を消す。
pub fn request_result(
    rule: &BillingRule,
    o: BillingOccurrence,
    resolution: RequestResolution<'_>,
) -> UiResult<Value> {
    let (skipped, line) = match resolution {
        RequestResolution::Skipped(skip) => (
            true,
            ja!(
                "billing.request_skipped",
                actor = format!("<@{}>", skip.actor),
                at = seconds(skip.at)
            ),
        ),
        RequestResolution::Registered(event) => {
            let r = event.receipt().ok_or_else(unavailable)?;
            let amount = match &r.preview {
                roomshare_application::record::Preview::Expense { expense, .. } => {
                    grouped_number(&expense.terms().amount().as_integer().to_string())
                }
                roomshare_application::record::Preview::Adjustment { .. } => {
                    return Err(unavailable())
                }
            };
            (
                false,
                ja!(
                    "billing.request_registered",
                    actor = actor(event.actor()),
                    amount = amount,
                    at = seconds(r.at)
                ),
            )
        }
    };
    resolved_request(rule, o, skipped, &line)
}

/// L05の解決後は通知先と操作部品を消す。
pub fn resolved_request(
    rule: &BillingRule,
    o: BillingOccurrence,
    skipped: bool,
    line: &str,
) -> UiResult<Value> {
    checked(embed_message(
        &ja!(
            "billing.request_result_title",
            icon = if skipped { "" } else { "✅ " },
            period = occurrence_period(o)?,
            title = rule.terms.form().title
        ),
        line,
        if skipped { COLOR_MUTED } else { COLOR_SUCCESS },
        vec![],
    ))
}

pub enum RequestResolution<'a> {
    Skipped(&'a BillingSkip),
    Registered(&'a roomshare_application::ledger::LedgerEvent),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::validation::validate_message;
    use roomshare_domain::expense::{ShareSplit, SplitMethod};

    #[test]
    fn 長い登録依頼でも_支払者メンションを本文に残し_詳細を埋め込みに示す() {
        let discord = roomshare_domain::member::DiscordUserId::parse("100000000000000003").unwrap();
        let members: Vec<_> = (1..=25)
            .map(|i| {
                roomshare_application::record::Member::new(
                    roomshare_domain::MemberId::parse(&format!("M-{i}")).unwrap(),
                    roomshare_domain::member::DisplayName::parse(&("😀".repeat(32))).unwrap(),
                    Some(discord),
                    roomshare_domain::member::Participation::Active,
                )
            })
            .collect();
        let input = BillingInput {
            kind: BillingKind::Variable,
            expense: roomshare_domain::expense::ExpenseForm {
                title: "𠮷".repeat(100),
                payer: "M-1".into(),
                participants: members.iter().map(|m| m.id().as_str().to_owned()).collect(),
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..Default::default()
            },
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        };
        let rule = BillingRule {
            no: BillingRuleNo::new(1).unwrap(),
            terms: input.validate(&members).unwrap(),
            ending: None,
        };
        let o = rule
            .occurrence(BillingMonth::parse("2026-11").unwrap())
            .unwrap();
        let title = format!("金額の登録をお願いします：{}", "𠮷".repeat(100));
        let payer = format!("支払った人：{}（M-1）", "😀".repeat(32));
        let people = (1..=25)
            .map(|i| format!("{}（M-{i}）", "😀".repeat(32)))
            .collect::<Vec<_>>()
            .join("、");
        let description =
            format!("対象：2026年11月分\n{payer}\n負担する人：{people}\n分け方：均等");
        assert!(description.encode_utf16().count() + title.encode_utf16().count() > 2000);
        let v = request(&rule, o, &members).unwrap();
        validate_message(&v).unwrap();
        assert_eq!(v["content"], format!("<@{discord}>"));
        assert_eq!(
            v["allowed_mentions"],
            json!({"parse":[],"users":[discord.to_string()]})
        );
        assert_eq!(v["embeds"][0]["title"], title);
        assert_eq!(v["embeds"][0]["color"], COLOR_ACCOUNTING);
        assert_eq!(v["embeds"][0]["description"], description);
        assert!(!description.contains("R-1"));
        assert!(!description.contains("<@"));
        assert_eq!(v["components"][0]["components"][0]["style"], 1);
    }
    #[test]
    fn アカウントが結びついていない支払者は_名前だけを示してメンションしない() {
        let member = roomshare_application::record::Member::new(
            roomshare_domain::MemberId::parse("M-1").unwrap(),
            roomshare_domain::member::DisplayName::parse("現金担当").unwrap(),
            None,
            roomshare_domain::member::Participation::Active,
        );
        let input = BillingInput {
            kind: BillingKind::Variable,
            expense: roomshare_domain::expense::ExpenseForm {
                title: "電気代".into(),
                payer: "M-1".into(),
                participants: vec!["M-1".into()],
                split: Some(SplitMethod::Share(ShareSplit::Equal)),
                ..Default::default()
            },
            interval: "1".into(),
            first_month: "2026-11".into(),
            first_run: "2026-11-25".into(),
        };
        let rule = BillingRule {
            no: BillingRuleNo::new(1).unwrap(),
            terms: input.validate(std::slice::from_ref(&member)).unwrap(),
            ending: None,
        };
        let o = rule
            .occurrence(BillingMonth::parse("2026-11").unwrap())
            .unwrap();
        let v = request(&rule, o, &[member]).unwrap();
        validate_message(&v).unwrap();
        assert_eq!(v["content"], "");
        assert_eq!(v["allowed_mentions"], json!({"parse":[],"users":[]}));
        assert_eq!(v["embeds"][0]["title"], "金額の登録をお願いします：電気代");
        assert_eq!(
            v["embeds"][0]["description"],
            "対象：2026年11月分\n支払った人：現金担当\n負担する人：現金担当\n分け方：均等"
        );
    }
}
