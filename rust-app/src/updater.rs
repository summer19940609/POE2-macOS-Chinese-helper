use crate::backend::{http_get_bytes, open_url_raw};
use crate::config::{APP_VERSION, REPO};
use serde::Deserialize;

const GITHUB_API_BASE: &str = "https://api.github.com";
const GITHUB_WEB_BASE: &str = "https://github.com";

#[derive(Debug, Clone, Default)]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    pub no_release: bool,
    pub title: String,
    pub notes: String,
    pub date: String,
    pub url: String,
    pub dmg: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GhRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GhAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
}

pub fn ver_parts(v: &str) -> Vec<u32> {
    v.trim()
        .trim_start_matches('v')
        .split('.')
        .map(|p| {
            p.trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<u32>()
                .unwrap_or(0)
        })
        .collect()
}

pub fn newer_than(a: &str, b: &str) -> bool {
    let x = ver_parts(a);
    let y = ver_parts(b);
    let max_len = x.len().max(y.len());
    for i in 0..max_len {
        let m = x.get(i).copied().unwrap_or(0);
        let n = y.get(i).copied().unwrap_or(0);
        if m != n {
            return m > n;
        }
    }
    false
}

fn fill_from_release(u: &mut UpdateInfo, r: GhRelease) {
    u.latest = r.tag_name.trim().trim_start_matches('v').to_string();
    u.title = r.name;
    u.notes = r.body;
    if !r.html_url.is_empty() {
        u.url = r.html_url;
    }
    if r.published_at.len() >= 10 {
        u.date = r.published_at[..10].to_string();
    }
    for a in r.assets {
        if a.name.to_ascii_lowercase().ends_with(".dmg") {
            u.dmg = a.browser_download_url;
        }
    }
    u.newer = APP_VERSION != "dev" && newer_than(&u.latest, APP_VERSION);
}

pub fn check_update() -> Result<UpdateInfo, String> {
    let mut u = UpdateInfo {
        current: APP_VERSION.to_string(),
        url: format!("{}/{}/releases", GITHUB_WEB_BASE, REPO),
        ..Default::default()
    };
    let ua = format!("poe2zh-helper/{}", APP_VERSION);
    let headers = [
        ("Accept", "application/vnd.github+json"),
        ("User-Agent", ua.as_str()),
    ];
    let (code, body) = http_get_bytes(
        &format!("{}/repos/{}/releases/latest", GITHUB_API_BASE, REPO),
        &headers,
        12,
    )
    .map_err(|_| "连不上 GitHub，请检查网络或代理后再试".to_string())?;

    if code == 404 {
        let (lcode, lbody) = http_get_bytes(
            &format!("{}/repos/{}/releases?per_page=1", GITHUB_API_BASE, REPO),
            &headers,
            12,
        )
        .map_err(|_| "连不上 GitHub，请检查网络或代理后再试".to_string())?;
        if lcode == 404 {
            return Err("未找到更新仓库或仓库未公开".to_string());
        }
        if lcode != 200 {
            return Err(format!("GitHub 返回 {}，请稍后再试", lcode));
        }
        let list: Vec<GhRelease> =
            serde_json::from_slice(&lbody).map_err(|_| "解析 GitHub 返回内容失败".to_string())?;
        if list.is_empty() {
            u.latest = APP_VERSION.to_string();
            u.no_release = true;
            return Ok(u);
        }
        fill_from_release(&mut u, list.into_iter().next().unwrap());
        return Ok(u);
    }
    if code == 403 {
        return Err("GitHub 请求频率达到上限，请几分钟后再试".to_string());
    }
    if code != 200 {
        return Err(format!("GitHub 返回 {}，请稍后再试", code));
    }
    let rel: GhRelease =
        serde_json::from_slice(&body).map_err(|_| "解析 GitHub 返回内容失败".to_string())?;
    fill_from_release(&mut u, rel);
    Ok(u)
}

pub fn open_repo_url(url: &str) -> Result<(), String> {
    let prefix = format!("{}/{}", GITHUB_WEB_BASE, REPO);
    if url != prefix && !url.starts_with(&format!("{}/", prefix)) {
        return Err("不允许打开这个链接".to_string());
    }
    open_url_raw(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_than_compares_semver_components() {
        assert!(newer_than("v1.0.62", "1.0.61"));
        assert!(newer_than("1.1.0", "1.0.99"));
        assert!(!newer_than("v1.0.61", "1.0.61"));
        assert!(!newer_than("1.0.59", "1.0.61"));
    }
}
