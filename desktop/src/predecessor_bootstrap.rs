// The independently commissioned native provider owns admission, the
// original role-7 scope, one-shot retirement, and all OS handles. This
// consumer cannot provide a grant or choose the startup role.

fn exit_code(native_result: u32) -> Option<i32> {
    match native_result {
        0 => None,
        2 => Some(0),
        _ => Some(41),
    }
}

#[cfg(all(windows, pressense_protected_predecessor_birth))]
unsafe extern "C" {
    fn ps_consume_independent_predecessor_birth_v1() -> u32;
}

#[cfg(all(windows, pressense_protected_predecessor_birth))]
pub(crate) fn enter_or_exit() {
    // SAFETY: Exact linked C ABI is argument-free, returns one u32, and
    // never unwinds. It is called once at process entry before Rust owns any
    // startup resources. The independent native provider does all validation.
    let native_result = unsafe { ps_consume_independent_predecessor_birth_v1() };
    if let Some(code) = exit_code(native_result) {
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::exit_code;

    #[test]
    fn only_exact_ordinary_proceeds_through_startup() {
        assert_eq!(exit_code(0), None);
        assert_eq!(exit_code(1), Some(41));
        assert_eq!(exit_code(2), Some(0));
    }

    #[test]
    fn unknown_native_results_fail_closed() {
        assert_eq!(exit_code(3), Some(41));
        assert_eq!(exit_code(41), Some(41));
        assert_eq!(exit_code(u32::MAX), Some(41));
    }
}
