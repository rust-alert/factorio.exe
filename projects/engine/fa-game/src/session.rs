//! 宿主会话状态。
//!
//! 一次 `emulate` 的观察结果（最近一次数据阶段摘要、成功或失败）由每个宿主实例各自持有，
//! 不放进进程全局状态。状态严格区分：
//!
//! - `Idle`：尚未运行；
//! - `Running`：正在运行（数据阶段可能已完成，但尚未干净退出）；
//! - `Completed`：最近一次运行干净退出，附带本次数据阶段摘要（允许有效零值）；
//! - `Failed`：本次运行失败，保留错误文本，不携带任何历史计数。
//!
//! 第二次启动失败时不会把上一次成功摘要当成本次结果。

use std::path::{Path, PathBuf};

/// 数据阶段摘要（来自本次运行的真实 `data.raw` 导出）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DataStageSummary {
    /// 原型总数。
    pub prototypes: usize,
    /// `item` 原型数。
    pub items: usize,
    /// `recipe` 原型数。
    pub recipes: usize,
    /// `tile` 原型数。
    pub tiles: usize,
}

/// 宿主会话状态。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SessionStatus {
    /// 尚未运行。
    #[default]
    Idle,
    /// 正在运行；`summary` 仅在本次数据阶段成功后存在。
    Running {
        /// 本次数据阶段摘要（完成前为 `None`）。
        summary: Option<DataStageSummary>,
    },
    /// 最近一次运行干净退出。
    Completed(DataStageSummary),
    /// 最近一次运行失败。
    Failed(String),
}

/// 单个宿主实例的会话状态机。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionState {
    status: SessionStatus,
    install_root: Option<PathBuf>,
}

impl SessionState {
    /// 新建未运行状态。
    pub fn new() -> Self {
        Self::default()
    }

