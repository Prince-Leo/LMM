use std::sync::OnceLock;
use std::time::Duration;

const USER_AGENT: &str = concat!(
    "LMM/",
    env!("CARGO_PKG_VERSION"),
    " (Stardew Valley mod manager)"
);

fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build()
}

fn shared(
    slot: &'static OnceLock<ureq::Agent>,
    build: impl FnOnce() -> ureq::Agent,
) -> ureq::Agent {
    // ureq::Agent 内部共享连接池；clone 很便宜，复用后可避免每次请求重新 TCP/TLS 握手。
    slot.get_or_init(build).clone()
}

/// Nexus 常规 JSON/封面请求（25 秒总超时）。
pub fn api() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    shared(&AGENT, || {
        ureq::Agent::config_builder()
            .tls_config(tls_config())
            .timeout_global(Some(Duration::from_secs(25)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(Duration::from_secs(20)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}

/// 模组文件长下载（无总时长上限，单次读取超时 60 秒）。
pub fn file_download() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    shared(&AGENT, || {
        ureq::Agent::config_builder()
            .tls_config(tls_config())
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}

pub fn installer_page() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    shared(&AGENT, || {
        ureq::Agent::config_builder()
            .tls_config(tls_config())
            .timeout_global(Some(Duration::from_secs(30)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}

pub fn installer_package() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    shared(&AGENT, || {
        ureq::Agent::config_builder()
            .tls_config(tls_config())
            .timeout_global(Some(Duration::from_secs(300)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}

/// AI 长文本请求：由调用方解析非 2xx 响应体里的错误信息。
pub fn ai() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    shared(&AGENT, || {
        ureq::Agent::config_builder()
            .tls_config(tls_config())
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(180)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(90)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}
