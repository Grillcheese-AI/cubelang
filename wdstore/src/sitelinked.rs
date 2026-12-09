//! `wdstore sitelinked <dir> <out.jsonl>`: every hot entity with an English or French Wikipedia page, one JSON line
//! each (CubbyLLM order 0109: the entity lines, a who's-who the reader builds from these).
//!
//! One pass over the hot chunks, in order. A line holds what the reader needs and nothing it would have to guess:
//!   id         the Q-id
//!   wiki       which of "en" / "fr" the entity has a Wikipedia page in
//!   names      its EN, FR and `mul` names, [lang, kind (0 label, 1 alias, 2 description), text], the store's order
//!   kinds      its best-rank `instance of` (P31) items
//!   times      its truthy dated statements (best rank, never deprecated) on the properties that date an entity --
//!              P569 P570 (birth, death), P571 P576 (inception, end), P577 (publication), P585 (point in time),
//!              P580 P582 (start, end) -- as [pid, literal as written, precision, calendar], the precision and the
//!              calendar from the statement's value node (null when it has none)
//! The literal keeps the dump's numbering (XSD 1.1: year 0 is 1 BC); the reader turns it into years.
use std::io::Write;

use crate::model::Value;
use crate::store::Store;

const DATING: [u32; 8] = [569, 570, 571, 576, 577, 585, 580, 582];

pub fn sitelinked(st: &Store, out: &str) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    let mut f = std::io::BufWriter::new(std::fs::File::create(out).map_err(|e| e.to_string())?);
    let (mut items, mut kept, mut dated) = (0u64, 0u64, 0u64);
    let n = st.hot_chunks();
    for k in 0..n {
        st.nodes.seen.borrow_mut().clear();
        let ents = st.hot_chunk(k)?;
        let seen = st.nodes.seen.borrow().clone();
        for e in ents {
            items += 1;
            let wiki: Vec<&str> = e.sitelinks.iter().filter_map(|(site, _)| match site.as_str() {
                "https://en.wikipedia.org/" => Some("en"),
                "https://fr.wikipedia.org/" => Some("fr"),
                _ => None,
            }).collect();
            if wiki.is_empty() { continue; }
            kept += 1;
            let names: Vec<serde_json::Value> = e.names.iter()
                .filter(|x| matches!(x.lang.as_str(), "en" | "fr" | "mul"))
                .map(|x| serde_json::json!([x.lang, x.kind as u8, x.text])).collect();
            let mut kinds = Vec::new();
            let mut times = Vec::new();
            for s in &e.statements {
                if !s.best || s.rank as u8 == 0 { continue; }
                if s.pid == 31 { if let Value::Entity(c) = &s.value { kinds.push(c.text()); } }
                if !DATING.contains(&s.pid) { continue; }
                let Value::Typed { lit, .. } = &s.value else { continue };
                let node = match s.value_node.as_ref().and_then(|h| seen.get(h)) {
                    Some(&i) => st.nodes.values.value(i)?,
                    None => None,
                };
                let field = |name: &str| node.as_ref().and_then(|v| v.fields.iter().find(|(k, _)| k == name).map(|(_, x)| x.clone()));
                let prec: Option<u8> = field("wikibase:timePrecision").and_then(|p| p.parse().ok());
                times.push(serde_json::json!([s.pid, lit, prec, field("wikibase:timeCalendarModel")]));
            }
            if !times.is_empty() { dated += 1; }
            let line = serde_json::json!({"id": e.id.map(|i| i.text()), "wiki": wiki, "names": names, "kinds": kinds, "times": times});
            writeln!(f, "{line}").map_err(|e| e.to_string())?;
        }
        if k % 50 == 0 || k + 1 == n {
            eprintln!("  sitelinked: chunk {}/{n}, {items} items, {kept} with a page, {dated} dated, {} s", k + 1, t0.elapsed().as_secs());
        }
    }
    f.flush().map_err(|e| e.to_string())?;
    let snap = crate::snapshot::at(&st.dir, None)?.hash;
    Ok(format!("{items} hot items; {kept} with an EN or FR Wikipedia page, {dated} of them dated; snapshot {snap}; {} s",
               t0.elapsed().as_secs()))
}
