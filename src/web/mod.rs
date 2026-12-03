mod actions;
mod auth;
mod background;
pub(crate) use background::{close_panel, worker};
pub(crate) mod jobs;

use crate::{acquire, activity, catalog, monitor, Cli};
use anyhow::{Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{self, IsTerminal},
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::watch;

struct Paths {
    source: PathBuf,
    output: PathBuf,
}
struct App {
    port: u16,
    paths: Paths,
    login: auth::Login,
    access: Mutex<auth::Access>,
    jobs: Mutex<jobs::Jobs>,
    journal: activity::Journal,
    stop: watch::Sender<bool>,
}
type Shared = Arc<App>;
type Failure = (StatusCode, Json<Value>);
fn error(status: StatusCode, text: impl ToString) -> Failure {
    (status, Json(json!({"error":text.to_string()})))
}
fn token(h: &HeaderMap) -> &str {
    h.get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
}

async fn guard(State(app): State<Shared>, req: Request, next: Next) -> Response {
    if *app.stop.borrow() {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Closing the web panel.").into_response();
    }
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let valid_host = ["localhost", "127.0.0.1"]
        .iter()
        .any(|h| host == format!("{h}:{}", app.port) || (app.port == 80 && host == *h));
    if !valid_host {
        return error(StatusCode::FORBIDDEN, "Invalid address.").into_response();
    }
    if req.method() == Method::POST {
        let origin = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        if origin != Some(format!("http://{host}").as_str()) {
            return error(StatusCode::FORBIDDEN, "Send the request from the panel.")
                .into_response();
        }
    }
    if req.uri().path().starts_with("/api/")
        && req.uri().path() != "/api/login"
        && !app.access.lock().unwrap().valid(token(req.headers()))
    {
        return error(StatusCode::UNAUTHORIZED, "Sign in.").into_response();
    }
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("content-security-policy",HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
    res
}
#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}
async fn login(
    State(app): State<Shared>,
    Json(c): Json<Credentials>,
) -> Result<Json<Value>, Failure> {
    if !app.access.lock().unwrap().allow_attempt() {
        return Err(error(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many attempts. Try again in one minute.",
        ));
    }
    let auth = app.clone();
    let valid = tokio::task::spawn_blocking(move || auth.login.accepts(&c.username, &c.password))
        .await
        .unwrap_or(false);
    if !valid {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "Incorrect username or password.",
        ));
    }
    let token = app
        .access
        .lock()
        .unwrap()
        .issue()
        .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({"token":token})))
}
// Filesystem, sqlite and systemd reads must not block HTTP login or job controls.
async fn read<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, Failure> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map_err(|e| error(StatusCode::BAD_REQUEST, e))
}
async fn state(State(app): State<Shared>) -> Result<Json<Value>, Failure> {
    read(move || {
        let engines:Vec<_>=catalog::ENGINES.iter().map(|e| {
            json!({"id":e.id, "unit":e.unit, "needs":e.prerequisites,
                "local":catalog::source_entry(&app.paths.source,e).1 == catalog::SourceState::Available})
        }).collect();
        let (inventory, inventory_error)=match monitor::packages(&app.paths.output) {
            Ok(rows)=>(rows,None),
            Err(err)=>(Vec::new(),Some(err.to_string())),
        };
        let paths:Vec<_>=inventory.iter().map(|r|&r["path"]).collect();
        Ok(Json(json!({
            "engines":engines, "packages":paths, "inventory":inventory, "inventory_error":inventory_error,
            "platform":std::env::consts::OS, "guides":monitor::GUIDES, "source":app.paths.source, "output":app.paths.output,
            "version":env!("SENTRAUP_VERSION"), "user":app.login.name, "uid":unsafe{libc::getuid()}
        })))
    }).await
}
async fn overview(State(app): State<Shared>) -> Result<Json<Value>, Failure> {
    read(move || monitor::overview(&app.journal).map(Json)).await
}
#[derive(Deserialize)]
struct OperationQuery {
    #[serde(default)]
    admin: bool,
    id: Option<i64>,
    before: Option<i64>,
}
async fn operations(
    State(app): State<Shared>,
    Json(q): Json<OperationQuery>,
) -> Result<Json<Value>, Failure> {
    read(move || {
        Ok(Json(match q.id {
            Some(id) => activity::detail(&app.journal, id)?,
            None => json!(app.journal.operations(None, q.before)?),
        }))
    })
    .await
}
async fn logs(
    State(app): State<Shared>,
    Json(q): Json<OperationQuery>,
) -> Result<Json<Value>, Failure> {
    read(move || {
        crate::logs::read(
            &app.journal,
            q.id.ok_or_else(|| anyhow::anyhow!("Select an operation"))?,
            q.admin,
            true,
        )
        .map(Json)
    })
    .await
}
async fn events(
    State(app): State<Shared>,
    Json(f): Json<activity::Filter>,
) -> Result<Json<Vec<activity::Event>>, Failure> {
    read(move || app.journal.events(&f, false).map(Json)).await
}
#[derive(Deserialize)]
struct ExportQuery {
    format: String,
    #[serde(flatten)]
    filter: activity::Filter,
}
async fn export(State(app): State<Shared>, Json(q): Json<ExportQuery>) -> Result<String, Failure> {
    read(move || activity::export(&app.journal.events(&q.filter, true)?, &q.format)).await
}
#[derive(Deserialize)]
struct BrowseQuery {
    path: PathBuf,
    #[serde(default)]
    offset: usize,
}
async fn browse(Json(q): Json<BrowseQuery>) -> Result<Json<Value>, Failure> {
    read(move || monitor::browse(&q.path, q.offset).map(Json)).await
}
async fn report(State(app): State<Shared>) -> Json<jobs::Report> {
    Json(app.jobs.lock().unwrap().report())
}
async fn start(
    State(app): State<Shared>,
    Json(form): Json<actions::Form>,
) -> Result<StatusCode, Failure> {
    app.jobs
        .lock()
        .unwrap()
        .start(form, &app.paths, &app.journal, &app.login.name)
        .map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    Ok(StatusCode::ACCEPTED)
}
#[derive(Deserialize)]
struct Answer {
    id: u64,
    number: u64,
    answer: String,
}
#[derive(Deserialize)]
struct JobId {
    id: u64,
}
async fn answer(State(app): State<Shared>, Json(a): Json<Answer>) -> Result<StatusCode, Failure> {
    app.jobs
        .lock()
        .unwrap()
        .answer(a.id, a.number, &a.answer)
        .map_err(|e| error(StatusCode::CONFLICT, e))?;
    Ok(StatusCode::NO_CONTENT)
}
async fn cancel(State(app): State<Shared>, Json(j): Json<JobId>) -> Result<StatusCode, Failure> {
    app.jobs
        .lock()
        .unwrap()
        .cancel(j.id)
        .map_err(|e| error(StatusCode::CONFLICT, e))?;
    Ok(StatusCode::NO_CONTENT)
}
async fn logout(State(app): State<Shared>, h: HeaderMap) -> StatusCode {
    app.access.lock().unwrap().revoke(token(&h));
    StatusCode::NO_CONTENT
}
async fn close(State(app): State<Shared>) -> StatusCode {
    app.stop.send_replace(true);
    StatusCode::NO_CONTENT
}

