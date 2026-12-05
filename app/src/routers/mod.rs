//! HTTP layer. Handlers call services and serialise; no business logic here.
use crate::{
    kg::Kg,
    services::{
        chat::{self, ChatRequest},
        combined::{self, CombinedRequest},
        graph::{self, ExplainRequest},
        llm::{self, SdkBackend},
        finance::{self, BadRequest, ScenarioRequest, Snapshot},
        market::{self, MarketData},
        portfolio, questions,
        sales::{self, SalesData},
        dss,
    },
    web,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post, put},
    Json, Router,
};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::Stream;
use serde::Deserialize;
use std::convert::Infallible;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct AppState {
    pub kg: Arc<Kg>,
    pub db: Arc<Mutex<rusqlite::Connection>>,
    pub graphs: Arc<Vec<crate::kg::GraphStat>>,
    /// Where the graph is rebuilt from after a model is created, edited or deleted.
    pub ontology_dir: Arc<std::path::PathBuf>,
    pub rules_dir: Arc<std::path::PathBuf>,
    pub llm: Arc<crate::config::LlmConfig>,
    /// `None` when login is switched off.
    pub auth: Option<Arc<crate::auth::Auth>>,
    /// Present only when an API key is configured.
    pub backend: Option<Arc<SdkBackend>>,
}

type ApiResult = Result<Json<Value>, (StatusCode, String)>;

fn internal(e: impl std::fmt::Display) -> (StatusCode, String) {
    tracing::error!(error = %e, "request failed");
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

/// Caller mistakes (unknown IRI, bad number) are 400; anything else is 500.
fn fail(e: anyhow::Error) -> (StatusCode, String) {
    match e.downcast_ref::<BadRequest>() {
        Some(b) => (StatusCode::BAD_REQUEST, b.0.clone()),
        None => internal(format!("{e:#}")),
    }
}

fn snapshot(s: &AppState) -> anyhow::Result<Snapshot> {
    let conn = s.db.lock().map_err(|e| anyhow::anyhow!("db lock poisoned: {e}"))?;
    Snapshot::load(&s.kg, &conn)
}

fn market_data(s: &AppState) -> anyhow::Result<(Snapshot, MarketData)> {
    let conn = s.db.lock().map_err(|e| anyhow::anyhow!("db lock poisoned: {e}"))?;
    Ok((Snapshot::load(&s.kg, &conn)?, MarketData::load(&s.kg, &conn)?))
}

fn sales_ctx(s: &AppState) -> anyhow::Result<(Snapshot, MarketData, SalesData)> {
    let conn = s.db.lock().map_err(|e| anyhow::anyhow!("db lock poisoned: {e}"))?;
    Ok((Snapshot::load(&s.kg, &conn)?, MarketData::load(&s.kg, &conn)?, SalesData::load(&s.kg, &conn)?))
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub fn router(state: AppState) -> Router {
    let open = Router::new()
        .route("/health", get(health))
        .route("/api/login", post(crate::auth::login))
        .route("/api/logout", post(crate::auth::logout))
        .route("/api/me", get(crate::auth::me));
    let guarded = Router::new()
        .route("/api/kg/graphs", get(graphs))
        .route("/api/models", get(models).post(model_create))
        .route("/api/models/options", get(model_options))
        .route("/api/models/{id}", get(model_get).put(model_update).delete(model_delete))
        .route("/api/contracts", get(contracts))
        .route("/api/scenarios/run", post(run_scenario))
        .route("/api/scenarios", get(list_scenarios))
        .route("/api/scenarios/combined", get(list_combined).post(run_combined))
        .route("/api/scenarios/combined/{id}", get(get_combined))
        .route("/api/scenarios/{id}", get(get_scenario))
        .route("/api/conversations", get(conversations).post(conversation_create))
        .route("/api/conversations/{id}", get(conversation_get).patch(conversation_rename).delete(conversation_delete))
        .route("/api/conversations/{id}/messages", post(conversation_message))
        .route("/api/chat", post(chat))
        .route("/api/chat/stream", post(chat_stream))
        .route("/api/chat/status", get(chat_status))
        .route("/api/chat/tools", get(chat_tools))
        .route("/api/chat/tools/{name}", post(chat_tool))
        .route("/api/dashboard", get(dashboard))
        .route("/api/market/series", get(market_series))
        .route("/api/exposure/currency", get(currency_exposure))
        .route("/api/exposure/commodity", get(commodity_exposure))
        .route("/api/contracts/detail", get(contract_detail))
        .route("/api/contracts/savings", get(savings))
        .route("/api/contracts/expiring", get(expiring))
        .route("/api/suppliers/risk", get(supplier_risk))
        .route("/api/suppliers/lead-time", get(lead_time))
        .route("/api/components/single-sourced", get(single_sourced))
        .route("/api/models/{model}/margin-trace", get(margin_trace))
        .route("/api/graph/explain", post(graph_explain))
        .route("/api/graph/entities", get(graph_entities))
        .route("/api/sales/leads", get(sales_leads))
        .route("/api/sales/campaigns", get(sales_campaigns))
        .route("/api/sales/financing", get(sales_financing))
        .route("/api/strategy/subsidy", get(subsidy))
        .route("/api/strategy/co2", get(co2))
        .route("/api/strategy/competitor", get(competitor))
        .route("/api/strategy/sites", get(sites))
        .route("/api/strategy/mix", get(mix))
        .route("/api/strategy/markets", get(strategy_markets))
        .route("/api/dss/resources", get(dss_kinds))
        .route("/api/dss/resources/{kind}", get(dss_catalogue))
        .route("/api/dss/preview", post(dss_preview))
        .route("/api/dss/drafts", get(dss_draft_find).post(dss_draft_create))
        .route("/api/dss/drafts/{id}", get(dss_draft_get).put(dss_draft_put))
        .route("/api/dss/scenarios", get(dss_list).post(dss_create))
        .route("/api/dss/scenarios/{id}", get(dss_get).patch(dss_update).delete(dss_delete))
        .route("/api/dss/scenarios/{id}/judgments", put(dss_put_judgments).delete(dss_delete_judgment))
        .route("/api/dss/scenarios/{id}/run", post(dss_run))
        .route("/api/dss/scenarios/{id}/runs", get(dss_runs))
        .route("/api/dss/ai/status", get(dss_ai_status))
        .route("/api/dss/ai/suggest", post(dss_ai_suggest))
        .route("/api/dss/ai/judge", post(dss_ai_judge))
        .route("/api/dss/ai/explain", post(dss_ai_explain))
        .route("/api/dss/runs/{id}", get(dss_get_run))
        .route("/api/dss/runs/{id}/final", post(dss_mark_final))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::require));
    // the web bundle stays public: it holds only the login page and code, no data
    open.merge(guarded).fallback(web::handler).with_state(state)
}

