//! Inputs of the config, provider and request comparisons with Swift.

use super::scenarios::Setup;

pub type Env = Vec<(&'static str, &'static str)>;

/// Values for `AskProvider(envValue:)`.
pub fn provider_values() -> Vec<&'static str> {
    vec![
        "openai", "anthropic", "google", "azure-openai", "azure-ai-inference", "ollama", "litellm", "mlx",
        "claude", "gemini", "azure_openai", "azure", "azure_ai_inference", "foundry", "mlx-lm",
        "OpenAI", "ANTHROPIC", " Claude ", "\tGEMINI\n", "Azure-OpenAI", "AZURE_AI_INFERENCE", "Foundry", "MLX-LM",
        "\u{a0}ollama\u{a0}", "\u{2028}litellm\u{2029}", "\u{200b}mlx\u{200b}", "\u{3000}openai",
        "", " ", "gpt", "open ai", "azureOpenAI", "azure-ai", "azure openai", "mlx_lm", "lite-llm", "google-gemini",
        "anthropic\u{0}", "\u{212a}", "OLLAMA\r\n", "openai,anthropic", "\u{130}", "azure\u{2010}openai",
        "\u{ff4f}penai", "MLX\u{301}", "o\u{0}llama", "\u{85}google\u{85}", "\u{1680}azure\u{1680}",
    ]
}

