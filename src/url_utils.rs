//! 轻量 URL 解析/编码与系统浏览器打开工具。
//!
//! 项目只需要处理结构固定的 Nexus NXM/HTTPS 链接和 AI Base URL，使用它替代
//! `url` + `idna` + ICU 整套依赖，避免为少量字符串处理携带大量国际化数据表。

use eframe::egui::OutputCommand;

#[derive(Debug, Clone, Copy)]
pub struct UrlRef<'a> {
    pub scheme: &'a str,
    pub authority: &'a str,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

impl<'a> UrlRef<'a> {
    pub fn host(&self) -> Option<&'a str> {
        authority_host(self.authority)
    }

    pub fn is_http(&self) -> bool {
        self.scheme.eq_ignore_ascii_case("http") || self.scheme.eq_ignore_ascii_case("https")
    }
}

/// 解析带 `scheme://authority` 的标准层级 URL，供 NXM、HTTPS 下载和 AI 接口校验使用。
pub fn parse(raw: &str) -> Option<UrlRef<'_>> {
    let trimmed = raw.trim_matches(|character: char| (character as u32) <= 0x20);
    if trimmed.contains('\\') || trimmed.chars().any(|c| c == '\t' || c == '\r' || c == '\n') {
        return None;
    }
    let colon = trimmed.find(':')?;
    let scheme = &trimmed[..colon];
    let mut scheme_chars = scheme.chars();
    if !scheme_chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !scheme_chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }

    let after_scheme = &trimmed[colon + 1..];
    let rest = after_scheme.strip_prefix("//")?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    authority_host(authority)?;

    let tail = &rest[authority_end..];
    let (before_fragment, fragment) = match tail.split_once('#') {
        Some((head, hash)) => (head, Some(hash)),
        None => (tail, None),
    };
    let (path, query) = match before_fragment.split_once('?') {
        Some((head, query)) => (head, Some(query)),
        None => (before_fragment, None),
    };

    Some(UrlRef {
        scheme,
        authority,
        path,
        query,
        fragment,
    })
}

fn authority_host(authority: &str) -> Option<&str> {
    if authority.is_empty()
        || !authority.is_ascii()
        || authority.bytes().any(|byte| {
            byte.is_ascii_whitespace()
                || matches!(
                    byte,
                    b'<' | b'>' | b'"' | b'{' | b'}' | b'|' | b'\\' | b'^' | b'`'
                )
        })
    {
        return None;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, tail)| tail);
    if host_port.starts_with('[') {
        let bracket_end = host_port.find(']')?;
        let host = &host_port[..=bracket_end];
        let port = &host_port[bracket_end + 1..];
        if port.is_empty()
            || port.strip_prefix(':').is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            })
        {
            return Some(host);
        }
        return None;
    }
    let (host, port) = match host_port.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_port, None),
    };
    if host.is_empty()
        || port
            .is_some_and(|digits| digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(host)
}

/// 把下载地址规范化为 HTTP 客户端可直接接受的 ASCII URI（例如把文件名里的空格编码为 `%20`）。
pub fn normalize_https(raw: &str) -> Option<String> {
    let url = parse(raw)?;
    if !url.scheme.eq_ignore_ascii_case("https") || url.host().is_none() {
        return None;
    }
    let mut output = String::with_capacity(url.path.len() + url.query.map_or(0, |q| q.len()) + 16);
    output.push_str("https://");
    output.push_str(url.authority);
    if url.path.is_empty() {
        output.push('/');
    } else {
        encode_url_bytes(url.path.as_bytes(), EncodeSet::Path, &mut output);
    }
    if let Some(query) = url.query {
        output.push('?');
        encode_url_bytes(query.as_bytes(), EncodeSet::Query, &mut output);
    }
    Some(output)
}

pub fn host_of(raw: &str) -> Option<String> {
    parse(raw).and_then(|url| url.host()).map(str::to_owned)
}

#[derive(Clone, Copy)]
enum EncodeSet {
    Path,
    Query,
}

fn encode_url_bytes(bytes: &[u8], set: EncodeSet, output: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%'
            && index + 2 < bytes.len()
            && bytes[index + 1].is_ascii_hexdigit()
            && bytes[index + 2].is_ascii_hexdigit()
        {
            output.push('%');
            output.push(bytes[index + 1] as char);
            output.push(bytes[index + 2] as char);
            index += 3;
            continue;
        }
        let allowed = byte.is_ascii_alphanumeric()
            || match set {
                EncodeSet::Path => matches!(
                    byte,
                    b'/' | b'-'
                        | b'.'
                        | b'_'
                        | b'~'
                        | b':'
                        | b'@'
                        | b'!'
                        | b'$'
                        | b'&'
                        | b'\''
                        | b'('
                        | b')'
                        | b'*'
                        | b'+'
                        | b','
                        | b';'
                        | b'='
                        | b'['
                        | b']'
                ),
                EncodeSet::Query => matches!(
                    byte,
                    b'/' | b'?'
                        | b'-'
                        | b'.'
                        | b'_'
                        | b'~'
                        | b':'
                        | b'@'
                        | b'!'
                        | b'$'
                        | b'&'
                        | b'\''
                        | b'('
                        | b')'
                        | b'*'
                        | b'+'
                        | b','
                        | b';'
                        | b'='
                        | b'['
                        | b']'
                ),
            };
        if allowed {
            output.push(byte as char);
        } else {
            output.push('%');
            output.push(HEX[(byte >> 4) as usize] as char);
            output.push(HEX[(byte & 0x0f) as usize] as char);
        }
        index += 1;
    }
}