async fn health(State(s): State<AppState>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let sqlite = s
        .db
        .lock()
        .map_err(|e| e.to_string())
        .and_then(|c| c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string()));
    let kg = s.kg.len().map_err(|e| e.to_string());
    let body = json!({
        "sqlite": sqlite.as_ref().map(|_| "ok").unwrap_or("error"),
        "kg_triples": kg.as_ref().ok(),
    });
    if sqlite.is_ok() && kg.is_ok() {
        Ok(Json(body))
    } else {
        Err((StatusCode::SERVICE_UNAVAILABLE, Json(body)))
    }
}

async fn graphs(State(s): State<AppState>) -> Json<Value> {
    Json(json!(*s.graphs))
}

async fn models(State(s): State<AppState>) -> ApiResult {
    let rows = portfolio::models(&s.kg).map_err(internal)?;
    Ok(Json(json!(rows)))
}

async fn model_options(State(s): State<AppState>) -> ApiResult {
    Ok(Json(json!(crate::models::options(&s.kg).map_err(internal)?)))
}

async fn model_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let conn = db(&s)?;
    match crate::models::get(&conn, &id).map_err(internal)? {
        Some(m) => Ok(Json(json!(m))),
        None => Err((StatusCode::NOT_FOUND, format!("no model {id}"))),
    }
}

/// Make the graph, and so every report and the chat, see what the model tables now say.
fn rebuild_graph(s: &AppState, conn: &mut rusqlite::Connection) -> Result<(), (StatusCode, String)> {
    s.kg.rebuild(&s.ontology_dir, &s.rules_dir, conn).map_err(|e| internal(format!("{e:#}")))?;
    crate::seed::refresh_budget_actuals(&s.kg, conn).map_err(|e| internal(format!("{e:#}")))
}

async fn model_create(State(s): State<AppState>, Json(input): Json<crate::models::ModelDoc>) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let mut conn = db(&s)?;
    let created = crate::models::create(&mut conn, &s.kg, &input).map_err(fail)?;
    rebuild_graph(&s, &mut conn)?;
    Ok((StatusCode::CREATED, Json(json!(created))))
}

async fn model_update(State(s): State<AppState>, Path(id): Path<String>, Json(input): Json<crate::models::ModelDoc>) -> ApiResult {
    let mut conn = db(&s)?;
    let Some(updated) = crate::models::update(&mut conn, &s.kg, &id, &input).map_err(fail)? else {
        return Err((StatusCode::NOT_FOUND, format!("no model {id}")));
    };
    rebuild_graph(&s, &mut conn)?;
    Ok(Json(json!(updated)))
}

