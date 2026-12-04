//! What the Copilot knows about decision support, as text it can look up.
//!
//! `knowledge.md` holds the method (AHP, the Saaty scale, consistency, criteria and sub-criteria design,
//! weighting and ranking methods, sensitivity, improvement advice) and how the builder app is laid out. It is
//! split at its `## ` headings into passages, and `search` ranks them against a question with BM25. The corpus
//! is a few dozen kilobytes of curated text, so keyword retrieval is exact enough and needs no embedding
//! service. The model gets the best passages through the `dss_knowledge` tool and answers from them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const TEXT: &str = include_str!("knowledge.md");

#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub title: String,
    pub text: String,
}

#[derive(Debug)]
struct Index {
    passages: Vec<Passage>,
    /// Term counts per passage (title words count three times).
    tf: Vec<BTreeMap<String, f64>>,
    len: Vec<f64>,
    df: BTreeMap<String, f64>,
    avg_len: f64,
}

const STOP: &[&str] = &[
    "the", "and", "for", "are", "but", "not", "you", "all", "any", "can", "had", "her", "was", "one", "our", "out", "has", "have", "that", "with", "this", "from", "they",
    "will", "what", "when", "where", "which", "who", "why", "how", "does", "did", "its", "into", "than", "then", "them", "these", "those", "there", "about", "would", "should",
    "could", "your", "mine", "make", "made", "use", "used", "using", "give", "tell", "explain", "please", "need", "want", "like", "think", "much", "many", "some", "more",
];

/// Lower-case words of three or more letters, without stop words, with plural and `ing`/`ed` endings trimmed so
/// "criteria", "criterion", "judgments" and "judged" meet their root forms.
fn terms(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3 && !STOP.contains(w))
        .map(stem)
        .collect()
}

fn stem(w: &str) -> String {
    let w = match w {
        "criteria" | "criterion" => "criteri",
        "alternatives" | "alternative" => "alternativ",
        _ => w,
    };
    let mut root = w.to_string();
    for end in ["ments", "ment", "ing", "ies", "ed", "es", "s"] {
        if let Some(r) = w.strip_suffix(end) {
            if r.len() >= 4 {
                root = r.to_string();
                break;
            }
        }
    }
    // improve, improving and improvement meet at "improv"
    if root.len() > 4 && root.ends_with('e') {
        root.pop();
    }
    root
}

fn passages() -> Vec<Passage> {
    let mut out: Vec<Passage> = Vec::new();
    for chunk in TEXT.split("\n## ") {
        let chunk = chunk.trim_start_matches("## ").trim();
        if chunk.is_empty() {
            continue;
        }
        let (title, body) = chunk.split_once('\n').unwrap_or((chunk, ""));
        out.push(Passage { title: title.trim().to_string(), text: body.trim().to_string() });
    }
    out
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let passages = passages();
        let mut tf = Vec::new();
        let mut len = Vec::new();
        let mut df: BTreeMap<String, f64> = BTreeMap::new();
        for p in &passages {
            let mut counts: BTreeMap<String, f64> = BTreeMap::new();
            for t in terms(&p.text) {
                *counts.entry(t).or_default() += 1.0;
            }
            for t in terms(&p.title) {
                *counts.entry(t).or_default() += 3.0;
            }
            len.push(counts.values().sum());
            for t in counts.keys() {
                *df.entry(t.clone()).or_default() += 1.0;
            }
            tf.push(counts);
        }
        let avg_len = len.iter().sum::<f64>() / len.len().max(1) as f64;
        Index { passages, tf, len, df, avg_len }
    })
}

/// The `limit` passages that best answer `query`, best first. Empty when nothing shares a word with it.
pub fn search(query: &str, limit: usize) -> Vec<Passage> {
    let ix = index();
    let n = ix.passages.len() as f64;
    let wanted: BTreeSet<String> = terms(query).into_iter().collect();
    let (k1, b) = (1.4, 0.75);
    let mut scored: Vec<(f64, usize)> = ix
        .passages
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let score = wanted
                .iter()
                .map(|t| {
                    let f = ix.tf[i].get(t).copied().unwrap_or(0.0);
                    if f == 0.0 {
                        return 0.0;
                    }
                    let df = ix.df.get(t).copied().unwrap_or(0.0);
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                    idf * f * (k1 + 1.0) / (f + k1 * (1.0 - b + b * ix.len[i] / ix.avg_len))
                })
                .sum::<f64>();
            (score, i)
        })
        .filter(|(s, _)| *s > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, i)| ix.passages[i].clone()).collect()
}

/// Every passage title, in order.
pub fn titles() -> Vec<String> {
    index().passages.iter().map(|p| p.title.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(q: &str) -> String {
        search(q, 1).first().map(|p| p.title.clone()).unwrap_or_default()
    }

    #[test]
    fn the_text_is_split_into_passages_by_heading() {
        let t = titles();
        assert!(t.len() >= 10, "{t:?}");
        assert!(t.contains(&"Consistency ratio".to_string()) && t.contains(&"Sub-criteria and depth".to_string()));
        assert!(passages().iter().all(|p| !p.text.is_empty()));
    }

    #[test]
    fn questions_find_the_passage_that_answers_them() {
        assert_eq!(top("why is my CR above 0.10 and how do I fix it"), "Consistency ratio");
        assert_eq!(top("should I split cost into sub criteria"), "Sub-criteria and depth");
        assert_eq!(top("what does a 5 mean on the Saaty scale"), "Pairwise judgments and the Saaty scale");
        assert_eq!(top("when to use entropy weights or hybrid"), "Weighting methods");
        assert_eq!(top("what is TOPSIS"), "Ranking methods");
        assert_eq!(top("how many criteria should I have"), "Criteria design");
        assert_eq!(top("the winner flips when a weight moves, is it stable"), "Reading results");
        assert_eq!(top("how can I improve my decision"), "Improving a decision");
        assert_eq!(top("what are the Copilot capabilities for decisions, can it run a decision several times"), "What the Copilot can do with decisions");
        assert_eq!(top("Copilot capabilities and limits: can it delete a decision or edit criteria"), "What the Copilot can do with decisions");
    }

    #[test]
    fn nothing_related_gives_nothing() {
        assert!(search("zzz qqq", 3).is_empty());
        assert!(search("", 3).is_empty());
    }

    #[test]
    fn results_are_capped_and_ranked() {
        let r = search("criteria weights judgments consistency", 2);
        assert_eq!(r.len(), 2);
    }
}