/// 与 `application/x-www-form-urlencoded`（原 `query_pairs_mut().append_pair`）一致的编码。
pub fn form_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_') {
            output.push(byte as char);
        } else if byte == b' ' {
            output.push('+');
        } else {
            output.push('%');
            output.push(HEX[(byte >> 4) as usize] as char);
            output.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    output
}

fn form_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'+' {
            decoded.push(b' ');
            index += 1;
        } else if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn query_pairs(query: Option<&str>) -> Vec<(String, String)> {
    let Some(query) = query.filter(|query| !query.is_empty()) else {
        return Vec::new();
    };
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (form_decode(name), form_decode(value))
        })
        .collect()
}

/// 接管 egui 的 `OpenUrl` 输出命令，在关闭 eframe `links` feature 后仍由系统默认浏览器打开。
/// 放在 `App::output_hook` 调用，平台层随后不会再收到重复命令。
pub fn open_from_output(commands: &mut Vec<OutputCommand>) {
    for url in take_open_urls(commands) {
        let _ = open_in_browser(&url);
    }
}

fn take_open_urls(commands: &mut Vec<OutputCommand>) -> Vec<String> {
    if commands.is_empty() {
        return Vec::new();
    }
    let mut urls = Vec::new();
    commands.retain(|command| {
        if let OutputCommand::OpenUrl(open_url) = command {
            urls.push(open_url.url.clone());
            false
        } else {
            true
        }
    });
    urls
}

pub fn open_in_browser(url: &str) -> Result<(), String> {
    let url = url.trim();
    let is_http = url
        .get(..7)
        .is_some_and(|head| head.eq_ignore_ascii_case("http://"))
        || url
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("https://"));
    if !is_http {
        return Err("只允许打开 HTTP/HTTPS 链接。".to_owned());
    }

    #[cfg(target_os = "windows")]
    {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        // SAFETY: 所有指针均指向 NUL 结尾且存活于调用期间的缓冲区；ShellExecuteW 异步交给默认浏览器。
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                verb.as_ptr(),
                wide.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize > 32 {
            Ok(())
        } else {
            Err(format!(
                "无法打开默认浏览器（错误码 {}）。",
                result as isize
            ))
        }
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("无法打开默认浏览器：{error}"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("无法打开默认浏览器：{error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    #[test]
    fn parses_query_and_encodes_download_uris() {
        assert_eq!(
            normalize_https("https://cdn.example/a b/中文.zip?md5=ab%2Fcd&x=1"),
            Some("https://cdn.example/a%20b/%E4%B8%AD%E6%96%87.zip?md5=ab%2Fcd&x=1".to_owned())
        );
        assert_eq!(normalize_https("http://example.com/a.zip"), None);
        assert_eq!(normalize_https("not a url"), None);
        assert_eq!(form_encode("a b+c/d"), "a+b%2Bc%2Fd");
        assert_eq!(
            parse("HTTPS://Example.com:443/v1").and_then(|u| u.host().map(str::to_owned)),
            Some("Example.com".to_owned())
        );
        assert_eq!(
            parse("http://[::1]:8080/v1").and_then(|u| u.host().map(str::to_owned)),
            Some("[::1]".to_owned())
        );
        assert!(parse("https://example.com:abc/v1").is_none());
        assert_eq!(
            query_pairs(Some("key=a%2Bb+c&expires=42&empty")),
            vec![
                ("key".to_owned(), "a+b c".to_owned()),
                ("expires".to_owned(), "42".to_owned()),
                ("empty".to_owned(), String::new()),
            ]
        );
    }

    #[test]
    fn open_commands_are_drained_without_touching_other_output() {
        let mut commands = vec![
            OutputCommand::OpenUrl(egui::OpenUrl::new_tab("https://example.com")),
            OutputCommand::CopyText("keep".to_owned()),
        ];
        assert_eq!(take_open_urls(&mut commands), ["https://example.com"]);
        assert_eq!(commands.len(), 1);
        assert!(take_open_urls(&mut commands).is_empty());
    }
}
