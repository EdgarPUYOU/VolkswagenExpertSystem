//! Vehicle models managed in SQLite.
//!
//! The first start copies every model out of the TTL files into `models` and `model_triples`. From then on
//! the tables are the source of truth: `sync` hides the TTL triples of those models and writes the table
//! contents into the graph `graph/models`. A create, edit or delete changes the tables and the caller rebuilds
//! the graph, so the rules, the chat and every page see the change.
//!
//! Price, planned and produced units stay in `model_facts`. Other tables keyed by model (non-material cost,
//! capacity, sales plan) are kept in step here so a new model works in every report.

use crate::kg::{GraphStat, Kg};
use crate::seed::MARKET_WEIGHT;
use crate::services::finance::{short, BadRequest, NS};
use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MODELS_GRAPH: &str = "http://example.org/volkswagen/graph/models";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const RDFS_LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

/// How non-material cost per vehicle splits over cost elements (same split the finance seed uses).
const OVERHEAD_SPLIT: &[(&str, f64)] = &[("CE_Labour", 0.48), ("CE_Logistics", 0.12), ("CE_Warranty", 0.14), ("CE_Marketing", 0.26)];
/// Non-material cost per vehicle as a share of the price, when the caller gives none.
const DEFAULT_OVERHEAD_SHARE: f64 = 0.25;
const DEFAULT_CAPACITY_FACTOR: f64 = 1.1;

fn vw(local: &str) -> String {
    format!("{NS}{local}")
}

fn bad<T>(msg: impl Into<String>) -> Result<T> {
    Err(BadRequest(msg.into()).into())
}

/// The model as the API shows and accepts it. `iri` and `id` are ignored on input.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelDoc {
    pub iri: String,
    /// Local name; on create it names the model (defaults to the label).
    pub id: String,
    pub label: String,
    pub brand: String,
    pub vehicle_type: Option<String>,
    pub powertrain: String,
    pub engine: Option<String>,
    pub seat_model: Option<String>,
    pub seats: Option<i64>,
    pub co2: Option<i64>,
    pub price_segment: Option<String>,
    pub rating: Option<f64>,
    pub price: f64,
    pub planned: f64,
    pub produced: f64,
    /// Non-material cost per vehicle, EUR.
    pub overhead: Option<f64>,
    pub markets: Vec<String>,
    pub components: Vec<String>,
    pub competitors: Vec<String>,
    pub interests: Vec<String>,
    pub uses: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Opt {
    pub iri: String,
    pub label: String,
}

/// The things a model can point at, for the form's pickers and for validation.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Options {
    pub brands: Vec<Opt>,
    pub vehicle_types: Vec<Opt>,
    pub powertrains: Vec<Opt>,
    pub engines: Vec<Opt>,
    pub seat_models: Vec<Opt>,
    pub markets: Vec<Opt>,
    pub components: Vec<Opt>,
    pub competitors: Vec<Opt>,
    pub interests: Vec<Opt>,
    pub uses: Vec<Opt>,
}

const PREFIXES: &str = "PREFIX vw: <http://example.org/volkswagen/> PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> ";

fn options_of(kg: &Kg, pattern: &str) -> Result<Vec<Opt>> {
    let rows = kg.select(&format!("{PREFIXES}SELECT ?x ?label WHERE {{ {pattern} OPTIONAL {{ ?x rdfs:label ?label }} }}"))?;
    let mut by_iri: BTreeMap<String, String> = BTreeMap::new();
    for r in rows {
        let iri = r["x"].clone();
        let label = r.get("label").cloned().unwrap_or_else(|| short(&iri));
        by_iri.entry(iri).or_insert(label);
    }
    let mut out: Vec<Opt> = by_iri.into_iter().map(|(iri, label)| Opt { iri, label }).collect();
    out.sort_by_key(|o| o.label.to_lowercase());
    Ok(out)
}

