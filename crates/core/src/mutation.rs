//! Test-only switches that turn one defence off, to check that the tests and evals notice.
//!
//! Without the `mutations` feature every function here is a constant `false` and the compiler
//! removes the branches that use it. With the feature, the switch named in `RAGRS_MUTATE` is on.
//! The feature refuses to build in release mode, so a shipped binary cannot carry a switch.

#[cfg(all(feature = "mutations", not(debug_assertions)))]
compile_error!(
    "the `mutations` feature turns safety checks off and must never be built in release"
);

/// The defences that can be switched off, one at a time.
pub const SWITCHES: [&str; 3] = ["acl_off", "escape_off", "citation_off"];

/// True when the defence called `name` has been switched off.
#[cfg(feature = "mutations")]
pub fn off(name: &str) -> bool {
    std::env::var("RAGRS_MUTATE").is_ok_and(|v| v == name)
}

#[cfg(not(feature = "mutations"))]
#[inline(always)]
pub fn off(_name: &str) -> bool {
    false
}

#[cfg(all(test, not(feature = "mutations")))]
mod tests {
    #[test]
    fn nothing_is_off_in_a_normal_build() {
        assert!(super::SWITCHES.iter().all(|s| !super::off(s)));
    }
}
