//! Native Worker 試験の入力。D1 には保存しない。
use super::*;
use roomshare_application::draft::ConfirmationId;
use roomshare_application::record::{Receipt, ReceiptKind};
/// 一人分の、正確な残高の変わり方（訂正・取消の受領の `delta`）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExactDeltaBody {
    pub id: String,
    pub delta_n: String,
    pub delta_d: String,
}

impl ExactDeltaBody {
    fn encode(id: &MemberId, value: &ExactAmount) -> Self {
        let (n, d) = exact_parts(value);
        Self {
            id: id.as_str().into(),
            delta_n: n,
            delta_d: d,
        }
    }

    fn decode(&self) -> AppResult<(MemberId, ExactAmount)> {
        Ok((member_id(&self.id)?, exact(&self.delta_n, &self.delta_d)?))
    }
}

fn delivery_code(d: Delivery) -> &'static str {
    match d {
        Delivery::Pending => "pending",
        Delivery::Sending => "sending",
        Delivery::Sent => "sent",
        Delivery::Failed => "failed",
    }
}

/// Native Worker 試験で、中身を部分的に壊すための受領の DTO。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReceiptBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<crate::billing::OccurrenceBody>,
    #[serde(default)]
    pub change: Option<ChangeBody>,
    #[serde(default)]
    pub delta: Option<Vec<ExactDeltaBody>>,
    /// 記録の内部の名前。表示の番号（E-n・A-n）とは別。
    pub record_id: String,
    /// 記録の表示の番号。
    pub id: String,
    pub confirmation: String,
    pub guard: Option<DraftGuardBody>,
    pub preview: PreviewBody,
    pub at: u64,
    pub delivery: String,
}

impl ReceiptBody {
    pub fn encode(r: &Receipt) -> AppResult<Self> {
        let (change, delta) = match &r.kind {
            ReceiptKind::Registered { .. } => (None, None),
            ReceiptKind::Changed { target, delta } => (
                Some(ChangeBody::try_from(&**target)?),
                Some(
                    delta
                        .iter()
                        .map(|(id, v)| ExactDeltaBody::encode(id, v))
                        .collect(),
                ),
            ),
        };
        Ok(Self {
            recurring: r.recurring.map(Into::into),
            change,
            delta,
            record_id: r.record().as_str().into(),
            id: match r.no() {
                Some(no) => record_label(r.family(), no),
                // Native の手順試験には、採番前の受領も渡る。
                None => format!("E-{}", r.confirmation.as_str()),
            },
            confirmation: r.confirmation.as_str().into(),
            guard: r.guard.as_ref().map(DraftGuardBody::from),
            preview: PreviewBody::try_from(&r.preview)?,
            at: millis(r.at)?,
            delivery: delivery_code(r.delivery).into(),
        })
    }

    /// 保存された受領を読む。番号は振られていなければならない。
    pub fn decode(&self) -> AppResult<Receipt> {
        let preview = self.preview.decode()?;
        let record = read(RecordKey::parse(&self.record_id))?;
        let (family, no) = read(parse_record_label(&self.id))?;
        if family != preview.family() {
            return Err(invalid());
        }
        let kind = match (&self.change, &self.delta) {
            (None, None) => ReceiptKind::Registered {
                record,
                no: Some(no),
            },
            (Some(change), Some(delta)) => {
                let target = change.decode()?;
                if target.record != record || target.no != no || target.family() != family {
                    return Err(invalid());
                }
                ReceiptKind::Changed {
                    target: Box::new(target),
                    delta: delta
                        .iter()
                        .map(ExactDeltaBody::decode)
                        .collect::<AppResult<_>>()?,
                }
            }
            (Some(_), None) | (None, Some(_)) => return Err(invalid()),
        };
        Ok(Receipt {
            recurring: self.recurring.as_ref().map(|r| r.decode()).transpose()?,
            kind,
            confirmation: read(ConfirmationId::restore(&self.confirmation))?,
            guard: self.guard.as_ref().map(|g| g.decode()).transpose()?,
            preview,
            at: time(self.at)?,
            delivery: delivery(&self.delivery)?,
        })
    }
}

/// 試験の受領を JSON にする。
pub fn receipt_json(r: &Receipt) -> AppResult<String> {
    json(&ReceiptBody::encode(r)?)
}

/// 試験の受領を読む。
pub fn receipt_from_json(body: &str) -> AppResult<Receipt> {
    parse::<ReceiptBody>(body)?.decode()
}