    /// 状态文本：`idle` / `running` / `completed` / `failed`。
    pub fn status_name(&self) -> &'static str {
        match self.status {
            SessionStatus::Idle => "idle",
            SessionStatus::Running { .. } => "running",
            SessionStatus::Completed(_) => "completed",
            SessionStatus::Failed(_) => "failed",
        }
    }

    /// 当前运行（或最近一次运行）对应的安装根。
    pub fn install_root(&self) -> Option<&Path> {
        self.install_root.as_deref()
    }

    /// 本次会话已观测到的数据阶段摘要。
    ///
    /// 仅 `Running { summary: Some(_) }` 或 `Completed(_)` 返回 `Some`；
    /// `Idle`、`Failed` 与数据阶段完成前的 `Running` 都是 `None`。
    pub fn summary(&self) -> Option<DataStageSummary> {
        match &self.status {
            SessionStatus::Running { summary } => *summary,
            SessionStatus::Completed(s) => Some(*s),
            SessionStatus::Idle | SessionStatus::Failed(_) => None,
        }
    }

    /// 最近一次成功会话的原型总数；没有成功会话时为 `None`。
    pub fn prototype_count(&self) -> Option<u32> {
        self.summary().map(|s| s.prototypes as u32)
    }

    /// 最近一次失败的错误文本。
    pub fn error(&self) -> Option<&str> {
        match &self.status {
            SessionStatus::Failed(e) => Some(e.as_str()),
            _ => None,
        }
    }

    /// 是否已干净完成。
    pub fn is_completed(&self) -> bool {
        matches!(self.status, SessionStatus::Completed(_))
    }

    /// 开始一次新的运行：清空上次摘要与错误，防止旧结果冒充本次结果。
    pub fn begin(&mut self, install_root: impl Into<PathBuf>) {
        self.install_root = Some(install_root.into());
        self.status = SessionStatus::Running { summary: None };
    }

    /// 记录本次运行的数据阶段摘要（只在 `Running` 状态下有效）。
    ///
    /// 返回 `false` 表示当前并不在运行中，调用方不应把它算作有效观测。
    pub fn record_data_stage(&mut self, summary: DataStageSummary) -> bool {
        if let SessionStatus::Running { summary: slot } = &mut self.status {
            *slot = Some(summary);
            true
        } else {
            false
        }
    }

    /// 标记本次运行干净退出。
    ///
    /// 只有处于 `Running` 且已记录数据阶段摘要时才转为 `Completed`；
    /// 否则转为 `Failed` 并返回 `false`。
    pub fn finish_ok(&mut self) -> bool {
        match &self.status {
            SessionStatus::Running {
                summary: Some(summary),
            } => {
                self.status = SessionStatus::Completed(*summary);
                true
            }
            SessionStatus::Running { summary: None } => {
                self.status =
                    SessionStatus::Failed("运行结束但未观测到数据阶段摘要".to_string());
                false
            }
            _ => false,
        }
    }

    /// 标记本次运行失败。
    pub fn fail(&mut self, message: impl Into<String>) {
        self.status = SessionStatus::Failed(message.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: DataStageSummary = DataStageSummary {
        prototypes: 2848,
        items: 181,
        recipes: 217,
        tiles: 52,
    };

    #[test]
    fn idle_reports_no_count() {
        let s = SessionState::new();
        assert_eq!(s.status_name(), "idle");
        assert_eq!(s.prototype_count(), None);
        assert_eq!(s.error(), None);
        assert_eq!(s.install_root(), None);
    }

    #[test]
    fn completed_reports_observed_summary() {
        let mut s = SessionState::new();
        s.begin("/fixture/install");
        assert_eq!(s.status_name(), "running");
        assert_eq!(s.prototype_count(), None, "数据阶段完成前不得报告数字");
        assert!(s.record_data_stage(SAMPLE));
        assert_eq!(s.prototype_count(), Some(2848));
        assert!(s.finish_ok());
        assert_eq!(s.status_name(), "completed");
        assert_eq!(s.prototype_count(), Some(2848));
        assert_eq!(s.summary(), Some(SAMPLE));
        assert_eq!(s.install_root(), Some(Path::new("/fixture/install")));
    }

    #[test]
    fn zero_count_is_a_valid_completed_result() {
        let mut s = SessionState::new();
        s.begin("/fixture/empty");
        assert!(s.record_data_stage(DataStageSummary::default()));
        assert!(s.finish_ok());
        assert_eq!(s.status_name(), "completed");
        assert_eq!(s.prototype_count(), Some(0), "有效零值要与未运行区分");
    }

    #[test]
    fn second_run_failure_does_not_reuse_previous_success() {
        let mut s = SessionState::new();
        s.begin("/fixture/a");
        s.record_data_stage(SAMPLE);
        s.finish_ok();
        assert_eq!(s.prototype_count(), Some(2848));

        s.begin("/fixture/b");
        assert_eq!(s.prototype_count(), None, "新会话开始后不得沿用上次计数");
        s.fail("INSTALL_NOT_FOUND：路径不存在");
        assert_eq!(s.status_name(), "failed");
        assert_eq!(s.prototype_count(), None);
        assert!(s.error().unwrap().contains("INSTALL_NOT_FOUND"));
        assert_eq!(s.install_root(), Some(Path::new("/fixture/b")));
    }

    #[test]
    fn finish_without_data_stage_is_failure() {
        let mut s = SessionState::new();
        s.begin("/fixture/a");
        assert!(!s.finish_ok());
        assert_eq!(s.status_name(), "failed");
        assert_eq!(s.prototype_count(), None);
    }

    #[test]
    fn record_outside_running_is_rejected() {
        let mut s = SessionState::new();
        assert!(!s.record_data_stage(SAMPLE));
        assert_eq!(s.status_name(), "idle");
        assert_eq!(s.prototype_count(), None);
    }

    #[test]
    fn two_hosts_do_not_share_state() {
        let mut a = SessionState::new();
        let b = SessionState::new();
        a.begin("/fixture/a");
        a.record_data_stage(SAMPLE);
        a.finish_ok();
        assert_eq!(a.prototype_count(), Some(2848));
        assert_eq!(b.status_name(), "idle");
        assert_eq!(b.prototype_count(), None);
    }
}