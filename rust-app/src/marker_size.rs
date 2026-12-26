use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::backend::{copy_file_atomic, game_running, valid_game};
use crate::config::write_atomic;
use crate::ooz::{build_raw_bundle, decompress_bundle};
use crate::poe_bundle::{hash_path, lookup_files, parse_index_header, LooseFs};

const TABLES: [(&str, bool); 2] = [
    ("data/balance/minimapicons.datc64", false),
    ("data/balance/minimapicons.datcl64", true),
];
const HOST: &str = "Folders/data/36/statdescriptions";
const ROW_SIZE: usize = 42;
const GRAN: usize = 262_144;

struct Table {
    path: &'static str,
    offset: usize,
    size: usize,
    dat: Vec<u8>,
    mini: i32,
    large: i32,
    party: (i32, i32),
}

struct MarkerHit {
    live: PathBuf,
    host: Vec<u8>,
    tables: [Table; 2],
}

fn i32_at(data: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

fn read_id(dat: &[u8], sep: usize, ptr: usize, utf32: bool) -> Result<String, String> {
    let step = if utf32 { 4 } else { 2 };
    if ptr < 8 || sep + ptr >= dat.len() {
        return Err("图标编号指针越界".to_string());
    }
    let mut chars = String::new();
    let mut end = sep + ptr;
    while end + step <= dat.len() {
        let unit = if utf32 {
            u32::from_le_bytes(dat[end..end + 4].try_into().unwrap())
        } else {
            u16::from_le_bytes(dat[end..end + 2].try_into().unwrap()) as u32
        };
        if unit == 0 {
            break;
        }
        chars.push(char::from_u32(unit).ok_or("图标编号不是合法字符")?);
        end += step;
        if chars.len() > 80 {
            return Err("图标编号过长".to_string());
        }
    }
    Ok(chars)
}

fn parse_table(dat: &[u8], utf32: bool, path: &str) -> Result<(i32, i32, (i32, i32)), String> {
    if dat.len() < 12 {
        return Err(format!("{path} 太小"));
    }
    let rows = u32::from_le_bytes(dat[0..4].try_into().unwrap()) as usize;
    let sep = dat
        .windows(8)
        .position(|w| w == [0xbb; 8])
        .ok_or_else(|| format!("{path} 找不到行尾标记"))?;
    if rows == 0 || sep < 4 || (sep - 4) % rows != 0 {
        return Err(format!("{path} 布局对不上"));
    }
    let width = (sep - 4) / rows;
    if width != ROW_SIZE {
        return Err(format!("{path} 行宽是 {width}，不是 {ROW_SIZE}"));
    }
    let ptr0 = u64::from_le_bytes(dat[4..12].try_into().unwrap()) as usize;
    let id0 = read_id(dat, sep, ptr0, utf32)?;
    if id0 != "MyPlayer" {
        return Err(format!("{path} 第 0 行是 {id0}，不是 MyPlayer"));
    }
    let row1 = 4 + ROW_SIZE;
    let ptr1 = u64::from_le_bytes(dat[row1..row1 + 8].try_into().unwrap()) as usize;
    let id1 = read_id(dat, sep, ptr1, utf32)?;
    if id1 != "PartyMember" {
        return Err(format!("{path} 第 1 行是 {id1}，不是 PartyMember"));
    }
    let mini = i32_at(dat, 12);
    let large = i32_at(dat, 16);
    let party = (i32_at(dat, row1 + 8), i32_at(dat, row1 + 12));
    Ok((mini, large, party))
}

fn load_marker(game: &Path) -> Result<MarkerHit, String> {
    if !game.join("Bundles2").is_dir() {
        return Err("找不到 Bundles2，个人定位放大只改游戏目录里的松散分包".to_string());
    }
    let store = LooseFs::new(game, None);
    let idx_raw = store.read_file("Bundles2/_.index.bin")?;
    let idx = decompress_bundle(&idx_raw)?;
    let hdr = parse_index_header(&idx)?;
    let hashes = TABLES.map(|(path, _)| hash_path(path));
    let map = lookup_files(&idx, &hdr, &std::collections::HashSet::from(hashes));

    let mut bundle = None;
    let mut located = Vec::new();
    for ((path, utf32), hash) in TABLES.iter().zip(hashes) {
        let ent = map.get(&hash).ok_or_else(|| format!("索引里没有 {path}"))?;
        let bname = hdr
            .bundles
            .get(ent.bundle_index as usize)
            .ok_or("分包下标越界")?
            .name
            .clone();
        if bname != HOST {
            return Err(format!("{path} 在分包 {bname}，不是 {HOST}"));
        }
        if bundle.is_none() {
            bundle = Some(bname);
        }
        located.push((*path, *utf32, ent.offset as usize, ent.size as usize));
    }
    let (a, b) = (
        (located[0].2, located[0].2 + located[0].3),
        (located[1].2, located[1].2 + located[1].3),
    );
    if a.0 < b.1 && b.0 < a.1 {
        return Err("两张小地图图标表在分包里重叠".to_string());
    }

    let rel = format!("Bundles2/{HOST}.bundle.bin");
    let live = store
        .resolve(&rel)
        .ok_or_else(|| format!("找不到分包文件：{rel}"))?;
    let raw = fs::read(&live).map_err(|e| format!("读取分包失败：{e}"))?;
    let host = decompress_bundle(&raw)?;

    let mut tables = Vec::new();
    for (path, utf32, offset, size) in located {
        if offset + size > host.len() {
            return Err(format!("{path} 切片越界"));
        }
        let dat = host[offset..offset + size].to_vec();
        let (mini, large, party) = parse_table(&dat, utf32, path)?;
        tables.push(Table {
            path,
            offset,
            size,
            dat,
            mini,
            large,
            party,
        });
    }
    Ok(MarkerHit {
        live,
        host,
        tables: [tables.remove(0), tables.remove(0)],
    })
}

fn pair_state(tables: &[Table; 2]) -> &'static str {
    let pairs = [(tables[0].mini, tables[0].large), (tables[1].mini, tables[1].large)];
    if pairs.iter().all(|p| *p == (1, 1)) {
        "stock"
    } else if pairs.iter().all(|p| *p == (2, 2)) {
        "enlarged"
    } else if pairs.iter().all(|p| *p == (1, 1) || *p == (2, 2)) {
        "mixed"
    } else {
        "unknown"
    }
}