async fn model_delete(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let mut conn = db(&s)?;
    if !crate::models::delete(&mut conn, &id).map_err(fail)? {
        return Err((StatusCode::NOT_FOUND, format!("no model {id}")));
    }
    rebuild_graph(&s, &mut conn)?;
    Ok(Json(json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct ConversationQuery {
    #[serde(default)]
    q: String,
}

#[derive(Deserialize, Default)]
struct ConversationInput {
    title: Option<String>,
}

async fn conversations(State(s): State<AppState>, Query(q): Query<ConversationQuery>) -> ApiResult {
    let conn = db(&s)?;
    Ok(Json(json!(crate::chat_history::list(&conn, &q.q).map_err(fail)?)))
}

async fn conversation_create(State(s): State<AppState>, body: Option<Json<ConversationInput>>) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let conn = db(&s)?;
    let title = body.and_then(|Json(b)| b.title);
    let created = crate::chat_history::create(&conn, title.as_deref()).map_err(fail)?;
    Ok((StatusCode::CREATED, Json(json!(created))))
}

async fn conversation_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let conn = db(&s)?;
    let Some(doc) = crate::chat_history::get(&conn, &id).map_err(fail)? else {
        return Err((StatusCode::NOT_FOUND, format!("no conversation {id}")));
    };
    Ok(Json(json!(doc)))
}

async fn conversation_rename(State(s): State<AppState>, Path(id): Path<String>, Json(input): Json<ConversationInput>) -> ApiResult {
    let conn = db(&s)?;
    let Some(c) = crate::chat_history::rename(&conn, &id, input.title.as_deref().unwrap_or("")).map_err(fail)? else {
        return Err((StatusCode::NOT_FOUND, format!("no conversation {id}")));
    };
    Ok(Json(json!(c)))
}

async fn conversation_delete(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let conn = db(&s)?;
    if !crate::chat_history::delete(&conn, &id).map_err(fail)? {
        return Err((StatusCode::NOT_FOUND, format!("no conversation {id}")));
    }
    Ok(Json(json!({ "deleted": id })))
}

async fn conversation_message(State(s): State<AppState>, Path(id): Path<String>, Json(m): Json<crate::chat_history::Message>) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let mut conn = db(&s)?;
    let Some(saved) = crate::chat_history::append(&mut conn, &id, &m).map_err(fail)? else {
        return Err((StatusCode::NOT_FOUND, format!("no conversation {id}")));
    };
    Ok((StatusCode::CREATED, Json(json!(saved))))
}

async fn contracts(State(s): State<AppState>) -> ApiResult {
    let rows = portfolio::contracts(&s.kg).map_err(internal)?;
    Ok(Json(json!(rows)))
}

async fn run_scenario(State(s): State<AppState>, Json(req): Json<ScenarioRequest>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    let result = finance::run_scenario(&snap, &req).map_err(fail)?;
    let id = match req.save_as.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            let params = serde_json::to_string(&req.shocks).map_err(internal)?;
            let body = serde_json::to_string(&result).map_err(internal)?;
            let conn = s.db.lock().map_err(internal)?;
            conn.execute(
                "INSERT INTO scenario_runs (name, params_json, result_json) VALUES (?1, ?2, ?3)",
                rusqlite::params![name, params, body],
            )
            .map_err(internal)?;
            Some(conn.last_insert_rowid())
        }
        None => None,
    };
    Ok(Json(json!({ "id": id, "result": result })))
}

async fn list_scenarios(State(s): State<AppState>) -> ApiResult {
    let conn = s.db.lock().map_err(internal)?;
    let mut stmt = conn
        .prepare("SELECT id, name, params_json, created_at FROM scenario_runs WHERE kind = 'scenario' ORDER BY id DESC")
        .map_err(internal)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "shocks": serde_json::from_str::<Value>(&r.get::<_, String>(2)?).unwrap_or(Value::Null),
                "created_at": r.get::<_, String>(3)?,
            }))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    Ok(Json(json!(rows)))
}

async fn get_scenario(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = s.db.lock().map_err(internal)?;
    let row = conn.query_row(
        "SELECT name, result_json, created_at FROM scenario_runs WHERE id = ?1 AND kind = 'scenario'",
        [id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
    );
    match row {
        Ok((name, result, created_at)) => Ok(Json(json!({
            "id": id,
            "name": name,
            "created_at": created_at,
            "result": serde_json::from_str::<Value>(&result).map_err(internal)?,
        }))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Err((StatusCode::NOT_FOUND, format!("no scenario run {id}"))),
        Err(e) => Err(internal(e)),
    }
}

async fn market_series(State(s): State<AppState>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(finance::series_overview(&snap))))
}

async fn currency_exposure(State(s): State<AppState>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::currency_exposure(&snap).map_err(fail)?)))
}

#[derive(Deserialize)]
struct BumpParams {
    /// Size of the index move in percent, default 10
    bump: Option<f64>,
}

async fn commodity_exposure(State(s): State<AppState>, Query(p): Query<BumpParams>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::commodity_sensitivity(&snap, p.bump.unwrap_or(10.0)).map_err(fail)?)))
}

async fn savings(State(s): State<AppState>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::discount_savings(&snap))))
}

#[derive(Deserialize)]
struct ExpiringParams {
    months: Option<u32>,
    /// YYYY-MM-DD, defaults to today
    today: Option<String>,
}

