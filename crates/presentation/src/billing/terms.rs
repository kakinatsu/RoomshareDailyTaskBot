//! 定期支払いの内容(金額・支払った人・分け方)の文字。
use crate::amount::grouped_number;
use crate::error::UiResult;
use crate::record;
use roomshare_application::billing::*;
use roomshare_domain::expense::{ShareSplit, SplitMethod};

pub(super) fn kind_label(kind: BillingKind) -> &'static str {
    match kind {
        BillingKind::Fixed => ja!("billing.fixed_kind"),
        BillingKind::Variable => ja!("billing.variable_kind"),
    }
}

fn variable_person_name(people: &[roomshare_application::record::Person], id: &str) -> String {
    people
        .iter()
        .find(|p| p.id().as_str() == id)
        .map(|p| {
            crate::member_display::name(
                p.id(),
                p.name().as_str(),
                people.iter().map(|p| (p.id(), p.name().as_str())),
            )
        })
        .unwrap_or_else(|| id.to_owned())
}

pub(super) fn terms_details(terms: &BillingTerms) -> UiResult<String> {
    Ok(match terms {
        BillingTerms::Fixed(t) => record::summary_details(&t.preview())?,
        BillingTerms::Variable(t) => {
            let form = t.form();
            let people = t.people();
            let lines = form
                .participants
                .iter()
                .map(|id| {
                    let allocation = match form.split {
                        Some(SplitMethod::Share(ShareSplit::Equal)) | None => {
                            ja!("expense.split.equal").into()
                        }
                        Some(SplitMethod::Share(ShareSplit::Ratio)) => ja!(
                            "billing.variable_ratio",
                            weight = form.ratios.get(id).cloned().unwrap_or_default()
                        ),
                        Some(SplitMethod::Amounts) => ja!(
                            "billing.variable_amount_share",
                            amount =
                                grouped_number(&form.amounts.get(id).cloned().unwrap_or_default())
                        ),
                    };
                    ja!(
                        "billing.variable_person",
                        allocation = allocation,
                        name = variable_person_name(people, id)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            ja!(
                "billing.variable_details",
                payer = variable_person_name(people, &form.payer),
                people = lines
            )
        }
    })
}

pub fn terms_summary(terms: &BillingTerms) -> UiResult<String> {
    Ok(match terms {
        BillingTerms::Fixed(t) => record::summary(&t.preview())?,
        BillingTerms::Variable(t) => format!(
            "{}\n{}",
            ja!("billing.variable_heading", title = t.form().title),
            terms_details(terms)?
        ),
    })
}

pub(super) fn split_text(
    form: &roomshare_domain::expense::ExpenseForm,
    people: &[roomshare_application::record::Person],
) -> String {
    let name = |id: &str| {
        people
            .iter()
            .find(|p| p.id().as_str() == id)
            .map(|p| {
                crate::member_display::name(
                    p.id(),
                    p.name().as_str(),
                    people.iter().map(|p| (p.id(), p.name().as_str())),
                )
            })
            .unwrap_or_else(|| id.to_owned())
    };
    match form.split {
        Some(SplitMethod::Share(ShareSplit::Equal)) | None => ja!("expense.split.equal").into(),
        Some(SplitMethod::Share(ShareSplit::Ratio)) => format!(
            "{} {}",
            ja!("expense.split.ratio"),
            form.participants
                .iter()
                .map(|id| format!(
                    "{}:{}",
                    name(id),
                    form.ratios.get(id).cloned().unwrap_or_default()
                ))
                .collect::<Vec<_>>()
                .join("、")
        ),
        Some(SplitMethod::Amounts) => format!(
            "{} {}",
            ja!("expense.split.amounts"),
            form.participants
                .iter()
                .map(|id| format!(
                    "{}:{}円",
                    name(id),
                    grouped_number(&form.amounts.get(id).cloned().unwrap_or_default())
                ))
                .collect::<Vec<_>>()
                .join("、")
        ),
    }
}