/// Environments for `AskConfigResolver.resolve(env:)`, by name.
pub fn config_cases() -> Vec<(String, Env)> {
    let mut cases: Vec<(String, Env)> = Vec::new();
    let mut add = |name: &str, env: &[(&'static str, &'static str)]| cases.push((name.to_string(), env.to_vec()));

    // ---- provider selection -------------------------------------------
    add("empty-environment", &[]);
    add("provider-empty", &[("UNTYPE_STUDIO_ASK_PROVIDER", "")]);
    add("provider-blank", &[("UNTYPE_STUDIO_ASK_PROVIDER", " \t\n")]);
    add("provider-unknown", &[("UNTYPE_STUDIO_ASK_PROVIDER", "gpt")]);
    add("provider-unknown-padded", &[("UNTYPE_STUDIO_ASK_PROVIDER", "  Open AI \n"), ("OPENAI_API_KEY", "k")]);
    add("provider-unknown-with-quote", &[("UNTYPE_STUDIO_ASK_PROVIDER", "it's")]);

    // ---- openai ---------------------------------------------------------
    add("openai-defaults", &[("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "sk-1")]);
    add("openai-no-key", &[("UNTYPE_STUDIO_ASK_PROVIDER", "openai")]);
    add("openai-blank-key", &[("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "  ")]);
    add(
        "openai-everything",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", " OpenAI\n"),
            ("OPENAI_API_KEY", "\tsk-padded "),
            ("OPENAI_BASE_URL", " https://proxy.example.com:8443/openai/v1/ "),
            ("UNTYPE_STUDIO_ASK_MODEL", " gpt-5 "),
            ("UNTYPE_STUDIO_ASK_CONTEXT_MINUTES", "12"),
        ],
    );
    add(
        "openai-blank-model-and-base",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "k"),
            ("OPENAI_BASE_URL", " "),
            ("UNTYPE_STUDIO_ASK_MODEL", ""),
        ],
    );
    add(
        "openai-other-providers-keys-ignored",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "k"),
            ("ANTHROPIC_API_KEY", "a"),
            ("AZURE_OPENAI_API_VERSION", "v"),
            ("LITELLM_API_KEY", "l"),
        ],
    );
    for (index, minutes) in [
        "0", "1", "5", "30", "31", "-3", "+7", " 12 ", "abc", "5.5", "", "99999999999999999999", "0x10", "1e1",
        "٣", "007", "-0", "+", "1 2", "9223372036854775807", "-9223372036854775808", "9223372036854775808",
    ]
    .into_iter()
    .enumerate()
    {
        let name: &'static str = Box::leak(format!("openai-context-minutes-{index:02}").into_boxed_str());
        add(
            name,
            &[("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "k"), ("UNTYPE_STUDIO_ASK_CONTEXT_MINUTES", minutes)],
        );
    }
    for (index, url) in base_urls().into_iter().enumerate() {
        let name: &'static str = Box::leak(format!("openai-base-url-{index:02}").into_boxed_str());
        add(name, &[("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "k"), ("OPENAI_BASE_URL", url)]);
    }

    // ---- anthropic ------------------------------------------------------
    add("anthropic-defaults", &[("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"), ("ANTHROPIC_API_KEY", "sk-ant")]);
    add("anthropic-alias-claude", &[("UNTYPE_STUDIO_ASK_PROVIDER", "Claude"), ("ANTHROPIC_API_KEY", "sk-ant")]);
    add("anthropic-no-key", &[("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"), ("OPENAI_API_KEY", "k")]);
    add(
        "anthropic-everything",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"),
            ("ANTHROPIC_API_KEY", "sk-ant"),
            ("ANTHROPIC_BASE_URL", "http://localhost:9000/anthropic/v1"),
            ("UNTYPE_STUDIO_ASK_MODEL", "claude-opus-4-5"),
            ("ANTHROPIC_VERSION", "2099-01-01"),
        ],
    );
    add(
        "anthropic-bad-base",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"), ("ANTHROPIC_API_KEY", "k"), ("ANTHROPIC_BASE_URL", "api.anthropic.com/v1")],
    );
    add(
        "anthropic-foundry-keys-are-not-anthropic-keys",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"),
            ("ANTHROPIC_FOUNDRY_API_KEY", "k"),
            ("ANTHROPIC_FOUNDRY_ENDPOINT", "https://f.example"),
        ],
    );

    // ---- google ---------------------------------------------------------
    add("google-defaults", &[("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", "g")]);
    add("google-alias-gemini-key-alias", &[("UNTYPE_STUDIO_ASK_PROVIDER", "gemini"), ("GEMINI_API_KEY", "gem")]);
    add(
        "google-both-keys",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", "g"), ("GEMINI_API_KEY", "gem")],
    );
    add(
        "google-blank-google-key-falls-to-gemini",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", " "), ("GEMINI_API_KEY", " gem ")],
    );
    add("google-no-key", &[("UNTYPE_STUDIO_ASK_PROVIDER", "google")]);
    add(
        "google-blank-keys",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", ""), ("GEMINI_API_KEY", "\n")],
    );
    add(
        "google-everything",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "google"),
            ("GOOGLE_API_KEY", "g"),
            ("GOOGLE_BASE_URL", "https://eu.googleapis.example/v1"),
            ("UNTYPE_STUDIO_ASK_MODEL", "gemini-3-pro"),
            ("UNTYPE_STUDIO_ASK_CONTEXT_MINUTES", "30"),
        ],
    );
    add(
        "google-bad-base",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", "g"), ("GOOGLE_BASE_URL", "not a url")],
    );

    // ---- azure-openai -----------------------------------------------------
    let azure: Env = vec![
        ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
        ("AZURE_OPENAI_API_KEY", "az"),
        ("AZURE_OPENAI_ENDPOINT", "https://res.openai.azure.com"),
        ("AZURE_OPENAI_DEPLOYMENT", "dep-1"),
    ];
    add("azure-openai-v1", &azure);
    for alias in ["azure", "azure_openai", "AZURE-OPENAI"] {
        let mut env = azure.clone();
        env[0].1 = alias;
        let name: &'static str = Box::leak(format!("azure-openai-alias-{alias}").into_boxed_str());
        add(name, &env);
    }
    for missing in ["AZURE_OPENAI_API_KEY", "AZURE_OPENAI_ENDPOINT", "AZURE_OPENAI_DEPLOYMENT"] {
        let env: Env = azure.iter().copied().filter(|(k, _)| *k != missing).collect();
        let name: &'static str = Box::leak(format!("azure-openai-missing-{missing}").into_boxed_str());
        add(name, &env);
    }
    add("azure-openai-nothing", &[("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai")]);
    {
        let mut env = azure.clone();
        env.push(("AZURE_OPENAI_API_VERSION", " 2024-06-01 "));
        add("azure-openai-legacy", &env);
        env.push(("UNTYPE_STUDIO_ASK_MODEL", "gpt-4o"));
        add("azure-openai-legacy-model-override", &env);
        let mut env = azure.clone();
        env.push(("AZURE_OPENAI_API_VERSION", "  "));
        env.push(("UNTYPE_STUDIO_ASK_MODEL", "  "));
        add("azure-openai-blank-version-and-model", &env);
    }
    for (index, endpoint) in ["abc", "a b", "::", "http://[bad", "/relative/path", "https://res.openai.azure.com/base/?x=1", "res.openai.azure.com", "https://", "%zz", "http://ex ample.com", "#", "?"]
        .into_iter()
        .enumerate()
    {
        let mut env = azure.clone();
        env[2].1 = endpoint;
        let name: &'static str = Box::leak(format!("azure-openai-endpoint-{index:02}").into_boxed_str());
        add(name, &env);
    }
    {
        // The endpoint is checked before the deployment.
        let mut env: Env = azure.iter().copied().filter(|(k, _)| *k != "AZURE_OPENAI_DEPLOYMENT").collect();
        env[2].1 = "http://[bad";
        add("azure-openai-bad-endpoint-and-no-deployment", &env);
    }

    // ---- azure-ai-inference -------------------------------------------------
    let foundry: Env = vec![
        ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-ai-inference"),
        ("AZURE_AI_INFERENCE_KEY", "fk"),
        ("AZURE_AI_INFERENCE_ENDPOINT", "https://res.services.ai.azure.com/models"),
        ("UNTYPE_STUDIO_ASK_MODEL", "Phi-4"),
    ];
    add("foundry-defaults", &foundry);
    for alias in ["foundry", "azure_ai_inference", "Azure-AI-Inference"] {
        let mut env = foundry.clone();
        env[0].1 = alias;
        let name: &'static str = Box::leak(format!("foundry-alias-{alias}").into_boxed_str());
        add(name, &env);
    }
    for missing in ["AZURE_AI_INFERENCE_KEY", "AZURE_AI_INFERENCE_ENDPOINT", "UNTYPE_STUDIO_ASK_MODEL"] {
        let env: Env = foundry.iter().copied().filter(|(k, _)| *k != missing).collect();
        let name: &'static str = Box::leak(format!("foundry-missing-{missing}").into_boxed_str());
        add(name, &env);
    }
    add("foundry-nothing", &[("UNTYPE_STUDIO_ASK_PROVIDER", "foundry")]);
    add(
        "foundry-anthropic-foundry-aliases",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "foundry"),
            ("ANTHROPIC_FOUNDRY_API_KEY", "afk"),
            ("ANTHROPIC_FOUNDRY_ENDPOINT", "https://res.services.ai.azure.com/anthropic"),
            ("UNTYPE_STUDIO_ASK_MODEL", "claude-sonnet-4-5"),
        ],
    );
    add(
        "foundry-canonical-names-win-over-aliases",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "foundry"),
            ("AZURE_AI_INFERENCE_KEY", "fk"),
            ("ANTHROPIC_FOUNDRY_API_KEY", "afk"),
            ("AZURE_AI_INFERENCE_ENDPOINT", "https://canonical.example"),
            ("ANTHROPIC_FOUNDRY_ENDPOINT", "https://alias.example"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
            ("AZURE_AI_INFERENCE_API_VERSION", " 2025-04-01 "),
        ],
    );
    add(
        "foundry-blank-canonical-falls-to-alias",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "foundry"),
            ("AZURE_AI_INFERENCE_KEY", " "),
            ("ANTHROPIC_FOUNDRY_API_KEY", "afk"),
            ("AZURE_AI_INFERENCE_ENDPOINT", ""),
            ("ANTHROPIC_FOUNDRY_ENDPOINT", "https://alias.example"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
            ("AZURE_AI_INFERENCE_API_VERSION", " "),
        ],
    );
    {
        // An endpoint `URL(string:)` refuses is reported as missing; an
        // invalid canonical endpoint does not fall back to the alias.
        let mut env = foundry.clone();
        env[2].1 = "http://[bad";
        add("foundry-endpoint-refused", &env);
        env.push(("ANTHROPIC_FOUNDRY_ENDPOINT", "https://alias.example"));
        add("foundry-endpoint-refused-alias-present", &env);
        let mut env = foundry.clone();
        env[2].1 = "relative";
        add("foundry-endpoint-relative", &env);
    }

    // ---- ollama ---------------------------------------------------------------
    add("ollama-defaults", &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("UNTYPE_STUDIO_ASK_MODEL", "llama3.2")]);
    add("ollama-no-model", &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama")]);
    add(
        "ollama-host",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "Ollama"), ("OLLAMA_HOST", "http://gpu-box.local:11434/"), ("UNTYPE_STUDIO_ASK_MODEL", "qwen3:8b")],
    );
    add(
        "ollama-host-without-scheme",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("OLLAMA_HOST", "127.0.0.1:11434"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );
    add(
        "ollama-host-name-only",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("OLLAMA_HOST", "localhost"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );
    add(
        "ollama-bad-host-and-no-model",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("OLLAMA_HOST", "0.0.0.0")],
    );
    add(
        "ollama-keys-are-not-used",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("UNTYPE_STUDIO_ASK_MODEL", "m"), ("OPENAI_API_KEY", "k"), ("OLLAMA_API_KEY", "o")],
    );

    // ---- litellm ----------------------------------------------------------------
    add(
        "litellm-proxy-url",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"), ("LITELLM_PROXY_URL", "http://localhost:4000"), ("UNTYPE_STUDIO_ASK_MODEL", "gpt-4o")],
    );
    add(
        "litellm-api-base-alias-and-key",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "LiteLLM"),
            ("LITELLM_API_BASE", " https://llm.example.com/v1 "),
            ("LITELLM_API_KEY", " sk-lite "),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ],
    );
    add(
        "litellm-both-urls",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_PROXY_URL", "http://proxy.example"),
            ("LITELLM_API_BASE", "http://base.example"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ],
    );
    add(
        "litellm-blank-proxy-falls-to-base",
        &[
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_PROXY_URL", " "),
            ("LITELLM_API_BASE", "http://base.example"),
            ("LITELLM_API_KEY", " "),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ],
    );
    add("litellm-no-url", &[("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"), ("UNTYPE_STUDIO_ASK_MODEL", "m")]);
    add(
        "litellm-no-model",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"), ("LITELLM_PROXY_URL", "http://localhost:4000")],
    );
    add(
        "litellm-url-refused",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"), ("LITELLM_PROXY_URL", "http://[bad"), ("LITELLM_API_BASE", "http://base.example"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );
    add(
        "litellm-url-without-scheme",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"), ("LITELLM_PROXY_URL", "localhost:4000"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );

    // ---- mlx ----------------------------------------------------------------------
    add("mlx-defaults", &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("UNTYPE_STUDIO_ASK_MODEL", "mlx-community/Qwen3")]);
    add("mlx-alias", &[("UNTYPE_STUDIO_ASK_PROVIDER", "MLX-LM"), ("UNTYPE_STUDIO_ASK_MODEL", "m")]);
    add("mlx-no-model", &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx")]);
    add(
        "mlx-base",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("MLX_BASE_URL", "http://127.0.0.1:9090/v1/"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );
    add(
        "mlx-base-refused",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("MLX_BASE_URL", "http://[bad"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );
    add(
        "mlx-base-refused-and-no-model",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("MLX_BASE_URL", "a b:c")],
    );
    add(
        "mlx-base-relative",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("MLX_BASE_URL", "localhost"), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );
    add(
        "mlx-blank-base",
        &[("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("MLX_BASE_URL", "  "), ("UNTYPE_STUDIO_ASK_MODEL", "m")],
    );

    cases
}

/// Values for an endpoint that must be an absolute URL (scheme and host).
fn base_urls() -> Vec<&'static str> {
    vec![
        "abc",
        "http://",
        "http:///v1",
        "//host.example/v1",
        "localhost:11434",
        "https://exa mple.com/v1",
        "https://example.com/a b",
        "http://[::1]:11434",
        "HTTP://EXAMPLE.com",
        "https://x.test/v1/",
        "https://x.test/v1?a=b",
        "https://\u{fc}.test/v1",
        "mailto:a@b.example",
        "file:///tmp/x",
        "https://user:pw@x.test/v1",
        "1http://x.test",
        "ht tp://x.test",
        "https://x.test/%zz",
        "https://x.test/#frag",
        "::",
        "http://x.test:port/",
        "https://x.test:8443",
        "http://[bad",
        "https:x.test",
        "https:/x.test",
        "ftp://files.example/v1",
        "http://x.test/\u{3b3}\u{3b5}\u{3b9}\u{3ac}",
        "http://127.0.0.1",
        "http://localhost.",
        "x-custom://host/path",
        "https://x.test/a%20b",
        "http://x.test/a|b",
        "http://x.test/a\"b",
        "http://x_y.test/",
        "http://%41.test/",
        "http://a.test\\b",
        "http://a.test/\u{1f600}",
        "data:text/plain,hi",
        "http://:8080/",
        "http://@/",
        "http://?x",
        "http://#x",
    ]
}

/// One request to build and capture (nothing is sent).
#[derive(Debug, Clone)]
pub struct RequestCase {
    pub name: String,
    pub setup: Setup,
    pub anthropic_version: Option<&'static str>,
    pub system: &'static str,
    pub user: &'static str,
}

pub fn request_cases() -> Vec<RequestCase> {
    let mut cases: Vec<RequestCase> = Vec::new();
    let mut add = |name: &str, setup: Setup| {
        cases.push(RequestCase { name: name.to_string(), setup, anthropic_version: None, system: "S", user: "U" })
    };
    let config = |provider, model, endpoint, api_key, azure_api_version| Setup::Config {
        provider,
        model,
        endpoint,
        api_key,
        azure_api_version,
    };

    // ---- defaults of every provider ---------------------------------------
    add("openai-defaults", Setup::Env(vec![("UNTYPE_STUDIO_ASK_PROVIDER", "openai"), ("OPENAI_API_KEY", "sk-1")]));
    add("anthropic-defaults", Setup::Env(vec![("UNTYPE_STUDIO_ASK_PROVIDER", "anthropic"), ("ANTHROPIC_API_KEY", "sk-ant")]));
    add("google-defaults", Setup::Env(vec![("UNTYPE_STUDIO_ASK_PROVIDER", "google"), ("GOOGLE_API_KEY", "AIza")]));
    add(
        "azure-openai-v1",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
            ("AZURE_OPENAI_API_KEY", "az"),
            ("AZURE_OPENAI_ENDPOINT", "https://res.openai.azure.com"),
            ("AZURE_OPENAI_DEPLOYMENT", "dep-1"),
        ]),
    );
    add(
        "azure-openai-legacy",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-openai"),
            ("AZURE_OPENAI_API_KEY", "az"),
            ("AZURE_OPENAI_ENDPOINT", "https://res.openai.azure.com/"),
            ("AZURE_OPENAI_DEPLOYMENT", "dep-1"),
            ("AZURE_OPENAI_API_VERSION", "2024-06-01"),
        ]),
    );
    add(
        "foundry-defaults",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "azure-ai-inference"),
            ("AZURE_AI_INFERENCE_KEY", "fk"),
            ("AZURE_AI_INFERENCE_ENDPOINT", "https://res.services.ai.azure.com/models"),
            ("UNTYPE_STUDIO_ASK_MODEL", "Phi-4"),
        ]),
    );
    add("ollama-defaults", Setup::Env(vec![("UNTYPE_STUDIO_ASK_PROVIDER", "ollama"), ("UNTYPE_STUDIO_ASK_MODEL", "llama3.2")]));
    add(
        "litellm-with-key",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_PROXY_URL", "http://localhost:4000"),
            ("LITELLM_API_KEY", "sk-lite"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
    );
    add(
        "litellm-without-key",
        Setup::Env(vec![
            ("UNTYPE_STUDIO_ASK_PROVIDER", "litellm"),
            ("LITELLM_API_BASE", "http://localhost:4000/"),
            ("UNTYPE_STUDIO_ASK_MODEL", "m"),
        ]),
    );
    add("mlx-defaults", Setup::Env(vec![("UNTYPE_STUDIO_ASK_PROVIDER", "mlx"), ("UNTYPE_STUDIO_ASK_MODEL", "mlx-community/Qwen3")]));

    // ---- how the path is joined: appendingPathComponent ---------------------
    for (index, endpoint) in [
        "https://x.test",
        "https://x.test/",
        "https://x.test/v1",
        "https://x.test/v1/",
        "https://x.test/v1//",
        "https://x.test/v1?a=b&c=d",
        "https://x.test/v1/?a=b#frag",
        "https://x.test/v1#frag",
        "https://x.test/a%20b/v1",
        "https://x.test/a%2Fb/",
        "https://x.test:8443/v1;params",
        "https://user:pw@x.test/v1",
        "http://[::1]:11434",
        "HTTP://EXAMPLE.com/V1",
        "https://x.test/\u{3b3}/v1",
        "abc",
        "abc/",
        "/abs/path",
        "//host.example/v1",
        "localhost:4000",
        "https://x.test/v1/.",
        "https://x.test/v1/..",
        "https://x.test?a=b",
        "",
        // Appended after the cases above, so their numbers stay.
        "localhost:4000/",
        "localhost:4000?x=1#f",
        "mailto:a@b.example",
        "x:",
        "x:?q=1",
        "data:text/plain,hi",
        "urn:a:b c",
    ]
    .into_iter()
    .enumerate()
    {
        if endpoint.is_empty() {
            continue;
        }
        for provider in ["openai", "ollama", "litellm", "mlx", "anthropic"] {
            let name = format!("{provider}-endpoint-{index:02}");
            let key = if matches!(provider, "ollama" | "mlx") { None } else { Some("key") };
            add(&name, config(provider, "model-x", endpoint, key, None));
        }
    }

    // ---- Azure OpenAI: URLComponents, two URL shapes ---------------------------
    for (index, endpoint) in [
        "https://res.openai.azure.com",
        "https://res.openai.azure.com/",
        "https://res.openai.azure.com/base",
        "https://res.openai.azure.com/base/",
        "https://res.openai.azure.com/base%20x/?q=1#f",
        "https://res.openai.azure.com:8443//",
        "https://user:pw@res.openai.azure.com/a%2Fb",
        "abc",
        "abc/def/",
        "/abs",
        "//host.example/x",
        "res.openai.azure.com",
        "localhost:4000",
        "http://res.example/\u{3b3}",
        "https://res.example/a;b",
        "https://",
        "?q=1",
        "#f",
        "https://res.example/%",
    ]
    .into_iter()
    .enumerate()
    {
        add(&format!("azure-v1-endpoint-{index:02}"), config("azure-openai", "dep", endpoint, Some("az"), None));
        add(
            &format!("azure-legacy-endpoint-{index:02}"),
            config("azure-openai", "dep", endpoint, Some("az"), Some("2024-06-01")),
        );
        add(
            &format!("foundry-endpoint-{index:02}"),
            config("azure-ai-inference", "m", endpoint, Some("fk"), Some("2024-05-01-preview")),
        );
        add(&format!("foundry-no-version-endpoint-{index:02}"), config("azure-ai-inference", "m", endpoint, Some("fk"), None));
        add(&format!("google-endpoint-{index:02}"), config("google", "gemini-2.5-flash", endpoint, Some("AIza"), None));
    }
    for (index, model) in [
        "plain",
        "my deployment",
        "a/b",
        "a%20b",
        "a%2Fb",
        "100%",
        "q?x=1",
        "h#f",
        "\u{3b3}\u{3b5}\u{3b9}\u{3ac}",
        "semi;colon",
        "a+b&c=d",
        "..",
        "a b/../c",
        "\u{1f600}",
        "quote\"s'",
        "[x]{y}|z\\w^`<>",
        "tuned:models/x@1",
        " lead",
        "tab\there",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        add(
            &format!("azure-legacy-model-{index:02}"),
            config("azure-openai", model, "https://res.openai.azure.com", Some("az"), Some("2024-06-01")),
        );
        add(&format!("azure-v1-model-{index:02}"), config("azure-openai", model, "https://res.openai.azure.com", Some("az"), None));
        add(&format!("google-model-{index:02}"), config("google", model, "https://g.example/v1beta", Some("AIza"), None));
        add(&format!("openai-model-{index:02}"), config("openai", model, "https://x.test/v1", Some("k"), None));
    }
    for (index, version) in ["2024-06-01", "2025-01-01-preview", "a b", "a&b=c", "a+b", "\u{3b3}", "100%", "a#b", "a?b", "a/b:c", ""]
        .into_iter()
        .enumerate()
    {
        add(
            &format!("azure-legacy-version-{index:02}"),
            config("azure-openai", "dep", "https://res.openai.azure.com", Some("az"), Some(version)),
        );
        add(
            &format!("foundry-version-{index:02}"),
            config("azure-ai-inference", "m", "https://res.services.ai.azure.com/models?old=1", Some("fk"), Some(version)),
        );
    }

    // ---- Gemini: the key in the query -----------------------------------------------
    for (index, key) in ["AIzaSyA-b_c", "k&x=y", "k+plus", "k k", "k%20k", "k#f", "k?q", "k/slash", "\u{3b3}", "k=eq", "k;semi", ""]
        .into_iter()
        .enumerate()
    {
        add(
            &format!("google-key-{index:02}"),
            config("google", "gemini-2.5-flash", "https://g.example/v1beta?existing=1&e2=a%20b", Some(key), None),
        );
    }
    add("google-no-key", config("google", "gemini-2.5-flash", "https://g.example/v1beta", None, None));
    add(
        "google-query-forms",
        config("google", "m", "https://g.example/v1beta/?flag&empty=&a=1&a=2&sp=a+b&enc=%26%3D", Some("k"), None),
    );

    // ---- keys in headers ----------------------------------------------------------------
    add("openai-no-key", config("openai", "m", "https://x.test/v1", None, None));
    add("litellm-key-with-spaces", config("litellm", "m", "https://x.test/v1", Some("two words"), None));
    add("azure-no-key", config("azure-openai", "dep", "https://res.openai.azure.com", None, None));
    add("foundry-no-key", config("azure-ai-inference", "m", "https://f.example", None, Some("v")));
    add("anthropic-no-key", config("anthropic", "m", "https://a.example/v1", None, None));
    add("ollama-key-is-not-sent", config("ollama", "m", "http://127.0.0.1:11434", Some("k"), None));
    add("mlx-key-is-not-sent", config("mlx", "m", "http://127.0.0.1:8080/v1", Some("k"), None));
    add("google-key-is-not-a-header", config("google", "m", "https://g.example/v1beta", Some("k"), None));

    // ---- Anthropic version (process environment) -------------------------------------------
    let anthropic = || config("anthropic", "claude-haiku-4-5-20251001", "https://api.anthropic.com/v1", Some("sk-ant"), None);
    for (name, version) in [
        ("anthropic-version-custom", "2024-10-22"),
        ("anthropic-version-empty", ""),
        ("anthropic-version-padded", " 2023-06-01 "),
    ] {
        cases.push(RequestCase {
            name: name.to_string(),
            setup: anthropic(),
            anthropic_version: Some(version),
            system: "S",
            user: "U",
        });
    }

    // ---- bodies ---------------------------------------------------------------------------------
    let prompts: [(&str, &str, &str); 6] = [
        ("empty", "", ""),
        ("quotes-slashes", "say \"hi\" </transcript> back\\slash", "a/b // c"),
        ("control", "tab\t nl\n cr\r bs\u{8} ff\u{c} nul\u{0} esc\u{1b} us\u{1f} del\u{7f}", "\u{1}\u{2}"),
        ("unicode", "\u{3b3}\u{3b5}\u{3b9}\u{3ac} \u{1f600} e\u{301} \u{2028}\u{2029} \u{feff} \u{fffd}", "\u{10ffff} \u{e000}"),
        ("json-looking", "{\"role\":\"system\"}", "[1,2,{\"a\":null}]"),
        ("long", "0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789", "x"),
    ];
    for (name, system, user) in prompts {
        for (provider, endpoint) in [("openai", "https://x.test/v1"), ("anthropic", "https://a.example/v1"), ("google", "https://g.example/v1beta")] {
            cases.push(RequestCase {
                name: format!("body-{provider}-{name}"),
                setup: config(provider, "model \"m\"/1", endpoint, Some("k"), None),
                anthropic_version: None,
                system,
                user,
            });
        }
    }

    cases
}