#[derive(Deserialize)]
struct ContractDetailParams {
    iri: String,
}

async fn contract_detail(State(s): State<AppState>, Query(p): Query<ContractDetailParams>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    let detail = questions::contract_detail(&snap, &p.iri, &today()).map_err(fail)?;
    // review reasons come from the rule-inferred graph, same as the listing
    let reasons = portfolio::contracts(&s.kg)
        .map_err(internal)?
        .into_iter()
        .find(|r| r["contract"] == p.iri)
        .and_then(|r| r.get("reasons").cloned())
        .unwrap_or_default();
    let mut v = json!(detail);
    v["review_reasons"] = json!(reasons.split(',').filter(|r| !r.is_empty()).collect::<Vec<_>>());
    Ok(Json(v))
}

async fn expiring(State(s): State<AppState>, Query(p): Query<ExpiringParams>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    let today = p.today.unwrap_or_else(today);
    Ok(Json(json!(questions::expiring(&snap, &today, p.months.unwrap_or(12)).map_err(fail)?)))
}

async fn supplier_risk(State(s): State<AppState>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::supplier_risk(&snap).map_err(fail)?)))
}

#[derive(Deserialize)]
struct LeadTimeParams {
    supplier: String,
    /// Multiplier on the supplier's lead time, default 2
    factor: Option<f64>,
}

async fn lead_time(State(s): State<AppState>, Query(p): Query<LeadTimeParams>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::lead_time_impact(&snap, &p.supplier, p.factor.unwrap_or(2.0)).map_err(fail)?)))
}

async fn single_sourced(State(s): State<AppState>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::single_sourced(&snap))))
}

#[derive(Deserialize)]
struct TraceParams {
    from: Option<String>,
    to: Option<String>,
}

async fn margin_trace(State(s): State<AppState>, Path(model): Path<String>, Query(p): Query<TraceParams>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::margin_trace(&snap, &model, p.from.as_deref(), p.to.as_deref()).map_err(fail)?)))
}

async fn dashboard(State(s): State<AppState>) -> ApiResult {
    let snap = snapshot(&s).map_err(fail)?;
    Ok(Json(json!(questions::dashboard(&snap, &today()).map_err(fail)?)))
}

/// The reply as JSON with the running summary added: the earlier summary compacted together with this exchange.
/// `use_model` is false for a keyword-planner reply, which gets the rule summary without another model call.
async fn reply_json(s: &AppState, req: &ChatRequest, reply: &chat::Reply, use_model: bool) -> Value {
    reply_json_with(s, req, reply, use_model, false).await
}

/// Like `reply_json`; `degraded` marks an answer from the keyword planner because the model call failed, so the web
/// app can offer to try the model again.
async fn reply_json_with(s: &AppState, req: &ChatRequest, reply: &chat::Reply, use_model: bool, degraded: bool) -> Value {
    let previous = req.summary.as_deref().unwrap_or("");
    let backend = if use_model { s.backend.as_deref() } else { None };
    let summary = llm::summarize(backend, &s.llm.model, previous, &req.message, &reply.text).await;
    let mut v = json!(reply);
    v["summary"] = json!(summary);
    if degraded {
        v["degraded"] = json!(true);
    }
    v
}

/// The decision the conversation is working on (its draft, or the decision that became), described for the prompt.
fn decision_context(s: &AppState, req: &ChatRequest, snap: &Snapshot, md: &MarketData) -> Option<String> {
    let conv = req.conversation_id.as_deref()?;
    let conn = s.db.lock().ok()?;
    chat::conversation_decision(&conn, snap, md, conv)
}

async fn chat(State(s): State<AppState>, Json(req): Json<ChatRequest>) -> ApiResult {
    let (snap, md, sd) = sales_ctx(&s).map_err(fail)?;
    if let Some(backend) = &s.backend {
        let decision = decision_context(&s, &req, &snap, &md);
        let cx = llm::Ctx { kg: &s.kg, snap: &snap, md: &md, sd: &sd, db: Some(&s.db), pane: req.context.as_ref(), decision: decision.as_deref(), summary: req.summary.as_deref() };
        match llm::answer(backend, &s.llm, &cx, &req.message, &req.history, &today()).await {
            Ok(reply) => return Ok(Json(reply_json(&s, &req, &reply, true).await)),
            Err(e) => tracing::warn!(error = %format!("{e:#}"), "model call failed, using the rule planner"),
        }
        let mut reply = chat::plan(&s.kg, &snap, &md, &sd, &req.message, &today()).map_err(fail)?;
        reply.text = format!("The language model could not be reached, so this answer comes from keyword matching. {}", reply.text);
        return Ok(Json(reply_json_with(&s, &req, &reply, false, true).await));
    }
    let reply = chat::plan(&s.kg, &snap, &md, &sd, &req.message, &today()).map_err(fail)?;
    Ok(Json(reply_json(&s, &req, &reply, false).await))
}

