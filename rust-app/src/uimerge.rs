use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

type ScopeKey = Vec<(String, Option<String>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Open,
    Close,
    Leaf,
}

#[derive(Debug, Clone)]
struct TagItem {
    start: usize,
    end: usize,
    kind: TagKind,
    tag: String,
    id: Option<String>,
    scope_path: ScopeKey,
}

fn tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?s)<!--.*?-->|<\?.*?\?>|<(/?)([A-Za-z_][\w.-]*)((?:[^>"']|"[^"]*"|'[^']*')*?)(/?)>"#)
            .unwrap()
    })
}

fn id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\bid="([^"]*)""#).unwrap())
}

fn inherits_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\binherits="([^"]*)""#).unwrap())
}

fn scan(text: &str) -> Vec<TagItem> {
    let re_tag = tag_regex();
    let re_id = id_regex();
    let mut stack: ScopeKey = Vec::new();
    let mut out = Vec::new();

    for cap in re_tag.captures_iter(text) {
        let Some(tag_m) = cap.get(2) else {
            continue;
        };
        let whole = cap.get(0).unwrap();
        let closing = !cap.get(1).map(|m| m.as_str()).unwrap_or("").is_empty();
        let tag = tag_m.as_str().to_string();
        let attrs = cap.get(3).map(|m| m.as_str()).unwrap_or("");
        let selfclose = !cap.get(4).map(|m| m.as_str()).unwrap_or("").is_empty();
        let eid = re_id.captures(attrs).map(|c| c[1].to_string());

        if closing {
            out.push(TagItem {
                start: whole.start(),
                end: whole.end(),
                kind: TagKind::Close,
                tag,
                id: None,
                scope_path: stack.clone(),
            });
            stack.pop();
        } else if selfclose {
            out.push(TagItem {
                start: whole.start(),
                end: whole.end(),
                kind: TagKind::Leaf,
                tag,
                id: eid,
                scope_path: stack.clone(),
            });
        } else {
            out.push(TagItem {
                start: whole.start(),
                end: whole.end(),
                kind: TagKind::Open,
                tag: tag.clone(),
                id: eid.clone(),
                scope_path: stack.clone(),
            });
            stack.push((tag, eid));
        }
    }
    out
}

fn scope_key(path: &[(String, Option<String>)]) -> ScopeKey {
    if path.len() <= 1 {
        Vec::new()
    } else {
        path[1..].to_vec()
    }
}

pub fn merge_uisettings(en: &str, tw: &str) -> (String, usize, usize, usize) {
    let en_items = scan(en);
    let tw_items = scan(tw);

    let mut tw_leaf: HashMap<(ScopeKey, String, String), &str> = HashMap::new();
    let mut tw_order: BTreeMap<ScopeKey, Vec<(ScopeKey, String, String)>> = BTreeMap::new();
    for it in &tw_items {
        if it.kind == TagKind::Leaf {
            if let Some(ref eid) = it.id {
                let sc = scope_key(&it.scope_path);
                let k = (sc.clone(), it.tag.clone(), eid.clone());
                tw_leaf.insert(k.clone(), &tw[it.start..it.end]);
                tw_order.entry(sc).or_default().push(k);
            }
        }
    }

    let mut used = HashSet::new();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut seen_en = HashSet::new();

    for it in &en_items {
        if it.kind == TagKind::Leaf {
            if let Some(ref eid) = it.id {
                let k = (scope_key(&it.scope_path), it.tag.clone(), eid.clone());
                seen_en.insert(k.clone());
                if let Some(&rep) = tw_leaf.get(&k) {
                    edits.push((it.start, it.end, rep.to_string()));
                    used.insert(k);
                }
            }
        }
    }

    let mut missing: HashMap<ScopeKey, Vec<&str>> = HashMap::new();
    for (sc, keys) in &tw_order {
        for k in keys {
            if !seen_en.contains(k) && !used.contains(k) {
                if let Some(&txt) = tw_leaf.get(k) {
                    missing.entry(sc.clone()).or_default().push(txt);
                    used.insert(k.clone());
                }
            }
        }
    }

    for it in &en_items {
        if it.kind == TagKind::Close {
            let sc = scope_key(&it.scope_path);
            if let Some(list) = missing.remove(&sc) {
                let mut ins = String::new();
                for x in list {
                    ins.push('\t');
                    ins.push_str(x);
                    ins.push_str("\r\n");
                }
                edits.push((it.start, it.start, ins));
            }
        }
    }
    let unplaced: usize = missing.values().map(Vec::len).sum();

    edits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let replaced = edits.iter().filter(|e| e.0 != e.1).count();
    let inserted = edits.iter().filter(|e| e.0 == e.1).count();

    let mut out = String::with_capacity(en.len() + 4096);
    let mut pos = 0usize;
    for (s, e, rep) in edits {
        out.push_str(&en[pos..s]);
        out.push_str(&rep);
        pos = e;
    }
    out.push_str(&en[pos..]);
    (out, replaced, inserted, unplaced)
}

