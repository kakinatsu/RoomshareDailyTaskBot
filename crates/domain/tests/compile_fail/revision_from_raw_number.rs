// 版は Revision::new か FIRST からしか作れない。0 番の版は作れない。
use roomshare_domain::revision::Revision;
use std::num::NonZeroU64;

fn main() {
    let _ = Revision(NonZeroU64::MIN);
}
