use indexmap::IndexMap;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

const RULES_JSON: &str = include_str!("../../../src/m1/model-rules.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRules {
    pub service_tier_multipliers: ServiceTierMultipliers,
    pub codex_auto_review_fallbacks: Vec<(String, String)>,
    pub alias_rules: AliasRules,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTierMultipliers {
    pub fast: FastRules,
    pub flex: ModelListMultiplier,
    pub ultrafast: ModelListMultiplier,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FastRules {
    pub exact: HashMap<String, f64>,
    pub prefixes: Vec<PrefixMultiplier>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefixMultiplier {
    pub prefix: String,
    pub multiplier: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelListMultiplier {
    pub multiplier: f64,
    pub models: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AliasRules {
    pub vendors: Vec<String>,
    pub extra_vendors: Vec<String>,
    pub antigravity_families: Vec<String>,
    pub effort_suffixes: Vec<String>,
    pub channel_tiers: Vec<String>,
    pub exact_groups: Vec<ExactAliasGroup>,
    pub gemini_token_map: IndexMap<String, Vec<String>>,
    pub gemini_role_tokens: Vec<String>,
    pub gemini_role_fallbacks: IndexMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExactAliasGroup {
    #[serde(rename = "match")]
    pub matches: Vec<String>,
    pub candidates: Vec<String>,
}

pub fn rules() -> &'static ModelRules {
    static RULES: OnceLock<ModelRules> = OnceLock::new();
    RULES.get_or_init(|| {
        serde_json::from_str(RULES_JSON).expect("embedded model-rules.json must be valid")
    })
}