fn with_radii(dat: &[u8], mini: i32, large: i32) -> Result<Vec<u8>, String> {
    let mut out = dat.to_vec();
    out[12..16].copy_from_slice(&mini.to_le_bytes());
    out[16..20].copy_from_slice(&large.to_le_bytes());
    for (i, (a, b)) in dat.iter().zip(out.iter()).enumerate() {
        if a != b && !(12..20).contains(&i) {
            return Err("拒绝改动 MyPlayer 半径以外的字节".to_string());
        }
    }
    Ok(out)
}

fn write_tables(host: &mut [u8], tables: &[Table; 2], target: (i32, i32)) -> Result<(), String> {
    for t in tables {
        let new_dat = if (t.mini, t.large) == target {
            t.dat.clone()
        } else {
            with_radii(&t.dat, target.0, target.1)?
        };
        if host[t.offset..t.offset + t.size] != t.dat {
            return Err("分包切片和索引对不上".to_string());
        }
        host[t.offset..t.offset + t.size].copy_from_slice(&new_dat);
    }
    Ok(())
}

fn write_bundle(live: &Path, host: &[u8]) -> Result<(), String> {
    let packed = build_raw_bundle(host, GRAN);
    let check = decompress_bundle(&packed)?;
    if check != host {
        return Err("补丁回读校验失败".to_string());
    }
    write_atomic(live, &packed)
}

pub fn marker_enlarged(game: &Path) -> bool {
    if !valid_game(game) {
        return false;
    }
    match load_marker(game) {
        Ok(hit) => pair_state(&hit.tables) == "enlarged",
        Err(_) => false,
    }
}

pub fn set_marker_size(game: &Path, on: bool) -> Result<String, String> {
    if game_running() {
        return Err("请先完全退出游戏（Cmd+Q）再开关个人定位放大".to_string());
    }
    if !valid_game(game) {
        return Err("还没有找到游戏目录".to_string());
    }
    let t0 = Instant::now();
    let hit = load_marker(game)?;
    let state = pair_state(&hit.tables);
    let target = if on { (2, 2) } else { (1, 1) };
    let expect = if on { "enlarged" } else { "stock" };
    if state == expect {
        return Ok(if on {
            "✅ 个人定位半径已经是 2".to_string()
        } else {
            "✅ 个人定位半径已经是 1".to_string()
        });
    }
    if state == "unknown" {
        return Err(if on {
            "个人定位半径不是 1 或 2，未修改任何文件".to_string()
        } else {
            "个人定位半径不是本助手写入的 2，未还原".to_string()
        });
    }
    let party_before = [hit.tables[0].party, hit.tables[1].party];
    let rel = format!("Bundles2/{HOST}.bundle.bin");
    let bak = game.join(".poe2-marker-size");
    let bak_bundle = bak.join("Bundles2").join(format!("{HOST}.bundle.bin"));

    if on && (state == "stock" || !bak_bundle.is_file()) {
        copy_file_atomic(&hit.live, &bak_bundle)?;
        let bak_bytes = fs::read(&bak_bundle).map_err(|e| e.to_string())?;
        let mut sha = String::new();
        for b in Sha256::digest(&bak_bytes) {
            sha.push_str(&format!("{b:02x}"));
        }
        let manifest = serde_json::json!({
            "version": 1,
            "paths": [hit.tables[0].path, hit.tables[1].path],
            "bundle": HOST,
            "files": [rel],
            "beforeState": state,
            "stockRadii": [1, 1],
            "appliedRadii": [2, 2],
            "partyBefore": [[party_before[0].0, party_before[0].1], [party_before[1].0, party_before[1].1]],
            "backupSha256": sha,
            "appliedAt": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%z").to_string(),
        });
        let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        write_atomic(&bak.join("manifest.json"), &bytes)?;
    }

    let mut candidate = hit.host.clone();
    write_tables(&mut candidate, &hit.tables, target)?;
    let mut restored_from_backup = false;
    if !on && bak_bundle.is_file() {
        if let Ok(bak_raw) = fs::read(&bak_bundle) {
            if let Ok(bak_host) = decompress_bundle(&bak_raw) {
                if bak_host == candidate {
                    copy_file_atomic(&bak_bundle, &hit.live)?;
                    restored_from_backup = true;
                }
            }
        }
    }
    if !restored_from_backup {
        write_bundle(&hit.live, &candidate)?;
    }

    let checked = load_marker(game)?;
    if pair_state(&checked.tables) != expect {
        return Err("写入后校验失败".to_string());
    }
    if checked.tables[0].party != party_before[0] || checked.tables[1].party != party_before[1] {
        return Err("队友定位半径被改动了".to_string());
    }
    let sec = t0.elapsed().as_secs_f64();
    Ok(if on {
        format!("✅ 已把个人定位半径从 1 改成 2（只改 MyPlayer，耗时 {sec:.1}s）。颜色不动。重启游戏生效。")
    } else {
        "✅ 已还原个人定位半径为 1（重启游戏生效）".to_string()
    })
}