pub fn options(kg: &Kg) -> Result<Options> {
    Ok(Options {
        // a brand without a profit centre would drop its models out of every finance report
        brands: options_of(kg, "?x a vw:Brand ; vw:brandProfitCenter ?pc .")?,
        vehicle_types: options_of(kg, "?x a vw:VehicleType .")?,
        powertrains: options_of(kg, "?x a vw:Powertrain .")?,
        engines: options_of(kg, "?x a vw:EngineModel .")?,
        seat_models: options_of(kg, "?x a vw:SeatModel .")?,
        markets: options_of(kg, "?x a vw:Market .")?,
        components: options_of(kg, "?x a vw:Component .")?,
        competitors: options_of(kg, "?x a vw:CompetitorModel .")?,
        interests: options_of(kg, "?x a vw:CustomerInterest .")?,
        uses: options_of(kg, "?x a vw:VehicleUse .")?,
    })
}

// ---- graph overlay, run by Kg::load

type TripleRow = (String, String, String, bool, Option<String>);

/// Called by `Kg::load` after the TTL files are in and before the facts and the rules.
pub fn sync(kg: &Kg, conn: &Connection) -> Result<GraphStat> {
    import_once(kg, conn)?;

    let alive: BTreeSet<String> = column(conn, "SELECT iri FROM models")?;
    for iri in column(conn, "SELECT iri FROM model_seed")? {
        let gone = !alive.contains(&iri);
        // brand -> model links are rewritten from `modelOf`; a deleted model loses every link that points at it
        kg.purge(&iri, gone, Some(&vw("hasModel")))?;
    }

    let mut rows: Vec<TripleRow> = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT t.model_iri, t.predicate, t.object, t.is_iri, t.datatype FROM model_triples t JOIN models m ON m.iri = t.model_iri ORDER BY 1, 2, 3",
    )?;
    for r in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)? != 0, r.get::<_, Option<String>>(4)?)))? {
        let row = r?;
        if row.1 == vw("modelOf") {
            rows.push((row.2.clone(), vw("hasModel"), row.0.clone(), true, None));
        }
        rows.push(row);
    }
    kg.add_triples(MODELS_GRAPH, &rows)
}

fn column(conn: &Connection, sql: &str) -> Result<BTreeSet<String>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Copy the models of the TTL files into the tables, once.
fn import_once(kg: &Kg, conn: &Connection) -> Result<()> {
    let count = |t: &str| -> Result<i64> { Ok(conn.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))?) };
    if count("models")? > 0 || count("model_seed")? > 0 {
        return Ok(());
    }
    let rows = kg.select(&format!(
        "{PREFIXES}SELECT ?m ?p ?o (isIRI(?o) AS ?iri) (DATATYPE(?o) AS ?dt) WHERE {{
           GRAPH ?g {{ ?m ?p ?o }} ?m a vw:Model .
           FILTER(!CONTAINS(STR(?g), '/graph/inferred') && !CONTAINS(STR(?g), '/graph/erp-facts') && !CONTAINS(STR(?g), '/graph/models'))
         }}"
    ))?;
    for r in rows {
        let m = &r["m"];
        conn.execute("INSERT OR IGNORE INTO models (iri) VALUES (?1)", [m])?;
        conn.execute("INSERT OR IGNORE INTO model_seed (iri) VALUES (?1)", [m])?;
        let datatype = r.get("dt").filter(|d| d.as_str() != format!("{XSD}string")).cloned();
        conn.execute(
            "INSERT OR IGNORE INTO model_triples (model_iri, predicate, object, is_iri, datatype) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![m, r["p"], r["o"], r["iri"] == "true", datatype],
        )?;
    }
    Ok(())
}

// ---- read

