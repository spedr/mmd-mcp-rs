//! The connection to a running MMD.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use mmd_protocol::{
    KeyQuery, Keys, Model, Outcome, Read, Request, Response, Run, STARTING, Scene, Step,
};
use serde_json::{Value, json};

use crate::process;

const START_TIMEOUT: Duration = Duration::from_secs(60);
/// What fits in MMD's frame box.
const MAX_FRAME: u32 = 9_999_999;

pub(crate) fn check_frame(frame: u32) -> Result<()> {
    ensure!(frame <= MAX_FRAME, "frames go up to {MAX_FRAME}");
    Ok(())
}

/// Goes to a frame. This drops unregistered poses, even at the current frame.
pub(crate) fn go_to(frame: u32) -> Step {
    Step::Type(417, frame.to_string())
}

/// Checks that keys and the current frame can change without losing anything.
pub(crate) fn editable(scene: &Scene) -> Result<()> {
    ensure!(!scene.playback.playing, "MMD is playing; stop it with set_timeline first");
    let posed = scene.models.iter().find(|model| model.unregistered);
    if let Some(model) = posed {
        bail!(
            "the pose on screen of model {} has changes without a key, which this would lose; \
             ask the user, then use run_command with register_pose to keep them or discard_poses to \
             drop them",
            model.slot
        );
    }
    Ok(())
}

/// Adds what MMD said, if anything, to an answer.
pub(crate) fn with_messages(mut answer: Value, outcome: &Outcome) -> Value {
    if !outcome.messages.is_empty() {
        answer["messages"] = json!(outcome.messages);
    }
    answer
}

pub(crate) struct Mmd {
    exe: Option<PathBuf>,
    connection: Option<Connection>,
}

struct Connection {
    pid: u32,
    pipe: BufReader<File>,
}

/// A bridge answer other than the one its request calls for.
fn mismatched() -> anyhow::Error {
    anyhow!("the bridge sent an unexpected answer")
}

impl Mmd {
    pub(crate) const fn new(exe: Option<PathBuf>) -> Self {
        Self { exe, connection: None }
    }

    /// Attaches to `pid`, to the only running MMD, or to a new one.
    pub(crate) fn launch(&mut self, pid: Option<u32>) -> Result<(u32, Scene)> {
        if let (None, Some(connection)) = (pid, &self.connection) {
            let pid = connection.pid;
            if let Ok(scene) = self.scene() {
                return Ok((pid, scene));
            }
        }
        let running = process::running()?;
        let pid = match (pid, running.as_slice()) {
            (Some(pid), _) if running.contains(&pid) => pid,
            (Some(pid), _) => bail!("process {pid} is not MikuMikuDance"),
            (None, []) => {
                let exe = self.exe.as_ref().context(
                    "MMD is not running, and this server was started without the path to \
                     MikuMikuDance.exe",
                )?;
                process::start(exe)?
            }
            (None, [pid]) => *pid,
            (None, pids) => bail!("several MMDs are running; pass one of these as pid: {pids:?}"),
        };
        self.attach(pid)?;
        let started = Instant::now();
        loop {
            match self.scene() {
                Ok(scene) => return Ok((pid, scene)),
                Err(error)
                    if error.to_string() == STARTING && started.elapsed() < START_TIMEOUT =>
                {
                    sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn attach(&mut self, pid: u32) -> Result<()> {
        self.connection = None;
        let pipe = process::enter(pid)?;
        self.connection = Some(Connection { pid, pipe: BufReader::new(pipe) });
        Ok(())
    }

    fn call(&mut self, request: &Request) -> Result<Response> {
        if self.connection.is_none() {
            match process::running()?.as_slice() {
                [pid] => self.attach(*pid)?,
                [] => bail!("MMD is not running; use the launch tool"),
                pids => bail!("several MMDs are running; use launch with one of {pids:?} as pid"),
            }
        }
        let connection = self.connection.as_mut().ok_or_else(mismatched)?;
        match exchange(&mut connection.pipe, request) {
            Ok(answer) => answer.map_err(|error| anyhow!(error)),
            Err(error) => {
                self.connection = None;
                Err(error).context("MMD closed or crashed during the request")
            }
        }
    }

    pub(crate) fn scene(&mut self) -> Result<Scene> {
        match self.call(&Request::Read(Read::Scene))? {
            Response::Scene(scene) => Ok(*scene),
            _ => Err(mismatched()),
        }
    }

    pub(crate) fn model(&mut self, slot: u8) -> Result<Model> {
        match self.call(&Request::Read(Read::Model { slot }))? {
            Response::Model(model) => Ok(model),
            _ => Err(mismatched()),
        }
    }

    pub(crate) fn pose(&mut self, slot: u8) -> Result<Vec<mmd_protocol::BonePose>> {
        match self.call(&Request::Read(Read::Pose { slot }))? {
            Response::Pose(pose) => Ok(pose),
            _ => Err(mismatched()),
        }
    }

    pub(crate) fn keys(&mut self, query: KeyQuery) -> Result<Keys> {
        match self.call(&Request::Read(Read::Keys(query)))? {
            Response::Keys(keys) => Ok(keys),
            _ => Err(mismatched()),
        }
    }

    pub(crate) fn count(&mut self, query: KeyQuery) -> Result<usize> {
        match self.call(&Request::Read(Read::Count(query)))? {
            Response::Count(count) => Ok(count),
            _ => Err(mismatched()),
        }
    }

    pub(crate) fn run(&mut self, run: Run) -> Result<Outcome> {
        match self.call(&Request::Run(run))? {
            Response::Ran(outcome) => Ok(outcome),
            _ => Err(mismatched()),
        }
    }

    pub(crate) fn steps(&mut self, steps: Vec<Step>) -> Result<Outcome> {
        self.run(Run { steps, ..Run::default() })
    }
}

fn exchange(pipe: &mut BufReader<File>, request: &Request) -> Result<Result<Response, String>> {
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    pipe.get_mut().write_all(&line)?;
    let mut answer = String::new();
    pipe.read_line(&mut answer)?;
    Ok(serde_json::from_str(&answer)?)
}
