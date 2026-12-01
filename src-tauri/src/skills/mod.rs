//! Standardized declarative Skill package parser, 5-gate read-only sandbox validator,
//! deterministic Rust DSL evaluator, .skill ZIP archive handler, and registry.
pub mod archive;
pub mod ast;
pub mod evaluator;
pub mod registry;
pub mod validator;

#[cfg(test)]
mod tests;

pub use archive::{export_skill_zip, import_skill_zip};
pub use ast::{
    CmpOp, Condition, DslRule, Expr, IndicatorKind, IntOrParam, MathOp, ParamSpec, ParamType,
    ParamsSchemaFile, QuoteField, RankBy, RankDirection, RawSkillPackage, SkillFrontmatter,
    UniverseFilters,
};
pub use evaluator::{
    EvalResult, IndicatorSeriesInput, InstrumentMeta, SkillBar, SkillHit, SkillSkipped,
    evaluate_dsl_on_day, evaluate_dsl_series,
};
pub use registry::{SkillRecord, SkillScheduleRecord, SkillService};
pub use validator::{GateResult, SkillValidator, ValidatedSkill, ValidationSummary};
