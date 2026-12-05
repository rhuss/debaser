//! `cargo xtask size-check <binary> [--limit-mb 10]` (FR-023, contracts/release.md).

const MB: u64 = 1024 * 1024;

pub fn run(args: &[String]) -> Result<(), String> {
    let mut binary = None;
    let mut limit_mb = 10;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--limit-mb" => {
                let value = it.next().ok_or("--limit-mb needs a value")?;
                limit_mb = value
                    .parse()
                    .map_err(|_| format!("--limit-mb must be a whole number, got {value}"))?;
            }
            _ if binary.is_none() => binary = Some(arg.as_str()),
            _ => return Err(format!("unexpected argument: {arg}")),
        }
    }
    let binary = binary.ok_or("usage: cargo xtask size-check <binary> [--limit-mb 10]")?;
    let size = std::fs::metadata(binary).map_err(|e| format!("{binary}: {e}"))?.len();
    let (line, ok) = check(binary, size, limit_mb);
    if ok {
        println!("{line}");
        Ok(())
    } else {
        Err(line)
    }
}

/// The report line for a binary of `size` bytes, and whether it is within the limit.
fn check(binary: &str, size: u64, limit_mb: u64) -> (String, bool) {
    let shown = size as f64 / MB as f64;
    if size <= limit_mb * MB {
        (format!("{binary}: {shown:.2} MB (limit {limit_mb} MB)"), true)
    } else {
        (
            format!("{binary} is {shown:.2} MB, over the limit of {limit_mb} MB"),
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binary_at_the_limit_passes_with_its_size() {
        assert_eq!(
            check("target/release/debaser", 10 * MB, 10),
            ("target/release/debaser: 10.00 MB (limit 10 MB)".to_string(), true)
        );
    }

    #[test]
    fn a_small_binary_passes_with_its_size() {
        assert_eq!(
            check("debaser", 3 * MB + MB / 2, 10),
            ("debaser: 3.50 MB (limit 10 MB)".to_string(), true)
        );
    }

    #[test]
    fn a_binary_one_byte_over_the_limit_fails_naming_binary_and_size() {
        let (line, ok) = check("dist/debaser", 10 * MB + 1, 10);
        assert!(!ok);
        assert_eq!(line, "dist/debaser is 10.00 MB, over the limit of 10 MB");
    }

    #[test]
    fn a_large_binary_fails_against_a_custom_limit() {
        assert_eq!(
            check("debaser", 6 * MB, 5),
            ("debaser is 6.00 MB, over the limit of 5 MB".to_string(), false)
        );
    }
}
