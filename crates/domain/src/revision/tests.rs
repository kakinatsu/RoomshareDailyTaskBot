use super::*;

fn rev(n: u64) -> Revision {
    Revision::new(n).unwrap()
}

#[test]
fn revision_zero_does_not_exist() {
    assert_eq!(Revision::new(0), None);
    assert_eq!(Revision::FIRST, rev(1));
}

#[test]
fn each_write_moves_to_the_next_revision() {
    assert_eq!(rev(1).next(), Some(rev(2)));
    assert_eq!(rev(u64::MAX).next(), None);
}

#[test]
fn writing_with_the_revision_that_was_read_is_allowed() {
    assert_eq!(rev(3).ensure_current(rev(3)), Ok(()));
}

#[test]
fn writing_after_someone_else_wrote_is_a_conflict() {
    // A reads revision 3; B saves revision 4; A's save must not overwrite B.
    assert_eq!(
        rev(3).ensure_current(rev(4)),
        Err(RevisionConflict {
            expected: rev(3),
            actual: rev(4),
        })
    );
}

#[test]
fn an_empty_ledger_starts_at_event_one() {
    assert_eq!(EventSeq::after(None), Some(EventSeq::FIRST));
    assert_eq!(EventSeq::FIRST.get(), 1);
    assert_eq!(EventSeq::new(0), None);
}

#[test]
fn the_next_event_follows_the_head_without_gaps() {
    let head = EventSeq::new(41).unwrap();
    assert_eq!(EventSeq::after(Some(head)), EventSeq::new(42));
    assert_eq!(EventSeq::after(EventSeq::new(u64::MAX)), None);
}
