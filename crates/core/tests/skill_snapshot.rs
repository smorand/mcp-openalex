//! Snapshot test for the deterministic skill document (spec E2E-074).

use openalex_core::skill_doc;

#[test]
fn skill_doc_matches_snapshot() {
    insta::assert_snapshot!("skill_doc", skill_doc());
}
