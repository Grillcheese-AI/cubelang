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
//!   facts      its best-rank item-valued statements on the properties in FACTS, as [pid, Q-id] (the reader names them)
//! The literal keeps the dump's numbering (XSD 1.1: year 0 is 1 BC); the reader turns it into years.
//!
//! `wdstore sitelinked <dir> <out.jsonl> all` (0109, Nick: more coverage) also keeps every entity without a page that
//! has an EN or FR label and description, unless it is one of BULK's kinds (scholarly articles, genes, proteins,
//! chemical compounds, stars and galaxies, taxa, Wikimedia pages); an entity with a page is kept whatever its kind,
//! except Wikimedia's own pages.
//!
//! `--from-chunk N` resumes a stopped pass: the output is cut back to its last whole line, the pass starts at chunk N
//! (at or before the chunk that line came from), skips every entity up to and including that line's, then appends.
//! The file is flushed after every chunk.
use std::io::Write;

use crate::model::Value;
use crate::store::Store;

const DATING: [u32; 8] = [569, 570, 571, 576, 577, 585, 580, 582];
/// occupation, citizenship, birth / death place, country, located in, author, director, genre, country of origin,
/// position, educated at, employer, member of, party, language, award, part of, continent, capital, official
/// language, currency, founded by, headquarters, performer, composer, creator, manufacturer, father, mother, spouse,
/// religion, field of work, notable work, instance of
pub const FACTS: [u32; 35] = [106, 27, 19, 20, 17, 131, 50, 57, 136, 495, 39, 69, 108, 463, 102, 1412, 166, 361, 30, 36,
                              37, 38, 112, 159, 175, 86, 170, 176, 22, 25, 26, 140, 101, 800, 31];
const BULK: [&str; 16] = ["Q13442814", "Q7187", "Q8054", "Q11173", "Q523", "Q318", "Q2247863", "Q83373", "Q1153690",
                          "Q16521", "Q4167836", "Q4167410", "Q11266439", "Q13406463", "Q17633526", "Q30612"];
const WIKIMEDIA: [&str; 4] = ["Q4167836", "Q4167410", "Q11266439", "Q13406463"];

pub fn sitelinked(st: &Store, out: &str, all: bool, from: usize) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    let mut after = if from > 0 { last_id(out)? } else { None };
    let file = if from > 0 { std::fs::OpenOptions::new().append(true).open(out) } else { std::fs::File::create(out) };
    let mut f = std::io::BufWriter::new(file.map_err(|e| e.to_string())?);
    if let Some(l) = &after { eprintln!("  sitelinked: resuming at chunk {from}, after {l}"); }
    let (mut items, mut kept, mut dated) = (0u64, 0u64, 0u64);
    let n = st.hot_chunks();
    for k in from..n {
        if after.is_some() && k > from + 20 { return Err(format!("{:?} not found in chunks {from}..{}", after, k)); }
        st.nodes.seen.borrow_mut().clear();
        let ents = st.hot_chunk(k)?;
        let seen = st.nodes.seen.borrow().clone();
        for e in ents {
            if let Some(l) = &after {
                if e.id.map(|i| i.text()).as_deref() == Some(l.as_str()) { after = None; }
                continue;
            }
            items += 1;
            let wiki: Vec<&str> = e.sitelinks.iter().filter_map(|(site, _)| match site.as_str() {
                "https://en.wikipedia.org/" => Some("en"),
                "https://fr.wikipedia.org/" => Some("fr"),
                _ => None,
            }).collect();
            let kinds0: Vec<String> = e.statements.iter().filter(|s| s.best && s.rank as u8 != 0 && s.pid == 31)
                .filter_map(|s| if let Value::Entity(c) = &s.value { Some(c.text()) } else { None }).collect();
            let is = |set: &[&str]| kinds0.iter().any(|k| set.contains(&k.as_str()));
            if is(&WIKIMEDIA) { continue; }
            if wiki.is_empty() {
                if !all || is(&BULK) { continue; }
                let has = |kind: u8| e.names.iter().any(|x| x.kind as u8 == kind && matches!(x.lang.as_str(), "en" | "fr"));
                if !has(0) || !has(2) { continue; }
            }
            kept += 1;
            let names: Vec<serde_json::Value> = e.names.iter()
                .filter(|x| matches!(x.lang.as_str(), "en" | "fr" | "mul"))
                .map(|x| serde_json::json!([x.lang, x.kind as u8, x.text])).collect();
            let mut kinds = Vec::new();
            let mut times = Vec::new();
            let mut facts = Vec::new();
            for s in &e.statements {
                if !s.best || s.rank as u8 == 0 { continue; }
                if s.pid == 31 { if let Value::Entity(c) = &s.value { kinds.push(c.text()); } }
                if FACTS.contains(&s.pid) { if let Value::Entity(c) = &s.value { facts.push(serde_json::json!([s.pid, c.text()])); } }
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
            let line = serde_json::json!({"id": e.id.map(|i| i.text()), "wiki": wiki, "names": names, "kinds": kinds, "times": times, "facts": facts});
            writeln!(f, "{line}").map_err(|e| e.to_string())?;
        }
        f.flush().map_err(|e| e.to_string())?;
        if k % 10 == 0 || k + 1 == n {
            eprintln!("  sitelinked: chunk {}/{n}, {items} items, {kept} with a page, {dated} dated, {} s", k + 1, t0.elapsed().as_secs());
        }
    }
    f.flush().map_err(|e| e.to_string())?;
    let snap = crate::snapshot::at(&st.dir, None)?.hash;
    Ok(format!("{items} hot items; {kept} kept (all: {all}), {dated} of them dated; snapshot {snap}; {} s",
               t0.elapsed().as_secs()))
}

/// Cut `out` back to its last whole line and return that line's id (None for an empty file).
fn last_id(out: &str) -> Result<Option<String>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut fh = std::fs::OpenOptions::new().read(true).write(true).open(out).map_err(|e| e.to_string())?;
    let len = fh.metadata().map_err(|e| e.to_string())?.len();
    let back = len.min(1 << 20);
    fh.seek(SeekFrom::Start(len - back)).map_err(|e| e.to_string())?;
    let mut tail = Vec::new();
    fh.read_to_end(&mut tail).map_err(|e| e.to_string())?;
    let Some(end) = tail.iter().rposition(|&b| b == b'\n') else { return Ok(None) };
    fh.set_len(len - back + end as u64 + 1).map_err(|e| e.to_string())?;
    let start = tail[..end].iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
    let v: serde_json::Value = serde_json::from_slice(&tail[start..end]).map_err(|e| e.to_string())?;
    Ok(v["id"].as_str().map(str::to_string))
}
