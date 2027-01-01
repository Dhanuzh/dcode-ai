//! Token-usage and cost estimation for a session.
//!
//! Pricing is per-model, matched by substring against the active model name
//! (same approach as `model_limits`). Rates are USD per 1M tokens and reflect
//! published list prices; they are estimates for display, not billing.

/// USD-per-1M-token rates for one model family.
#[derive(Debug, Clone, Copy)]
struct ModelPricing {
    /// Substring matched against the model name (longest match wins).
    pattern: &'static str,
    input_per_mtok: f64,
    output_per_mtok: f64,
}

/// Pricing table. Order is irrelevant; the longest matching `pattern` wins so
/// that e.g. `claude-3-5-haiku` beats a hypothetical `claude` catch-all.
const PRICING: &[ModelPricing] = &[
    // ── Anthropic ────────────────────────────────────────────────────
    ModelPricing {
        pattern: "claude-opus-4",
        input_per_mtok: 15.0,
        output_per_mtok: 75.0,
    },
    ModelPricing {
        pattern: "claude-sonnet-4",
        input_per_mtok: 3.0,
        output_per_mtok: 15.0,
    },
    ModelPricing {
        pattern: "claude-haiku-4",
        input_per_mtok: 1.0,
        output_per_mtok: 5.0,
    },
    // Current generation (Anthropic list prices, 2026-10). Longest match wins,
    // so `claude-opus-5-5` beats `claude-opus-5` beats `claude-opus-4`.
    ModelPricing {
        pattern: "claude-opus-4-5",
        input_per_mtok: 5.0,
        output_per_mtok: 25.0,
    },
    ModelPricing {
        pattern: "claude-opus-4-6",
        input_per_mtok: 5.0,
        output_per_mtok: 25.0,
    },
    ModelPricing {
        pattern: "claude-opus-4-7",
        input_per_mtok: 5.0,
        output_per_mtok: 25.0,
    },
    ModelPricing {
        pattern: "claude-opus-4-8",
        input_per_mtok: 5.0,
        output_per_mtok: 25.0,
    },
    ModelPricing {
        pattern: "claude-opus-5",
        input_per_mtok: 5.0,
        output_per_mtok: 25.0,
    },
    ModelPricing {
        pattern: "claude-opus-5-5",
        input_per_mtok: 4.0,
        output_per_mtok: 20.0,
    },
    ModelPricing {
        pattern: "claude-sonnet-5",
        input_per_mtok: 2.0,
        output_per_mtok: 10.0,
    },
    ModelPricing {
        pattern: "claude-sonnet-5-5",
        input_per_mtok: 2.0,
        output_per_mtok: 10.0,
    },
    ModelPricing {
        pattern: "claude-haiku-5-5",
        input_per_mtok: 0.1,
        output_per_mtok: 0.5,
    },
    ModelPricing {
        pattern: "claude-fable-5",
        input_per_mtok: 10.0,
        output_per_mtok: 50.0,
    },
    ModelPricing {
        pattern: "claude-fable-5-2",
        input_per_mtok: 8.0,
        output_per_mtok: 40.0,
    },
    ModelPricing {
        pattern: "claude-mythos-5-2",
        input_per_mtok: 8.0,
        output_per_mtok: 40.0,
    },
    ModelPricing {
        pattern: "claude-opus-5-6",
        input_per_mtok: 4.0,
        output_per_mtok: 20.0,
    },
    ModelPricing {
        pattern: "claude-sonnet-5-6",
        input_per_mtok: 2.0,
        output_per_mtok: 10.0,
    },
    ModelPricing {
        pattern: "claude-mythos-5",
        input_per_mtok: 10.0,
        output_per_mtok: 50.0,
    },
    ModelPricing {
        pattern: "claude-3-7-sonnet",
        input_per_mtok: 3.0,
        output_per_mtok: 15.0,
    },
    ModelPricing {
        pattern: "claude-3-5-sonnet",
        input_per_mtok: 3.0,
        output_per_mtok: 15.0,
    },
    ModelPricing {
        pattern: "claude-3-5-haiku",
        input_per_mtok: 0.8,
        output_per_mtok: 4.0,
    },
    ModelPricing {
        pattern: "claude-3-opus",
        input_per_mtok: 15.0,
        output_per_mtok: 75.0,
    },
    ModelPricing {
        pattern: "claude-3-sonnet",
        input_per_mtok: 3.0,
        output_per_mtok: 15.0,
    },
    ModelPricing {
        pattern: "claude-3-haiku",
        input_per_mtok: 0.25,
        output_per_mtok: 1.25,
    },
    // ── OpenAI GPT-4.1 ──────────────────────────────────────────────
    ModelPricing {
        pattern: "gpt-4.1-nano",
        input_per_mtok: 0.10,
        output_per_mtok: 0.40,
    },
    ModelPricing {
        pattern: "gpt-4.1-mini",
        input_per_mtok: 0.40,
        output_per_mtok: 1.60,
    },
    ModelPricing {
        pattern: "gpt-4.1",
        input_per_mtok: 2.0,
        output_per_mtok: 8.0,
    },
    // ── OpenAI o-series reasoning ────────────────────────────────────
    ModelPricing {
        pattern: "o4-mini",
        input_per_mtok: 1.10,
        output_per_mtok: 4.40,
    },
    ModelPricing {
        pattern: "o3-pro",
        input_per_mtok: 20.0,
        output_per_mtok: 80.0,
    },
    ModelPricing {
        pattern: "o3-mini",
        input_per_mtok: 1.10,
        output_per_mtok: 4.40,
    },
    ModelPricing {
        pattern: "o3",
        input_per_mtok: 10.0,
        output_per_mtok: 40.0,
    },
    ModelPricing {
        pattern: "o1-mini",
        input_per_mtok: 3.0,
        output_per_mtok: 12.0,
    },
    ModelPricing {
        pattern: "o1",
        input_per_mtok: 15.0,
        output_per_mtok: 60.0,
    },
    // ── OpenAI GPT-4o ───────────────────────────────────────────────
    ModelPricing {
        pattern: "gpt-4o-mini",
        input_per_mtok: 0.15,
        output_per_mtok: 0.60,
    },
    ModelPricing {
        pattern: "gpt-4o",
        input_per_mtok: 2.50,
        output_per_mtok: 10.0,
    },
    ModelPricing {
        pattern: "gpt-4-turbo",
        input_per_mtok: 10.0,
        output_per_mtok: 30.0,
    },
    ModelPricing {
        pattern: "gpt-4",
        input_per_mtok: 30.0,
        output_per_mtok: 60.0,
    },
    ModelPricing {
        pattern: "gpt-3.5-turbo",
        input_per_mtok: 0.50,
        output_per_mtok: 1.50,
    },
    // ── Google Gemini ───────────────────────────────────────────────
    ModelPricing {
        pattern: "gemini-2.5-pro",
        input_per_mtok: 1.25,
        output_per_mtok: 10.0,
    },
    ModelPricing {
        pattern: "gemini-2.5-flash",
        input_per_mtok: 0.15,
        output_per_mtok: 0.60,
    },
    ModelPricing {
        pattern: "gemini-2.0-flash",
        input_per_mtok: 0.10,
        output_per_mtok: 0.40,
    },
    ModelPricing {
        pattern: "gemini-1.5-pro",
        input_per_mtok: 1.25,
        output_per_mtok: 5.0,
    },
    ModelPricing {
        pattern: "gemini-1.5-flash",
        input_per_mtok: 0.075,
        output_per_mtok: 0.30,
    },
    // ── DeepSeek ────────────────────────────────────────────────────
    ModelPricing {
        pattern: "deepseek-r1",
        input_per_mtok: 0.55,
        output_per_mtok: 2.19,
    },
    ModelPricing {
        pattern: "deepseek-v3",
        input_per_mtok: 0.27,
        output_per_mtok: 1.10,
    },
    // ── Mistral ─────────────────────────────────────────────────────
    ModelPricing {
        pattern: "mistral-large",
        input_per_mtok: 2.0,
        output_per_mtok: 6.0,
    },
    ModelPricing {
        pattern: "codestral",
        input_per_mtok: 0.30,
        output_per_mtok: 0.90,
    },
];

