use crate::agent_engine::assert_allowed_model;
use crate::i18n::UiLang;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Role classification for approved local Ollama models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Daily,
    Coding,
    Reasoning,
    Router,
}

impl ModelRole {
    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (ModelRole::Daily, UiLang::Ja) => "日常",
            (ModelRole::Daily, UiLang::Ko) => "일상",
            (ModelRole::Daily, UiLang::En) => "Daily",
            (ModelRole::Coding, UiLang::Ja) => "開発",
            (ModelRole::Coding, UiLang::Ko) => "코딩",
            (ModelRole::Coding, UiLang::En) => "Coding",
            (ModelRole::Reasoning, UiLang::Ja) => "推論",
            (ModelRole::Reasoning, UiLang::Ko) => "추론",
            (ModelRole::Reasoning, UiLang::En) => "Reasoning",
            (ModelRole::Router, UiLang::Ja) => "振分",
            (ModelRole::Router, UiLang::Ko) => "라우터",
            (ModelRole::Router, UiLang::En) => "Router",
        }
    }
}

/// Hardware compatibility tier for a given local model on the user's PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitTier {
    Optimal,
    Comfortable,
    Tight,
    TooLarge,
}

impl FitTier {
    pub fn badge(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (FitTier::Optimal, UiLang::Ja) => "最適",
            (FitTier::Optimal, UiLang::Ko) => "최적",
            (FitTier::Optimal, UiLang::En) => "Optimal",
            (FitTier::Comfortable, UiLang::Ja) => "快適",
            (FitTier::Comfortable, UiLang::Ko) => "쾌적",
            (FitTier::Comfortable, UiLang::En) => "Good",
            (FitTier::Tight, UiLang::Ja) => "注意",
            (FitTier::Tight, UiLang::Ko) => "빠듯",
            (FitTier::Tight, UiLang::En) => "Tight",
            (FitTier::TooLarge, UiLang::Ja) => "超過",
            (FitTier::TooLarge, UiLang::Ko) => "초과",
            (FitTier::TooLarge, UiLang::En) => "TooLarge",
        }
    }

    pub fn is_recommended(self) -> bool {
        matches!(self, FitTier::Optimal | FitTier::Comfortable)
    }
}

/// Curated approved local model metadata (100% verified against `assert_allowed_model`).
#[derive(Debug, Clone, Copy)]
pub struct LocalModelSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub role: ModelRole,
    pub est_ram_gb: f64,
    pub min_ram_gb: f64,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub note_ja: &'static str,
    pub note_ko: &'static str,
    pub note_en: &'static str,
}

impl LocalModelSpec {
    pub fn note(&self, lang: UiLang) -> &'static str {
        match lang {
            UiLang::Ja => self.note_ja,
            UiLang::Ko => self.note_ko,
            UiLang::En => self.note_en,
        }
    }
}

