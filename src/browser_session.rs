//! One offline, workspace-bound Chromium session over a private DevTools pipe.
use super::{Result, Workspace, browser};
use serde_json::{Value, json};
use std::{collections::BTreeMap, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::{Instant, sleep, timeout},
};

const MAX_FRAME: u64 = 2 * 1024 * 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(8);
const WIDTH: u64 = 1024;
const HEIGHT: u64 = 768;
const MAX_TABS: usize = 4;

struct Tab {
    target: String,
    session: String,
}

pub(super) struct Browser {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    sequence: u64,
    tabs: BTreeMap<u64, Tab>,
    active: Option<u64>,
    next_tab: u64,
    healthy: bool,
}

impl Browser {
    pub(super) async fn open(workspace: &Workspace, profile: &str, file: &str) -> Result<Self> {
        let profile = browser::profile_path(profile)?;
        browser::local_file(file)?;
        let w = workspace.clone();
        let running = tokio::task::spawn_blocking(move || w.running())
            .await
            .map_err(|_| "workspace status check interrupted")??;
        if !running {
            return Err("start the assigned workspace before opening Chromium".into());
        }

        // Chromium reads CDP on fd 3 and replies on fd 4. Keep regular browser
        // stdout separate. The shell program is constant and user data is argv.
        // No network port, credentials, host browser, or sandbox-disabling flag.
        let exec = workspace.runtime.command()?;
        let mut child = Command::from(exec)
            .args([
                "exec",
                "-i",
                "--user=1000:1000",
                "--workdir=/workspace",
                &workspace.container,
                "/bin/sh",
                "-c",
                r#"exec "$@" 3<&0 4>&1 1>&2"#,
                "agent-computer-browser",
                browser::CHROMIUM,
                "--headless",
                "--no-first-run",
                "--remote-debugging-pipe",
                &profile,
                "about:blank",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("could not launch Chromium in the workspace: {e}"))?;
        let input = child
            .stdin
            .take()
            .ok_or("browser input pipe is unavailable")?;
        let output = BufReader::new(
            child
                .stdout
                .take()
                .ok_or("browser output pipe is unavailable")?,
        );
        let mut session = Self {
            child,
            input,
            output,
            sequence: 0,
            tabs: BTreeMap::new(),
            active: None,
            next_tab: 1,
            healthy: true,
        };
        session.open_tab(file).await?;
        Ok(session)
    }

    pub(super) fn list_tabs(&self) -> Result<Value> {
        if !self.healthy {
            return Err(
                "browser tab state is uncertain; close this browser before continuing".into(),
            );
        }
        Ok(json!({"active_tab":self.active, "tabs":self.tabs.keys().collect::<Vec<_>>() }))
    }

    pub(super) async fn open_tab(&mut self, file: &str) -> Result<Value> {
        browser::local_file(file)?;
        if self.tabs.len() >= MAX_TABS {
            return Err("browser has the maximum of four managed tabs".into());
        }
        let id = self.next_tab;
        self.next_tab = id.checked_add(1).ok_or("no browser tab IDs remain")?;
        let previous = self.active;
        let target = self
            .call("Target.createTarget", json!({"url":"about:blank"}), false)
            .await?;
        let Some(target) = target["targetId"].as_str().map(str::to_owned) else {
            self.healthy = false;
            return Err("Chromium did not return a target".into());
        };
        let opened = self.attach_tab(id, &target, file).await;
        if opened.is_err() {
            self.tabs.remove(&id);
            self.active = previous;
            if !self.close_target(&target).await.unwrap_or(false) {
                self.healthy = false;
            } else if let Some(previous) = previous {
                // Opening a new tab can change Chromium's focus even when it fails.
                if self.select_tab(previous).await.is_err() {
                    self.healthy = false;
                }
            }
        }
        opened
    }

    async fn attach_tab(&mut self, id: u64, target: &str, file: &str) -> Result<Value> {
        let attached = self
            .call(
                "Target.attachToTarget",
                json!({"targetId":target,"flatten":true}),
                false,
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("Chromium did not attach to the page")?
            .to_owned();
        self.tabs.insert(
            id,
            Tab {
                target: target.to_owned(),
                session,
            },
        );
        self.select_tab(id).await?;
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width":WIDTH,"height":HEIGHT,"deviceScaleFactor":1,"mobile":false}),
            true,
        )
        .await?;
        let result = self.navigate(file).await?;
        Ok(json!({"active_tab":id,"url":result["url"],"ready":true}))
    }

    pub(super) async fn select_tab(&mut self, id: u64) -> Result<Value> {
        let target = &self
            .tabs
            .get(&id)
            .ok_or("unknown managed browser tab")?
            .target;
        self.call("Target.activateTarget", json!({"targetId":target}), false)
            .await?;
        self.active = Some(id);
        Ok(json!({"active_tab":id}))
    }

    async fn close_target(&mut self, target: &str) -> Result<bool> {
        let response = self
            .call("Target.closeTarget", json!({"targetId":target}), false)
            .await?;
        if response["success"].as_bool() != Some(true) {
            return Ok(false);
        }
        // Chromium acknowledges the request before the target necessarily disappears.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let response = self.call("Target.getTargets", json!({}), false).await?;
            let targets = response["targetInfos"]
                .as_array()
                .ok_or("Chromium did not return a target list")?;
            if !targets.iter().any(|entry| entry["targetId"] == target) {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            sleep(Duration::from_millis(50)).await;
        }
    }

    pub(super) async fn close_tab(&mut self, id: u64) -> Result<Value> {
        let target = self
            .tabs
            .get(&id)
            .ok_or("unknown managed browser tab")?
            .target
            .clone();
        if self.tabs.len() == 1 {
            return Err("use browser_close to close the last managed tab".into());
        }
        if !self.close_target(&target).await.unwrap_or(false) {
            self.healthy = false;
            return Err("Chromium did not confirm the tab closed".into());
        }
        self.tabs.remove(&id);
        if self.active == Some(id) {
            self.active = None;
            let next = *self.tabs.keys().next().expect("remaining tab");
            if self.select_tab(next).await.is_err() {
                self.healthy = false;
                return Err("closed the tab but could not confirm the next active tab".into());
            }
        }
        Ok(json!({"closed_tab":id,"active_tab":self.active}))
    }

    async fn call(&mut self, method: &str, params: Value, page: bool) -> Result<Value> {
        if !self.healthy {
            return Err(
                "browser session lost its DevTools connection; close it before opening a new one"
                    .into(),
            );
        }
        self.sequence += 1;
        let id = self.sequence;
        let mut request = json!({"id":id,"method":method,"params":params});
        if page {
            let page = self
                .active
                .and_then(|id| self.tabs.get(&id))
                .ok_or("no active managed browser tab")?;
            request["sessionId"] = json!(page.session);
        }
        let mut data = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
        data.push(0);
        let exchange = timeout(CALL_TIMEOUT, async {
            self.input
                .write_all(&data)
                .await
                .map_err(|_| "Chromium's input pipe closed")?;
            self.input
                .flush()
                .await
                .map_err(|_| "Chromium's input pipe closed")?;
            loop {
                let mut frame = Vec::new();
                let count = (&mut self.output)
                    .take(MAX_FRAME + 1)
                    .read_until(0, &mut frame)
                    .await
                    .map_err(|_| "could not read Chromium output")?;
                if count == 0 || frame.pop() != Some(0) {
                    return Err("Chromium stopped or returned an oversized frame");
                }
                if count as u64 > MAX_FRAME {
                    return Err("Chromium returned an oversized frame");
                }
                let msg: Value =
                    serde_json::from_slice(&frame).map_err(|_| "invalid Chromium response")?;
                if msg.get("id").and_then(Value::as_u64) == Some(id) {
                    return Ok(msg);
                }
            }
        })
        .await;
        match exchange {
            Ok(Ok(msg)) if msg.get("error").is_some() => Err(format!("Chromium rejected {method}")),
            Ok(Ok(msg)) => msg
                .get("result")
                .cloned()
                .ok_or_else(|| "Chromium returned an incomplete response".into()),
            Ok(Err(msg)) => {
                self.healthy = false;
                Err(msg.into())
            }
            Err(_) => {
                self.healthy = false;
                Err(format!(
                    "Chromium did not confirm {method}; inspect before retrying"
                ))
            }
        }
    }

    pub(super) async fn navigate(&mut self, file: &str) -> Result<Value> {
        let url = browser::local_file(file)?;
        let r = self.call("Page.navigate", json!({"url":url}), true).await?;
        if r.get("errorText").is_some() {
            return Err("Chromium could not open the workspace HTML file".into());
        }
        // This expression is fixed; no client-provided JavaScript is evaluated.
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let state = self
                .call(
                    "Runtime.evaluate",
                    json!({
                        "expression":"({url:location.href,state:document.readyState})",
                        "returnByValue":true
                    }),
                    true,
                )
                .await?;
            let value = &state["result"]["value"];
            if value["url"] == url
                && matches!(value["state"].as_str(), Some("interactive" | "complete"))
            {
                return Ok(json!({"url":url,"ready":true}));
            }
            if Instant::now() >= deadline {
                return Err(
                    "workspace HTML did not become ready; inspect the page before retrying".into(),
                );
            }
            sleep(Duration::from_millis(80)).await;
        }
    }