/// The chat as Server-Sent Events: `text` pieces as the model writes them, `tool` and `blocks` while tools
/// run, then `done` with the whole reply (the same JSON `POST /api/chat` returns). If the model fails
/// part-way, a `reset` clears what was streamed and the rule planner's answer follows in `done`.
async fn chat_stream(State(s): State<AppState>, Json(req): Json<ChatRequest>) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        if let Err(e) = run_chat_stream(&s, &req, &tx).await {
            tracing::error!(error = %format!("{e:#}"), "chat stream failed");
            let _ = tx.send(json!({ "type": "error", "message": e.to_string() }));
        }
    });
    let events = futures_util::stream::unfold(rx, |mut rx| async move {
        let v = rx.recv().await?;
        Some((Ok(SseEvent::default().data(v.to_string())), rx))
    });
    Sse::new(events).keep_alive(KeepAlive::default())
}

async fn run_chat_stream(s: &AppState, req: &ChatRequest, tx: &tokio::sync::mpsc::UnboundedSender<Value>) -> anyhow::Result<()> {
    let (snap, md, sd) = sales_ctx(s)?;
    let today = today();
    let mut note = None;
    if let Some(backend) = &s.backend {
        let decision = decision_context(s, req, &snap, &md);
        let cx = llm::Ctx { kg: &s.kg, snap: &snap, md: &md, sd: &sd, db: Some(&s.db), pane: req.context.as_ref(), decision: decision.as_deref(), summary: req.summary.as_deref() };
        let mut emit = |ev: llm::Event| {
            let v = match ev {
                llm::Event::Text(delta) => json!({ "type": "text", "delta": delta }),
                llm::Event::Tool(name) => json!({ "type": "tool", "name": name }),
                llm::Event::Blocks(blocks) => json!({ "type": "blocks", "blocks": blocks }),
            };
            let _ = tx.send(v);
        };
        match llm::answer_stream(backend, &s.llm, &cx, &req.message, &req.history, &today, &mut emit).await {
            Ok(reply) => {
                // the answer is complete: release the chat now and send the (system-only) summary when it is ready
                let _ = tx.send(json!({ "type": "done", "reply": json!(reply) }));
                let previous = req.summary.as_deref().unwrap_or("");
                let summary = llm::summarize(s.backend.as_deref(), &s.llm.model, previous, &req.message, &reply.text).await;
                let _ = tx.send(json!({ "type": "summary", "summary": summary }));
                return Ok(());
            }
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "model call failed, using the rule planner");
                let _ = tx.send(json!({ "type": "reset" }));
                note = Some("The language model could not be reached, so this answer comes from keyword matching. ");
            }
        }
    }
    let mut reply = chat::plan(&s.kg, &snap, &md, &sd, &req.message, &today)?;
    if let Some(n) = note {
        reply.text = format!("{n}{}", reply.text);
    }
    let _ = tx.send(json!({ "type": "done", "reply": reply_json_with(s, req, &reply, false, note.is_some()).await }));
    Ok(())
}

async fn chat_status(State(s): State<AppState>) -> Json<Value> {
    let llm = s.backend.is_some();
    Json(json!({
        "planner": if llm { "llm" } else { "rules" },
        "llm": llm,
        "llm_model": s.llm.model,
        "llm_base_url": s.llm.base_url,
        "suggestions": chat::SUGGESTIONS,
    }))
}

async fn chat_tools() -> Json<Value> {
    Json(json!(chat::tools()))
}

async fn chat_tool(State(s): State<AppState>, Path(name): Path<String>, Json(args): Json<Value>) -> ApiResult {
    let (snap, md, sd) = sales_ctx(&s).map_err(fail)?;
    let conn = s.db.lock().map_err(internal)?;
    Ok(Json(json!(chat::call_tool_with(Some(&conn), &s.kg, &snap, &md, &sd, &name, &args, &today()).map_err(fail)?)))
}

#[derive(Deserialize)]
struct SubsidyParams {
    /// Market name or IRI, default Germany
    market: Option<String>,
    elasticity: Option<f64>,
}

async fn subsidy(State(s): State<AppState>, Query(p): Query<SubsidyParams>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    let r = market::subsidy_removal(&snap, &md, p.market.as_deref().unwrap_or("Germany"), p.elasticity.unwrap_or(market::DEFAULT_SUBSIDY_ELASTICITY));
    Ok(Json(json!(r.map_err(fail)?)))
}

#[derive(Deserialize)]
struct Co2Params {
    /// Percent the target is lowered by, default 10
    tighten: Option<f64>,
}

async fn co2(State(s): State<AppState>, Query(p): Query<Co2Params>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    Ok(Json(json!(market::co2_fleet(&snap, &md, p.tighten.unwrap_or(10.0)).map_err(fail)?)))
}

#[derive(Deserialize)]
struct CompetitorParams {
    competitor: Option<String>,
    cut: Option<f64>,
    elasticity: Option<f64>,
}