/// Validates well-formed XML tag nesting and the game's same-scope ordered `<Font inherits=...>` rule.
pub fn validate_uisettings(text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let items = scan(text);

    // 1. Check tag stack well-formedness and at least one root tag
    let mut check_stack: Vec<&str> = Vec::new();
    let mut root_count = 0usize;
    for it in &items {
        match it.kind {
            TagKind::Open => {
                if check_stack.is_empty() {
                    root_count += 1;
                }
                check_stack.push(&it.tag);
            }
            TagKind::Close => match check_stack.pop() {
                Some(top) if top == it.tag => {}
                Some(top) => {
                    problems.push(format!(
                        "xml parse error: mismatched </{}> for <{}>",
                        it.tag, top
                    ));
                    return problems;
                }
                None => {
                    problems.push(format!("xml parse error: unexpected </{}>", it.tag));
                    return problems;
                }
            },
            TagKind::Leaf => {
                if check_stack.is_empty() {
                    root_count += 1;
                }
            }
        }
    }
    if !check_stack.is_empty() || root_count != 1 {
        problems.push("xml parse error: unclosed root or multiple roots".to_string());
        return problems;
    }

    // 2. Font inheritance rule
    let re_inh = inherits_regex();
    let mut first_pos: HashMap<(ScopeKey, String), usize> = HashMap::new();
    for it in &items {
        if it.tag == "Font" && it.kind == TagKind::Leaf {
            if let Some(ref eid) = it.id {
                first_pos
                    .entry((it.scope_path.clone(), eid.clone()))
                    .or_insert(it.start);
            }
        }
    }
    for it in &items {
        if it.tag == "Font" && it.kind == TagKind::Leaf {
            if let Some(cap) = re_inh.captures(&text[it.start..it.end]) {
                let target = &cap[1];
                let eid = it.id.as_deref().unwrap_or("");
                let where_s: String = it
                    .scope_path
                    .iter()
                    .map(|p| p.1.as_deref().unwrap_or("None"))
                    .collect::<Vec<_>>()
                    .join("/");
                match first_pos.get(&(it.scope_path.clone(), target.to_string())) {
                    None => problems.push(format!(
                        "Font '{}' in {} inherits '{}' not defined in the same scope",
                        eid, where_s, target
                    )),
                    Some(&pos) if pos > it.start => problems.push(format!(
                        "Font '{}' in {} inherits '{}' defined later (order)",
                        eid, where_s, target
                    )),
                    _ => {}
                }
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_and_validate_same_scope_fonts() {
        let en = "<?xml version=\"1.0\"?>\r\n<Props id=\"PathOfExile\">\r\n\t<Props id=\"MKB\">\r\n\t\t<InstalledFont id=\"EN\" typeface=\"Fontin\" value=\"a.ttf\"/>\r\n\t\t<Font id=\"Base\" typeface=\"Fontin\" size=\"18\"/>\r\n\t\t<Font id=\"Child\" inherits=\"Base\" size=\"16\"/>\r\n\t</Props>\r\n</Props>";
        let tw = "<Props id=\"PathOfExile\">\r\n\t<Props id=\"MKB\">\r\n\t\t<Font id=\"Base\" typeface=\"Noto Sans CJK TC\" size=\"20\"/>\r\n\t\t<Font id=\"Extra\" inherits=\"Base\" size=\"14\"/>\r\n\t</Props>\r\n</Props>";
        let (merged, rep, ins, unpl) = merge_uisettings(en, tw);
        assert_eq!((rep, ins, unpl), (1, 1, 0));
        assert!(validate_uisettings(&merged).is_empty());
        assert!(merged.contains("Noto Sans CJK TC"));
        assert!(merged.contains("Extra"));
    }
}