    pub(super) async fn inspect(&mut self) -> Result<Value> {
        let status = self.call("Runtime.evaluate", json!({
            "expression":"({title:document.title.slice(0,200),url:location.href.slice(0,2048),readyState:document.readyState,activeElement:document.activeElement?.tagName??null})",
            "returnByValue":true
        }), true).await?;
        let tree = self
            .call("Accessibility.getFullAXTree", json!({"depth":4}), true)
            .await?;
        Ok(
            json!({"active_tab":self.active,"page":status["result"]["value"],"viewport":{"width":WIDTH,"height":HEIGHT},"nodes":summarize(&tree)}),
        )
    }

    pub(super) async fn screenshot(&mut self) -> Result<String> {
        let r = self
            .call(
                "Page.captureScreenshot",
                json!({"format":"png","captureBeyondViewport":false}),
                true,
            )
            .await?;
        let data = r["data"]
            .as_str()
            .ok_or("Chromium did not return image data")?;
        if !data.starts_with("iVBORw0KGgo") || data.len() > 2_000_000 {
            return Err("Chromium screenshot was not a supported bounded PNG".into());
        }
        Ok(data.to_owned())
    }

    pub(super) async fn click(&mut self, x: u64, y: u64) -> Result<Value> {
        if x >= WIDTH || y >= HEIGHT {
            return Err("click must be inside the reported viewport".into());
        }
        for action in ["mousePressed", "mouseReleased"] {
            self.call(
                "Input.dispatchMouseEvent",
                json!({
                    "type":action,"x":x,"y":y,"button":"left","clickCount":1
                }),
                true,
            )
            .await?;
        }
        Ok(json!({"clicked":true}))
    }