async fn competitor(State(s): State<AppState>, Query(p): Query<CompetitorParams>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    let r = market::competitor_cut(&snap, &md, p.competitor.as_deref(), p.cut.unwrap_or(10.0), p.elasticity.unwrap_or(market::DEFAULT_CROSS_ELASTICITY));
    Ok(Json(json!(r.map_err(fail)?)))
}

async fn sites(State(s): State<AppState>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    Ok(Json(json!(market::site_dependency(&snap, &md))))
}

#[derive(Deserialize)]
struct MixParams {
    /// Percent of combustion cars moved to electric, default 10
    shift: Option<f64>,
}

async fn mix(State(s): State<AppState>, Query(p): Query<MixParams>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    Ok(Json(json!(market::mix_analysis(&snap, &md, p.shift.unwrap_or(10.0)).map_err(fail)?)))
}

/// Reference lists for the Markets and regulation page: markets, competitors and the regulations in force.
async fn strategy_markets(State(s): State<AppState>) -> ApiResult {
    let (_, md) = market_data(&s).map_err(fail)?;
    Ok(Json(json!({
        "markets": md.markets.values().collect::<Vec<_>>(),
        "subsidies": md.subsidies,
        "co2": md.co2,
        "competitors": md.rivals.values().map(|r| r.competitor.clone()).collect::<std::collections::BTreeSet<_>>(),
    })))
}

#[derive(Deserialize)]
struct LeadParams {
    floor: Option<f64>,
    buffer: Option<f64>,
    months: Option<u32>,
}

async fn sales_leads(State(s): State<AppState>, Query(p): Query<LeadParams>) -> ApiResult {
    let (snap, md, _) = sales_ctx(&s).map_err(fail)?;
    Ok(Json(json!(sales::lead_pressure(&snap, &md, p.floor.unwrap_or(15.0), p.buffer.unwrap_or(1.0), p.months.unwrap_or(6)).map_err(fail)?)))
}

#[derive(Deserialize)]
struct CampaignParams {
    threshold: Option<f64>,
}

async fn sales_campaigns(State(s): State<AppState>, Query(p): Query<CampaignParams>) -> ApiResult {
    let (snap, _, sd) = sales_ctx(&s).map_err(fail)?;
    Ok(Json(json!(sales::campaign_capacity(&snap, &sd, p.threshold.unwrap_or(95.0)).map_err(fail)?)))
}

#[derive(Deserialize)]
struct FinancingParams {
    model: Option<String>,
    market: Option<String>,
}

async fn sales_financing(State(s): State<AppState>, Query(p): Query<FinancingParams>) -> ApiResult {
    let (snap, md, sd) = sales_ctx(&s).map_err(fail)?;
    let r = sales::financing_comparison(&snap, &md, &sd, p.model.as_deref().unwrap_or("Taycan"), p.market.as_deref().unwrap_or("Czech Republic"));
    Ok(Json(json!(r.map_err(fail)?)))
}

async fn run_combined(State(s): State<AppState>, Json(req): Json<CombinedRequest>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    let result = combined::run_combined(&snap, &md, &req).map_err(fail)?;
    let id = match req.save_as.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            let params = serde_json::to_string(&req).map_err(internal)?;
            let body = serde_json::to_string(&result).map_err(internal)?;
            let conn = s.db.lock().map_err(internal)?;
            conn.execute(
                "INSERT INTO scenario_runs (name, params_json, result_json, kind) VALUES (?1, ?2, ?3, 'combined')",
                rusqlite::params![name, params, body],
            )
            .map_err(internal)?;
            Some(conn.last_insert_rowid())
        }
        None => None,
    };
    Ok(Json(json!({ "id": id, "result": result })))
}

async fn list_combined(State(s): State<AppState>) -> ApiResult {
    let conn = s.db.lock().map_err(internal)?;
    let mut stmt = conn
        .prepare("SELECT id, name, params_json, result_json, created_at FROM scenario_runs WHERE kind = 'combined' ORDER BY id DESC")
        .map_err(internal)?;
    let rows = stmt
        .query_map([], |r| {
            let result: Value = serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or(Value::Null);
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "request": serde_json::from_str::<Value>(&r.get::<_, String>(2)?).unwrap_or(Value::Null),
                "totals": result.get("totals").cloned().unwrap_or(Value::Null),
                "created_at": r.get::<_, String>(4)?,
            }))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    Ok(Json(json!(rows)))
}

