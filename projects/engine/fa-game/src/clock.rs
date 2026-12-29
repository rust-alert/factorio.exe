//! 运行时整数纳秒时钟报告的累积摘要（供桌面与 Headless 报告共用）。

use serde::{Deserialize, Serialize};
use spark_engine::FrameReport;

/// 运行时显式报告的时钟规划累计值。
///
/// 产品/Harness 只做累加与序列化，不自行计算帧间隔、追帧步数或丢弃策略。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockReport {
    /// 已观察的墙钟帧数（同一墙钟帧的多个子步只计一次）。
    pub frames: u64,
    /// 运行时实际执行的逻辑步总数。
    pub executed_steps_total: u64,
    /// 未受追帧上限约束前的应执行逻辑步总数。
    pub requested_steps_total: u64,
    /// 触达追帧上限并截断的墙钟帧数。
    pub truncated_frames: u64,
    /// 因超限被丢弃的整步总数。
    pub dropped_steps_total: u64,
    /// 运行时配置的每帧最大追帧步数。
    pub max_substeps: u32,
    /// 单帧最高应执行步数。
    pub max_requested_steps: u64,
    /// 最近一帧应执行步数。
    pub last_frame_requested_steps: u64,
    /// 最近一帧实际执行步数。
    pub last_frame_steps: u32,
    /// 最近一帧的亚步余量（纳秒）。
    pub last_remainder_ns: u64,
    /// 观察到的最大亚步余量（纳秒）。
    pub max_remainder_ns: u64,
    /// 最近一帧输入的墙钟纳秒数。
    pub last_input_ns: u64,
    /// 已观察的墙钟纳秒输入总和。
    pub input_ns_total: u64,
    /// 暂停（硬暂停或缩放为零）的墙钟帧数。
    pub paused_frames: u64,
    /// 未暂停但本帧不需要逻辑步的墙钟帧数。
    pub zero_step_frames: u64,
    /// 运行时超限丢弃策略名称。
    pub drop_policy: String,
    /// 上次记录的运行时帧序号（用于消除同一墙钟帧多子步的重复记录）。
    #[serde(skip)]
    last_frame_index: Option<u64>,
}

impl Default for ClockReport {
    fn default() -> Self {
        Self {
            frames: 0,
            executed_steps_total: 0,
            requested_steps_total: 0,
            truncated_frames: 0,
            dropped_steps_total: 0,
            max_substeps: 0,
            max_requested_steps: 0,
            last_frame_requested_steps: 0,
            last_frame_steps: 0,
            last_remainder_ns: 0,
            max_remainder_ns: 0,
            last_input_ns: 0,
            input_ns_total: 0,
            paused_frames: 0,
            zero_step_frames: 0,
            drop_policy: "drop_excess_whole_steps".into(),
            last_frame_index: None,
        }
    }
}

impl ClockReport {
    /// 记录一帧运行时 [`FrameReport`]；同一 `frame_index` 的重复子步观测被忽略。
    pub fn record(&mut self, report: &FrameReport) {
        if report.frame_index != 0 && self.last_frame_index == Some(report.frame_index) {
            return;
        }
        self.last_frame_index = Some(report.frame_index);
        self.frames = self.frames.saturating_add(1);
        self.executed_steps_total = self.executed_steps_total.saturating_add(u64::from(report.steps));
        self.requested_steps_total = self.requested_steps_total.saturating_add(report.requested_steps);
        self.input_ns_total = self.input_ns_total.saturating_add(report.input_ns);
        self.last_input_ns = report.input_ns;
        self.last_frame_requested_steps = report.requested_steps;
        self.last_frame_steps = report.steps;
        self.max_requested_steps = self.max_requested_steps.max(report.requested_steps);
        self.last_remainder_ns = report.remainder_ns;
        self.max_remainder_ns = self.max_remainder_ns.max(report.remainder_ns);
        if report.max_substeps != 0 {
            self.max_substeps = report.max_substeps;
        }
        if report.clamped {
            self.truncated_frames = self.truncated_frames.saturating_add(1);
            self.dropped_steps_total = self.dropped_steps_total.saturating_add(report.dropped_steps);
        }
        if report.paused {
            self.paused_frames = self.paused_frames.saturating_add(1);
        } else if report.steps == 0 {
            self.zero_step_frames = self.zero_step_frames.saturating_add(1);
        }
        self.drop_policy = report.drop_policy.as_str().to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spark_engine::DropPolicy;

    fn report(index: u64, requested: u64, steps: u32, clamped: bool, dropped: u64) -> FrameReport {
        FrameReport {
            frame_index: index,
            input_ns: 1_010_000_000,
            scaled_input_ns: 1_010_000_000,
            paused: false,
            fixed: true,
            steps,
            requested_steps: requested,
            max_substeps: 16,
            clamped,
            dropped_steps: dropped,
            remainder_scaled: 600_000_000,
            remainder_ns: 10_000_000,
            drop_policy: DropPolicy::DropExcessWholeSteps,
        }
    }

    #[test]
    fn accumulates_explicit_runtime_report_and_ignores_substep_duplicates() {
        let mut summary = ClockReport::default();
        let frame = report(7, 60, 16, true, 44);
        summary.record(&frame);
        summary.record(&frame);
        summary.record(&report(8, 0, 0, false, 0));
        assert_eq!(summary.frames, 2);
        assert_eq!(summary.executed_steps_total, 16);
        assert_eq!(summary.requested_steps_total, 60);
        assert_eq!(summary.truncated_frames, 1);
        assert_eq!(summary.dropped_steps_total, 44);
        assert_eq!(summary.max_substeps, 16);
        assert_eq!(summary.max_requested_steps, 60);
        assert_eq!(summary.last_remainder_ns, 10_000_000);
        assert_eq!(summary.max_remainder_ns, 10_000_000);
        assert_eq!(summary.zero_step_frames, 1);
        assert_eq!(summary.drop_policy, "drop_excess_whole_steps");
    }
}