/// Approved local Ollama model catalog ordered by practical utility.
pub const LOCAL_MODEL_CATALOG: &[LocalModelSpec] = &[
    LocalModelSpec {
        id: "gemma4:e4b",
        display_name: "Gemma 4 E4B",
        role: ModelRole::Daily,
        est_ram_gb: 5.8,
        min_ram_gb: 12.0,
        supports_vision: true,
        supports_tools: true,
        note_ja: "画像対応・高速バランス定番",
        note_ko: "이미지 지원 · 빠르고 균형 잡힌 기본 모델",
        note_en: "Fast balanced multimodal daily driver",
    },
    LocalModelSpec {
        id: "gemma4:e2b",
        display_name: "Gemma 4 E2B",
        role: ModelRole::Daily,
        est_ram_gb: 3.2,
        min_ram_gb: 6.0,
        supports_vision: true,
        supports_tools: true,
        note_ja: "8GB RAM 端末向け超軽量",
        note_ko: "8GB RAM 환경용 초경량 멀티모달",
        note_en: "Ultra-light multimodal for 8GB laptops",
    },
    LocalModelSpec {
        id: "llama3.2:3b",
        display_name: "Llama 3.2 3B",
        role: ModelRole::Daily,
        est_ram_gb: 2.6,
        min_ram_gb: 6.0,
        supports_vision: false,
        supports_tools: true,
        note_ja: "最小フットプリントの軽快対話",
        note_ko: "최소 메모리 점유율의 가벼운 일상 대화",
        note_en: "Smallest memory footprint for brisk chat",
    },
    LocalModelSpec {
        id: "llama3.1:8b",
        display_name: "Llama 3.1 8B",
        role: ModelRole::Daily,
        est_ram_gb: 5.5,
        min_ram_gb: 12.0,
        supports_vision: false,
        supports_tools: true,
        note_ja: "汎用 8B テキスト・ツール連携",
        note_ko: "범용 8B 텍스트·도구 호출 모델",
        note_en: "Versatile 8B general & tool-calling model",
    },
    LocalModelSpec {
        id: "functiongemma:latest",
        display_name: "FunctionGemma",
        role: ModelRole::Router,
        est_ram_gb: 1.8,
        min_ram_gb: 6.0,
        supports_vision: false,
        supports_tools: true,
        note_ja: "二段階ツール事前ルーティング専用",
        note_ko: "2단계 도구 사전 라우팅 전용 경량 모델",
        note_en: "Dedicated ultra-fast tool pre-router",
    },
    LocalModelSpec {
        id: "devstral-small-2",
        display_name: "Devstral Small 2",
        role: ModelRole::Coding,
        est_ram_gb: 14.5,
        min_ram_gb: 24.0,
        supports_vision: false,
        supports_tools: true,
        note_ja: "ローカル開発・コード生成特化",
        note_ko: "로컬 개발·코드 생성 특화 모델",
        note_en: "Local software engineering specialist",
    },
    LocalModelSpec {
        id: "gpt-oss:20b",
        display_name: "GPT-OSS 20B",
        role: ModelRole::Reasoning,
        est_ram_gb: 13.5,
        min_ram_gb: 24.0,
        supports_vision: false,
        supports_tools: true,
        note_ja: "高密度推論・ツール実行向け",
        note_ko: "고밀도 추론·도구 실행용 오픈 모델",
        note_en: "Strong local reasoning & tool execution",
    },
    LocalModelSpec {
        id: "gemma4:31b",
        display_name: "Gemma 4 31B",
        role: ModelRole::Reasoning,
        est_ram_gb: 19.5,
        min_ram_gb: 32.0,
        supports_vision: true,
        supports_tools: true,
        note_ja: "32GB+ 向け最高精度マルチモーダル",
        note_ko: "32GB+ 하이엔드용 최상위 멀티모달·추론",
        note_en: "Flagship local vision & deep reasoning",
    },
];

/// Detected or overridden local machine hardware profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub ram_total_gb: f64,
    pub ram_avail_gb: f64,
    pub cpu_cores: usize,
    pub os: String,
    pub arch: String,
    pub unified_memory: bool,
    pub tier: String,
}

impl HardwareProfile {
    pub fn from_specs(
        ram_total_gb: f64,
        ram_avail_gb: f64,
        cpu_cores: usize,
        os: &str,
        arch: &str,
        unified_memory: bool,
    ) -> Self {
        let total = if ram_total_gb.is_finite() && ram_total_gb > 0.0 {
            (ram_total_gb * 10.0).round() / 10.0
        } else {
            0.0
        };
        let avail = if ram_avail_gb.is_finite() && ram_avail_gb > 0.0 {
            ((ram_avail_gb * 10.0).round() / 10.0).min(if total > 0.0 { total } else { ram_avail_gb })
        } else {
            0.0
        };
        let cores = cpu_cores.clamp(1, 256);
        let tier = if total >= 32.0 {
            "workstation"
        } else if total >= 24.0 {
            "power"
        } else if total >= 12.0 {
            "standard"
        } else {
            "lightweight"
        }
        .to_string();
        Self {
            ram_total_gb: total,
            ram_avail_gb: avail,
            cpu_cores: cores,
            os: os.to_string(),
            arch: arch.to_string(),
            unified_memory,
            tier,
        }
    }