/// Fallback rates when no pattern matches (Claude Sonnet tier).
const DEFAULT_PRICING: ModelPricing = ModelPricing {
    pattern: "",
    input_per_mtok: 3.0,
    output_per_mtok: 15.0,
};

fn pricing_for(model: &str) -> ModelPricing {
    PRICING
        .iter()
        .filter(|p| model.contains(p.pattern))
        .max_by_key(|p| p.pattern.len())
        .copied()
        .unwrap_or(DEFAULT_PRICING)
}

/// Anthropic prompt-cache multipliers relative to the base input rate:
/// reads are ~0.1x (less on the newer models), writes (cache creation) ~1.25x.
fn cache_read_multiplier(model: &str) -> f64 {
    let any = |ids: &[&str]| ids.iter().any(|id| model.contains(id));
    if any(&["fable-5-1", "fable-5-2", "mythos-5-1", "mythos-5-2"]) {
        0.025
    } else if any(&["opus-5-5", "opus-5-6", "sonnet-5-5", "sonnet-5-6"]) {
        0.05
    } else {
        0.1
    }
}
const CACHE_WRITE_MULTIPLIER: f64 = 1.25;

/// Tracks token usage and estimates cost for a session.
#[derive(Debug, Clone, Default)]
pub struct CostTracker {
    /// Fresh (non-cached) input tokens.
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Tokens served from the prompt cache (billed at the cheaper read tier).
    pub cache_read_tokens: u64,
    /// Tokens written to the prompt cache (billed at the higher write tier).
    pub cache_creation_tokens: u64,
    /// Active model name, used to pick the pricing tier. With auto routing,
    /// the strong model: what everything would cost without routing.
    pub model: String,
    /// Auto routing: the model the current request went to. Tokens are
    /// billed to it, and also priced at `model` to show what routing saved.
    pub bill_to: Option<String>,
    /// Auto routing: spent at the routed models' prices.
    pub routed_usd: f64,
    /// Auto routing: the same tokens at `model`'s prices.
    pub unrouted_usd: f64,
}

