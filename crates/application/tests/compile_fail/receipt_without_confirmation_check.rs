// 確定の証し（Ready）は外で作れない。Ready は Workspace::begin_confirm だけが作り、
// 期限・版・下書きを確かめる。確定の手順は、この確認を飛ばして受領を記録できない。
// （保存層が読み戻すときは Workspace の項目へ直接入れる。それは保存の形を写すだけである。）
use roomshare_domain::change::ChangeIntent;
use roomshare_application::draft::{Confirmation, Ready, Target, Workspace};

#[derive(Clone, PartialEq)]
struct Of;
impl Target for Of {
    fn intent(&self) -> ChangeIntent {
        ChangeIntent::Correct
    }
}

fn forge<'a>(
    workspace: &'a mut Workspace<String, Of, u32, String>,
    confirmation: Confirmation<Of, u32>,
) {
    let ready = Ready {
        workspace,
        confirmation,
    };
    ready.commit("受領".into());
}

fn main() {}