fn routes(app: Shared) -> Router {
    Router::new()
        .route("/", get(|| async { Html(include_str!("index.html")) }))
        .route(
            "/app.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("app.css"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("app.js"),
                )
            }),
        )
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .route("/api/login", post(login))
        .route("/api/state", get(state))
        .route("/api/overview", get(overview))
        .route("/api/operations", post(operations))
        .route("/api/logs", post(logs))
        .route("/api/activity", post(events))
        .route("/api/export", post(export))
        .route("/api/browse", post(browse))
        .route(
            "/sentraup-black.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("sentraup-black.svg"),
                )
            }),
        )
        .route(
            "/sentraup-white.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("sentraup-white.svg"),
                )
            }),
        )
        .route(
            "/views.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("views.js"),
                )
            }),
        )
        .route("/api/job", get(report).post(start))
        .route("/api/answer", post(answer))
        .route("/api/cancel", post(cancel))
        .route("/api/logout", post(logout))
        .route("/api/close", post(close))
        .route(
            "/api/license",
            get(|| async { include_str!("../../LICENSE") }),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}
fn input(prompt: &str) -> Result<String> {
    acquire::ask(prompt)?.context("Web panel startup cancelled.")
}
fn password(prompt: &str) -> Result<String> {
    if io::stdin().is_terminal() {
        Ok(rpassword::prompt_password(prompt)?)
    } else {
        input(prompt)
    }
}
pub(crate) fn open(cli: &Cli) -> Result<()> {
    if let Some(port) = background::active_port()? {
        background::PanelAddress::Existing(port).show();
        return Ok(());
    }
    let listener = loop {
        let port = input("Web port [8080, or 0 to select automatically]:")?;
        let parsed = if port.is_empty() {
            Ok(8080)
        } else {
            port.parse::<u16>()
        };
        match parsed {
            Ok(port) => match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
                Ok(l) => break l,
                Err(e) => eprintln!("Could not open port: {e}"),
            },
            Err(_) => eprintln!("Enter a port between 0 and 65535."),
        }
    };
    let name = loop {
        let value = input("Web username:")?;
        if !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control) {
            break value;
        }
        eprintln!("Enter a username of 1–64 characters.");
    };
    let login = loop {
        let p = password("Web password (at least 8 characters): ")?;
        if p.chars().count() < 8 || p.len() > 1024 {
            eprintln!("Enter a password of at least 8 characters.");
            continue;
        }
        if p != password("Enter the web password again: ")? {
            eprintln!("Passwords do not match.");
            continue;
        }
        break auth::Login::new(name, &p)?;
    };
    background::launch(cli, listener, &login)?.show();
    Ok(())
}

async fn serve(listener: tokio::net::TcpListener, app: Shared, mut stopped: watch::Receiver<bool>) {
    let mut deadline = stopped.clone();
    let server = axum::serve(listener, routes(app)).with_graceful_shutdown(async move {
        let _ = stopped.wait_for(|stop| *stop).await;
    });
    // Permit the close response to flush, but a slow HTTP peer cannot hold the port open.
    tokio::select! {
        result = std::future::IntoFuture::into_future(server) => {
            if let Err(e) = result { eprintln!("Web: {e}"); }
        }
        _ = async {
            let _ = deadline.wait_for(|stop| *stop).await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        } => {}
    }
}
