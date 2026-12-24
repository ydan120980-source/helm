//! 7-dimension deterministic Sprint Decision Scorecard (inspired by `template-advanced`).
//!
//! Guides Vibe Coding & Agentic Engineering tasks into Lite (80%), Standard (15%), or Full (5%)
//! execution tracks and blocks premature coding when verification confidence or context is too low.

use crate::models::{ReviewProfile, ScorecardEvaluation, ScorecardInput};

pub fn evaluate_scorecard(input: &ScorecardInput) -> ScorecardEvaluation {
    let clamp = |v: u8| v.clamp(1, 5);
    let outcome = clamp(input.outcome_impact);
    let value = clamp(input.project_value);
    let verify = clamp(input.verification_confidence);
    let context = clamp(input.context_completeness);
    let boundary = clamp(input.boundary_risk);
    let reversibility = clamp(input.reversibility);
    let breadth = clamp(input.scope_breadth);

    let mut blockers = Vec::new();
    let mut recommendations = Vec::new();

    if outcome + value < 7 {
        blockers.push(
            "收益分（产出影响 + 项目价值 < 7）：建议先收窄目标、推迟或切换更有价值的轴向，避免无意义改动".to_owned(),
        );
    }
    if verify <= 2 {
        blockers.push(
            "验证信心偏低（<= 2）：严禁直接大改代码，请先执行只读探针/补齐最小可复现验证路径".to_owned(),
        );
    }
    if context <= 2 {
        blockers.push(
            "上下文完整度不足（<= 2）：请先明确验收标准、允许修改目录与受保护边界后再开工".to_owned(),
        );
    }

    let requires_rollback_plan = reversibility <= 2;
    if requires_rollback_plan {
        recommendations.push("可逆性较低（<= 2）：开工前请保留明确回滚方案与备份快照".to_owned());
    }

    let requires_independent_reviewer = boundary >= 4 || breadth >= 4 || reversibility <= 2;
    let mode = if boundary >= 4 || breadth >= 5 || reversibility <= 2 {
        "full"
    } else if boundary >= 3 || breadth >= 3 || verify == 3 {
        "standard"
    } else {
        "lite"
    };

    if mode == "full" {
        recommendations.push(
            "高风险/跨模块改动：自动升级为 Full 档，必须设定任务合同并由独立只读审查者跑完闭环签核".to_owned(),
        );
    } else if mode == "standard" {
        recommendations.push(
            "中规模改动：推荐 Standard 档，改完后运行提交前检查并做针对性专项审查".to_owned(),
        );
    } else {
        recommendations.push(
            "轻量明确改动：使用 Lite 档（80% 日常节奏），改完后运行快速自检即可".to_owned(),
        );
    }

    let recommended_profile = if mode == "full" {
        ReviewProfile::Release
    } else if mode == "standard" {
        ReviewProfile::Frontend
    } else {
        ReviewProfile::Fast
    };

    ScorecardEvaluation {
        mode: mode.to_owned(),
        allow_code_edits: blockers.is_empty(),
        requires_independent_reviewer,
        requires_rollback_plan,
        recommended_profile,
        blockers,
        recommendations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_low_verification_and_escalates_high_boundary_risk() {
        let low = evaluate_scorecard(&ScorecardInput {
            outcome_impact: 4,
            project_value: 4,
            verification_confidence: 2,
            context_completeness: 4,
            boundary_risk: 4,
            reversibility: 2,
            scope_breadth: 4,
        });
        assert!(!low.allow_code_edits);
        assert_eq!(low.mode, "full");
        assert!(low.requires_independent_reviewer);
        assert!(low.requires_rollback_plan);

        let lite = evaluate_scorecard(&ScorecardInput {
            outcome_impact: 4,
            project_value: 4,
            verification_confidence: 5,
            context_completeness: 5,
            boundary_risk: 1,
            reversibility: 5,
            scope_breadth: 2,
        });
        assert!(lite.allow_code_edits);
        assert_eq!(lite.mode, "lite");
        assert!(!lite.requires_independent_reviewer);
    }
}
