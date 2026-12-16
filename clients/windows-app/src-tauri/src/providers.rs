//! The models Winfall offers, what each sends where, and the brain spec for
//! each. Mirrors the Mac app's `BrainLaunch.providers` and `Disclosure`
//! (app/Sources/FreefallCore), with Vercel AI Gateway added and the Mac-only
//! ChatGPT plan left out.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    /// Stable id stored in settings and used by the UI.
    pub id: &'static str,
    /// Shown in the UI.
    pub name: &'static str,
    /// The brain's vendor prefix (`openai:...`).
    pub vendor: &'static str,
    /// Credential Manager entry and the brain's environment variable. None:
    /// no key (Ollama, Demo).
    pub key_env: Option<&'static str>,
    pub default_model: &'static str,
    /// Where to get a key, in plain words.
    pub key_hint: &'static str,
    /// The company that receives the screen and the request. None: nothing
    /// leaves this PC.
    pub company: Option<&'static str>,
    /// Runs a fixed script and never looks at the request: Preview only.
    pub scripted: bool,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "openai",
        name: "OpenAI",
        vendor: "openai",
        key_env: Some("OPENAI_API_KEY"),
        default_model: "gpt-6-luna",
        key_hint: "Create a key at platform.openai.com/api-keys",
        company: Some("OpenAI"),
        scripted: false,
    },
    Provider {
        id: "anthropic",
        name: "Anthropic",
        vendor: "anthropic",
        key_env: Some("ANTHROPIC_API_KEY"),
        default_model: "claude-haiku-5-5",
        key_hint: "Create a key at console.anthropic.com/settings/keys",
        company: Some("Anthropic"),
        scripted: false,
    },
    Provider {
        id: "gemini",
        name: "Google Gemini",
        vendor: "gemini",
        key_env: Some("GEMINI_API_KEY"),
        default_model: "gemini-3.1-flash-lite",
        key_hint: "Create a key at aistudio.google.com/apikey",
        company: Some("Google"),
        scripted: false,
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        vendor: "openrouter",
        key_env: Some("OPENROUTER_API_KEY"),
        default_model: "google/gemini-3.1-flash-lite",
        key_hint: "One key for many models: openrouter.ai/keys",
        company: Some("OpenRouter"),
        scripted: false,
    },
    Provider {
        id: "deepseek",
        name: "DeepSeek",
        vendor: "deepseek",
        key_env: Some("DEEPSEEK_API_KEY"),
        default_model: "deepseek-flash",
        key_hint: "Create a key at platform.deepseek.com/api_keys",
        company: Some("DeepSeek"),
        scripted: false,
    },
    Provider {
        id: "vercel",
        name: "Vercel AI Gateway",
        vendor: "vercel",
        key_env: Some("AI_GATEWAY_API_KEY"),
        default_model: "google/gemini-3.1-flash-lite",
        key_hint: "One key for many models: vercel.com, AI Gateway, API keys",
        company: Some("Vercel"),
        scripted: false,
    },
    Provider {
        id: "ollama",
        name: "Ollama (on this PC)",
        vendor: "ollama",
        key_env: None,
        default_model: "qwen2.5vl:7b",
        key_hint: "Runs on this PC with Ollama. No key. Install Ollama and pull a vision model first.",
        company: None,
        scripted: false,
    },
    Provider {
        id: "demo",
        name: "Demo",
        vendor: "fake",
        key_env: None,
        default_model: "demo",
        key_hint: "A scripted model for a first look. No key, no internet, nothing leaves this PC.",
        company: None,
        scripted: true,
    },
];

/// Every environment variable a key can be passed in. The brain the app
/// starts never inherits any of these from the user's environment: it gets
/// only the key saved in Winfall for the chosen model.
pub fn all_key_envs() -> Vec<&'static str> {
    PROVIDERS.iter().filter_map(|p| p.key_env).collect()
}

pub fn by_id(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// The Demo model, the first-run default.
pub fn demo() -> &'static Provider {
    by_id("demo").expect("demo is listed")
}

/// A model name the brain accepts: letters, digits and `-._:/@`, no spaces,
/// at most 120 characters. Anything else could be read as another argument.
pub fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 120
        && !model.starts_with('-')
        && model.chars().all(|c| c.is_ascii_alphanumeric() || "-._:/@".contains(c))
}

/// `openrouter:google/gemini-3.1-flash-lite`. An empty or invalid model
/// falls back to the provider's default.
pub fn spec(p: &Provider, model: &str) -> String {
    let m = model.trim();
    let m = if valid_model(m) { m } else { p.default_model };
    format!("{}:{}", p.vendor, m)
}