async fn get_combined(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = s.db.lock().map_err(internal)?;
    let row = conn.query_row(
        "SELECT name, params_json, result_json, created_at FROM scenario_runs WHERE id = ?1 AND kind = 'combined'",
        [id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
    );
    match row {
        Ok((name, params, result, created_at)) => Ok(Json(json!({
            "id": id,
            "name": name,
            "created_at": created_at,
            "request": serde_json::from_str::<Value>(&params).map_err(internal)?,
            "result": serde_json::from_str::<Value>(&result).map_err(internal)?,
        }))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Err((StatusCode::NOT_FOUND, format!("no combined run {id}"))),
        Err(e) => Err(internal(e)),
    }
}

async fn graph_explain(State(s): State<AppState>, Json(req): Json<ExplainRequest>) -> ApiResult {
    Ok(Json(json!(graph::explain(&s.kg, &req).map_err(fail)?)))
}

#[derive(Deserialize)]
struct EntityParams {
    q: Option<String>,
    limit: Option<usize>,
}

async fn graph_entities(State(s): State<AppState>, Query(p): Query<EntityParams>) -> ApiResult {
    let index = graph::GraphIndex::build(&s.kg).map_err(fail)?;
    Ok(Json(json!(index.entities(p.q.as_deref().unwrap_or(""), p.limit.unwrap_or(20)))))
}

// ---------------------------------------------------------------- decision support builder

fn not_found(what: &str, id: i64) -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, format!("no {what} {id}"))
}

fn db(s: &AppState) -> Result<std::sync::MutexGuard<'_, rusqlite::Connection>, (StatusCode, String)> {
    s.db.lock().map_err(internal)
}

#[derive(Deserialize)]
struct DraftQuery {
    conversation_id: String,
}

#[derive(Deserialize)]
struct DraftCreate {
    conversation_id: Option<String>,
    #[serde(default)]
    data: Option<Value>,
}

#[derive(Deserialize)]
struct DraftPut {
    data: Option<Value>,
    scenario_id: Option<i64>,
}

/// The draft a conversation is working on, or null.
async fn dss_draft_find(State(s): State<AppState>, Query(q): Query<DraftQuery>) -> ApiResult {
    let conn = db(&s)?;
    Ok(Json(json!(dss::drafts::for_conversation(&conn, &q.conversation_id).map_err(fail)?)))
}

async fn dss_draft_create(State(s): State<AppState>, Json(req): Json<DraftCreate>) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let conn = db(&s)?;
    let d = dss::drafts::create(&conn, req.conversation_id.as_deref(), &req.data.unwrap_or_else(|| json!({}))).map_err(fail)?;
    Ok((StatusCode::CREATED, Json(json!(d))))
}

async fn dss_draft_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = db(&s)?;
    Ok(Json(json!(dss::drafts::get(&conn, id).map_err(fail)?.ok_or_else(|| not_found("draft", id))?)))
}

async fn dss_draft_put(State(s): State<AppState>, Path(id): Path<i64>, Json(req): Json<DraftPut>) -> ApiResult {
    let conn = db(&s)?;
    Ok(Json(json!(dss::drafts::put(&conn, id, req.data.as_ref(), req.scenario_id).map_err(fail)?.ok_or_else(|| not_found("draft", id))?)))
}

async fn dss_kinds() -> ApiResult {
    Ok(Json(json!(dss::resources::kinds())))
}

async fn dss_catalogue(State(s): State<AppState>, Path(kind): Path<String>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    Ok(Json(json!(dss::service::catalogue(&kind, &snap, &md).map_err(fail)?)))
}

#[derive(Deserialize)]
struct PreviewRequest {
    spec: dss::DssSpec,
    #[serde(default)]
    judgments: Vec<dss::Judgment>,
}

async fn dss_preview(Json(req): Json<PreviewRequest>) -> ApiResult {
    Ok(Json(json!(dss::service::preview(&req.spec, &req.judgments).map_err(fail)?)))
}

async fn dss_list(State(s): State<AppState>) -> ApiResult {
    let conn = db(&s)?;
    Ok(Json(json!(dss::store::list(&conn).map_err(fail)?)))
}

async fn dss_create(State(s): State<AppState>, Json(req): Json<dss::service::CreateRequest>) -> ApiResult {
    let (snap, md) = market_data(&s).map_err(fail)?;
    let conn = db(&s)?;
    let id = dss::service::create(&conn, &snap, &md, req).map_err(fail)?;
    let sc = dss::store::get(&conn, id).map_err(fail)?.ok_or_else(|| not_found("scenario", id))?;
    Ok(Json(json!(sc)))
}

async fn dss_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = db(&s)?;
    let sc = dss::store::get(&conn, id).map_err(fail)?.ok_or_else(|| not_found("scenario", id))?;
    Ok(Json(json!(sc)))
}

async fn dss_update(State(s): State<AppState>, Path(id): Path<i64>, Json(patch): Json<dss::store::ScenarioPatch>) -> ApiResult {
    let conn = db(&s)?;
    if !dss::store::update(&conn, id, &patch).map_err(fail)? {
        return Err(not_found("scenario", id));
    }
    let sc = dss::store::get(&conn, id).map_err(fail)?.ok_or_else(|| not_found("scenario", id))?;
    Ok(Json(json!(sc)))
}

