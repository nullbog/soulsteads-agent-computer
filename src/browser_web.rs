//! Owner-only, loopback view of the same managed Chromium used by MCP.
use crate::{Result, mcp::BrowserState};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    fs::{File, OpenOptions},
    io::{Read, Write as _},
    os::unix::fs::OpenOptionsExt,
    sync::Arc,
};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    sync::{Mutex, Semaphore},
    task::JoinHandle,
};

#[derive(Clone)]
struct Viewer {
    browser: Arc<Mutex<BrowserState>>,
    slot: Arc<Semaphore>,
    authority: String,
    origin: String,
    key: Arc<[u8]>,
}

pub(super) struct RunningViewer(JoinHandle<()>);
impl Drop for RunningViewer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) async fn start(
    path: &str,
    browser: Arc<Mutex<BrowserState>>,
    slot: Arc<Semaphore>,
) -> Result<RunningViewer> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("could not bind local browser viewer: {e}"))?;
    let authority = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .to_string();
    let origin = format!("http://{authority}");
    let mut random = [0; 32];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut random))
        .map_err(|e| format!("could not generate viewer key: {e}"))?;
    let mut key = String::with_capacity(64);
    for byte in random {
        write!(&mut key, "{byte:02x}").expect("writing to String");
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("could not create new private browser key file: {e}"))?;
    writeln!(file, "{key}")
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("could not save browser key: {e}"))?;
    let state = Viewer {
        browser,
        slot,
        authority,
        origin: origin.clone(),
        key: key.into_bytes().into(),
    };
    let app = Router::new()
        .route("/", get(index))
        .route("/viewer.css", get(styles))
        .route("/viewer.js", get(script))
        .route("/api", post(api))
        .layer(DefaultBodyLimit::max(8192))
        .with_state(state);
    eprintln!("Agent Computer Browser: {origin}/ (access key in the private key file)");
    Ok(RunningViewer(tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            eprintln!("agent-computer: browser viewer stopped: {error}");
        }
    })))
}

fn authorized_host(state: &Viewer, headers: &HeaderMap) -> bool {
    headers.get(header::HOST).and_then(|h| h.to_str().ok()) == Some(state.authority.as_str())
}

fn protected(mut response: Response) -> Response {
    let h = response.headers_mut();
    for (name, value) in [
        ("cache-control", "no-store"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        ),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        h.insert(name, HeaderValue::from_static(value));
    }
    response
}

async fn index(State(s): State<Viewer>, h: HeaderMap) -> Response {
    if !authorized_host(&s, &h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    protected(Html(include_str!("web/browser.html")).into_response())
}
async fn styles(State(s): State<Viewer>, h: HeaderMap) -> Response {
    if !authorized_host(&s, &h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    protected(
        (
            [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
            include_str!("web/browser.css"),
        )
            .into_response(),
    )
}
async fn script(State(s): State<Viewer>, h: HeaderMap) -> Response {
    if !authorized_host(&s, &h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    protected(
        (
            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
            include_str!("web/browser.js"),
        )
            .into_response(),
    )
}
fn reply(status: StatusCode, body: Value) -> Response {
    protected((status, Json(body)).into_response())
}

async fn api(State(s): State<Viewer>, h: HeaderMap, Json(action): Json<Value>) -> Response {
    if !authorized_host(&s, &h)
        || h.get(header::ORIGIN).and_then(|h| h.to_str().ok()) != Some(s.origin.as_str())
        || !h
            .get(header::AUTHORIZATION)
            .and_then(|h| h.as_bytes().strip_prefix(b"Bearer "))
            .is_some_and(|key| key.len() == s.key.len() && bool::from(key.ct_eq(&s.key)))
    {
        return reply(
            StatusCode::FORBIDDEN,
            json!({"error":"Viewer access denied"}),
        );
    }
    let Ok(_permit) = s.slot.try_acquire() else {
        return reply(StatusCode::CONFLICT, json!({"error":"Browser busy"}));
    };
    let Ok(mut state) = s.browser.try_lock() else {
        return reply(StatusCode::CONFLICT, json!({"error":"Browser busy"}));
    };
    match operate(&mut state, &action).await {
        Ok(result) => reply(StatusCode::OK, result),
        Err(error) => reply(StatusCode::CONFLICT, json!({"error":error})),
    }
}

async fn operate(state: &mut BrowserState, action: &Value) -> Result<Value> {
    match action["op"].as_str() {
        Some("frame") => {
            let controlled = state.manual_epoch.is_some();
            if let Some(browser) = state.live.as_mut() {
                let tab = browser.list_tabs()?["active_tab"].clone();
                let png = browser.screenshot().await?;
                Ok(json!({"png":png,"tab":tab,"manual":controlled,"epoch":state.epoch}))
            } else {
                Ok(json!({"png":null,"manual":controlled,"epoch":state.epoch}))
            }
        }
        Some("take") => {
            let browser = state.live.as_ref().ok_or("No browser open")?;
            browser.list_tabs()?;
            // Rotate even after reconnect, so input from older controls cannot apply.
            let epoch = bump_epoch(state)?;
            state.manual_epoch = Some(epoch);
            Ok(json!({"epoch":epoch}))
        }
        Some("return") => {
            require_control(state, action)?;
            bump_epoch(state)?;
            state.manual_epoch = None;
            Ok(json!({"manual":false}))
        }
        Some(op @ ("click" | "type" | "key" | "scroll")) => {
            require_control(state, action)?;
            let browser = state.live.as_mut().ok_or("Browser closed")?;
            let tab = browser.list_tabs()?["active_tab"]
                .as_u64()
                .ok_or("No active tab")?;
            if action["tab"].as_u64() != Some(tab) {
                return Err("The active tab changed; wait for the next view".into());
            }
            match op {
                "click" => {
                    browser
                        .click(
                            action["x"].as_u64().ok_or("Invalid click")?,
                            action["y"].as_u64().ok_or("Invalid click")?,
                        )
                        .await
                }
                "type" => {
                    browser
                        .type_text(action["text"].as_str().ok_or("Invalid text")?)
                        .await
                }
                "key" => {
                    browser
                        .press_key(action["key"].as_str().ok_or("Invalid key")?)
                        .await
                }
                "scroll" => {
                    browser
                        .scroll(action["delta_y"].as_i64().ok_or("Invalid scroll")?)
                        .await
                }
                _ => unreachable!(),
            }
        }
        _ => Err("Unknown browser action".into()),
    }
}

fn bump_epoch(state: &mut BrowserState) -> Result<u64> {
    // Accept only epoch values browsers can represent exactly as JS numbers.
    if state.epoch >= (1 << 53) - 1 {
        return Err("Control counter exhausted; restart the viewer".into());
    }
    state.epoch += 1;
    Ok(state.epoch)
}
fn require_control(state: &BrowserState, action: &Value) -> Result<()> {
    match state.manual_epoch {
        Some(epoch) if action["epoch"].as_u64() == Some(epoch) => Ok(()),
        _ => Err("Take control before sending input or returning the browser".into()),
    }
}
