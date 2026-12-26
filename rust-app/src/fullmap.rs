use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::backend::{copy_file_atomic, game_running, valid_game};
use crate::config::write_atomic;
use crate::ooz::{build_raw_bundle, decompress_bundle};
use crate::poe_bundle::{hash_path, lookup_files, parse_index_header, LooseFs};

const SHADER: &str = "shaders/minimap_visibility_pixel.hlsl";
const GRAN: usize = 262_144;
const SUB_FULL_OLD: &[u8] = b"if(visibility_fully_revealed > 0.5f)";
const SUB_FULL_NEW: &[u8] = b"if(visibility_fully_revealed >-1.0f)";
const SUB_WALK_OLD: &[u8] = b"if(visibility_walkable_revealed > 0.5f)";
const SUB_WALK_NEW: &[u8] = b"if(visibility_walkable_revealed > 9.5f)";

const _: () = {
    assert!(SUB_FULL_OLD.len() == SUB_FULL_NEW.len());
    assert!(SUB_WALK_OLD.len() == SUB_WALK_NEW.len());
};

struct ShaderHit {
    bundle: String,
    offset: usize,
    size: usize,
    live: PathBuf,
    host: Vec<u8>,
}

fn has(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|w| w == needle)
}

fn replace_once(buf: &mut [u8], old: &[u8], new: &[u8]) -> Result<(), String> {
    let Some(pos) = buf.windows(old.len()).position(|w| w == old) else {
        return Err("找不到要替换的着色器片段".to_string());
    };
    buf[pos..pos + new.len()].copy_from_slice(new);
    Ok(())
}

fn load_shader(game: &Path) -> Result<ShaderHit, String> {
    if !game.join("Bundles2").is_dir() {
        return Err("找不到 Bundles2，开全图只改游戏目录里的松散分包".to_string());
    }
    let store = LooseFs::new(game, None);
    let idx_raw = store.read_file("Bundles2/_.index.bin")?;
    let idx = decompress_bundle(&idx_raw)?;
    let hdr = parse_index_header(&idx)?;
    let h = hash_path(SHADER);
    let map = lookup_files(&idx, &hdr, &std::collections::HashSet::from([h]));
    let ent = map
        .get(&h)
        .ok_or("索引里没有 shaders/minimap_visibility_pixel.hlsl")?;
    let bname = hdr
        .bundles
        .get(ent.bundle_index as usize)
        .ok_or("分包下标越界")?
        .name
        .clone();
    let rel = format!("Bundles2/{bname}.bundle.bin");
    let live = store
        .resolve(&rel)
        .ok_or_else(|| format!("找不到分包文件：{rel}"))?;
    let raw = fs::read(&live).map_err(|e| format!("读取分包失败：{e}"))?;
    let host = decompress_bundle(&raw)?;
    let offset = ent.offset as usize;
    let size = ent.size as usize;
    if offset + size > host.len() {
        return Err(format!("着色器切片越界：{bname}"));
    }
    Ok(ShaderHit {
        bundle: bname,
        offset,
        size,
        live,
        host,
    })
}

fn slice_of(hit: &ShaderHit) -> &[u8] {
    &hit.host[hit.offset..hit.offset + hit.size]
}

fn applied(slice: &[u8]) -> bool {
    has(slice, SUB_FULL_NEW) && !has(slice, SUB_FULL_OLD)
}

pub fn fullmap_applied(game: &Path) -> bool {
    if !valid_game(game) {
        return false;
    }
    match load_shader(game) {
        Ok(hit) => applied(slice_of(&hit)),
        Err(_) => false,
    }
}

fn find_metal(game: &Path) -> Vec<PathBuf> {
    let metal = game.join("CachedHLSLShaders").join("Metal");
    let Ok(rd) = fs::read_dir(&metal) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for ent in rd.flatten() {
        if ent.file_name().to_string_lossy().starts_with("._") {
            continue;
        }
        let p = ent.path();
        if !p.is_file() {
            continue;
        }
        let Ok(data) = fs::read(&p) else {
            continue;
        };
        if has(&data, b"RenderVisibility") {
            hits.push(p);
        }
    }
    hits
}

fn patch_slice(slice: &mut [u8]) -> Result<(), String> {
    if applied(slice) {
        return Ok(());
    }
    if !has(slice, SUB_FULL_OLD) {
        return Err("找不到原版可见性标记（游戏更新后着色器可能变了）".to_string());
    }
    replace_once(slice, SUB_FULL_OLD, SUB_FULL_NEW)?;
    replace_once(slice, SUB_WALK_OLD, SUB_WALK_NEW)?;
    if !applied(slice) {
        return Err("补丁没有写上".to_string());
    }
    Ok(())
}

fn unpatch_slice(slice: &mut [u8]) -> Result<(), String> {
    if has(slice, SUB_FULL_OLD) && !has(slice, SUB_FULL_NEW) {
        return Ok(());
    }
    replace_once(slice, SUB_FULL_NEW, SUB_FULL_OLD)?;
    replace_once(slice, SUB_WALK_NEW, SUB_WALK_OLD)?;
    Ok(())
}