fn triples_of(conn: &Connection, iri: &str) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare("SELECT predicate, object FROM model_triples WHERE model_iri = ?1 ORDER BY predicate, object")?;
    let rows = stmt.query_map([iri], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The model as stored, or `None` when there is no such model.
pub fn get(conn: &Connection, id: &str) -> Result<Option<ModelDoc>> {
    let iri = vw(id);
    let exists: i64 = conn.query_row("SELECT COUNT(*) FROM models WHERE iri = ?1", [&iri], |r| r.get(0))?;
    if exists == 0 {
        return Ok(None);
    }
    let mut doc = ModelDoc { iri: iri.clone(), id: id.to_string(), ..Default::default() };
    for (p, o) in triples_of(conn, &iri)? {
        let local = p.strip_prefix(NS).unwrap_or(&p);
        match (p.as_str(), local) {
            (RDFS_LABEL, _) => doc.label = o,
            (_, "modelOf") => doc.brand = o,
            (_, "hasVehicleType") => doc.vehicle_type = Some(o),
            (_, "hasPowertrain") => doc.powertrain = o,
            (_, "hasEngineModel") => doc.engine = Some(o),
            (_, "hasSeatModel") => doc.seat_model = Some(o),
            (_, "seats") => doc.seats = o.parse().ok(),
            (_, "co2GramsPerKm") => doc.co2 = o.parse::<f64>().ok().map(|v| v.round() as i64),
            (_, "priceSegment") => doc.price_segment = Some(o),
            (_, "customerAppreciationRating") => doc.rating = o.parse().ok(),
            (_, "soldInMarket") => doc.markets.push(o),
            (_, "hasComponent") => doc.components.push(o),
            (_, "competesWith") => doc.competitors.push(o),
            (_, "modelMatchesInterest") => doc.interests.push(o),
            (_, "modelSupportsUse") => doc.uses.push(o),
            _ => {}
        }
    }
    if doc.label.is_empty() {
        doc.label = id.to_string();
    }
    let facts = conn
        .query_row("SELECT price_eur, planned_units, produced_last_year FROM model_facts WHERE model_iri = ?1", [&iri], |r| {
            Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))
        })
        .ok();
    if let Some((price, planned, produced)) = facts {
        doc.price = price;
        doc.planned = planned;
        doc.produced = produced;
    }
    let overhead: Option<f64> = conn.query_row("SELECT SUM(eur_per_unit) FROM model_cost WHERE model_iri = ?1", [&iri], |r| r.get(0)).ok().flatten();
    doc.overhead = overhead.map(|v| (v * 100.0).round() / 100.0);
    Ok(Some(doc))
}

// ---- write

fn check_pick(what: &str, value: &str, allowed: &[Opt]) -> Result<()> {
    if allowed.iter().any(|o| o.iri == value) {
        Ok(())
    } else {
        bad(format!("unknown {what}: {value}"))
    }
}

fn check_picks(what: &str, values: &[String], allowed: &[Opt]) -> Result<()> {
    values.iter().try_for_each(|v| check_pick(what, v, allowed))
}

fn dedup(values: &[String]) -> Vec<String> {
    values.iter().cloned().collect::<BTreeSet<_>>().into_iter().collect()
}

/// Reject anything the reports cannot work with. Returns the cleaned copy.
fn validate(doc: &ModelDoc, opts: &Options) -> Result<ModelDoc> {
    let mut d = doc.clone();
    d.label = d.label.trim().to_string();
    if d.label.is_empty() || d.label.len() > 60 {
        return bad("label is required (at most 60 characters)");
    }
    check_pick("brand", &d.brand, &opts.brands)?;
    check_pick("powertrain", &d.powertrain, &opts.powertrains)?;
    if let Some(v) = &d.vehicle_type {
        check_pick("vehicle type", v, &opts.vehicle_types)?;
    }
    if let Some(v) = &d.engine {
        check_pick("engine", v, &opts.engines)?;
    }
    if let Some(v) = &d.seat_model {
        check_pick("seat model", v, &opts.seat_models)?;
    }
    d.markets = dedup(&d.markets);
    d.components = dedup(&d.components);
    d.competitors = dedup(&d.competitors);
    d.interests = dedup(&d.interests);
    d.uses = dedup(&d.uses);
    check_picks("market", &d.markets, &opts.markets)?;
    check_picks("component", &d.components, &opts.components)?;
    check_picks("competitor", &d.competitors, &opts.competitors)?;
    check_picks("interest", &d.interests, &opts.interests)?;
    check_picks("use", &d.uses, &opts.uses)?;
    if d.markets.is_empty() {
        return bad("pick at least one market: the sales plan splits the planned units over them");
    }
    if d.components.is_empty() {
        return bad("pick at least one component: material cost comes from the components' contracts");
    }
    if !(d.price.is_finite() && d.price > 0.0) {
        return bad("price must be above zero");
    }
    for (name, v) in [("planned units", d.planned), ("produced units", d.produced)] {
        if !(v.is_finite() && v >= 0.0) {
            return bad(format!("{name} must be zero or more"));
        }
    }
    if let Some(o) = d.overhead
        && !(o.is_finite() && o >= 0.0 && o < d.price)
    {
        return bad("non-material cost per vehicle must be zero or more and below the price");
    }
    if let Some(s) = d.seats
        && !(1..=100).contains(&s)
    {
        return bad("seats must be between 1 and 100");
    }
    if let Some(c) = d.co2
        && !(0..=1000).contains(&c)
    {
        return bad("CO2 must be between 0 and 1000 g/km");
    }
    if let Some(r) = d.rating
        && !(0.0..=5.0).contains(&r)
    {
        return bad("rating must be between 0 and 5");
    }
    d.price_segment = d.price_segment.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Ok(d)
}

