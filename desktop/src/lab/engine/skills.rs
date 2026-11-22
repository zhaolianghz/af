//! Built-in desktop research skills. The catalog and execution share one registry.
use super::{graph, jobs, number, string};
use crate::lab::data;
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

struct Skill {
    guide: &'static str,
    category: &'static str,
    output: &'static str,
    range: bool,
}

impl Skill {
    // Built-in guides use single-line name and description fields and one H1.
    fn field(&self, prefix: &str) -> &'static str {
        self.guide
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .expect("embedded skill guide is missing a required field")
    }

    fn section(&self, title: &str) -> Option<&str> {
        let (_, body) = self.guide.split_once(&format!("## {title}\n"))?;
        Some(body.split("\n## ").next()?.trim())
    }

    fn id(&self) -> &'static str {
        self.field("name: ")
    }
}

const SKILLS: &[Skill] = &[
    Skill {
        guide: include_str!("../../../skills/af-volume-breakout/SKILL.md"),
        category: "选股心法",
        output: "volume-breakout",
        range: true,
    },
    Skill {
        guide: include_str!("../../../skills/af-quiet-pullback/SKILL.md"),
        category: "选股心法",
        output: "quiet-pullback",
        range: true,
    },
    Skill {
        guide: include_str!("../../../skills/af-screen/SKILL.md"),
        category: "选股",
        output: "replay",
        range: false,
    },
    Skill {
        guide: include_str!("../../../skills/af-replay/SKILL.md"),
        category: "选股",
        output: "replay",
        range: true,
    },
    Skill {
        guide: include_str!("../../../skills/af-stock-review/SKILL.md"),
        category: "复盘",
        output: "explain",
        range: false,
    },
    Skill {
        guide: include_str!("../../../skills/af-review-report/SKILL.md"),
        category: "复盘",
        output: "report",
        range: true,
    },
    Skill {
        guide: include_str!("../../../skills/af-compare/SKILL.md"),
        category: "比较",
        output: "compare",
        range: true,
    },
];

pub(super) fn catalog() -> Vec<Value> {
    SKILLS
        .iter()
        .map(|s| {
            json!({"id": s.id(), "title": s.field("# "),
        "description": s.field("description: "), "category": s.category,
        "range": s.range, "output": s.output, "trigger":s.section("触发条件"), "review":s.section("复盘方法"), "sources":s.section("来源")})
        })
        .collect()
}

pub(in crate::lab) fn named_screens(text: &str) -> impl Iterator<Item = &'static str> {
    SKILLS
        .iter()
        .filter(|s| crate::lab::pattern::Pattern::from_tool(s.output).is_some())
        .filter(move |s| text.contains(s.field("# ")) || text.contains(s.id()))
        .map(|s| s.output)
}

pub(super) fn plan(db: &Connection, args: &Value) -> Result<Value> {
    let key = string(args, "skill")?;
    let skill = SKILLS
        .iter()
        .find(|s| s.id() == key)
        .context("未知的研究技能")?;
    let project_id = number(args, "project")?;
    let project = data::project(db, project_id)?;
    let end = string(args, "end")?;
    let start = if skill.range {
        if args.get("start").is_none()
            && crate::lab::pattern::Pattern::from_tool(skill.output).is_some()
        {
            end
        } else {
            string(args, "start")?
        }
    } else {
        end
    };
    let ctx = json!({"dataset":project["dataset"], "pool":project["pool"], "strategy":project["strategy"],
        "start":start, "end":end, "coverage":args.get("coverage").cloned().unwrap_or(json!("partial"))});
    let mut plan = graph::template(skill.output, &ctx);
    let nodes = plan["nodes"]
        .as_array_mut()
        .expect("template contains nodes");
    match skill.output {
        "explain" => {
            let symbol = string(args, "symbol")?;
            let frozen = data::describe(db, &ctx)?;
            ensure!(
                frozen["symbols"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|v| v == symbol)),
                "请选择当前股票池中的证券"
            );
            nodes.last_mut().unwrap()["params"] = json!({"symbol":symbol, "date":end});
        }
        "compare" => {
            let baseline = number(args, "baseline")?;
            let current = number(&ctx, "strategy")?;
            ensure!(baseline != current, "请选择不同的基准策略和当前策略版本");
            for n in nodes.iter_mut().filter(|n| n["tool"] == "check") {
                let id = if n["id"] == "check" {
                    baseline
                } else {
                    current
                };
                n["params"] = json!({"strategy":id, "rules":data::rules(db, id)?});
            }
        }
        _ => {}
    }
    if let Some(compact) = args.get("hits_only") {
        nodes.last_mut().unwrap()["params"]["hits_only"] = compact.clone();
    }
    Ok(plan)
}

pub(super) fn run(db: &mut Connection, dir: &Path, args: &Value) -> Result<Value> {
    let plan = plan(db, args)?;
    let ready = graph::ready(db, &plan)?;
    jobs::enqueue(
        db,
        dir,
        ready,
        jobs::Trigger {
            origin: format!("skill:{}", string(args, "skill")?),
            project: Some(number(args, "project")?),
            attempt: 1,
            ..Default::default()
        },
    )
}
