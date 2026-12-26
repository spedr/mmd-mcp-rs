//! A minimal MCP client for the server under test.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

pub(crate) struct Client {
    server: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    requests: u32,
    mmd: Option<u32>,
}

/// The installation to test, from the `MMD_EXE` environment variable.
pub(crate) fn mmd_exe() -> PathBuf {
    std::env::var_os("MMD_EXE").expect("set MMD_EXE to the path of MikuMikuDance.exe").into()
}

/// A file that ships with MMD.
pub(crate) fn sample(path: &str) -> PathBuf {
    mmd_exe().with_file_name("UserFile").join(path)
}

/// Cargo does not know that the server loads the bridge, so it would leave a stale one.
fn build_bridge() {
    let mut build = Command::new(env!("CARGO"));
    build.args(["build", "--package", "mmd-bridge"]);
    if !cfg!(debug_assertions) {
        build.arg("--release");
    }
    assert!(build.status().unwrap().success(), "the bridge does not build");
}

impl Client {
    pub(crate) fn start() -> Self {
        build_bridge();
        let mut server = Command::new(env!("CARGO_BIN_EXE_mmd-mcp"))
            .arg(mmd_exe())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = server.stdin.take().unwrap();
        let output = BufReader::new(server.stdout.take().unwrap());
        let mut client = Self { server, input, output, requests: 0, mmd: None };
        let info = json!({ "name": "regression", "version": "0" });
        client.request(
            "initialize",
            &json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": info }),
        );
        client.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        client
    }

    /// Starts an MMD of its own. Fails if one is open, which could be someone's work.
    pub(crate) fn launch(&mut self) {
        // Not through the server, which would attach to it.
        let filter = ["/nh", "/fi", "imagename eq MikuMikuDance.exe"];
        let open = Command::new("tasklist").args(filter).output().unwrap();
        let open = String::from_utf8_lossy(&open.stdout).contains("MikuMikuDance");
        assert!(!open, "close MMD before running these tests");
        let error = self.fail("scene", json!({}));
        assert!(error.contains("use the launch tool"), "{error}");
        let scene = self.call("launch", json!({}));
        self.mmd = Some(scene["pid"].as_u64().unwrap() as u32);
    }

    pub(crate) const fn mmd(&self) -> u32 {
        self.mmd.expect("MMD was launched")
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        self.requests += 1;
        let id = self.requests;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let mut line = String::new();
            assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "the server stopped");
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["id"] == id {
                return message;
            }
        }
    }

    fn tool(&mut self, name: &str, arguments: &Value) -> (bool, Vec<Value>) {
        let answer = self.request("tools/call", &json!({ "name": name, "arguments": arguments }));
        let result = &answer["result"];
        let content = result["content"].as_array().unwrap_or_else(|| panic!("{name}: {answer}"));
        (result["isError"] == true, content.clone())
    }

    /// Calls a tool that must succeed, and returns its content blocks.
    pub(crate) fn blocks(&mut self, name: &str, arguments: Value) -> Vec<Value> {
        let (failed, content) = self.tool(name, &arguments);
        assert!(!failed, "{name} {arguments}: {content:?}");
        content
    }

    /// Calls a tool that must succeed, and returns its JSON.
    pub(crate) fn call(&mut self, name: &str, arguments: Value) -> Value {
        let content = self.blocks(name, arguments);
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
    }

    /// Calls a tool that must fail, and returns the message.
    pub(crate) fn fail(&mut self, name: &str, arguments: Value) -> String {
        let (failed, content) = self.tool(name, &arguments);
        assert!(failed, "{name} {arguments} succeeded: {content:?}");
        content[0]["text"].as_str().unwrap().to_owned()
    }

    pub(crate) fn new_project(&mut self) {
        let action = json!({ "type": "new_project", "discard_changes": true });
        self.call("action", json!({ "action": action }));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(pid) = self.mmd {
            let pid = pid.to_string();
            let kill = Command::new("taskkill").args(["/f", "/pid", &pid]).output();
            drop(kill);
        }
        drop(self.server.kill());
    }
}