    pub fn tier_label(&self, lang: UiLang) -> &'static str {
        match (self.tier.as_str(), lang) {
            ("workstation", UiLang::Ja) => "ハイエンド",
            ("workstation", UiLang::Ko) => "워크스테이션",
            ("workstation", UiLang::En) => "Workstation",
            ("power", UiLang::Ja) => "高スペック",
            ("power", UiLang::Ko) => "고사양",
            ("power", UiLang::En) => "Power",
            ("standard", UiLang::Ja) => "標準",
            ("standard", UiLang::Ko) => "표준",
            ("standard", UiLang::En) => "Standard",
            (_, UiLang::Ja) => "軽量",
            (_, UiLang::Ko) => "경량",
            (_, UiLang::En) => "Lightweight",
        }
    }
}

/// Detects the local host hardware profile once per process (`OnceLock` cached, zero unsafe).
pub fn detect_hardware_profile() -> HardwareProfile {
    static HW_PROFILE: OnceLock<HardwareProfile> = OnceLock::new();
    HW_PROFILE
        .get_or_init(|| {
            let (total_gb, avail_gb) = crate::builtin_tools::query_ram_gb();
            let cores = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4);
            let unified = cfg!(target_os = "macos") && cfg!(target_arch = "aarch64");
            HardwareProfile::from_specs(
                total_gb,
                avail_gb,
                cores,
                std::env::consts::OS,
                std::env::consts::ARCH,
                unified,
            )
        })
        .clone()
}

/// Evaluated compatibility entry for a single approved local model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFitEntry {
    pub id: String,
    pub display_name: String,
    pub role: ModelRole,
    pub fit: FitTier,
    pub fit_badge: String,
    pub est_ram_gb: f64,
    pub min_ram_gb: f64,
    pub headroom_gb: f64,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub is_current: bool,
    pub installed: bool,
    pub note: String,
}

/// Recommended role-specific model bundle for 1-click preset apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecommendedPreset {
    pub daily_model: String,
    pub router_model: String,
    pub coding_model: String,
    pub reasoning_model: String,
}

/// Full offline hardware suitability & model recommendation report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelAdvisorReport {
    pub hardware: HardwareProfile,
    pub current_model: String,
    pub preset: RecommendedPreset,
    pub summary_line: String,
    pub fitting_count: usize,
    pub models: Vec<ModelFitEntry>,
}

/// Computes fit tier for a single model specification against total system RAM.
pub fn score_model_fit(spec: &LocalModelSpec, ram_total_gb: f64, unified_memory: bool) -> FitTier {
    if ram_total_gb <= 0.1 {
        return if spec.est_ram_gb <= 3.5 {
            FitTier::Comfortable
        } else {
            FitTier::TooLarge
        };
    }
    // Apple Silicon unified memory can comfortably allocate ~75% to GPU/LLM workloads;
    // discrete/shared systems reserve more headroom for OS + VRAM split.
    let optimal_mult = if unified_memory { 1.75 } else { 2.0 };
    if ram_total_gb >= (spec.est_ram_gb * optimal_mult).max(spec.min_ram_gb) {
        FitTier::Optimal
    } else if ram_total_gb >= spec.min_ram_gb {
        FitTier::Comfortable
    } else if ram_total_gb >= spec.est_ram_gb * 1.15 {
        FitTier::Tight
    } else {
        FitTier::TooLarge
    }
}