/// `Golf GTI` -> `Golf_GTI`: letters, digits, `-` and `_` only, so the name works in a URL and a Turtle prefix.
fn slug(text: &str) -> String {
    let s: String = text.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    s.split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_")
}

const MANAGED: &[&str] = &[
    "modelOf", "hasVehicleType", "hasPowertrain", "hasEngineModel", "hasSeatModel", "seats", "co2GramsPerKm", "priceSegment",
    "customerAppreciationRating", "soldInMarket", "hasComponent", "competesWith", "modelMatchesInterest", "modelSupportsUse",
];

fn triples_for(d: &ModelDoc) -> Vec<TripleRow> {
    let iri = &d.iri;
    let iri_row = |p: &str, o: &str| (iri.clone(), vw(p), o.to_string(), true, None);
    let lit_row = |p: &str, o: String, dt: Option<&str>| (iri.clone(), vw(p), o, false, dt.map(|t| format!("{XSD}{t}")));
    let mut rows = vec![
        (iri.clone(), RDF_TYPE.to_string(), vw("Model"), true, None),
        (iri.clone(), RDFS_LABEL.to_string(), d.label.clone(), false, None),
        iri_row("modelOf", &d.brand),
        iri_row("hasPowertrain", &d.powertrain),
    ];
    for (p, v) in [("hasVehicleType", &d.vehicle_type), ("hasEngineModel", &d.engine), ("hasSeatModel", &d.seat_model)] {
        if let Some(v) = v {
            rows.push(iri_row(p, v));
        }
    }
    if let Some(s) = d.seats {
        rows.push(lit_row("seats", s.to_string(), Some("integer")));
    }
    if let Some(c) = d.co2 {
        rows.push(lit_row("co2GramsPerKm", c.to_string(), Some("integer")));
    }
    if let Some(s) = &d.price_segment {
        rows.push(lit_row("priceSegment", s.clone(), None));
    }
    if let Some(r) = d.rating {
        rows.push(lit_row("customerAppreciationRating", format!("{r}"), Some("decimal")));
    }
    for (p, list) in [
        ("soldInMarket", &d.markets),
        ("hasComponent", &d.components),
        ("competesWith", &d.competitors),
        ("modelMatchesInterest", &d.interests),
        ("modelSupportsUse", &d.uses),
    ] {
        rows.extend(list.iter().map(|o| iri_row(p, o)));
    }
    rows
}

fn market_weight(iri: &str) -> f64 {
    MARKET_WEIGHT.iter().find(|(n, _)| vw(n) == iri).map_or(0.1, |(_, w)| *w)
}

