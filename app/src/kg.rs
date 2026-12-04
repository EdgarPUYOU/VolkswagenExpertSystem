//! Knowledge graph adapter. Oxigraph runs in memory and is rebuilt from the
//! TTL files at startup, so the files stay the single source of truth.

use anyhow::{Context, Result};
use oxigraph::io::{RdfFormat, RdfParser};
use oxigraph::model::{GraphNameRef, Literal, NamedNode, Quad, Term};
use oxigraph::sparql::{QueryResults, SparqlEvaluator};
use oxigraph::store::Store;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::RwLock;

pub const GRAPH_BASE: &str = "http://example.org/volkswagen/graph/";
/// Prefix of the named graphs that receive the triples derived by the rules: one graph per rule file,
/// `<prefix>/<rule file stem>`, so every inferred triple records which rule file derived it.
/// Named graph that receives the numeric facts written from SQLite.
pub const FACTS_GRAPH: &str = "http://example.org/volkswagen/graph/erp-facts";
pub const INFERRED_GRAPH: &str = "http://example.org/volkswagen/graph/inferred";
/// What the rule files write to; replaced by the per-file graph before a rule runs.
const RULE_TARGET: &str = "<http://example.org/volkswagen/graph/inferred>";
/// Upper bound on fixpoint passes; hitting it means a rule keeps producing new triples.
const MAX_PASSES: usize = 25;

pub type Row = BTreeMap<String, String>;

