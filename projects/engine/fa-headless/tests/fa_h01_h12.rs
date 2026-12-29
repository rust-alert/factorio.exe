//! FA-H01–FA-H12 合成验收用例：只走正式 fa-headless 入口。

use fa_headless::{run_case, RunStatus};

fn assert_case_passed(case_id: &str, seed: u64) -> fa_headless::CaseReport {
    let report = run_case(case_id, seed, None);
    eprintln!(
        "{case_id} status={:?} steps={} tick={} digest={} systems={:?} consumed={:?} first_diff={:?}",
        report.status,
        report.logical_steps,
        report.tick,
        report.world_digest,
        report.systems,
        report.consumed_actions,
        report.first_diff
    );
    for assertion in &report.assertions {
        eprintln!(
            "  [{}] {}: {}",
            if assertion.passed { "ok" } else { "FAIL" },
            assertion.name,
            assertion.detail
        );
    }
    assert!(
        report.assertions.iter().all(|a| a.passed),
        "{case_id} failed assertion(s): {:?}",
        report
            .assertions
            .iter()
            .filter(|a| !a.passed)
            .collect::<Vec<_>>()
    );
    assert!(
        report.status == RunStatus::Passed
            || (case_id == "FA-H11" && report.status == RunStatus::Cancelled),
        "{case_id} report status: {:?}, abort={:?}",
        report.status,
        report.abort_reason
    );
    assert_eq!(report.required_assertions, report.actual_assertions);
    assert_eq!(report.schema, "factorio.headless.report/v1");
    assert_eq!(report.windows_created, 0);
    assert_eq!(report.device_slots_used, 0);
    assert_eq!(report.process.worker_processes_spawned, 0);
    assert_eq!(report.process.leftover_child_processes, 0);
    report
}

#[test]
fn fa_h01_minimal_data_initialization() {
    let report = assert_case_passed("FA-H01", 101);
    assert_eq!(report.logical_steps, 1);
    assert!(report.error_chain.is_empty());
}

#[test]
fn fa_h02_missing_data_file() {
    let report = assert_case_passed("FA-H02", 102);
    assert!(report
        .abort_reason
        .as_deref()
        .unwrap_or("")
        .contains("data_stage"));
    assert_eq!(report.observations.len(), 0);
}

#[test]
fn fa_h03_script_load_failure_and_retry() {
    let report = assert_case_passed("FA-H03", 103);
    assert_eq!(report.logical_steps, 1);
    assert!(report.error_chain.len() >= 3);
}

#[test]
fn fa_h04_two_independent_sessions() {
    let report = assert_case_passed("FA-H04", 104);
    assert_eq!(report.logical_steps, 10);
}

#[test]
fn fa_h05_fixed_logical_stepping() {
    let report = assert_case_passed("FA-H05", 105);
    assert_eq!(report.logical_steps, 60);
    assert_eq!(report.tick, 60);
}

#[test]
fn fa_h06_pause_resume_single_step() {
    let report = assert_case_passed("FA-H06", 106);
    assert_eq!(report.logical_steps, 16);
}

#[test]
fn fa_h07_input_edge_once_per_press() {
    let report = assert_case_passed("FA-H07", 107);
    assert_eq!(
        report.consumed_actions.get("toggle_pause").copied(),
        Some(2)
    );
}

#[test]
fn fa_h08_time_splitting_equivalence() {
    let report = assert_case_passed("FA-H08", 108);
    assert_eq!(report.logical_steps, 60);
    assert_eq!(report.clock.frames, 60);
    assert_eq!(report.clock.executed_steps_total, 60);
    assert_eq!(report.clock.requested_steps_total, 60);
    assert_eq!(report.clock.truncated_frames, 0);
    assert_eq!(report.clock.drop_policy, "drop_excess_whole_steps");
}

#[test]
fn fa_h09_checkpoint_restore_equivalence() {
    let report = assert_case_passed("FA-H09", 109);
    let checkpoint = report.checkpoint.expect("checkpoint report");
    assert!(checkpoint.same_final_digest);
    assert!(checkpoint.same_restored_tail);
}

#[test]
fn fa_h10_first_divergence_localization() {
    let report = assert_case_passed("FA-H10", 110);
    let diff = report.first_diff.expect("first diff");
    assert_eq!(diff.logical_step, 11);
    assert_eq!(diff.phase, "frame_end");
    assert_eq!(diff.field, "sim.tick");
    assert_eq!(diff.expected, "11");
    assert_eq!(diff.actual, "18");
}

#[test]
fn fa_h11_mid_run_cancel() {
    let report = assert_case_passed("FA-H11", 111);
    assert_eq!(report.status, RunStatus::Cancelled);
    assert_eq!(report.observations.len(), 17);
}

#[test]
fn fa_h12_repeat_run_determinism() {
    let report = assert_case_passed("FA-H12", 112);
    assert!(report.logical_steps > 0);
    let json = serde_json::to_string(&report).expect("serialize report");
    assert!(json.contains("factorio.headless.report/v1"));
}