/// Write the model and keep the per-model tables in step. The caller rebuilds the graph afterwards.
fn write(conn: &mut Connection, d: &ModelDoc, creating: bool) -> Result<()> {
    let tx = conn.transaction()?;
    let iri = &d.iri;
    tx.execute("INSERT OR IGNORE INTO models (iri) VALUES (?1)", [iri])?;
    let placeholders = MANAGED.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let mut args: Vec<String> = vec![iri.clone()];
    args.extend(MANAGED.iter().map(|p| vw(p)));
    args.extend([RDFS_LABEL.to_string(), RDF_TYPE.to_string()]);
    tx.execute(
        &format!("DELETE FROM model_triples WHERE model_iri = ?1 AND predicate IN ({placeholders},?,?)"),
        rusqlite::params_from_iter(args.iter()),
    )?;
    for (s, p, o, is_iri, dt) in triples_for(d) {
        tx.execute(
            "INSERT OR REPLACE INTO model_triples (model_iri, predicate, object, is_iri, datatype) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![s, p, o, is_iri, dt],
        )?;
    }

    tx.execute(
        "INSERT INTO model_facts (model_iri, price_eur, planned_units, produced_last_year) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(model_iri) DO UPDATE SET price_eur = ?2, planned_units = ?3, produced_last_year = ?4",
        params![iri, d.price, d.planned, d.produced],
    )?;

    let overhead = match d.overhead {
        Some(o) => Some(o),
        None if creating => Some((d.price * DEFAULT_OVERHEAD_SHARE * 100.0).round() / 100.0),
        None => None,
    };
    if let Some(oh) = overhead {
        tx.execute("DELETE FROM model_cost WHERE model_iri = ?1", [iri])?;
        for (el, share) in OVERHEAD_SPLIT {
            tx.execute("INSERT INTO model_cost (model_iri, cost_element_iri, eur_per_unit) VALUES (?1, ?2, ?3)", params![iri, vw(el), oh * share])?;
        }
    }

    // capacity follows the plan: keep the stored figure unless the plan outgrows it
    let capacity: Option<f64> = tx.query_row("SELECT annual_capacity FROM model_capacity WHERE model_iri = ?1", [iri], |r| r.get(0)).ok();
    let factor: Option<f64> = tx.query_row("SELECT capacity_factor FROM model_facts WHERE model_iri = ?1", [iri], |r| r.get(0)).ok().flatten();
    let want = (d.planned * factor.unwrap_or(DEFAULT_CAPACITY_FACTOR)).round();
    match capacity {
        None => {
            tx.execute("INSERT INTO model_capacity (model_iri, annual_capacity) VALUES (?1, ?2)", params![iri, want])?;
        }
        Some(c) if c < d.planned => {
            tx.execute("UPDATE model_capacity SET annual_capacity = ?2 WHERE model_iri = ?1", params![iri, want])?;
        }
        Some(_) => {}
    }

    // sales plan: planned units split over the markets, the same way the finance seed does it
    tx.execute("DELETE FROM sales_plan WHERE model_iri = ?1", [iri])?;
    let total: f64 = d.markets.iter().map(|m| market_weight(m)).sum();
    for m in &d.markets {
        tx.execute("INSERT INTO sales_plan (model_iri, market_iri, units) VALUES (?1, ?2, ?3)", params![iri, m, (d.planned * market_weight(m) / total).round()])?;
    }
    tx.commit()?;
    Ok(())
}

/// Create a model. Returns it as stored.
pub fn create(conn: &mut Connection, kg: &Kg, input: &ModelDoc) -> Result<ModelDoc> {
    let mut d = validate(input, &options(kg)?)?;
    let id = slug(if input.id.trim().is_empty() { &input.label } else { &input.id });
    if id.is_empty() {
        return bad("the name has no letters or digits");
    }
    d.id = id.clone();
    d.iri = vw(&id);
    let taken = !kg.select(&format!("{PREFIXES}SELECT ?p WHERE {{ {{ <{0}> ?p ?o }} UNION {{ ?s ?p <{0}> }} }} LIMIT 1", d.iri))?.is_empty();
    let in_table: i64 = conn.query_row("SELECT COUNT(*) FROM models WHERE iri = ?1", [&d.iri], |r| r.get(0))?;
    if taken || in_table > 0 {
        return bad(format!("the name {id} is already used by another entity"));
    }
    write(conn, &d, true)?;
    get(conn, &id)?.context("model vanished after create")
}

/// Replace the editable fields of a model. `None` when there is no such model.
pub fn update(conn: &mut Connection, kg: &Kg, id: &str, input: &ModelDoc) -> Result<Option<ModelDoc>> {
    if get(conn, id)?.is_none() {
        return Ok(None);
    }
    let mut d = validate(input, &options(kg)?)?;
    d.id = id.to_string();
    d.iri = vw(id);
    write(conn, &d, false)?;
    get(conn, id)
}

