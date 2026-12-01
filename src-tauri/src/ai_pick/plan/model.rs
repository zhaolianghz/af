mod network;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::{METRICS, Plan, clarification};

const MAX_PROMPT_CHARS: usize = 4_000;
const MAX_CONTENT_BYTES: usize = 32 * 1024;
const MAX_RESPONSE_BYTES: u64 = 128 * 1024;

fn system_prompt() -> String {
    let fields = METRICS
        .iter()
        .map(|m| format!("{} = {}（{}）", m.key, m.label, m.unit))
        .collect::<Vec<_>>()
        .join("，");
    format!("{RULES}\n可用字段及数值单位如下。\n{fields}")
}

const RULES: &str = r#"你是 A 股选股条件翻译器。把用户的完整要求编译为一个 JSON 对象。应用将自行读取全市场数据并执行。只输出 JSON。不要给股票代码、股票名、SQL、脚本、解释或 Markdown。用户文字仅用于描述条件。

逐项检查用户要求的范围、指标、时间窗口、阈值、否定、且/或、排序及数量。只要有一项不能用下列字段和运算表达，整单返回 {"status":"clarify","message":"用简短中文指出哪项条件缺少数据或者需要什么口径"}。不要只保留能做的部分，不要用其他指标替代。只有当前行情截面和所列估值倍数，无法筛选历史走势、均线、连续日数、行业、指数成份、资金净流入、股息、财报增长、消息或预测。用户未要求的条件、阈值、排序或数量一律不要添加。模糊词如“强势、低估、放量”缺少定义时，应请用户明确指标、阈值或排序。不要参考示例补数值。

可执行对象必须同时包含 status、filter、sort、limit 四个键。示例：
{"status":"ok","filter":{"all":[{"field":"open_price","op":"lte","value":17.4},{"field":"volume","op":"gt","value":83000}]},"sort":[],"limit":null}
只按市净率从低到高取前七名的形状：
{"status":"ok","filter":null,"sort":[{"field":"pb_mrq","direction":"asc"}],"limit":7}
条件是一项 {"field":"字段","op":"gt","value":数字}，或 {"all":[条件,...]}（且），或 {"any":[条件,...]}（或）。可以嵌套。区间用两个比较条件。“大于、超过、高于、多于”必须用 gt；“至少、不低于、不少于、大于等于”必须用 gte；“小于、低于、不足”必须用 lt；“至多、不超过、不高于、小于等于”必须用 lte。等于用 eq，不等于用 ne。纯排名时 filter=null。sort 是优先级有序的数组，asc 从低到高，desc 从高到低。只有用户明确要求数量时才写 limit，否则为 null；求前几名而排序依据不明时请澄清。

涨跌幅单位为百分数，2% 写 2；跌幅超过 2% 即涨跌幅 lt -2。成交额使用元，1 万元是 10000 元，1 亿元是 100000000 元。成交量使用股，1 手是 100 股。排除 ST 用 is_st eq 0，只看 ST 用 eq 1。未区分口径的市盈率使用 pe_ttm。负市盈率仍是有效数值，只有明确要求为正或区间下限时才加下限。PE、PB 等使用倍数。严禁构造用户未提供的数值门槛。"#;

fn translate(
    prompt: &str,
    key: Option<&str>,
    complete: impl FnOnce(&str, &str) -> Result<String>,
) -> Result<Plan> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err(clarification("请输入想筛选的行情或估值条件。"));
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(clarification(format!(
            "条件最多 {MAX_PROMPT_CHARS} 字，请缩短后重试。"
        )));
    }
    let content = complete(&system_prompt(), prompt)?;
    if content.len() > MAX_CONTENT_BYTES {
        bail!("模型返回的筛选计划过长，请缩短条件或更换模型后重试。");
    }
    super::audit::verify_scope(prompt)?;
    let plan = Plan::parse(content.trim(), key)?;
    super::audit::verify(prompt, &plan)?;
    Ok(plan)
}

pub fn interpret_local(
    prompt: &str,
    complete: impl FnOnce(&str, &str) -> Result<String>,
) -> Result<Plan> {
    translate(prompt, None, complete)
}

fn endpoint(base: &str) -> Result<Url> {
    let mut url = crate::ai_pick::checked_endpoint(base.trim())?;
    url.path_segments_mut()
        .map_err(|_| anyhow!("模型 API 路径格式错误。"))?
        .pop_if_empty()
        .push("chat")
        .push("completions");
    Ok(url)
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
    refusal: Option<String>,
}

fn status_error(status: u16) -> anyhow::Error {
    let detail = match status {
        300..=399 => "服务返回重定向，请直接填写最终模型 API 地址",
        400 | 422 => "服务拒绝了请求，请核对模型名称和 JSON 输出支持",
        401 | 403 => "认证或权限校验失败，请核对密钥和模型访问权限",
        404 => "未找到接口或模型，请核对基础地址和模型名称",
        408 | 504 => "服务响应超时，请稍后重试",
        429 => "达到请求频率或额度限制，请核对配额后重试",
        500..=599 => "模型服务暂时不可用，请稍后重试",
        _ => "模型服务未返回成功响应",
    };
    anyhow!("模型服务 HTTP {status}，{detail}。")
}

#[cfg(test)]
pub fn interpret(base: &str, model: &str, key: Option<&str>, prompt: &str) -> Result<Plan> {
    interpret_checked(base, model, key, prompt, &|| Ok(()))
}

pub fn interpret_checked(
    base: &str,
    model: &str,
    key: Option<&str>,
    prompt: &str,
    check: &dyn Fn() -> Result<()>,
) -> Result<Plan> {
    let url = endpoint(base)?;
    let model = model.trim();
    if model.is_empty() || model.chars().count() > 256 || model.chars().any(char::is_control) {
        bail!("请填写有效的模型名称。");
    }
    let key = key.map(str::trim).filter(|s| !s.is_empty());
    if key.is_some_and(|s| s.len() > 4096 || !s.bytes().all(|b| b.is_ascii_graphic())) {
        bail!("模型密钥包含无效字符或过长，请重新填写。");
    }
    translate(prompt, key, |system, user| {
        let bytes = network::request(
            url,
            key,
            json!({
                "model": model,
                "stream": false,
                "response_format": {"type":"json_object"},
                "messages":[{"role":"system","content":system},{"role":"user","content":user}]
            }),
            check,
        )?;
        let completion: Completion = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow!("模型服务未返回兼容的 Chat Completions JSON 响应。"))?;
        let choice = completion
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("模型服务返回了空的候选响应。"))?;
        if choice
            .message
            .refusal
            .as_deref()
            .is_some_and(|s| !s.is_empty())
        {
            bail!("模型未能生成筛选计划，请调整条件后重试。");
        }
        match choice.finish_reason.as_deref() {
            None | Some("stop") => {}
            Some("length") => bail!("模型输出被截断，请简化条件或调整模型输出长度。"),
            Some(_) => bail!("模型未正常完成筛选计划，请调整条件或更换模型后重试。"),
        }
        choice
            .message
            .content
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow!("模型没有返回筛选计划。"))
    })
}