fn apply(game: &Path) -> Result<String, String> {
    let mut hit = load_shader(game)?;
    if applied(slice_of(&hit)) {
        return Ok(hit.bundle);
    }
    let off = hit.offset;
    let sz = hit.size;
    patch_slice(&mut hit.host[off..off + sz])?;
    let patched = hit.host[off..off + sz].to_vec();
    let new_bundle = build_raw_bundle(&hit.host, GRAN);
    let check = decompress_bundle(&new_bundle)?;
    if check.len() != hit.host.len() || check[off..off + sz] != patched {
        return Err("补丁回读校验失败".to_string());
    }

    let bak = game.join(".poe2-fullmap");
    let bak_bundle = bak
        .join("Bundles2")
        .join(format!("{}.bundle.bin", hit.bundle));
    copy_file_atomic(&hit.live, &bak_bundle)?;

    let metal_bak = bak.join("CachedHLSLShaders").join("Metal");
    fs::create_dir_all(&metal_bak).map_err(|e| e.to_string())?;
    let metal_hits = find_metal(game);
    let mut metal_saved = Vec::new();
    if !metal_hits.is_empty() {
        if let Ok(rd) = fs::read_dir(&metal_bak) {
            for ent in rd.flatten() {
                if ent.file_name().to_string_lossy().starts_with("._") || !ent.path().is_file() {
                    continue;
                }
                fs::remove_file(ent.path()).map_err(|e| format!("清掉旧 Metal 备份失败：{e}"))?;
            }
        }
        for mp in &metal_hits {
            let name = mp.file_name().unwrap().to_string_lossy().into_owned();
            copy_file_atomic(mp, &metal_bak.join(&name))?;
            metal_saved.push(name);
        }
    } else if let Ok(rd) = fs::read_dir(&metal_bak) {
        for ent in rd.flatten() {
            let name = ent.file_name();
            let ns = name.to_string_lossy();
            if ns.starts_with("._") || !ent.path().is_file() {
                continue;
            }
            metal_saved.push(ns.into_owned());
        }
    }

    let manifest = serde_json::json!({
        "version": 1,
        "path": SHADER,
        "bundle": hit.bundle,
        "offset": off,
        "size": sz,
        "files": [format!("Bundles2/{}.bundle.bin", hit.bundle)],
        "metalFiles": metal_saved,
        "appliedAt": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%z").to_string(),
    });
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    write_atomic(&bak.join("manifest.json"), &bytes)?;
    write_atomic(&hit.live, &new_bundle)?;

    for mp in &metal_hits {
        let _ = fs::remove_file(mp);
    }
    Ok(hit.bundle)
}

fn restore(game: &Path) -> Result<(), String> {
    let mut hit = load_shader(game)?;
    let off = hit.offset;
    let sz = hit.size;
    if !applied(slice_of(&hit)) {
        return Ok(());
    }

    let bak = game.join(".poe2-fullmap");
    let bak_bundle = bak
        .join("Bundles2")
        .join(format!("{}.bundle.bin", hit.bundle));
    let mut backup_matches = false;
    if bak_bundle.is_file() {
        if let Ok(bak_raw) = fs::read(&bak_bundle) {
            if let Ok(bak_host) = decompress_bundle(&bak_raw) {
                if bak_host.len() == hit.host.len() {
                    let mut unpatched = hit.host[off..off + sz].to_vec();
                    unpatch_slice(&mut unpatched)?;
                    // 整包一致才用备份覆盖，游戏更新后旧备份不能盖掉新分包
                    backup_matches = bak_host[..off] == hit.host[..off]
                        && bak_host[off..off + sz] == unpatched
                        && bak_host[off + sz..] == hit.host[off + sz..];
                }
            }
        }
    }

    let mut metal_names = Vec::new();
    if backup_matches {
        let mpath = bak.join("manifest.json");
        if mpath.is_file() {
            let bytes = fs::read(&mpath).map_err(|e| e.to_string())?;
            let v: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|e| format!("全图备份清单损坏：{e}"))?;
            if let Some(arr) = v.get("metalFiles").and_then(|x| x.as_array()) {
                metal_names = arr
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect();
            }
        }
    }

    if backup_matches {
        copy_file_atomic(&bak_bundle, &hit.live)?;
    } else {
        unpatch_slice(&mut hit.host[off..off + sz])?;
        let new_bundle = build_raw_bundle(&hit.host, GRAN);
        let check = decompress_bundle(&new_bundle)?;
        if check.len() != hit.host.len() || check[off..off + sz] != hit.host[off..off + sz] {
            return Err("还原回读校验失败".to_string());
        }
        write_atomic(&hit.live, &new_bundle)?;
    }

    for mp in find_metal(game) {
        let _ = fs::remove_file(mp);
    }
    if backup_matches {
        let metal_bak = bak.join("CachedHLSLShaders").join("Metal");
        for name in metal_names {
            let src = metal_bak.join(&name);
            if src.is_file() {
                let dst = game.join("CachedHLSLShaders").join("Metal").join(&name);
                copy_file_atomic(&src, &dst)?;
            }
        }
    }
    Ok(())
}

pub fn set_full_map(game: &Path, on: bool) -> Result<String, String> {
    if game_running() {
        return Err("请先完全退出游戏（Cmd+Q）再开关全图".to_string());
    }
    if !valid_game(game) {
        return Err("还没有找到游戏目录".to_string());
    }
    let t0 = Instant::now();
    if on {
        let bundle = apply(game)?;
        let sec = t0.elapsed().as_secs_f64();
        Ok(format!(
            "✅ 已开启全图（补丁分包 {bundle}，耗时 {sec:.1}s）。请重启游戏使着色器生效。改的是本地小地图着色器，可能不符合 GGG 服务条款，有账号风险；游戏更新后需重新开启。"
        ))
    } else {
        restore(game)?;
        Ok("✅ 已关闭全图并还原着色器分包（重启游戏生效）".to_string())
    }
}