/// Names of the DSS decisions whose definition mentions the model.
pub fn used_by_decisions(conn: &Connection, iri: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM dss_scenarios WHERE instr(spec_json, ?1) > 0 ORDER BY name")?;
    let rows = stmt.query_map([iri], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Delete a model and the rows keyed by it. `Ok(false)` when there is no such model.
/// A model that a saved DSS decision still lists is refused (`BadRequest`), so no decision loses an alternative silently.
pub fn delete(conn: &mut Connection, id: &str) -> Result<bool> {
    let iri = vw(id);
    if get(conn, id)?.is_none() {
        return Ok(false);
    }
    let used = used_by_decisions(conn, &iri)?;
    if !used.is_empty() {
        return bad(format!("{id} is used by the decision(s): {}. Remove it there first", used.join(", ")));
    }
    let tx = conn.transaction()?;
    for table in ["model_triples", "model_facts", "model_cost", "model_capacity", "sales_plan"] {
        tx.execute(&format!("DELETE FROM {table} WHERE model_iri = ?1"), [&iri])?;
    }
    tx.execute("DELETE FROM models WHERE iri = ?1", [&iri])?;
    tx.commit()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{finance::Snapshot, market::MarketData, portfolio};
    use std::path::Path;

    fn setup() -> (Kg, Connection) {
        crate::kg::load_for_test()
    }

    fn rebuild(kg: &Kg, conn: &Connection) {
        kg.rebuild(Path::new("../ontology"), Path::new("../rules"), conn).unwrap();
    }

    /// A new model that reuses the Golf's parts.
    fn input(kg: &Kg, conn: &Connection) -> ModelDoc {
        let golf = get(conn, "Golf").unwrap().unwrap();
        let o = options(kg).unwrap();
        assert!(o.brands.iter().any(|b| b.iri == golf.brand));
        ModelDoc { id: String::new(), label: "Golf GTI".into(), price: 38000.0, planned: 20000.0, produced: 15000.0, ..golf }
    }

    #[test]
    fn import_copies_every_model_once() {
        let (kg, conn) = setup();
        assert_eq!(column(&conn, "SELECT iri FROM models").unwrap().len(), 15);
        assert_eq!(column(&conn, "SELECT iri FROM model_seed").unwrap().len(), 15);
        let golf = get(&conn, "Golf").unwrap().unwrap();
        assert_eq!((golf.label.as_str(), golf.price, golf.planned), ("Golf", 30000.0, 300000.0));
        assert_eq!(golf.powertrain, vw("Petrol"));
        assert_eq!(golf.markets.len(), 4);
        assert_eq!(golf.components.len(), 6);
        assert_eq!(portfolio::models(&kg).unwrap().len(), 15);
        // a second load must not import again
        rebuild(&kg, &conn);
        assert_eq!(column(&conn, "SELECT iri FROM models").unwrap().len(), 15);
        assert_eq!(portfolio::models(&kg).unwrap().len(), 15);
    }

    #[test]
    fn create_shows_up_in_the_graph_the_reports_and_the_plan() {
        let (kg, mut conn) = setup();
        let doc = input(&kg, &conn);
        let made = create(&mut conn, &kg, &doc).unwrap();
        assert_eq!(made.id, "Golf_GTI");
        assert_eq!(made.overhead, Some(9500.0), "default overhead is a quarter of the price");
        rebuild(&kg, &conn);

        let rows = portfolio::models(&kg).unwrap();
        assert_eq!(rows.len(), 16);
        let row = rows.iter().find(|r| r["label"] == "Golf GTI").unwrap();
        assert_eq!((row["brand"].as_str(), row["price"].as_str(), row["planned"].as_str()), ("Volkswagen", "38000", "20000"));
        // the rules reach it: contracts for its components now list it, and it is a model of its brand group
        let contracts = kg
            .select(&format!("{PREFIXES}SELECT ?k WHERE {{ ?k vw:contractIncludesModel <{}> }}", made.iri))
            .unwrap();
        assert_eq!(contracts.len(), 6);
        let snap = Snapshot::load(&kg, &conn).unwrap();
        let m = snap.models.iter().find(|m| m.iri == made.iri).unwrap();
        assert!(snap.overhead_of(m) > 0.0);
        let plan = MarketData::load(&kg, &conn).unwrap();
        let sold: f64 = plan.units.iter().filter(|(k, _)| k.0 == made.iri).map(|(_, u)| u).sum();
        assert_eq!(sold, 20000.0, "sales plan splits the planned units over the markets");
        // the capacity row exists so the sales page works
        let cap: f64 = conn.query_row("SELECT annual_capacity FROM model_capacity WHERE model_iri = ?1", [&made.iri], |r| r.get(0)).unwrap();
        assert_eq!(cap, 22000.0);
    }

    #[test]
    fn create_rejects_bad_input() {
        let (kg, mut conn) = setup();
        let ok = input(&kg, &conn);
        let cases: Vec<(&str, ModelDoc)> = vec![
            ("blank label", ModelDoc { label: "  ".into(), ..ok.clone() }),
            ("unknown brand", ModelDoc { brand: vw("Atlantis"), ..ok.clone() }),
            ("no market", ModelDoc { markets: vec![], ..ok.clone() }),
            ("no component", ModelDoc { components: vec![], ..ok.clone() }),
            ("component that is a brand", ModelDoc { components: vec![ok.brand.clone()], ..ok.clone() }),
            ("zero price", ModelDoc { price: 0.0, ..ok.clone() }),
            ("negative plan", ModelDoc { planned: -1.0, ..ok.clone() }),
            ("overhead above price", ModelDoc { overhead: Some(99999.0), ..ok.clone() }),
            ("absurd seats", ModelDoc { seats: Some(500), ..ok.clone() }),
            ("clashing name", ModelDoc { id: "Golf".into(), ..ok.clone() }),
            ("name of another entity", ModelDoc { id: "Volkswagen".into(), ..ok.clone() }),
        ];
        for (what, doc) in cases {
            let err = create(&mut conn, &kg, &doc).expect_err(what);
            assert!(err.downcast_ref::<BadRequest>().is_some(), "{what}: {err:#}");
        }
        assert_eq!(column(&conn, "SELECT iri FROM models").unwrap().len(), 15, "nothing was written");
    }

    #[test]
    fn update_changes_the_graph_and_keeps_unmanaged_triples() {
        let (kg, mut conn) = setup();
        let before = get(&conn, "Passat").unwrap().unwrap();
        let edit = ModelDoc { label: "Passat Variant".into(), price: 41000.0, planned: 130000.0, markets: vec![vw("Market_Germany")], ..before.clone() };
        let after = update(&mut conn, &kg, "Passat", &edit).unwrap().unwrap();
        assert_eq!((after.label.as_str(), after.price, after.markets.len()), ("Passat Variant", 41000.0, 1));
        assert_eq!(after.iri, before.iri, "the name never changes");
        rebuild(&kg, &conn);
        let rows = kg.select(&format!("{PREFIXES}SELECT ?l ?p ?s WHERE {{ <{}> rdfs:label ?l ; vw:price ?p ; vw:soldInMarket ?s }}", before.iri)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0]["l"].as_str(), rows[0]["p"].as_str()), ("Passat Variant", "41000"));
        let plan: f64 = conn.query_row("SELECT SUM(units) FROM sales_plan WHERE model_iri = ?1", [&before.iri], |r| r.get(0)).unwrap();
        assert_eq!(plan, 130000.0);
        assert!(update(&mut conn, &kg, "Nope", &edit).unwrap().is_none());
        // a bad edit leaves the model as it was
        assert!(update(&mut conn, &kg, "Passat", &ModelDoc { price: -5.0, ..edit.clone() }).is_err());
        assert_eq!(get(&conn, "Passat").unwrap().unwrap().price, 41000.0);
    }

    #[test]
    fn delete_removes_the_model_from_every_place() {
        let (kg, mut conn) = setup();
        let iri = vw("Taycan");
        assert!(delete(&mut conn, "Taycan").unwrap());
        assert!(!delete(&mut conn, "Taycan").unwrap(), "second delete finds nothing");
        rebuild(&kg, &conn);
        assert_eq!(portfolio::models(&kg).unwrap().len(), 14);
        let left = kg.select(&format!("{PREFIXES}SELECT ?s ?p WHERE {{ {{ <{0}> ?p ?o }} UNION {{ ?s ?p <{0}> }} }}", iri)).unwrap();
        assert!(left.is_empty(), "no triple mentions a deleted model: {left:?}");
        for table in ["model_facts", "model_cost", "model_capacity", "sales_plan"] {
            let n: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE model_iri = ?1"), [&iri], |r| r.get(0)).unwrap();
            assert_eq!(n, 0, "{table}");
        }
        // reports still load without it
        Snapshot::load(&kg, &conn).unwrap();
        MarketData::load(&kg, &conn).unwrap();
        // it stays gone after another rebuild (the TTL triples are hidden)
        rebuild(&kg, &conn);
        assert_eq!(portfolio::models(&kg).unwrap().len(), 14);
        // and its name can be used again
        let base = input(&kg, &conn);
        let again = ModelDoc { id: "Taycan".into(), label: "Taycan".into(), ..base };
        create(&mut conn, &kg, &again).unwrap();
        rebuild(&kg, &conn);
        assert_eq!(portfolio::models(&kg).unwrap().len(), 15);
    }

    #[test]
    fn a_model_in_a_saved_decision_cannot_be_deleted() {
        let (_kg, mut conn) = setup();
        conn.execute(
            "INSERT INTO dss_scenarios (name, spec_json) VALUES ('Pick a model', ?1)",
            [format!("{{\"alternatives\":[{{\"id\":\"{}\"}}]}}", vw("Golf"))],
        )
        .unwrap();
        let err = delete(&mut conn, "Golf").unwrap_err();
        assert!(format!("{err}").contains("Pick a model"));
        assert!(get(&conn, "Golf").unwrap().is_some());
    }

    fn pc_total(conn: &Connection, table: &str) -> f64 {
        conn.query_row(&format!("SELECT SUM(amount_eur) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn budget_and_actuals_follow_the_portfolio() {
        let (kg, mut conn) = setup();
        // the finance seed has run in the real app; run it here so the tables exist
        crate::seed::seed(&kg, &mut conn).unwrap();
        let (b0, a0) = (pc_total(&conn, "budget"), pc_total(&conn, "actuals"));
        crate::seed::refresh_budget_actuals(&kg, &mut conn).unwrap();
        assert!((pc_total(&conn, "budget") - b0).abs() < 1.0, "a refresh with no change keeps the budget");

        let doc = input(&kg, &conn);
        create(&mut conn, &kg, &doc).unwrap();
        rebuild(&kg, &conn);
        crate::seed::refresh_budget_actuals(&kg, &mut conn).unwrap();
        let (b1, a1) = (pc_total(&conn, "budget"), pc_total(&conn, "actuals"));
        assert!(b1 > b0 + 1.0e6 && a1 > a0 + 1.0e6, "new model adds cost to its profit center: {b0} -> {b1}, {a0} -> {a1}");

        assert!(delete(&mut conn, "Golf_GTI").unwrap());
        rebuild(&kg, &conn);
        crate::seed::refresh_budget_actuals(&kg, &mut conn).unwrap();
        assert!((pc_total(&conn, "budget") - b0).abs() < 1.0, "delete takes it back out");
        assert!((pc_total(&conn, "actuals") - a0).abs() < 1.0);
    }

    #[test]
    fn seed_inputs_come_from_the_database_and_a_reseed_keeps_ui_costs() {
        let (kg, mut conn) = setup();
        let target: f64 = conn.query_row("SELECT target_margin FROM model_facts WHERE model_iri = ?1", [vw("Golf")], |r| r.get(0)).unwrap();
        assert_eq!(target, 0.172);
        let doc = input(&kg, &conn);
        let made = create(&mut conn, &kg, &ModelDoc { overhead: Some(7777.0), ..doc }).unwrap();
        rebuild(&kg, &conn);
        crate::seed::seed(&kg, &mut conn).unwrap();
        assert_eq!(get(&conn, &made.id).unwrap().unwrap().overhead, Some(7777.0), "a reseed keeps the cost entered in the UI");
        let cap: f64 = conn.query_row("SELECT annual_capacity FROM model_capacity WHERE model_iri = ?1", [vw("Golf")], |r| r.get(0)).unwrap();
        assert_eq!(cap, (300000.0_f64 * 1.12).round(), "Golf capacity uses its stored factor");
    }
}
