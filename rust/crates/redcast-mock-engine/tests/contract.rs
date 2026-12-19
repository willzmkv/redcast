//! Replays every script in `rust/contract/` against the mock engine.

use redcast_mock_engine::contract::{run_script, script_dir, scripts};

#[test]
fn every_contract_script_passes() {
    let all = scripts(&script_dir());
    assert!(!all.is_empty(), "no scripts in {}", script_dir().display());
    let mut failures = Vec::new();
    for p in &all {
        match run_script(p) {
            Ok(n) => println!(
                "ok   {} ({n} steps)",
                p.file_name().unwrap().to_string_lossy()
            ),
            Err(e) => failures.push(e),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}