fn model_matches(a: &str, b: &str) -> bool {
    let na = a.trim().to_ascii_lowercase();
    let nb = b.trim().to_ascii_lowercase();
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let ba = na.strip_suffix(":latest").unwrap_or(&na);
    let bb = nb.strip_suffix(":latest").unwrap_or(&nb);
    ba == bb
}

/// Evaluates all approved models in `LOCAL_MODEL_CATALOG` for the given hardware profile.
pub fn evaluate_models(
    hw: &HardwareProfile,
    current_model: &str,
    installed_models: &[String],
    lang: UiLang,
) -> ModelAdvisorReport {
    let mut models = Vec::with_capacity(LOCAL_MODEL_CATALOG.len());
    for spec in LOCAL_MODEL_CATALOG {
        if assert_allowed_model(spec.id).is_err() {
            continue;
        }
        let fit = score_model_fit(spec, hw.ram_total_gb, hw.unified_memory);
        let headroom = if hw.ram_total_gb > 0.1 {
            ((hw.ram_total_gb - spec.est_ram_gb) * 10.0).round() / 10.0
        } else {
            0.0
        };
        let is_current = model_matches(current_model, spec.id);
        let installed = installed_models.iter().any(|m| model_matches(m, spec.id));
        models.push(ModelFitEntry {
            id: spec.id.to_string(),
            display_name: spec.display_name.to_string(),
            role: spec.role,
            fit,
            fit_badge: fit.badge(lang).to_string(),
            est_ram_gb: spec.est_ram_gb,
            min_ram_gb: spec.min_ram_gb,
            headroom_gb: headroom,
            supports_vision: spec.supports_vision,
            supports_tools: spec.supports_tools,
            is_current,
            installed,
            note: spec.note(lang).to_string(),
        });
    }

    // Sort: fitting tiers first (Optimal -> Comfortable -> Tight -> TooLarge), then larger capability inside same tier.
    models.sort_by(|a, b| {
        a.fit
            .cmp(&b.fit)
            .then_with(|| b.est_ram_gb.total_cmp(&a.est_ram_gb))
    });

    let pick_best = |role: ModelRole| -> Option<String> {
        models
            .iter()
            .filter(|m| m.role == role && m.fit.is_recommended())
            .max_by(|a, b| a.est_ram_gb.total_cmp(&b.est_ram_gb))
            .map(|m| m.id.clone())
    };

    let daily_model = pick_best(ModelRole::Daily).unwrap_or_else(|| {
        if hw.ram_total_gb > 0.1 && hw.ram_total_gb < 12.0 {
            "gemma4:e2b".to_string()
        } else {
            "llama3.2:3b".to_string()
        }
    });
    let router_model = pick_best(ModelRole::Router).unwrap_or_default();
    let coding_model = pick_best(ModelRole::Coding).unwrap_or_default();
    let reasoning_model = pick_best(ModelRole::Reasoning).unwrap_or_default();

    let preset = RecommendedPreset {
        daily_model: daily_model.clone(),
        router_model,
        coding_model,
        reasoning_model: reasoning_model.clone(),
    };

    let fitting_count = models.iter().filter(|m| m.fit.is_recommended()).count();
    let summary_line = format_summary_line(hw, &preset, fitting_count, lang);

    ModelAdvisorReport {
        hardware: hw.clone(),
        current_model: current_model.trim().to_string(),
        preset,
        summary_line,
        fitting_count,
        models,
    }
}

fn format_summary_line(
    hw: &HardwareProfile,
    preset: &RecommendedPreset,
    fitting_count: usize,
    lang: UiLang,
) -> String {
    let tier = hw.tier_label(lang);
    let ram_str = if hw.ram_total_gb > 0.1 {
        format!("{:.0}GB", hw.ram_total_gb)
    } else {
        "?GB".to_string()
    };
    let top_pair = if !preset.reasoning_model.is_empty() {
        format!("{} / {}", preset.daily_model, preset.reasoning_model)
    } else {
        preset.daily_model.clone()
    };
    match lang {
        UiLang::Ja => format!(
            "RAM {ram_str} · {}C ({tier}, 適合{fitting_count}種) → {top_pair}",
            hw.cpu_cores
        ),
        UiLang::Ko => format!(
            "RAM {ram_str} · {}C ({tier}, 적합 {fitting_count}종) → {top_pair}",
            hw.cpu_cores
        ),
        UiLang::En => format!(
            "RAM {ram_str} · {}C ({tier}, {fitting_count} fit) -> {top_pair}",
            hw.cpu_cores
        ),
    }
}

