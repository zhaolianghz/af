pub(crate) mod momentum;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectorStockRef {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub pct_chg: f64,
    pub role_tag: String, // e.g. "推荐龙头 · 机构中军" or "跌幅最大 · 破位下杀"
    pub reason: String,   // 推荐理由或下杀主因
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectorMomentumItem {
    pub id: String,
    pub name: String,
    pub direction: String,         // "gain" (领涨) | "loss" (领跌)
    pub chg_5d: f64,               // 5日累计涨跌幅 (%)
    pub chg_today: f64,            // 今日涨跌幅 (%)
    pub heat_score: u32,           // 题材热度指数 (0-100)
    pub key_stock: SectorStockRef, // 领涨时为“推荐龙头”，领跌时为“跌幅最大”
    pub logic_summary: String,     // 核心逻辑或下杀原因
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketRumorItem {
    pub id: String,
    pub time: String,                 // 发布时间，如 "09:12"
    pub title: String,                // 小作文标题
    pub sector: String,               // 涉及题材
    pub related_symbols: Vec<String>, // 关联股票代码，如 ["603728.SH", "002046.SZ"]
    pub content: String,              // 详细传闻摘要
    pub reliability: String,          // "高 (多方印证)" | "中 (待产业验证)" | "低 (传闻扩散)"
    pub impact_type: String,          // "强利好" | "利好" | "利空" | "中性"
    pub ai_risk_alert: String,        // AI风险警示
}

/// Returns empty intelligence feeds by default until a real source is configured.
pub fn generate_sector_momentum() -> Vec<SectorMomentumItem> {
    Vec::new()
}

/// Returns empty rumor feeds by default until a real source is configured.
pub fn generate_market_rumors() -> Vec<MarketRumorItem> {
    Vec::new()
}

/// Checks `app_settings["app_preferences"].offline_demo_mode` and returns demo fixtures only when explicitly opted in.
pub fn load_desk_intelligence(
    wb_conn: &rusqlite::Connection,
) -> (Vec<SectorMomentumItem>, Vec<MarketRumorItem>, bool) {
    let demo_mode = wb_conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'app_preferences'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v["offline_demo_mode"].as_bool())
        .unwrap_or(false);
    if demo_mode {
        (demo_sector_momentum(), demo_market_rumors(), true)
    } else {
        (Vec::new(), Vec::new(), false)
    }
}

/// Sample sector momentum fixtures shown only when `offline_demo_mode` is explicitly enabled.
pub fn demo_sector_momentum() -> Vec<SectorMomentumItem> {
    vec![
        // 领涨题材 (Top Gainers with Recommended Leaders)
        SectorMomentumItem {
            id: "sec_robot".to_string(),
            name: "人形机器人".to_string(),
            direction: "gain".to_string(),
            chg_5d: 11.85,
            chg_today: 3.62,
            heat_score: 96,
            key_stock: SectorStockRef {
                symbol: "603728.SH".to_string(),
                name: "鸣志电器".to_string(),
                price: 62.50,
                pct_chg: 9.84,
                role_tag: "推荐龙头 · 空心杯电机全球先锋".to_string(),
                reason: "灵巧手微型电机第一梯队，网传二期量产定点排产翻倍，主力大单持续抢筹"
                    .to_string(),
            },
            logic_summary: "特斯拉 Optimus 新迭代与国内整机厂零部件送样密集落地，自主替代空间巨大"
                .to_string(),
        },
        SectorMomentumItem {
            id: "sec_semicond".to_string(),
            name: "半导体/光刻胶".to_string(),
            direction: "gain".to_string(),
            chg_5d: 8.64,
            chg_today: 2.91,
            heat_score: 91,
            key_stock: SectorStockRef {
                symbol: "688012.SH".to_string(),
                name: "中微公司".to_string(),
                price: 168.00,
                pct_chg: 6.52,
                role_tag: "推荐龙头 · 刻蚀设备自主中军".to_string(),
                reason: "先进制程刻蚀机国产化份额提速，大基金三期落地预期驱动估值修复".to_string(),
            },
            logic_summary: "自主可控与国产替代催化，高端芯片先进制程产能扩张订单饱满".to_string(),
        },
        SectorMomentumItem {
            id: "sec_cpo".to_string(),
            name: "AI硬件/CPO".to_string(),
            direction: "gain".to_string(),
            chg_5d: 7.42,
            chg_today: 2.15,
            heat_score: 88,
            key_stock: SectorStockRef {
                symbol: "300308.SZ".to_string(),
                name: "中际旭创".to_string(),
                price: 142.80,
                pct_chg: 5.23,
                role_tag: "推荐龙头 · 1.6T光模块全球核心".to_string(),
                reason: "海外头部云厂商AI资本开支上修，800G及1.6T光模块排产高景气".to_string(),
            },
            logic_summary: "全球AI算力基础设施扩建确定性高，光电共封与高带宽互联放量".to_string(),
        },
        SectorMomentumItem {
            id: "sec_media".to_string(),
            name: "AI短剧/漫剧传媒".to_string(),
            direction: "gain".to_string(),
            chg_5d: 6.25,
            chg_today: 1.84,
            heat_score: 83,
            key_stock: SectorStockRef {
                symbol: "301052.SZ".to_string(),
                name: "果麦文化".to_string(),
                price: 36.80,
                pct_chg: 8.42,
                role_tag: "推荐龙头 · AI多模态应用弹性先锋".to_string(),
                reason: "多模态文生视频大幅降低制作成本，短剧出海买量ROI显著改善".to_string(),
            },
            logic_summary: "AI应用加速商业化落地，优质内容IP出海变现能力超预期".to_string(),
        },
        // 领跌题材 (Top Losers with Hardest-hit Stocks)
        SectorMomentumItem {
            id: "sec_coal".to_string(),
            name: "煤炭开采".to_string(),
            direction: "loss".to_string(),
            chg_5d: -4.52,
            chg_today: -1.41,
            heat_score: 42,
            key_stock: SectorStockRef {
                symbol: "600546.SH".to_string(),
                name: "山煤国际".to_string(),
                price: 12.30,
                pct_chg: -7.21,
                role_tag: "跌幅最大 · 破位放量阴跌".to_string(),
                reason: "动力煤淡季价格回调，高股息抱团资金向科技成长高低切换，机构卖单涌出"
                    .to_string(),
            },
            logic_summary: "商品期货价格承压，市场风险偏好提升时防御类红利资产遭到持续抽血"
                .to_string(),
        },
        SectorMomentumItem {
            id: "sec_liquor".to_string(),
            name: "白酒消费".to_string(),
            direction: "loss".to_string(),
            chg_5d: -3.81,
            chg_today: -0.92,
            heat_score: 48,
            key_stock: SectorStockRef {
                symbol: "600702.SH".to_string(),
                name: "舍得酒业".to_string(),
                price: 65.20,
                pct_chg: -6.82,
                role_tag: "跌幅最大 · 渠道去库缓慢".to_string(),
                reason: "次高端白酒商务宴请需求复苏平淡，经销商批价倒挂，主力减仓规避".to_string(),
            },
            logic_summary: "终端动销数据分化，短期缺乏强刺激政策，板块处于缩量磨底阶段".to_string(),
        },
        SectorMomentumItem {
            id: "sec_pv".to_string(),
            name: "光伏组件/电池片".to_string(),
            direction: "loss".to_string(),
            chg_5d: -3.22,
            chg_today: -0.85,
            heat_score: 51,
            key_stock: SectorStockRef {
                symbol: "600732.SH".to_string(),
                name: "爱旭股份".to_string(),
                price: 11.80,
                pct_chg: -6.12,
                role_tag: "跌幅最大 · 价格战阶段阵痛".to_string(),
                reason: "组件价格内卷见底缓慢，海外贸易壁垒预期压制估值反弹空间".to_string(),
            },
            logic_summary: "供给侧出清周期尚未结束，产业链中游各环节利润持续承压".to_string(),
        },
        SectorMomentumItem {
            id: "sec_pig".to_string(),
            name: "生猪养殖".to_string(),
            direction: "loss".to_string(),
            chg_5d: -2.94,
            chg_today: -0.63,
            heat_score: 45,
            key_stock: SectorStockRef {
                symbol: "600975.SH".to_string(),
                name: "新五丰".to_string(),
                price: 6.40,
                pct_chg: -5.51,
                role_tag: "跌幅最大 · 猪价旺季落空".to_string(),
                reason: "生猪出栏放量抑制现货反弹，二次育肥博弈减退，短期资金加速兑现".to_string(),
            },
            logic_summary: "短期供应充足抑制猪价冲高，周期反转斜率低于此前乐观预期".to_string(),
        },
    ]
}

/// Sample market rumors shown only when `offline_demo_mode` is explicitly enabled.
pub fn demo_market_rumors() -> Vec<MarketRumorItem> {
    vec![
        MarketRumorItem {
            id: "rumor_1".to_string(),
            time: "09:12".to_string(),
            title: "传国内头部车企整机厂完成核心零部件供应链第二轮定点，灵巧手与减速器排产翻倍".to_string(),
            sector: "人形机器人".to_string(),
            related_symbols: vec!["603728.SH".to_string(), "002046.SZ".to_string()],
            content: "坊间传闻某主流车企具身智能实验室已敲定明年一季度小批量千台装机测试供应商名单，核心标的迎放量催化。".to_string(),
            reliability: "中 (待产业验证)".to_string(),
            impact_type: "强利好".to_string(),
            ai_risk_alert: "短期情绪抢跑较快，注意辨别开盘脉冲真伪，警惕日内冲高回落，勿盲目追高。".to_string(),
        },
        MarketRumorItem {
            id: "rumor_2".to_string(),
            time: "08:45".to_string(),
            title: "传北美算力大厂上调明年 AI 基础设施资本开支指引，1.6T 光模块订单追加 30%".to_string(),
            sector: "AI硬件/CPO".to_string(),
            related_symbols: vec!["300308.SZ".to_string(), "300502.SZ".to_string()],
            content: "券商海外电话会流出纪要，海外云巨头在液冷与 1.6T 光电协同架构上追加采购预算，产业链出货指引乐观。".to_string(),
            reliability: "高 (多方调研印证)".to_string(),
            impact_type: "利好".to_string(),
            ai_risk_alert: "行业景气度确定，但龙头个股历史涨幅较大，建议结合支撑位与回踩均线逢低布局。".to_string(),
        },
        MarketRumorItem {
            id: "rumor_3".to_string(),
            time: "08:30".to_string(),
            title: "传险资长周期投资考核细则加速制定，拟拉长股票投资评估周期引导长钱入市".to_string(),
            sector: "宏观资金面".to_string(),
            related_symbols: vec!["601398.SH".to_string(), "600900.SH".to_string()],
            content: "有关部门拟优化保险资金权益投资考核周期至 3-5 年，重点支持低估值高分红蓝筹与核心战略资产。".to_string(),
            reliability: "高 (政策导向契合)".to_string(),
            impact_type: "中性偏多".to_string(),
            ai_risk_alert: "利好大盘底仓与防御品种，但对短线成长股或产生短期资金分流，形成跷跷板效应。".to_string(),
        },
        MarketRumorItem {
            id: "rumor_4".to_string(),
            time: "08:15".to_string(),
            title: "传某院所高端光刻胶与单体化学材料获产线试产验证，关键技术实现自主替代".to_string(),
            sector: "半导体材料".to_string(),
            related_symbols: vec!["688012.SH".to_string(), "300537.SZ".to_string()],
            content: "社交网络流传自主攻关团队在先进制程光刻胶单体纯化与配方上取得突破，预计近期送样。".to_string(),
            reliability: "低 (传闻扩散)".to_string(),
            impact_type: "短线催化".to_string(),
            ai_risk_alert: "小作文源头未经官方核验，开盘谨防游资假借未经证实的小作文拉高出货砸盘，严守风控止损。".to_string(),
        },
    ]
}
