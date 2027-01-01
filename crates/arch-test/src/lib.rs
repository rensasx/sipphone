//! The architecture rules of the workspace, and what a crate needs to add its own. Used only by the
//! `tests/architecture.rs` of each crate; no part of the application.

#![expect(clippy::expect_used, reason = "used only by tests")]

mod module_uses;
mod privacy;
mod rules;
mod security;
mod sources;

pub use module_uses::{Uses, assert_one_way, module_uses};
pub use privacy::nothing_private_is_published;
pub use rules::{
    assert_unused, files_stay_within_line_limit, only_the_public_api_of_sip_core_is_used,
    os_only_crates_stay_in_os_files, tests_stand_where_rust_looks_for_them,
    the_product_name_is_not_typed_by_hand, workarounds_in,
    workarounds_name_the_version_in_use_and_say_when_they_go,
};
pub use security::{
    nothing_dangerous_is_used, secrets_have_no_derived_debug, unsafe_code_stays_in_os_files,
};
pub use sources::{CrateDir, Source};

/// The tests of the rules that every crate keeps, for the crate in `$dir`, a [`CrateDir`].
#[macro_export]
macro_rules! shared_rules {
    ($dir:expr) => {
        #[test]
        fn only_the_public_api_of_sip_core_is_used() {
            $crate::only_the_public_api_of_sip_core_is_used(&$dir);
        }

        #[test]
        fn tests_stand_where_rust_looks_for_them() {
            $crate::tests_stand_where_rust_looks_for_them(&$dir);
        }

        #[test]
        fn files_stay_within_line_limit() {
            $crate::files_stay_within_line_limit(&$dir);
        }

        #[test]
        fn workarounds_name_the_version_in_use_and_say_when_they_go() {
            $crate::workarounds_name_the_version_in_use_and_say_when_they_go(&$dir);
        }

        #[test]
        fn the_product_name_is_not_typed_by_hand() {
            $crate::the_product_name_is_not_typed_by_hand(&$dir);
        }

        #[test]
        fn os_only_crates_stay_in_os_files() {
            $crate::os_only_crates_stay_in_os_files(&$dir);
        }

        #[test]
        fn secrets_have_no_derived_debug() {
            $crate::secrets_have_no_derived_debug(&$dir);
        }

        #[test]
        fn nothing_dangerous_is_used() {
            $crate::nothing_dangerous_is_used(&$dir);
        }

        #[test]
        fn unsafe_code_stays_in_os_files() {
            $crate::unsafe_code_stays_in_os_files(&$dir);
        }
    };
}