impl CostTracker {
    /// Create a tracker that prices usage for `model`.
    pub fn for_model(model: String) -> Self {
        Self {
            model,
            ..Self::default()
        }
    }

    pub fn add(&mut self, input: u64, output: u64) {
        self.input_tokens += input;
        self.output_tokens += output;
        self.bill(input, output, 0, 0);
    }

    /// Record prompt-cache token usage for a turn.
    pub fn add_cache(&mut self, read: u64, creation: u64) {
        self.cache_read_tokens += read;
        self.cache_creation_tokens += creation;
        self.bill(0, 0, read, creation);
    }

    fn bill(&mut self, input: u64, output: u64, read: u64, write: u64) {
        if let Some(m) = &self.bill_to {
            self.routed_usd += price(m, input, output, read, write);
            self.unrouted_usd += price(&self.model, input, output, read, write);
        }
    }

    /// Auto routing: what it saved against the strong model for everything.
    pub fn saved_usd(&self) -> f64 {
        (self.unrouted_usd - self.routed_usd).max(0.0)
    }

    /// Total input tokens processed, including cached prefix — for display so
    /// the reported input doesn't appear to drop on a cache hit.
    pub fn total_input_tokens(&self) -> u64 {
        self.input_tokens + self.cache_read_tokens + self.cache_creation_tokens
    }

    /// Rough cost estimate in USD using per-model list pricing, with cached
    /// tokens billed at their cheaper/expensive tiers. Falls back to Claude
    /// Sonnet rates for unknown models.
    pub fn estimated_cost_usd(&self) -> f64 {
        if self.bill_to.is_some() {
            return self.routed_usd;
        }
        price(
            &self.model,
            self.input_tokens,
            self.output_tokens,
            self.cache_read_tokens,
            self.cache_creation_tokens,
        )
    }
}

