// 精算の内容を確かめる段（OpenSettlement::confirm）には、外から入れない。
// 入るには SettlementConfirmation::open を通り、保留中で期限内だと確かめられる。
use roomshare_domain::settlement::OpenSettlement;

fn skip_status_check() -> OpenSettlement {
    OpenSettlement(())
}

fn main() {}