    pub(super) async fn type_text(&mut self, text: &str) -> Result<Value> {
        if text.is_empty() || text.len() > 4096 || text.contains('\0') {
            return Err("type requests require up to 4096 bytes of nonempty text".into());
        }
        self.call("Input.insertText", json!({"text":text}), true)
            .await?;
        Ok(json!({"inserted":true}))
    }

    pub(super) async fn press_key(&mut self, requested: &str) -> Result<Value> {
        let (key, code, virtual_key, modifiers, text) = match requested {
            "Tab" => ("Tab", "Tab", 9, 0, None),
            "Shift+Tab" => ("Tab", "Tab", 9, 8, None),
            "Enter" => ("Enter", "Enter", 13, 0, Some("\r")),
            "Space" => (" ", "Space", 32, 0, Some(" ")),
            "Escape" => ("Escape", "Escape", 27, 0, None),
            "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37, 0, None),
            "ArrowUp" => ("ArrowUp", "ArrowUp", 38, 0, None),
            "ArrowRight" => ("ArrowRight", "ArrowRight", 39, 0, None),
            "ArrowDown" => ("ArrowDown", "ArrowDown", 40, 0, None),
            "Home" => ("Home", "Home", 36, 0, None),
            "End" => ("End", "End", 35, 0, None),
            "Backspace" => ("Backspace", "Backspace", 8, 0, None),
            "Delete" => ("Delete", "Delete", 46, 0, None),
            _ => return Err("unsupported browser key; use a key listed in the tool schema".into()),
        };
        let mut event = json!({
            "type":if text.is_some() {"keyDown"} else {"rawKeyDown"},
            "key":key,"code":code,"windowsVirtualKeyCode":virtual_key,"modifiers":modifiers,
        });
        if let Some(text) = text {
            event["text"] = json!(text);
            event["unmodifiedText"] = json!(text);
        }
        self.call("Input.dispatchKeyEvent", event, true).await?;
        self.call(
            "Input.dispatchKeyEvent",
            json!({
                "type":"keyUp","key":key,"code":code,
                "windowsVirtualKeyCode":virtual_key,"modifiers":modifiers,
            }),
            true,
        )
        .await
        .map_err(
            |_| "key down was sent but release is unconfirmed; inspect the page before retrying",
        )?;
        Ok(json!({"pressed":true,"active_tab":self.active}))
    }

    pub(super) async fn scroll(&mut self, delta_y: i64) -> Result<Value> {
        if delta_y == 0 || delta_y.unsigned_abs() > 2400 {
            return Err("scroll delta must be between -2400 and 2400 pixels and not zero".into());
        }
        self.call(
            "Input.dispatchMouseEvent",
            json!({
                "type":"mouseWheel","x":WIDTH/2,"y":HEIGHT/2,"deltaX":0,"deltaY":delta_y
            }),
            true,
        )
        .await?;
        Ok(json!({"scrolled":true}))
    }

    pub(super) async fn close(mut self) -> Result<()> {
        if self.healthy {
            // Browser.close may terminate the pipe before delivering a response.
            let _ = self.call("Browser.close", json!({}), false).await;
        }
        drop(self.input);
        match timeout(Duration::from_secs(3), self.child.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            _ => Err("Chromium exit was not confirmed; the operator should inspect or stop the workspace before reopening".into()),
        }
    }
}

fn summarize(tree: &Value) -> Vec<Value> {
    tree["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["ignored"].as_bool() != Some(true))
        .take(90)
        .map(|n| {
            let bounded = |field: &str| {
                n[field]["value"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect::<String>()
            };
            json!({"role":bounded("role"),"name":bounded("name")})
        })
        .collect()
}