/// One numeric fact to write into the graph: `subject vw:predicate "value"^^datatype`.
#[derive(Debug, Clone)]
pub struct Fact {
    pub subject: String,
    /// Local name in the `vw:` namespace
    pub predicate: String,
    pub value: String,
    pub datatype: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphStat {
    pub graph: String,
    pub file: String,
    pub triples: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct InferStats {
    /// Passes over all rule files, including the final pass that derived nothing.
    pub passes: usize,
    /// Triples in the inferred graph.
    pub inferred: usize,
}

pub struct Kg {
    /// Swapped as a whole by `rebuild`, so readers never see a half-built graph.
    store: RwLock<Store>,
    /// graph IRI -> the TTL file it was loaded from
    graph_files: BTreeMap<String, String>,
}

impl Kg {
    /// Load every `*.ttl` file in `dir` (sorted by name) into a named graph
    /// derived from the file stem.
    pub fn load_dir(dir: &Path) -> Result<(Kg, Vec<GraphStat>)> {
        let store = Store::new()?;
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .with_context(|| format!("reading ontology dir {}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ttl"))
            .collect();
        files.sort();

        let mut stats = Vec::new();
        let mut graph_files = BTreeMap::new();
        for path in files {
            let stem = path.file_stem().unwrap().to_string_lossy().to_lowercase();
            let graph = NamedNode::new(format!("{GRAPH_BASE}{stem}"))?;
            let reader = BufReader::new(
                File::open(&path).with_context(|| format!("opening {}", path.display()))?,
            );
            let parser = RdfParser::from_format(RdfFormat::Turtle)
                .with_default_graph(graph.clone());
            store
                .load_from_reader(parser, reader)
                .with_context(|| format!("parsing {}", path.display()))?;
            let triples = store
                .quads_for_pattern(None, None, None, Some(GraphNameRef::NamedNode(graph.as_ref())))
                .count();
            let file = path.file_name().unwrap().to_string_lossy().into_owned();
            graph_files.insert(graph.as_str().to_string(), file.clone());
            stats.push(GraphStat { graph: graph.into_string(), file, triples });
        }
        Ok((Kg { store: RwLock::new(store), graph_files }, stats))
    }

    /// Write numeric facts (from SQLite) into their own named graph.
    pub fn add_facts(&self, facts: &[Fact]) -> Result<GraphStat> {
        let store = self.store();
        let graph = NamedNode::new(FACTS_GRAPH)?;
        for f in facts {
            let quad = Quad::new(
                NamedNode::new(&f.subject)?,
                NamedNode::new(format!("http://example.org/volkswagen/{}", f.predicate))?,
                Literal::new_typed_literal(&f.value, NamedNode::new(f.datatype)?),
                graph.clone(),
            );
            store.insert(&quad)?;
        }
        let triples = store.quads_for_pattern(None, None, None, Some(GraphNameRef::NamedNode(graph.as_ref()))).count();
        Ok(GraphStat { graph: FACTS_GRAPH.to_string(), file: "(SQLite facts)".to_string(), triples })
    }

    /// Load the TTL files, add the numeric facts from SQLite, then run the rules.
    /// The inferred graph is appended to the stats.
    pub fn load(ontology_dir: &Path, rules_dir: &Path, conn: &rusqlite::Connection) -> Result<(Kg, Vec<GraphStat>, InferStats)> {
        let (kg, mut stats) = Kg::load_dir(ontology_dir)?;
        stats.push(crate::models::sync(&kg, conn)?);
        stats.push(kg.add_facts(&crate::facts::from_db(&kg, conn)?)?);
        let infer = kg.infer(rules_dir)?;
        stats.push(GraphStat {
            graph: INFERRED_GRAPH.to_string(),
            file: "(rules)".to_string(),
            triples: infer.inferred,
        });
        Ok((kg, stats, infer))
    }

    /// Apply every `*.ru` file in `dir` (sorted by name) repeatedly until a full pass adds nothing.
    /// Rules insert into the inferred graph and read the union of all graphs, so rules can build on
    /// each other regardless of file order.
    pub fn infer(&self, dir: &Path) -> Result<InferStats> {
        let store = self.store();
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .with_context(|| format!("reading rules dir {}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ru"))
            .collect();
        files.sort();
        let rules: Vec<(String, String)> = files
            .iter()
            .map(|p| {
                let text = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
                let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
                let text = text.replace(RULE_TARGET, &format!("<{INFERRED_GRAPH}/{stem}>"));
                Ok((p.file_name().unwrap().to_string_lossy().into_owned(), text))
            })
            .collect::<Result<_>>()?;

        let mut passes = 0;
        loop {
            let before = store.len()?;
            for (name, text) in &rules {
                let mut prepared = SparqlEvaluator::new()
                    .parse_update(text)
                    .with_context(|| format!("parsing {name}"))?;
                for spec in prepared.using_datasets_mut() {
                    spec.set_default_graph_as_union();
                }
                prepared
                    .on_store(&store)
                    .execute()
                    .with_context(|| format!("running {name}"))?;
            }
            passes += 1;
            if store.len()? == before {
                break;
            }
            anyhow::ensure!(passes < MAX_PASSES, "rules did not reach a fixpoint after {MAX_PASSES} passes");
        }
        let prefix = format!("{INFERRED_GRAPH}/");
        let mut inferred = 0;
        for g in store.named_graphs() {
            if let oxigraph::model::NamedOrBlankNode::NamedNode(n) = g?
                && n.as_str().starts_with(&prefix)
            {
                inferred += store.quads_for_pattern(None, None, None, Some(GraphNameRef::NamedNode(n.as_ref()))).count();
            }
        }
        Ok(InferStats { passes, inferred })
    }

    fn store(&self) -> Store {
        self.store.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Rebuild the whole graph (TTL files, model overlay, SQLite facts, rules) and swap it in.
    /// Queries running during the rebuild finish on the old graph.
    pub fn rebuild(&self, ontology_dir: &Path, rules_dir: &Path, conn: &rusqlite::Connection) -> Result<InferStats> {
        let (fresh, _, infer) = Kg::load(ontology_dir, rules_dir, conn)?;
        let fresh = fresh.store();
        *self.store.write().unwrap_or_else(|e| e.into_inner()) = fresh;
        Ok(infer)
    }

    /// Remove the asserted triples about `iri`: as subject, and optionally those that point at it.
    /// `inbound_predicate` limits the inbound removal to one predicate; `None` with `all_inbound` removes every one.
    pub fn purge(&self, iri: &str, all_inbound: bool, inbound_predicate: Option<&str>) -> Result<usize> {
        let store = self.store();
        let node = NamedNode::new(iri)?;
        let mut doomed: Vec<Quad> = store.quads_for_pattern(Some(node.as_ref().into()), None, None, None).collect::<Result<_, _>>()?;
        if all_inbound {
            doomed.extend(store.quads_for_pattern(None, None, Some(node.as_ref().into()), None).collect::<Result<Vec<_>, _>>()?);
        } else if let Some(p) = inbound_predicate {
            let p = NamedNode::new(p)?;
            doomed.extend(store.quads_for_pattern(None, Some(p.as_ref()), Some(node.as_ref().into()), None).collect::<Result<Vec<_>, _>>()?);
        }
        for q in &doomed {
            store.remove(q)?;
        }
        Ok(doomed.len())
    }

    /// Insert asserted triples into a named graph. Each row is (subject, predicate IRI, object, is_iri, datatype).
    pub fn add_triples(&self, graph: &str, rows: &[(String, String, String, bool, Option<String>)]) -> Result<GraphStat> {
        let store = self.store();
        let graph_node = NamedNode::new(graph)?;
        for (s, p, o, is_iri, dt) in rows {
            let object: Term = if *is_iri {
                NamedNode::new(o)?.into()
            } else {
                match dt {
                    Some(d) => Literal::new_typed_literal(o, NamedNode::new(d)?).into(),
                    None => Literal::new_simple_literal(o).into(),
                }
            };
            store.insert(&Quad::new(NamedNode::new(s)?, NamedNode::new(p)?, object, graph_node.clone()))?;
        }
        let triples = store.quads_for_pattern(None, None, None, Some(GraphNameRef::NamedNode(graph_node.as_ref()))).count();
        Ok(GraphStat { graph: graph.to_string(), file: "(SQLite models)".to_string(), triples })
    }

    /// The TTL file a graph was loaded from, if any.
    pub fn graph_file(&self, graph: &str) -> Option<&str> {
        self.graph_files.get(graph).map(String::as_str)
    }

    pub fn len(&self) -> Result<usize> {
        Ok(self.store().len()?)
    }

    /// Run a SELECT query and return each solution as variable -> lexical value.
    pub fn select(&self, query: &str) -> Result<Vec<Row>> {
        let store = self.store();
        // Each TTL file lives in its own named graph; queries see their union.
        let mut prepared = SparqlEvaluator::new().parse_query(query)?;
        prepared.dataset_mut().set_default_graph_as_union();
        let results = prepared.on_store(&store).execute()?;
        let QueryResults::Solutions(solutions) = results else {
            anyhow::bail!("not a SELECT query");
        };
        let mut rows = Vec::new();
        for solution in solutions {
            let solution = solution?;
            let mut row = Row::new();
            for (var, term) in solution.iter() {
                row.insert(var.as_str().to_string(), term_value(term));
            }
            rows.push(row);
        }
        Ok(rows)
    }
}

fn term_value(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => n.as_str().to_string(),
        Term::BlankNode(b) => format!("_:{}", b.as_str()),
        Term::Literal(l) => l.value().to_string(),
    }
}

/// Test helper: an in-memory database with all migrations applied and a graph built from it.
#[cfg(test)]
pub fn load_for_test() -> (Kg, rusqlite::Connection) {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    crate::db::migrate(&mut conn).unwrap();
    let (kg, _, _) = Kg::load(Path::new("../ontology"), Path::new("../rules"), &conn).unwrap();
    (kg, conn)
}