async fn dss_delete(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = db(&s)?;
    if !dss::store::delete(&conn, id).map_err(fail)? {
        return Err(not_found("scenario", id));
    }
    Ok(Json(json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct JudgmentsBody {
    judgments: Vec<dss::Judgment>,
}

async fn dss_put_judgments(State(s): State<AppState>, Path(id): Path<i64>, Json(body): Json<JudgmentsBody>) -> ApiResult {
    let conn = db(&s)?;
    if dss::store::get(&conn, id).map_err(fail)?.is_none() {
        return Err(not_found("scenario", id));
    }
    dss::store::put_judgments(&conn, id, &body.judgments).map_err(fail)?;
    let sc = dss::store::get(&conn, id).map_err(fail)?.ok_or_else(|| not_found("scenario", id))?;
    Ok(Json(json!(sc.judgments)))
}

#[derive(Deserialize)]
struct JudgmentKey {
    scope: String,
    i: String,
    j: String,
}

async fn dss_delete_judgment(State(s): State<AppState>, Path(id): Path<i64>, Query(k): Query<JudgmentKey>) -> ApiResult {
    let conn = db(&s)?;
    let gone = dss::store::delete_judgment(&conn, id, &k.scope, &k.i, &k.j).map_err(fail)?;
    Ok(Json(json!({ "deleted": gone })))
}

#[derive(Deserialize, Default)]
struct RunBody {
    label: Option<String>,
    /// Criterion ids to calculate on. Left out, every criterion is used.
    criteria: Option<Vec<String>>,
}

async fn dss_run(State(s): State<AppState>, Path(id): Path<i64>, body: Option<Json<RunBody>>) -> ApiResult {
    let conn = db(&s)?;
    if dss::store::get(&conn, id).map_err(fail)?.is_none() {
        return Err(not_found("scenario", id));
    }
    let b = body.map(|Json(b)| b).unwrap_or_default();
    Ok(Json(json!(dss::store::run(&conn, id, b.label.as_deref(), b.criteria.as_deref()).map_err(fail)?)))
}

async fn dss_runs(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = db(&s)?;
    Ok(Json(json!(dss::store::runs(&conn, id).map_err(fail)?)))
}

async fn dss_get_run(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = db(&s)?;
    let r = dss::store::get_run(&conn, id).map_err(fail)?.ok_or_else(|| not_found("run", id))?;
    Ok(Json(json!(r)))
}

#[derive(Deserialize)]
struct FinalBody {
    #[serde(default = "yes")]
    is_final: bool,
}

fn yes() -> bool {
    true
}

async fn dss_mark_final(State(s): State<AppState>, Path(id): Path<i64>, body: Option<Json<FinalBody>>) -> ApiResult {
    let conn = db(&s)?;
    let is_final = body.map_or(true, |Json(b)| b.is_final);
    if !dss::store::mark_final(&conn, id, is_final).map_err(fail)? {
        return Err(not_found("run", id));
    }
    Ok(Json(json!({ "id": id, "is_final": is_final })))
}

// AI assist: proposals only. Each call falls back to a data-driven answer when no model is set up.

async fn dss_ai_status(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "enabled": s.backend.is_some(), "model": s.llm.model }))
}

#[derive(Deserialize)]
struct SuggestBody {
    goal: String,
    resource_kind: String,
}

async fn dss_ai_suggest(State(s): State<AppState>, Json(b): Json<SuggestBody>) -> ApiResult {
    let cat = {
        let (snap, md) = market_data(&s).map_err(fail)?;
        dss::resources::catalogue(&b.resource_kind, &snap, &md).map_err(fail)?
    };
    let out = dss::ai::suggest(s.backend.as_deref(), &s.llm.model, &b.goal, &cat).await.map_err(fail)?;
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
struct JudgeBody {
    scenario_id: i64,
    scope: String,
}

async fn dss_ai_judge(State(s): State<AppState>, Json(b): Json<JudgeBody>) -> ApiResult {
    let sc = {
        let conn = db(&s)?;
        dss::store::get(&conn, b.scenario_id).map_err(fail)?.ok_or_else(|| not_found("scenario", b.scenario_id))?
    };
    let out = dss::ai::judge(s.backend.as_deref(), &s.llm.model, &sc.goal, &sc.spec, &b.scope).await.map_err(fail)?;
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
struct ExplainBody {
    run_id: i64,
}

async fn dss_ai_explain(State(s): State<AppState>, Json(b): Json<ExplainBody>) -> ApiResult {
    let (run, goal) = {
        let conn = db(&s)?;
        let run = dss::store::get_run(&conn, b.run_id).map_err(fail)?.ok_or_else(|| not_found("run", b.run_id))?;
        let goal = dss::store::get(&conn, run.scenario_id).map_err(fail)?.map(|sc| sc.goal).unwrap_or_default();
        (run, goal)
    };
    let out = dss::ai::explain(s.backend.as_deref(), &s.llm.model, &goal, &run.spec, &run.result).await.map_err(fail)?;
    Ok(Json(json!(out)))
}