/// The safety checker the brain the app starts uses. It must not send
/// anything to a company the person did not pick: OpenAI's own checker for
/// OpenAI, the same model answering in JSON for the other cloud models, and
/// the offline checker for Ollama and Demo.
pub fn decider(p: &Provider, model: &str) -> String {
    match p.id {
        "openai" => "openai:gpt-6-luna".into(),
        "demo" | "ollama" => "local".into(),
        _ => format!("structured:{}", spec(p, model)),
    }
}

/// The company behind a routed model id (`google/...` on OpenRouter).
pub fn model_company(model: &str) -> Option<&'static str> {
    let (prefix, _) = model.split_once('/')?;
    Some(match prefix.to_ascii_lowercase().as_str() {
        "google" => "Google",
        "openai" => "OpenAI",
        "anthropic" => "Anthropic",
        "meta-llama" | "meta" => "Meta",
        "mistralai" | "mistral" => "Mistral",
        "qwen" => "Alibaba Cloud",
        "x-ai" | "xai" => "xAI",
        "deepseek" => "DeepSeek",
        "moonshotai" => "Moonshot AI",
        "amazon" => "Amazon",
        "microsoft" => "Microsoft",
        _ => return None,
    })
}

/// Who receives the screen and the request, as people read it: "OpenAI",
/// "OpenRouter (passes it to Google)". None: nothing leaves this PC.
pub fn recipient(p: &Provider, model: &str) -> Option<String> {
    let company = p.company?;
    match model_company(model) {
        Some(routed) if routed != company => Some(format!("{company} (passes it to {routed})")),
        _ => Some(company.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_has_every_model_the_app_promises() {
        let names: Vec<_> = PROVIDERS.iter().map(|p| p.id).collect();
        assert_eq!(
            names,
            [
                "openai",
                "anthropic",
                "gemini",
                "openrouter",
                "deepseek",
                "vercel",
                "ollama",
                "demo"
            ]
        );
        // Key names are the brain's (src/freefall/cli.py KEY_ENV_FOR).
        assert_eq!(by_id("vercel").unwrap().key_env, Some("AI_GATEWAY_API_KEY"));
        assert!(demo().scripted && demo().company.is_none() && demo().key_env.is_none());
        assert!(by_id("ollama").unwrap().company.is_none());
        assert_eq!(all_key_envs().len(), 6);
    }

    #[test]
    fn specs_never_carry_an_argument_or_a_space() {
        let p = by_id("openrouter").unwrap();
        assert_eq!(spec(p, ""), "openrouter:google/gemini-3.1-flash-lite");
        assert_eq!(
            spec(p, " anthropic/claude-haiku-5-5 "),
            "openrouter:anthropic/claude-haiku-5-5"
        );
        assert_eq!(spec(p, "--host 0.0.0.0"), "openrouter:google/gemini-3.1-flash-lite");
        assert_eq!(spec(p, "-x"), "openrouter:google/gemini-3.1-flash-lite");
        assert_eq!(spec(p, "a b"), "openrouter:google/gemini-3.1-flash-lite");
        assert_eq!(spec(demo(), ""), "fake:demo");
        assert_eq!(spec(by_id("ollama").unwrap(), "llava:13b"), "ollama:llava:13b");
        assert!(!valid_model(&"x".repeat(121)));
    }

    #[test]
    fn the_safety_checker_stays_with_the_chosen_company() {
        assert_eq!(decider(by_id("openai").unwrap(), ""), "openai:gpt-6-luna");
        assert_eq!(decider(demo(), ""), "local");
        assert_eq!(decider(by_id("ollama").unwrap(), ""), "local");
        assert_eq!(
            decider(by_id("anthropic").unwrap(), ""),
            "structured:anthropic:claude-haiku-5-5"
        );
    }

    #[test]
    fn recipients_name_the_company_and_the_one_it_forwards_to() {
        assert_eq!(recipient(by_id("openai").unwrap(), "").as_deref(), Some("OpenAI"));
        assert_eq!(
            recipient(by_id("openrouter").unwrap(), "google/gemini-3.1-flash-lite").as_deref(),
            Some("OpenRouter (passes it to Google)")
        );
        assert_eq!(
            recipient(by_id("vercel").unwrap(), "anthropic/claude-haiku-5-5").as_deref(),
            Some("Vercel (passes it to Anthropic)")
        );
        assert_eq!(recipient(demo(), "demo"), None);
        assert_eq!(recipient(by_id("ollama").unwrap(), "qwen2.5vl:7b"), None);
    }
}