/// Cached concise hardware fit summary line for Settings Panel Tab 3 (`UiLang`-aware).
pub fn recommended_settings_summary(lang: UiLang) -> String {
    let hw = detect_hardware_profile();
    evaluate_models(&hw, "", &[], lang).summary_line
}

/// Validates a model name requested for `apply`, rejecting empty, overlong, or forbidden models.
pub fn validate_advisor_model_apply(model: &str) -> Result<String, String> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err("model must not be empty".to_string());
    }
    if trimmed.len() > 96
        || trimmed
            .chars()
            .any(|c| c.is_control() || c == '\\' || c.is_whitespace())
    {
        return Err("model contains invalid characters".to_string());
    }
    assert_allowed_model(trimmed)?;
    Ok(trimmed.to_string())
}

/// Builds an interactive Sakura Script balloon hub showing hardware fit and 1-click model actions.
/// Compact 4-line + 3-choice layout guarantees full visibility inside a single balloon without scrolling.
/// Follows anti-pattern rule: NO `\n` between consecutive `\q[...]` choice tags.
pub fn build_hw_advisor_hub_script(report: &ModelAdvisorReport, lang: UiLang) -> String {
    let hw = &report.hardware;
    let tier = hw.tier_label(lang);
    let ram_txt = if hw.ram_total_gb > 0.1 {
        format!("{:.0}GB", hw.ram_total_gb)
    } else {
        "N/A".to_string()
    };

    let mut out = String::with_capacity(512);
    out.push_str("\\0\\s[5]\\_q");
    match lang {
        UiLang::Ja => {
            out.push_str(&format!(
                "【AIモデル適合診断】 {ram_txt} · {}C ({tier})\\n",
                hw.cpu_cores
            ));
        }
        UiLang::Ko => {
            out.push_str(&format!(
                "【AI 모델 적합 진단】 {ram_txt} · {}C ({tier})\\n",
                hw.cpu_cores
            ));
        }
        UiLang::En => {
            out.push_str(&format!(
                "[AI Model Fit] {ram_txt} · {}C ({tier})\\n",
                hw.cpu_cores
            ));
        }
    }

    // Show top 3 best-fitting models in compact single lines so nothing wraps or scrolls off-screen
    for m in report.models.iter().take(3) {
        let role_lbl = m.role.label(lang);
        let cur_mark = if m.is_current { " ★" } else { "" };
        out.push_str(&format!(
            "• [{}] {} ({:.1}G·{}){cur_mark}\\n",
            m.fit_badge, m.id, m.est_ram_gb, role_lbl
        ));
    }

    // Action choices (strictly NO `\n` between `\q[...]` items; 3 concise buttons fit with zero scroll)
    let (lbl_preset, lbl_settings) = match lang {
        UiLang::Ja => ("⚡ 推奨プリセット一括適用", "🛠 AI設定タブを開く"),
        UiLang::Ko => ("⚡ 추천 프리셋 일괄 적용", "🛠 설정 AI 탭 열기"),
        UiLang::En => ("⚡ Apply Recommended Preset", "🛠 Open Settings AI Tab"),
    };
    out.push_str(&format!("\\q[{lbl_preset},__hw_apply_preset__]"));
    out.push_str(&format!(
        "\\q[🎯 {},__hw_set_model__:{}]",
        report.preset.daily_model, report.preset.daily_model
    ));
    if !report.preset.reasoning_model.is_empty() {
        out.push_str(&format!(
            "\\q[🧠 {},__hw_set_model__:{}]",
            report.preset.reasoning_model, report.preset.reasoning_model
        ));
    } else if !report.preset.coding_model.is_empty() {
        out.push_str(&format!(
            "\\q[💻 {},__hw_set_model__:{}]",
            report.preset.coding_model, report.preset.coding_model
        ));
    } else {
        out.push_str(&format!("\\q[{lbl_settings},__open_settings_ai__]"));
    }
    out.push_str("\\_q\\e");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_only_approved_models() {
        assert!(LOCAL_MODEL_CATALOG.len() >= 8);
        for spec in LOCAL_MODEL_CATALOG {
            assert!(
                assert_allowed_model(spec.id).is_ok(),
                "catalog model {} failed policy guard",
                spec.id
            );
        }
    }

    #[test]
    fn evaluate_models_scales_across_8gb_16gb_48gb_hardware() {
        let hw8 = HardwareProfile::from_specs(8.0, 4.0, 8, "macos", "aarch64", true);
        let r8 = evaluate_models(&hw8, "gemma4:e2b", &[], UiLang::Ko);
        assert_eq!(r8.hardware.tier, "lightweight");
        assert_eq!(r8.preset.daily_model, "gemma4:e2b");
        assert!(r8.preset.reasoning_model.is_empty());
        assert!(r8
            .models
            .iter()
            .find(|m| m.id == "gemma4:31b")
            .unwrap()
            .fit == FitTier::TooLarge);

        let hw16 = HardwareProfile::from_specs(16.0, 9.0, 10, "windows", "x86_64", false);
        let r16 = evaluate_models(&hw16, "gemma4:e4b", &[], UiLang::En);
        assert_eq!(r16.hardware.tier, "standard");
        assert_eq!(r16.preset.daily_model, "gemma4:e4b");
        assert!(r16.preset.reasoning_model.is_empty());

        let hw48 = HardwareProfile::from_specs(48.0, 32.0, 14, "macos", "aarch64", true);
        let r48 = evaluate_models(&hw48, "gemma4:e4b", &["gemma4:31b".into()], UiLang::Ja);
        assert_eq!(r48.hardware.tier, "workstation");
        assert_eq!(r48.preset.daily_model, "gemma4:e4b");
        assert_eq!(r48.preset.coding_model, "devstral-small-2");
        assert_eq!(r48.preset.reasoning_model, "gemma4:31b");
        assert_eq!(r48.preset.router_model, "functiongemma:latest");
        assert!(r48
            .models
            .iter()
            .find(|m| m.id == "gemma4:31b")
            .unwrap()
            .installed);
    }

    #[test]
    fn validate_advisor_model_apply_blocks_forbidden_and_invalid() {
        assert_eq!(
            validate_advisor_model_apply("gemma4:e4b").unwrap(),
            "gemma4:e4b"
        );
        assert!(validate_advisor_model_apply("").is_err());
        assert!(validate_advisor_model_apply("qwen2.5:7b").is_err());
        assert!(validate_advisor_model_apply("deepseek-r1:8b").is_err());
        assert!(validate_advisor_model_apply("bad\\model").is_err());
    }

    #[test]
    fn hub_script_has_no_newlines_between_choices() {
        let hw = HardwareProfile::from_specs(48.0, 30.0, 14, "macos", "aarch64", true);
        let rep = evaluate_models(&hw, "gemma4:e4b", &[], UiLang::Ko);
        let script = build_hw_advisor_hub_script(&rep, UiLang::Ko);
        assert!(script.contains("__hw_apply_preset__"));
        assert!(script.contains("__hw_set_model__:gemma4:e4b"));
        assert!(script.contains("__hw_set_model__:gemma4:31b"));
        assert!(!script.contains("]\\n\\q["));
    }
}
