//! Rules of the whole workspace, not of one crate.

use arch_test::CrateDir;

#[test]
fn nothing_private_is_published() {
    let workspace = CrateDir::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    arch_test::nothing_private_is_published(&workspace);
}
