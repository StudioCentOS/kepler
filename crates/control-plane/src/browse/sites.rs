//! Which addresses the browser may open, and which cookies go with it.

use serde_json::{json, Value};

/// A site as a person writes it: a host, with a port when it is not the usual one. `None` when it is not
/// one.
pub fn site(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let address = if text.contains("://") {
        text
    } else {
        format!("https://{text}")
    };
    let url = reqwest::Url::parse(&address).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || host.is_empty()
        || (!host.contains('.') && host != "localhost" && !host.starts_with('['))
    {
        return None;
    }
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

/// A site opens its own pages and those of its subdomains, on the port that was written.
pub fn allowed(address: &str, sites: &[String]) -> bool {
    if address == "about:blank" {
        return true;
    }
    let Some(asked) = address.contains("://").then(|| site(address)).flatten() else {
        return false;
    };
    let (host, port) = split(&asked);
    sites.iter().any(|ours| {
        let (site, own) = split(ours);
        port == own && (host == site || host.ends_with(&format!(".{site}")))
    })
}

fn split(site: &str) -> (&str, Option<&str>) {
    match site.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|byte| byte.is_ascii_digit()) => (host, Some(port)),
        _ => (site, None),
    }
}

/// The site on the list a cookie belongs to.
pub fn site_of<'a>(cookie: &Value, sites: &'a [String]) -> Option<&'a String> {
    let domain = cookie["domain"].as_str()?.trim_start_matches('.');
    sites.iter().find(|ours| {
        let (site, _) = split(ours);
        domain == site || domain.ends_with(&format!(".{site}"))
    })
}

/// The cookies of a file saved by a browser extension or by Playwright, as Chrome takes them. Only those
/// of the listed sites: the second number says how many were left out.
pub fn read_cookies(file: &Value, sites: &[String]) -> Option<(Vec<Value>, usize)> {
    let list = file.as_array().or_else(|| file["cookies"].as_array())?;
    let mut kept = Vec::new();
    for cookie in list.iter().take(5_000) {
        let (Some(name), Some(value)) = (cookie["name"].as_str(), cookie["value"].as_str()) else {
            continue;
        };
        if site_of(cookie, sites).is_none() {
            continue;
        }
        let mut ready = json!({
            "name": name,
            "value": value,
            "domain": cookie["domain"],
            "path": cookie["path"].as_str().unwrap_or("/"),
            "secure": cookie["secure"].as_bool().unwrap_or(false),
            "httpOnly": cookie["httpOnly"].as_bool().unwrap_or(false),
        });
        let ends = cookie["expires"]
            .as_f64()
            .or(cookie["expirationDate"].as_f64());
        if let Some(ends) = ends.filter(|ends| *ends > 0.0) {
            ready["expires"] = json!(ends);
        }
        let same = cookie["sameSite"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        if let Some(same) = match same.as_str() {
            "strict" => Some("Strict"),
            "lax" => Some("Lax"),
            "none" | "no_restriction" => Some("None"),
            _ => None,
        } {
            ready["sameSite"] = json!(same);
        }
        kept.push(ready);
    }
    let left_out = list.len() - kept.len();
    Some((kept, left_out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_sites_open() {
        let sites = ["example.com".to_string(), "localhost:3000".to_string()];
        for yes in [
            "https://example.com/a?b",
            "http://shop.example.com",
            "http://localhost:3000/x",
            "about:blank",
        ] {
            assert!(allowed(yes, &sites), "{yes}");
        }
        for no in [
            "https://notexample.com",
            "https://example.com.evil.test",
            "https://example.com@evil.test",
            "https://user@example.com",
            "https://example.com:8443",
            "http://localhost:3001",
            "file:///etc/passwd",
            "chrome://settings",
            "javascript:alert(1)",
            "data:text/html,x",
        ] {
            assert!(!allowed(no, &sites), "{no}");
        }
        assert_eq!(
            site(" HTTPS://Example.com/path "),
            Some("example.com".into())
        );
        assert_eq!(site("localhost:3000"), Some("localhost:3000".into()));
        assert_eq!(site("com"), None);
        assert_eq!(site("ftp://example.com"), None);
    }

    #[test]
    fn the_cookies_of_other_sites_are_left_out() {
        let file = json!([
            { "name": "a", "value": "1", "domain": ".example.com", "expirationDate": 2e9, "sameSite": "no_restriction" },
            { "name": "b", "value": "2", "domain": "bank.test" },
            { "name": "c", "value": "3", "domain": "notexample.com" },
        ]);
        let sites = ["example.com".to_string()];
        let (kept, left_out) = read_cookies(&file, &sites).expect("a list");
        assert_eq!((kept.len(), left_out), (1, 2));
        assert_eq!(kept[0]["sameSite"], "None");
        assert_eq!(kept[0]["expires"], json!(2e9));
        let playwright = json!({ "cookies": file });
        assert_eq!(read_cookies(&playwright, &sites).expect("a list").1, 2);
        assert!(read_cookies(&json!("no"), &sites).is_none());
    }
}