/// `model`'s list price for these tokens.
fn price(model: &str, input: u64, output: u64, read: u64, write: u64) -> f64 {
    let pricing = pricing_for(model);
    let per_input_tok = pricing.input_per_mtok / 1_000_000.0;
    input as f64 * per_input_tok
        + read as f64 * per_input_tok * cache_read_multiplier(model)
        + write as f64 * per_input_tok * CACHE_WRITE_MULTIPLIER
        + output as f64 * pricing.output_per_mtok / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_routing_bills_the_routed_model_and_counts_the_saving() {
        let mut t = CostTracker::for_model("claude-opus-4".into());
        t.bill_to = Some("claude-haiku-4".into());
        t.add(1_000_000, 0);
        let haiku = pricing_for("claude-haiku-4").input_per_mtok;
        let opus = pricing_for("claude-opus-4").input_per_mtok;
        assert!((t.estimated_cost_usd() - haiku).abs() < 1e-9);
        assert!((t.saved_usd() - (opus - haiku)).abs() < 1e-9);
        // Moved up to the strong model: billed at its price, nothing saved.
        t.bill_to = Some("claude-opus-4".into());
        t.add(1_000_000, 0);
        assert!((t.estimated_cost_usd() - (haiku + opus)).abs() < 1e-9);
        assert!((t.saved_usd() - (opus - haiku)).abs() < 1e-9);
    }

    #[test]
    fn unknown_model_uses_sonnet_default() {
        let mut t = CostTracker::for_model("some-unknown-model".into());
        t.add(1_000_000, 1_000_000);
        // 3.0 input + 15.0 output
        assert!((t.estimated_cost_usd() - 18.0).abs() < 1e-9);
    }

    #[test]
    fn opus_priced_higher_than_haiku() {
        let mut opus = CostTracker::for_model("claude-opus-4-7".into());
        opus.add(1_000_000, 1_000_000);
        let mut haiku = CostTracker::for_model("claude-haiku-4-5".into());
        haiku.add(1_000_000, 1_000_000);
        assert!(opus.estimated_cost_usd() > haiku.estimated_cost_usd());
    }

    #[test]
    fn longest_pattern_wins() {
        // "gpt-4o-mini" must not be priced as "gpt-4o" or "gpt-4".
        let mut mini = CostTracker::for_model("gpt-4o-mini".into());
        mini.add(1_000_000, 0);
        assert!((mini.estimated_cost_usd() - 0.15).abs() < 1e-9);
    }

    #[test]
    fn default_tracker_still_prices() {
        let mut t = CostTracker::default();
        t.add(1_000_000, 0);
        assert!((t.estimated_cost_usd() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn cache_reads_cost_less_than_fresh_input() {
        let mut fresh = CostTracker::for_model("claude-sonnet-4-6".into());
        fresh.add(1_000_000, 0);
        let mut cached = CostTracker::for_model("claude-sonnet-4-6".into());
        cached.add_cache(1_000_000, 0);
        // Same token count, but cache reads are 0.1x.
        assert!(cached.estimated_cost_usd() < fresh.estimated_cost_usd());
        assert!((cached.estimated_cost_usd() - 0.3).abs() < 1e-9);
    }

    #[test]
    fn current_claude_prices() {
        let usd = |m: &str| (price(m, 1_000_000, 0, 0, 0), price(m, 0, 0, 1_000_000, 0));
        assert_eq!(usd("claude-opus-5-6"), (4.0, 0.2));
        assert_eq!(usd("claude-sonnet-5-6"), (2.0, 0.1));
        assert_eq!(usd("claude-fable-5-2"), (8.0, 0.2));
    }

    #[test]
    fn cache_writes_cost_more_than_fresh_input() {
        let mut writes = CostTracker::for_model("claude-sonnet-4-6".into());
        writes.add_cache(0, 1_000_000);
        // 3.0 * 1.25 = 3.75
        assert!((writes.estimated_cost_usd() - 3.75).abs() < 1e-9);
    }

    #[test]
    fn total_input_includes_cache_buckets() {
        let mut t = CostTracker::default();
        t.add(100, 0);
        t.add_cache(50, 25);
        assert_eq!(t.total_input_tokens(), 175);
    }
}
